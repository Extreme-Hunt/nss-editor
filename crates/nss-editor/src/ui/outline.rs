//! The outline under the file tree: the whole project grouped by kind, or
//! the active file. Clicking a row selects its entry; the selected entry's
//! row is highlighted and its parents are opened when the selection changes.
//!
//! Rows are drag sources. While an entry is dragged, the upper half of a row means "before it",
//! the lower half "after it", or for a menu "into it, at the end".

use std::path::PathBuf;

use eframe::egui::{self, Pos2, Sense, accesskit::Role, collapsing_header::CollapsingState};
use nss_model::Entry;
use nss_model::imports::{ImportLine, import_lines};
use nss_model::locate::{container_holding, entry_starting_at};
use nss_model::outline::{OutlineKind, OutlineNode};
use nss_model::templates::NewEntry;
use nss_preview::{Dragged, DropTarget, SourceRef};

use crate::app::{App, OutlineMode, Selection};
use crate::preview_state::PreviewState;
use crate::ui::{DropMark, RowAction, add_menu, drag_payload, drop_feedback, focus_ring, row_menu};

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
    /// The pointer, while an entry is dragged.
    drag_pointer: Option<Pos2>,
    /// The drop slot under the pointer.
    slot: Option<Slot>,
    /// A row whose drag started this frame.
    drag_started: Option<Selection>,
    /// An import's text was clicked.
    import_clicked: Option<Selection>,
    /// An import's checkbox was clicked: its file, its place among the file's imports, its path
    /// and the state asked for.
    toggle: Option<(PathBuf, usize, String, bool)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlotPlace {
    Before,
    After,
    /// Into a menu, at the end.
    Into,
}

/// A drop slot next to (or in) a row's entry.
struct Slot {
    row: Selection,
    place: SlotPlace,
    mark: DropMark,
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
    let payload = drag_payload(ui.ctx());
    let mut rows = Rows {
        preview: &app.preview,
        sel: sel.as_ref(),
        reveal: sel.is_some() && sel != app.revealed,
        clicked: None,
        right_clicked: None,
        action: None,
        drag_pointer: payload.as_ref().and_then(|_| ui.ctx().pointer_latest_pos()),
        slot: None,
        drag_started: None,
        import_clicked: None,
        toggle: None,
    };
    let mut add: Option<NewEntry> = None;
    let mut group_clicked: Option<&'static str> = None;
    let key_form = app.key_form;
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
            let imports: Vec<(PathBuf, Vec<ImportLine>)> = match *mode {
                OutlineMode::Project => {
                    let files: Vec<PathBuf> = ws
                        .files()
                        .filter(|f| ws.is_reachable(f))
                        .map(PathBuf::from)
                        .collect();
                    files
                        .into_iter()
                        .filter_map(|f| {
                            let lines = import_lines(&ws.parsed(&f)?);
                            (!lines.is_empty()).then_some((f, lines))
                        })
                        .collect()
                }
                OutlineMode::File => active
                    .as_deref()
                    .and_then(|p| Some((p.to_path_buf(), import_lines(&ws.parsed(p)?))))
                    .filter(|(_, lines)| !lines.is_empty())
                    .into_iter()
                    .collect(),
            };
            egui::ScrollArea::vertical()
                .id_salt("outline")
                .auto_shrink(false)
                .show(ui, |ui| match *mode {
                    OutlineMode::Project => {
                        import_group(ui, &imports, true, &mut rows);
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
                            if let Some(section) = form_section(salt) {
                                // The header itself is a row: it shows the section's form.
                                let id = ui.make_persistent_id(("outline_group", salt));
                                let mut state =
                                    CollapsingState::load_with_default_open(ui.ctx(), id, false);
                                if reveal {
                                    state.set_open(true);
                                }
                                let selected = rows.sel.is_none() && key_form == Some(section);
                                let (arrow, ..) = state
                                    .show_header(ui, |ui| {
                                        if ui.selectable_label(selected, &title).clicked() {
                                            group_clicked = Some(section);
                                        }
                                    })
                                    .body(|ui| node_rows(ui, nodes, &mut rows));
                                expander(ui, &arrow, &title);
                                continue;
                            }
                            egui::CollapsingHeader::new(title)
                                .id_salt(("outline_group", salt))
                                .default_open(salt == "menus")
                                .open(reveal.then_some(true))
                                .show(ui, |ui| node_rows(ui, nodes, &mut rows));
                        }
                    }
                    OutlineMode::File => {
                        import_group(ui, &imports, false, &mut rows);
                        match active.as_deref().and_then(|p| ws.file_outline(p)) {
                            Some(nodes) => node_rows(ui, nodes, &mut rows),
                            None => {
                                ui.weak("No file open.");
                            }
                        }
                    }
                });
        },
    );
    let (clicked, right_clicked, action, slot, drag_started) = (
        rows.clicked,
        rows.right_clicked,
        rows.action,
        rows.slot,
        rows.drag_started,
    );
    let (import_clicked, toggle) = (rows.import_clicked, rows.toggle);
    if let Some(sel) = import_clicked {
        app.click_row(sel, false);
    }
    if let Some((file, index, path, enabled)) = toggle {
        app.toggle_import(&file, index, &path, enabled);
    }
    if let Some(row) = drag_started {
        let dragged = Dragged::Entry(SourceRef {
            file: row.file,
            range: row.range,
        });
        app.start_drag(ui.ctx(), dragged, false);
    }
    if let Some(sel) = clicked {
        app.click_row(sel, false);
    }
    if let Some(sel) = right_clicked {
        app.select_row_for_menu(sel, false);
    }
    if let Some((sel, action)) = action {
        app.run_row_action(ui.ctx(), sel, action, false);
    }
    if let Some(kind) = add {
        app.add_entry(kind);
    }
    if let Some(section) = group_clicked {
        app.show_key_form(section);
    }
    if let (Some(payload), Some(slot)) = (payload, slot)
        && let Some(target) = drop_target(app, &slot.row, slot.place)
    {
        drop_feedback(app, ui, &payload, target, slot.mark);
    }
}

/// What an outline group header shows in the inspector: the form of `theme` or `settings`, or
/// the list of `variables` or `images`.
fn form_section(group: &str) -> Option<&'static str> {
    match group {
        "theme" => Some("theme"),
        "settings" => Some("settings"),
        "vars" => Some("variables"),
        "images" => Some("images"),
        _ => None,
    }
}

/// The outline slot as `move_entry` counts it, from the parse the outline was made from.
fn drop_target(app: &mut App, row: &Selection, place: SlotPlace) -> Option<DropTarget> {
    let root = app.ws.as_mut()?.parsed(&row.file)?;
    let entry = entry_starting_at(&root, row.range.start())
        .filter(|e| e.syntax().text_range() == row.range)?;
    let (menu_start, index) = match (place, &entry) {
        (SlotPlace::Into, Entry::Menu(m)) => (Some(row.range.start()), m.body().len()),
        (SlotPlace::Into, _) => return None,
        (SlotPlace::Before | SlotPlace::After, _) => {
            let (container, own) = container_holding(&entry)?;
            (
                container.menu_start(),
                own + usize::from(place == SlotPlace::After),
            )
        }
    };
    Some(DropTarget::Source {
        file: row.file.clone(),
        menu_start,
        index,
    })
}

/// The "imports" group: each import with a checkbox that switches it on and off. Clicking the
/// path selects the import's entry; a disabled import is only a comment and has none.
fn import_group(
    ui: &mut egui::Ui,
    files: &[(PathBuf, Vec<ImportLine>)],
    per_file: bool,
    rows: &mut Rows,
) {
    let count: usize = files.iter().map(|(_, lines)| lines.len()).sum();
    if count == 0 {
        return;
    }
    egui::CollapsingHeader::new(format!("imports ({count})"))
        .id_salt("outline_group_imports")
        .default_open(true)
        .show(ui, |ui| {
            for (file, lines) in files {
                if per_file {
                    ui.weak(file.file_name().unwrap_or_default().to_string_lossy());
                }
                for (index, line) in lines.iter().enumerate() {
                    import_row(ui, file, index, line, rows);
                }
            }
        });
}

fn import_row(ui: &mut egui::Ui, file: &PathBuf, index: usize, line: &ImportLine, rows: &mut Rows) {
    ui.horizontal(|ui| {
        let mut on = line.enabled;
        let checkbox = ui.checkbox(&mut on, "");
        let label = line.path.clone();
        ui.ctx()
            .accesskit_node_builder(checkbox.id, |node| node.set_label(label));
        if checkbox.changed() {
            rows.toggle = Some((file.clone(), index, line.path.clone(), on));
        }
        let selected = line.enabled
            && rows
                .sel
                .is_some_and(|s| s.file == *file && s.range == line.range);
        let mut text = egui::RichText::new(&line.path);
        if !line.enabled {
            text = text.weak();
        }
        // Truncated: a long path must not widen the panel.
        let response = ui
            .add(egui::Button::selectable(selected, text).truncate())
            .on_hover_text(&line.path);
        if response.clicked() && line.enabled {
            rows.import_clicked = Some(Selection {
                file: file.clone(),
                range: line.range,
            });
        }
    });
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
        let (arrow, ..) = state
            .show_header(ui, |ui| row(ui, n, rows))
            .body(|ui| node_rows(ui, &n.children, rows));
        expander(ui, &arrow, &n.label);
    }
}

fn row(ui: &mut egui::Ui, n: &OutlineNode, rows: &mut Rows) {
    let selected = is_selected(n, rows.sel);
    let file = n.file.file_name().unwrap_or_default().to_string_lossy();
    let mut tip = format!("{:?} in {file}", n.kind);
    let mut label = egui::RichText::new(&n.label);
    if let Some(reason) = rows.preview.hidden_reason(&n.file, n.range) {
        // Left out of the preview in this scenario.
        if !selected {
            label = label.weak();
        }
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
    let response = ui
        .selectable_label(selected, label)
        .interact(Sense::drag())
        .on_hover_text(tip);
    if selected && rows.reveal {
        response.scroll_to_me(Some(egui::Align::Center));
    }
    let sel = Selection {
        file: n.file.clone(),
        range: n.range,
    };
    if response.drag_started() {
        rows.drag_started = Some(sel.clone());
    }
    if let Some(p) = rows.drag_pointer {
        rows.slot = slot_at(ui, &response.rect, p, n.kind == OutlineKind::Menu)
            .map(|(place, mark)| Slot {
                row: sel.clone(),
                place,
                mark,
            })
            .or(rows.slot.take());
    }
    // A right-click acts on its own row, which becomes the selection.
    if response.clicked() {
        rows.clicked = Some(sel.clone());
    }
    let menu = row_menu(ui, &response, n.kind == OutlineKind::Menu);
    if menu.opened {
        rows.right_clicked = Some(sel.clone());
    }
    if let Some(action) = menu.action {
        rows.action = Some((sel, action));
    }
}

/// The expand arrow of the row or group `name`: egui gives it neither a name nor a visible focus.
fn expander(ui: &egui::Ui, arrow: &egui::Response, name: &str) {
    let id = arrow.id;
    let open = CollapsingState::load(ui.ctx(), id).is_some_and(|s| s.is_open());
    let label = format!("{} {name}", if open { "Collapse" } else { "Expand" });
    arrow.widget_info(|| egui::WidgetInfo::labeled(Role::Button, true, &label));
    ui.ctx()
        .accesskit_node_builder(id, |n| n.set_expanded(open));
    focus_ring(ui, arrow);
}

/// The slot of the row at `rect` under `p`: its band reaches halfway into the gaps around it.
fn slot_at(ui: &egui::Ui, rect: &egui::Rect, p: Pos2, menu: bool) -> Option<(SlotPlace, DropMark)> {
    let clip = ui.clip_rect();
    let half_gap = ui.spacing().item_spacing.y / 2.0;
    let (top, bottom) = (rect.top() - half_gap, rect.bottom() + half_gap);
    if !clip.contains(p) || p.y < top || p.y >= bottom {
        return None;
    }
    let x = clip.x_range();
    Some(match (p.y >= rect.center().y, menu) {
        (false, _) => (SlotPlace::Before, DropMark::Line { x, y: top }),
        (true, false) => (SlotPlace::After, DropMark::Line { x, y: bottom }),
        (true, true) => (SlotPlace::Into, DropMark::Into(*rect)),
    })
}
