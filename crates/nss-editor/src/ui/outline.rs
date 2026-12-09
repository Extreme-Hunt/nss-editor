//! The outline under the file tree: the whole project grouped by kind, or
//! the active file. Clicking a row selects its entry; the selected entry's
//! row is highlighted and its parents are opened when the selection changes.

use eframe::egui::{self, collapsing_header::CollapsingState};
use nss_model::outline::{OutlineKind, OutlineNode};
use nss_model::templates::NewEntry;

use crate::app::{App, OutlineMode, Selection};
use crate::preview_state::PreviewState;
use crate::ui::{RowAction, add_menu, row_menu};

struct Rows<'a> {
    preview: &'a PreviewState,
    sel: Option<&'a Selection>,
    /// The selection changed since the last frame: open its parents and
    /// scroll to it.
    reveal: bool,
    clicked: Option<Selection>,
    right_clicked: Option<Selection>,
    /// A choice in a row's right-click menu, with the row's entry.
    action: Option<(Selection, RowAction)>,
}

fn is_selected(n: &OutlineNode, sel: Option<&Selection>) -> bool {
    sel.is_some_and(|s| s.file == n.file && s.range == n.range)
}

fn contains(nodes: &[OutlineNode], sel: Option<&Selection>) -> bool {
    nodes
        .iter()
        .any(|n| is_selected(n, sel) || contains(&n.children, sel))
}

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    let sel = app.selection.clone();
    let mut rows = Rows {
        preview: &app.preview,
        sel: sel.as_ref(),
        reveal: sel.is_some() && sel != app.revealed,
        clicked: None,
        right_clicked: None,
        action: None,
    };
    let mut add: Option<NewEntry> = None;
    app.revealed = sel.clone();
    let active = app.active.clone();
    let mode = &mut app.outline_mode;
    let ws = app.ws.as_mut();
    ui.scope_builder(
        egui::UiBuilder::new().accessibility_label("Outline"),
        |ui| {
            ui.horizontal(|ui| {
                ui.strong("OUTLINE");
                ui.selectable_value(mode, OutlineMode::Project, "Project");
                ui.selectable_value(mode, OutlineMode::File, "File");
                add = add_menu(ui, ws.is_some());
            });
            let Some(ws) = ws else { return };
            egui::ScrollArea::vertical()
                .id_salt("outline")
                .auto_shrink(false)
                .show(ui, |ui| match *mode {
                    OutlineMode::Project => {
                        let o = ws.outline();
                        let groups = [
                            ("menus", "menus".to_string(), &o.menus),
                            (
                                "rules",
                                format!("modify rules ({})", o.rules.len()),
                                &o.rules,
                            ),
                            (
                                "vars",
                                format!("variables ({})", o.variables.len()),
                                &o.variables,
                            ),
                            ("images", format!("images ({})", o.images.len()), &o.images),
                            ("theme", "theme".to_string(), &o.theme),
                            ("settings", "settings".to_string(), &o.settings),
                        ];
                        for (salt, title, nodes) in groups {
                            let reveal = rows.reveal && contains(nodes, rows.sel);
                            egui::CollapsingHeader::new(title)
                                .id_salt(("outline_group", salt))
                                .default_open(salt == "menus")
                                .open(reveal.then_some(true))
                                .show(ui, |ui| node_rows(ui, nodes, &mut rows));
                        }
                    }
                    OutlineMode::File => match active.as_deref().and_then(|p| ws.file_outline(p)) {
                        Some(nodes) => node_rows(ui, nodes, &mut rows),
                        None => {
                            ui.weak("No file open.");
                        }
                    },
                });
        },
    );
    let (clicked, right_clicked, action) = (rows.clicked, rows.right_clicked, rows.action);
    if let Some(sel) = clicked {
        app.select(sel);
    }
    if let Some(sel) = right_clicked {
        app.select_row_for_menu(sel, false);
    }
    if let Some((sel, action)) = action {
        app.run_row_action(sel, action, false);
    }
    if let Some(kind) = add {
        app.add_entry(kind);
    }
}

fn node_rows(ui: &mut egui::Ui, nodes: &[OutlineNode], rows: &mut Rows) {
    for (i, n) in nodes.iter().enumerate() {
        if n.children.is_empty() {
            row(ui, n, rows);
            continue;
        }
        // Keyed by what survives edits elsewhere in the file (not offsets),
        // so the open state does too. The parent's id is part of `ui`'s; the
        // count tells apart same-named siblings (e.g. a file imported twice).
        let twin = nodes[..i]
            .iter()
            .filter(|m| m.file == n.file && m.label == n.label)
            .count();
        let id = ui.make_persistent_id(("outline_node", &n.file, &n.label, twin));
        let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
        if rows.reveal && contains(&n.children, rows.sel) {
            state.set_open(true);
        }
        state
            .show_header(ui, |ui| row(ui, n, rows))
            .body(|ui| node_rows(ui, &n.children, rows));
    }
}

fn row(ui: &mut egui::Ui, n: &OutlineNode, rows: &mut Rows) {
    let selected = is_selected(n, rows.sel);
    let file = n.file.file_name().unwrap_or_default().to_string_lossy();
    let mut tip = format!("{:?} in {file}", n.kind);
    let mut label = egui::RichText::new(&n.label);
    if let Some(reason) = rows.preview.hidden_reason(&n.file, n.range) {
        // Left out of the preview in this scenario.
        label = label.weak();
        tip = format!(
            "{tip}
Hidden: {reason}"
        );
    } else if let reasons @ [_, ..] = rows.preview.undetermined_reasons(&n.file, n.range) {
        label = egui::RichText::new(format!("{} ?", n.label));
        tip = format!(
            "{tip}
Can't tell: {}",
            reasons.join("; ")
        );
    }
    let response = ui.selectable_label(selected, label).on_hover_text(tip);
    if selected && rows.reveal {
        response.scroll_to_me(Some(egui::Align::Center));
    }
    let sel = Selection {
        file: n.file.clone(),
        range: n.range,
    };
    // A right-click acts on its own row, which becomes the selection.
    if response.clicked() {
        rows.clicked = Some(sel.clone());
    }
    if response.secondary_clicked() {
        rows.right_clicked = Some(sel.clone());
    }
    response.context_menu(|ui| {
        if let Some(action) = row_menu(ui, n.kind == OutlineKind::Menu) {
            rows.action = Some((sel.clone(), action));
        }
    });
}
