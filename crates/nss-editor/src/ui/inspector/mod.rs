//! The inspector: the selected entry as a form. Every field can be unset, a bare flag, a
//! literal value in a fitting widget or a raw expression (ƒx), with what it evaluates to in the
//! preview's scenario next to it. Every change is a minimal text edit through
//! [`App::edit_file`], planned on the live text; looking never edits.

mod fields;
mod gradient;
mod keys;
mod lists;
mod widgets;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use eframe::egui;
use nss_model::Entry;
use nss_model::ast::AstNode;
use nss_model::form::{Section, fields_for};
use nss_model::imports::import_lines;
use nss_model::locate::entry_starting_at;
use nss_model::outline::entry_label;
use nss_preview::Explain;
use rowan::{TextRange, TextSize};

use crate::app::{App, Selection};
use crate::ui::image_picker::ImagePicker;
use crate::workspace::norm;
use fields::{Mode, decl_form, field_row};

/// What the form remembers between frames, for one entry.
#[derive(Default)]
pub(crate) struct InspectorState {
    /// The entry (file, start) and the section form the rest belongs to. While a section's form
    /// (or a list) is shown, only the section: an edit above the selected assignment moves its
    /// start, and must not reset the form.
    entry: (Option<(PathBuf, TextSize)>, Option<&'static str>),
    /// The canonical key whose row was last scrolled to, as the selected assignment's.
    key_revealed: Option<String>,
    /// What is typed into a text-like field, while that field has focus.
    drafts: HashMap<FieldKey, Draft>,
    /// Fields switched to ƒx whose text is still a literal or unset (nothing written yet).
    expr_mode: HashSet<FieldKey>,
    /// The image picker, while open.
    picker: Option<OpenPicker>,
    /// The filter box of the variables and images lists.
    list_filter: String,
}

/// The open image picker, and what it was opened for.
struct OpenPicker {
    field: FieldKey,
    /// The document's version then: any other means the text changed behind the picker, and the
    /// field may be another entry's now.
    version: Option<u64>,
    picker: ImagePicker,
    /// Its field was drawn (and so the picker) since `close_lost_picker` last looked.
    drawn: bool,
}

impl InspectorState {
    pub(crate) fn picker_open(&self) -> bool {
        self.picker.is_some()
    }

    /// Closes a picker whose field was not drawn this frame (its entry is gone, or no longer
    /// selected): it would stay open unseen and keep swallowing the shortcuts. Call once a frame,
    /// after the panels.
    pub(crate) fn close_lost_picker(&mut self) {
        self.picker.take_if(|p| !std::mem::take(&mut p.drawn));
    }
}

/// Closes the image picker when the document changed behind it (another program wrote the file):
/// its field may be another entry's now, and OK would write there. Call before the panels.
pub(crate) fn close_stale_picker(app: &mut App) {
    if let Some(p) = &app.inspector.picker
        && p.version != doc_version(app, &p.field.file)
    {
        app.inspector.picker = None;
        app.status_note =
            Some("The file changed, so the image picker closed; nothing was written".into());
    }
}

/// One field of one entry: (file, entry start, canonical name). A theme or settings key is
/// (the file its edits go to, 0, canonical key).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct FieldKey {
    file: PathBuf,
    start: TextSize,
    name: &'static str,
}

#[derive(Debug, Clone)]
struct Draft {
    mode: Mode,
    text: String,
    /// The document version the draft goes with; any other change (undo, typing in the text)
    /// drops it.
    version: Option<u64>,
}

fn doc_version(app: &App, file: &Path) -> Option<u64> {
    app.ws.as_ref()?.doc(file).map(|d| d.version())
}

/// Drops the draft of `key` unless its widget (`id`) has focus and the document is as the
/// draft left it.
fn keep_draft(app: &mut App, ui: &egui::Ui, key: &FieldKey, id: egui::Id) {
    let version = doc_version(app, &key.file);
    let focused = ui.memory(|m| m.has_focus(id));
    app.inspector
        .drafts
        .retain(|k, d| k != key || (focused && d.version == version));
}

/// Records `text`, just typed in `mode`, for the document as it is now.
fn set_draft(app: &mut App, key: &FieldKey, mode: Mode, text: String) {
    let version = doc_version(app, &key.file);
    app.inspector.drafts.insert(
        key.clone(),
        Draft {
            mode,
            text,
            version,
        },
    );
}

/// After the draft of `key` was written: it goes with the new text.
fn draft_written(app: &mut App, key: &FieldKey) {
    let version = doc_version(app, &key.file);
    if let Some(d) = app.inspector.drafts.get_mut(key) {
        d.version = version;
    }
}

/// The entry the form shows, as the live text has it.
struct FormCx {
    file: PathBuf,
    /// The selection's start: edits re-find the entry at it in the live parse.
    at: TextSize,
    entry: Entry,
    /// The same entry in the text the preview was built from; `None` while that text differs
    /// from the live one (a refresh or rebuild is owed), so values show as pending.
    refreshed: Option<Entry>,
}

impl FormCx {
    fn start(&self) -> TextSize {
        self.entry.syntax().text_range().start()
    }

    fn key(&self, name: &'static str) -> FieldKey {
        FieldKey {
            file: self.file.clone(),
            start: self.start(),
            name,
        }
    }
}

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    // The entry at the selection's start in the live text: the selected entry itself, or for a
    // problem's range the entry the problem is in.
    let at = app.selection.as_ref().map(|s| s.range.start());
    let current = app.current_entry();
    let here = current
        .as_ref()
        .map(|(f, e)| (f.clone(), e.syntax().text_range().start()));
    // A theme or settings section or assignment shows its section's form, as does the section's
    // outline group with nothing selected.
    let key_form = match &current {
        Some((file, entry)) => keys::section_of(app, file, entry),
        None if app.selection.is_none() => app.key_form,
        None => None,
    };
    let state_for = match key_form {
        Some(_) => (None, key_form),
        None => (here, None),
    };
    if app.inspector.entry != state_for {
        app.inspector = InspectorState {
            entry: state_for,
            ..InspectorState::default()
        };
    }
    app.key_form_shown = key_form.is_some();
    ui.scope_builder(
        egui::UiBuilder::new().accessibility_label("Inspector"),
        |ui| {
            ui.horizontal(|ui| {
                ui.strong("INSPECTOR");
                crate::ui::add_button(app, ui);
            });
            ui.separator();
            if let Some(group @ (lists::VARIABLES | lists::IMAGES)) = key_form {
                lists::show(app, ui, group);
                return;
            }
            if let Some(section) = key_form {
                let assign = match &current {
                    Some((file, Entry::Assign(a))) => {
                        Some((file.clone(), a.syntax().text_range().start()))
                    }
                    _ => None,
                };
                keys::form(app, ui, section, assign);
                return;
            }
            let (Some((file, entry)), Some(at)) = (current, at) else {
                ui.weak("Nothing selected.");
                return;
            };
            ui.heading(format!(
                "{}  \"{}\"",
                entry.kind_name(),
                entry_label(&entry)
            ));
            let refreshed = refreshed_entry(app, &file, entry.syntax().text_range().start());
            // What the preview's current scenario does with the entry (cached; not recomputed
            // per frame). Only once the preview was built from the live text: before that the
            // range would name what used to be there.
            let explain = refreshed
                .as_ref()
                .map(|e| app.preview.explain(&file, e.syntax().text_range()).cloned());
            let cx = FormCx {
                file,
                at,
                entry,
                refreshed,
            };
            egui::ScrollArea::vertical()
                .id_salt("inspector_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    form(app, ui, &cx);
                    ui.separator();
                    preview_section(ui, explain.as_ref().map(Option::as_ref));
                });
        },
    );
}

/// The form for the entry's kind.
fn form(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    match &cx.entry {
        Entry::Item(_)
        | Entry::Menu(_)
        | Entry::Separator(_)
        | Entry::Modify(_)
        | Entry::Remove(_) => {
            property_form(app, ui, cx);
        }
        Entry::VarDecl(_) | Entry::ImageDecl(_) => decl_form(app, ui, cx),
        Entry::Import(import) => {
            egui::Grid::new("inspector_import")
                .num_columns(2)
                .show(ui, |ui| {
                    ui.label("Path");
                    match import.path_literal() {
                        Some(p) => ui.monospace(p),
                        None => ui.monospace(collapse(&import.syntax().text().to_string())),
                    };
                    ui.end_row();
                });
            // The entry is in the live parse, so it is an enabled import there: its place among
            // the file's imports is where `toggle_import` looks. That re-find (place and path) is
            // the guard, not `row_is_current`: the form is drawn from the live text, so there is
            // no refresh to wait for.
            let mut enabled = true;
            if ui.checkbox(&mut enabled, "Enabled").changed() {
                let range = cx.entry.syntax().text_range();
                let place = app
                    .ws
                    .as_mut()
                    .and_then(|ws| ws.doc_mut(&cx.file))
                    .and_then(|doc| {
                        import_lines(&doc.parsed().root)
                            .into_iter()
                            .enumerate()
                            .find(|(_, l)| l.enabled && l.range == range)
                    });
                match place {
                    Some((index, line)) => app.toggle_import(&cx.file, index, &line.path, enabled),
                    None => app.status_note = Some(crate::drop::FILE_CHANGED.into()),
                }
            }
        }
        // Theme and settings entries have their section's form (see `show`); other sections
        // are shown as written.
        Entry::Section(_) | Entry::Assign(_) | Entry::Error(_) => {
            read_only_grid(ui, &cx.entry);
        }
    }
}

/// Items, menus, separators and rules: one collapsing section per `Section`, open when any of
/// its fields is set.
fn property_form(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    let specs = fields_for(cx.entry.kind_name());
    let mut sections: Vec<(Section, Vec<_>)> = Vec::new();
    for spec in specs {
        match sections.last_mut() {
            Some((s, list)) if *s == spec.section => list.push(spec),
            _ => sections.push((spec.section, vec![spec])),
        }
    }
    for (section, specs) in sections {
        let any_set = specs.iter().any(|s| cx.entry.prop(s.name).is_some());
        egui::CollapsingHeader::new(section_name(section))
            .id_salt(("inspector_section", &cx.file, cx.start(), section))
            .default_open(any_set)
            .show(ui, |ui| {
                for spec in specs {
                    field_row(app, ui, cx, spec);
                }
            });
    }
    if let Entry::Item(item) = &cx.entry {
        let groups = item.command_groups();
        if !groups.is_empty() {
            ui.separator();
            ui.strong("Body commands");
            for group in groups {
                let (Some(first), Some(last)) = (group.first(), group.last()) else {
                    continue;
                };
                let range = TextRange::new(
                    first.syntax().text_range().start(),
                    last.syntax().text_range().end(),
                );
                let text: Vec<String> = group
                    .iter()
                    .map(|p| p.syntax().text().to_string())
                    .collect();
                read_only_value(app, ui, &cx.file, &text.join(" "), range);
            }
        }
    }
}

fn section_name(section: Section) -> &'static str {
    match section {
        Section::Basic => "Basic",
        Section::Placement => "Placement",
        Section::Conditions => "Conditions",
        Section::Command => "Command",
        Section::State => "State",
    }
}

/// A value the form cannot edit: its text, and a button that selects it in the text.
fn read_only_value(app: &mut App, ui: &mut egui::Ui, file: &Path, text: &str, range: TextRange) {
    ui.horizontal_wrapped(|ui| {
        ui.monospace(collapse(text));
        if ui.button("Edit in text").clicked() {
            app.select_text(Selection {
                file: file.to_path_buf(),
                range,
            });
        }
    });
}

/// Section and assignment entries: their settings as written.
fn read_only_grid(ui: &mut egui::Ui, entry: &Entry) {
    let rows: Vec<(String, String)> = match entry {
        Entry::Assign(a) => vec![(a.key().join("."), value_text(a.value()))],
        Entry::Section(s) => s
            .children()
            .iter()
            .filter_map(|c| match c {
                Entry::Assign(a) => Some((a.key().join("."), value_text(a.value()))),
                Entry::Section(inner) => Some((inner.key().join("."), "{…}".into())),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    if rows.is_empty() {
        return;
    }
    egui::Grid::new("inspector_props_grid")
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            for (key, value) in rows {
                ui.monospace(key);
                ui.monospace(value);
                ui.end_row();
            }
        });
}

fn value_text(node: Option<nss_syntax::SyntaxNode>) -> String {
    node.map_or_else(String::new, |n| collapse(&n.text().to_string()))
}

/// The entry at `start` in the text the preview tree was built from, when that is the live
/// text of `file` and the tree is current; `None` while a refresh or rebuild is owed.
fn refreshed_entry(app: &mut App, file: &Path, start: TextSize) -> Option<Entry> {
    let ws = app.ws.as_mut()?;
    let current = ws.doc(file)?.text() == ws.refreshed_text(file)?
        && app.preview.tree.is_some()
        && app.preview.built_for == ws.generation()
        && !ws.stale_files().iter().any(|f| norm(f) == norm(file));
    if !current {
        return None;
    }
    let root = ws.parsed(file)?;
    entry_starting_at(&root, start)
}

/// "In the preview": whether the entry is in the menu for the current scenario, and why.
/// `None` while the preview is not built from the live text yet.
fn preview_section(ui: &mut egui::Ui, explain: Option<Option<&Explain>>) {
    ui.strong("In the preview");
    let Some(explain) = explain else {
        ui.weak("…");
        return;
    };
    let Some(e) = explain else {
        ui.weak("No preview information for this entry");
        return;
    };
    if e.rule {
        for r in &e.reasons {
            ui.label(r);
        }
    } else if e.shown {
        ui.label("Shown");
        for r in &e.reasons {
            ui.weak(format!("Can't tell: {r}"));
        }
    } else {
        ui.label(format!("Hidden: {}", e.reasons.join("; ")));
    }
    for (name, value) in &e.evaluated {
        ui.monospace(format!("{name}: {value}"));
    }
    if e.side_effect {
        ui.weak("side effect skipped");
    }
}

/// Whitespace runs (multi-line values) as single spaces.
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
