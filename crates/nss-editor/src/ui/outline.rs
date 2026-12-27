//! The outline: the project's entries grouped by kind, each tab with its own groups, or in Menu
//! the active file's. Clicking a row selects its entry; the selected entry's row is highlighted
//! and its parents are opened when the selection changes.
//!
//! Rows are drag sources. While an entry is dragged, the upper half of a row means "before it",
//! the lower half "after it", or for a menu "into it, at the end".

use std::path::{Path, PathBuf};

use eframe::egui::{self, Pos2, Sense, accesskit::Role, collapsing_header::CollapsingState};
use nss_eval::System;
use nss_model::locate::{container_holding, entry_starting_at};
use nss_model::outline::{OutlineKind, OutlineNode};
use nss_model::templates::NewEntry;
use nss_model::{Entry, Root};
use nss_preview::{Dragged, DropTarget, SourceRef};

use crate::app::{App, OutlineMode, Selection, Tab};
use crate::preview_state::{PreviewState, ShownTitle};
use crate::ui::style::subheading;
use crate::ui::{DropMark, RowAction, add_menu, drag_payload, drop_feedback, focus_ring, row_menu};

struct Rows<'a> {
    preview: &'a mut PreviewState,
    system: &'a dyn System,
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
    /// See [`PreviewState::outdated_files`]: rows of these files keep their written label.
    outdated: Option<Vec<PathBuf>>,
    /// Every file's parse the outline was made from.
    roots: Vec<(PathBuf, Root)>,
}

impl Rows<'_> {
    /// The title of `n`'s entry in the menu.
    fn title(&mut self, n: &OutlineNode) -> Option<ShownTitle> {
        if !has_title(n.kind) || self.outdated.as_ref()?.contains(&n.file) {
            return None;
        }
        let roots = &self.roots;
        self.preview.title(self.system, &n.file, n.range, || {
            let (_, root) = roots.iter().find(|(f, _)| *f == n.file)?;
            entry_starting_at(root, n.range.start())
        })
    }
}

fn has_title(kind: OutlineKind) -> bool {
    use OutlineKind::{Item, Menu, Modify};
    matches!(kind, Item | Menu | Modify)
}

/// `title` as the name of a row or heading: a rule's says what it is.
fn named(title: &ShownTitle, rule: bool) -> String {
    if rule {
        format!("modify: {}", title.text)
    } else {
        title.text.clone()
    }
}

/// The name the outline has for `entry` of `file`, when the menu gives it one. `entry` is from
/// the text the preview was built from (`None` while that is not the current text).
pub(crate) fn shown_name(app: &mut App, file: &Path, entry: Option<&Entry>) -> Option<String> {
    let entry = entry?;
    let range = entry.syntax().text_range();
    let title = app
        .preview
        .title(app.system.as_ref(), file, range, || Some(entry.clone()))?;
    Some(named(&title, matches!(entry, Entry::Modify(_))))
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
    let sel = app.here.selection.clone();
    let key_form = app.form_section();
    let tab = app.tab();
    let payload = drag_payload(ui.ctx());
    let mut rows = Rows {
        preview: &mut app.preview,
        system: app.system.as_ref(),
        sel: sel.as_ref(),
        reveal: sel.is_some() && sel != app.here.revealed,
        clicked: None,
        right_clicked: None,
        action: None,
        drag_pointer: payload.as_ref().and_then(|_| ui.ctx().pointer_latest_pos()),
        slot: None,
        drag_started: None,
        outdated: None,
        roots: Vec::new(),
    };
    let mut add: Option<NewEntry> = None;
    let mut group_clicked: Option<&'static str> = None;
    app.here.revealed = sel.clone();
    let active = app.active.clone();
    let mode = &mut app.outline_mode;
    let ws = app.ws.as_mut();
    ui.scope_builder(
        egui::UiBuilder::new().accessibility_label("Outline"),
        |ui| {
            ui.horizontal(|ui| {
                ui.label(subheading("OUTLINE"));
                if tab == Tab::Menu {
                    ui.selectable_value(mode, OutlineMode::Project, "Project");
                    ui.selectable_value(mode, OutlineMode::File, "File");
                }
                add = add_menu(ui, ws.is_some());
            });
            let Some(ws) = ws else { return };
            // For the titles not looked up since the build: finding their entries.
            rows.outdated = rows.preview.outdated_files(ws);
            if rows.outdated.is_some() {
                let files: Vec<PathBuf> = ws.files().map(PathBuf::from).collect();
                let parsed = files.into_iter().filter_map(|f| Some((ws.parsed(&f)?, f)));
                rows.roots = parsed.map(|(root, f)| (f, root)).collect();
            }
            egui::ScrollArea::vertical()
                .id_salt("outline")
                .auto_shrink(false)
                .show(ui, |ui| match *mode {
                    OutlineMode::File if tab == Tab::Menu => {
                        match active.as_deref().and_then(|p| ws.file_outline(p)) {
                            Some(nodes) => node_rows(ui, nodes, &mut rows),
                            None => {
                                ui.weak("No file open.");
                            }
                        }
                    }
                    _ => {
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
                            if tab_of_group(salt) != tab {
                                continue;
                            }
                            let open = !matches!(salt, "vars" | "images");
                            let reveal = rows.reveal && contains(nodes, rows.sel);
                            if let Some(section) = form_section(salt) {
                                // The header itself is a row: it shows the section's form.
                                let id = ui.make_persistent_id(("outline_group", salt));
                                let mut state =
                                    CollapsingState::load_with_default_open(ui.ctx(), id, open);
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
                                .default_open(open)
                                .open(reveal.then_some(true))
                                .show(ui, |ui| node_rows(ui, nodes, &mut rows));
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

fn tab_of_group(group: &str) -> Tab {
    match group {
        "menus" => Tab::Menu,
        "theme" => Tab::Theme,
        "settings" => Tab::Settings,
        _ => Tab::Rules,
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
        let (arrow, header, _) = state
            .show_header(ui, |ui| row(ui, n, rows))
            .body(|ui| node_rows(ui, &n.children, rows));
        expander(ui, &arrow, &header.inner);
    }
}

/// The row of one entry; returns the name it shows.
fn row(ui: &mut egui::Ui, n: &OutlineNode, rows: &mut Rows) -> String {
    let title = rows.title(n);
    let name = title.as_ref().map_or_else(
        || n.label.clone(),
        |t| named(t, n.kind == OutlineKind::Modify),
    );
    let selected = is_selected(n, rows.sel);
    let file = n.file.file_name().unwrap_or_default().to_string_lossy();
    let mut tip = format!("{:?} in {file}", n.kind);
    if let Some(t) = title.filter(|_| name != n.label) {
        // What the row doesn't say: the title as written, and what a rule is for.
        if n.kind == OutlineKind::Modify {
            tip = format!("{tip}\n{}", n.label);
        }
        tip = format!("{tip}\nTitle: {}", t.written);
    }
    let mut label = egui::RichText::new(&name);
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
        label = egui::RichText::new(format!("{name} ?"));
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
    name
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
