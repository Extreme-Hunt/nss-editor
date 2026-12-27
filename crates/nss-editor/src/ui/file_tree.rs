//! The project file tree, grouped by folder. Files `shell.nss` doesn't reach
//! are greyed; dirty files carry `●`. Files that can't be read are listed but can't be opened.
//!
//! A file one import line imports has that import's checkbox; the imports that fit no single
//! file are in a group at the end.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Key, Modifiers};

use crate::app::{App, Selection};
use crate::drop::FILE_CHANGED;
use crate::import_places::{ImportAt, NoRow};
use crate::ui::{file_label, file_name, style};

/// What the tree leaves the outline below it: its header and the first menus. And what the tree
/// keeps in a panel too low for that: three rows.
const MIN_OUTLINE: f32 = 144.0;
const MIN_TREE: f32 = 72.0;

/// The tree's share of a panel of this height: half, or less in a low one.
fn max_height(panel: f32) -> f32 {
    (panel * 0.5).min((panel - MIN_OUTLINE).max(MIN_TREE))
}

/// What the rows were asked to do this frame.
#[derive(Default)]
struct Asked {
    open: Option<PathBuf>,
    /// An import's checkbox, and the state asked for.
    toggle: Option<(ImportAt, bool)>,
    go_to: Option<ImportAt>,
}

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    let Some(ws) = &app.ws else {
        ui.weak("No project open. File ▸ Open folder…");
        return;
    };
    // Relative folder → files; the root's own files are under "".
    let mut groups: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    let unreadable = ws.unreadable().keys().map(PathBuf::as_path);
    let unopened = unreadable.filter(|f| {
        ws.doc(f).is_none() && f.extension().is_some_and(|e| e.eq_ignore_ascii_case("nss"))
    });
    for f in ws.files().chain(unopened) {
        let rel = f.strip_prefix(ws.root()).unwrap_or(f);
        let dir = rel.parent().map(Path::to_path_buf).unwrap_or_default();
        groups.entry(dir).or_default().push(f.to_path_buf());
    }
    let mut asked = Asked::default();
    ui.scope_builder(egui::UiBuilder::new().accessibility_label("Files"), |ui| {
        egui::ScrollArea::vertical()
            .id_salt("file_tree")
            .max_height(max_height(ui.available_height()))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (dir, files) in &groups {
                    if dir.as_os_str().is_empty() {
                        file_rows(app, ui, files, &mut asked);
                    } else {
                        egui::CollapsingHeader::new(dir.display().to_string())
                            .id_salt(dir)
                            .default_open(true)
                            .show(ui, |ui| file_rows(app, ui, files, &mut asked));
                    }
                }
                other_imports(ui, ws.import_places().others(), app, &mut asked);
            });
    });
    if let Some(path) = asked.open {
        app.open_text();
        app.open_file(&path);
    }
    if let Some((at, on)) = asked.toggle {
        app.toggle_import(&at.file, at.index, &at.line.path, on);
    }
    if let Some(at) = asked.go_to {
        go_to(app, at);
    }
}

fn file_rows(app: &App, ui: &mut egui::Ui, files: &[PathBuf], asked: &mut Asked) {
    let Some(ws) = &app.ws else { return };
    for f in files {
        let import = ws.import_places().of_file(f);
        ui.horizontal(|ui| {
            // The same room with and without a checkbox, so the names line up.
            let slot = checkbox_slot(ui);
            if let Some(at) = import {
                import_checkbox(ui, slot, at, &file_name(f), asked);
            }
            let row = file_row(app, ui, f, import, asked);
            if let Some(at) = import {
                import_menu(ui, &row, at, asked);
            }
        });
    }
}

fn file_row(
    app: &App,
    ui: &mut egui::Ui,
    f: &Path,
    import: Option<&ImportAt>,
    asked: &mut Asked,
) -> egui::Response {
    let ws = app.ws.as_ref();
    let mut text = egui::RichText::new(file_label(app, f));
    let mut hover = f.display().to_string();
    let unreadable = ws
        .filter(|ws| ws.doc(f).is_none())
        .and_then(|ws| ws.unreadable().get(f));
    let reachable = ws.is_some_and(|ws| ws.is_reachable(f));
    let selected = app.active.as_deref() == Some(f);
    if let Some(why) = unreadable {
        hover.push_str(&format!("\nCan't be read: {}", why.error));
    } else if !reachable {
        if !selected {
            text = text.color(ui.visuals().weak_text_color());
        }
        hover.push_str("\nNot imported by shell.nss");
    }
    if let Some(at) = import {
        let state = if at.line.enabled { "on" } else { "off" };
        hover.push_str(&format!("\nIts import is {state}: {}", place(at)));
        hover.push_str("\nRight-click to go to the import");
    }
    if unreadable.is_some() {
        let mut label = egui::Label::new(text.weak());
        if import.is_some() {
            label = label.sense(egui::Sense::click());
        }
        return ui.add(label).on_hover_text(hover);
    }
    let row = ui.selectable_label(selected, text).on_hover_text(hover);
    if row.clicked() {
        asked.open = Some(f.to_path_buf());
    }
    row
}

/// `shell.nss, line 12`
fn place(at: &ImportAt) -> String {
    format!("{}, line {}", file_name(&at.file), at.line_number)
}

/// The room of a row's checkbox.
fn checkbox_slot(ui: &mut egui::Ui) -> egui::Rect {
    ui.allocate_space(egui::Vec2::splat(ui.spacing().interact_size.y))
        .1
}

fn import_checkbox(
    ui: &mut egui::Ui,
    slot: egui::Rect,
    at: &ImportAt,
    name: &str,
    asked: &mut Asked,
) {
    let mut on = at.line.enabled;
    let checkbox = ui.put(slot, egui::Checkbox::without_text(&mut on));
    let label = format!("Import {name}");
    ui.ctx()
        .accesskit_node_builder(checkbox.id, |node| node.set_label(label));
    if checkbox.changed() {
        asked.toggle = Some((at.clone(), on));
    }
}

/// A file row's menu, which leads to its import. A right-click opens it, and so do Shift+F10 and
/// the Menu key on the focused row.
fn import_menu(ui: &egui::Ui, row: &egui::Response, at: &ImportAt, asked: &mut Asked) {
    let ctx = ui.ctx();
    let id = egui::Popup::default_response_id(row);
    let was_open = egui::Popup::is_id_open(ctx, id);
    let key = row.has_focus()
        && ui.input_mut(|i| {
            i.consume_key(Modifiers::SHIFT, Key::F10) || i.consume_key(Modifiers::NONE, Key::Menu)
        });
    let open = key || row.secondary_clicked();
    egui::Popup::menu(row)
        .style(style::menu)
        .open_memory(open.then_some(egui::SetOpenCommand::Bool(true)))
        .show(|ui| {
            let button = ui.button(format!("Go to import in {}", file_name(&at.file)));
            if open {
                button.request_focus();
            }
            if button.clicked() {
                ui.close();
                asked.go_to = Some(at.clone());
            }
        });
    // Closed by the keyboard: the row gets the focus back.
    let closed = was_open && !egui::Popup::is_id_open(ctx, id);
    if closed && !ui.input(|i| i.pointer.any_click()) {
        row.request_focus();
    }
}

/// The imports without a file row of their own, open while one of them is missing.
fn other_imports(ui: &mut egui::Ui, others: &[(ImportAt, NoRow)], app: &App, asked: &mut Asked) {
    if others.is_empty() {
        return;
    }
    let missing = others.iter().filter(|(_, w)| *w == NoRow::Missing).count();
    let mut title = egui::RichText::new(format!("other imports ({})", others.len()));
    if missing > 0 {
        title = egui::RichText::new(format!(
            "other imports ({}, {missing} missing)",
            others.len()
        ))
        .color(ui.visuals().warn_fg_color);
    }
    egui::CollapsingHeader::new(title)
        // Its own state while something is missing: it then opens though it was closed before.
        .id_salt(("other_imports", missing > 0))
        .default_open(missing > 0)
        .show(ui, |ui| {
            for (at, why) in others {
                ui.horizontal(|ui| {
                    let slot = checkbox_slot(ui);
                    import_checkbox(
                        ui,
                        slot,
                        at,
                        &format!("{} ({})", at.line.path, place(at)),
                        asked,
                    );
                    other_import(ui, at, *why, app.selection.as_ref(), asked);
                });
            }
        });
}

fn other_import(
    ui: &mut egui::Ui,
    at: &ImportAt,
    why: NoRow,
    selection: Option<&Selection>,
    asked: &mut Asked,
) {
    let selected =
        at.line.enabled && selection.is_some_and(|s| s.file == at.file && s.range == at.line.range);
    let path = &at.line.path;
    let mut text = egui::RichText::new(match why {
        NoRow::Missing => format!("{path} (missing)"),
        // Tells the lines apart.
        NoRow::Several => format!("{path} (line {})", at.line_number),
        _ => path.clone(),
    });
    if why == NoRow::Missing && !selected {
        text = text.color(ui.visuals().warn_fg_color);
    } else if !at.line.enabled {
        text = text.weak();
    }
    let reason = match why {
        NoRow::Missing => "The file does not exist",
        NoRow::Several => "The file is imported more than once",
        NoRow::Expression => "The path is not a plain string, so the file is not known",
        NoRow::Main => "This is the project's main file",
        NoRow::Elsewhere => "Not one of the project's files",
    };
    let state = if at.line.enabled { "On" } else { "Off" };
    // Truncated: a long path must not widen the panel.
    let row = ui
        .add(egui::Button::selectable(selected, text).truncate())
        .on_hover_text(format!(
            "{path}\n{state}: {}\n{reason}\nClick to go to the import",
            place(at)
        ));
    if row.clicked() {
        asked.go_to = Some(at.clone());
    }
}

/// Selects the import, which shows it in the text and the inspector. One that is off is only a
/// comment: it is marked in the text, and no entry is selected.
fn go_to(app: &mut App, at: ImportAt) {
    let selection = Selection {
        file: at.file,
        range: at.line.range,
    };
    if at.line.enabled {
        app.open_text();
        app.click_row(selection, false);
    } else if app.row_is_current(&selection.file, false) {
        app.select_text(selection);
        // The Enter that chose this would replace the marked text.
        app.pending_focus = false;
        app.selection = None;
        app.status_note = None;
    } else {
        app.status_note = Some(FILE_CHANGED.into());
    }
}
