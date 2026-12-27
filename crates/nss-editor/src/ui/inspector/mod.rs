//! The inspector: the selected entry as a form. It has the fields that are set, each a bare flag,
//! a literal value in a fitting widget or a raw expression (ƒx), with what it evaluates to in the
//! preview's scenario next to it. "Add property" lists the others. Every change is a minimal text
//! edit through [`App::edit_file`], planned on the live text; looking never edits.

mod add;
mod fields;
mod gradient;
mod keys;
mod lists;
mod rows;
mod widgets;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use eframe::egui;
use eframe::egui::text_edit::TextEditState;
use nss_model::aliases::aliases_of;
use nss_model::ast::AstNode;
use nss_model::edit::{EditError, TextEdit, map_range};
use nss_model::form::{FieldSpec, Section, fields_for};
use nss_model::imports::import_lines;
use nss_model::locate::entry_starting_at;
use nss_model::outline::entry_label;
use nss_model::{Entry, Root};
use nss_preview::Explain;
use rowan::{TextRange, TextSize};

use crate::app::{App, Selection, Tab};
use crate::document::EditKind;
use crate::ui::image_picker::ImagePicker;
use crate::ui::style::subheading;
use crate::workspace::norm;
use fields::{Mode, Shown, add_field, decl_form, field_row, value_id};
pub(crate) use keys::section_of;

/// What the form remembers between frames, for one entry.
#[derive(Default)]
pub(crate) struct InspectorState {
    /// The entry (file, start) and the section form the rest belongs to. While a section's form
    /// (or a list) is shown, only the section: an edit above the selected assignment moves its
    /// start, and must not reset the form.
    entry: (Option<(PathBuf, TextSize)>, Option<&'static str>),
    /// The canonical key whose row was last scrolled to, as the selected assignment's.
    key_revealed: Option<String>,
    /// What is typed into the text-like fields (see [`Draft`]).
    drafts: HashMap<FieldKey, Draft>,
    /// The ids a focused field had and has, after an edit above its entry moved it.
    refocus: Option<(egui::Id, egui::Id)>,
    /// Fields switched to ƒx whose text is still a literal or unset (nothing written yet).
    expr_mode: HashSet<FieldKey>,
    /// Unset text-like fields whose editor "Set" opened: nothing is written until something is
    /// typed.
    opened: HashSet<FieldKey>,
    /// What gets the focus once it is drawn, after "Set" or "×".
    focus_next: Option<(FieldKey, rows::Part)>,
    /// The list of "Add property".
    add: add::AddList,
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

    /// Its tab is left: no field has the focus then, so Undo is not for one out of sight, and the
    /// image picker is closed. What is half typed stays.
    pub(crate) fn leave(&mut self) {
        self.drafts.values_mut().for_each(|d| d.focused = false);
        self.focus_next = None;
        self.picker = None;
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
    if let Some(p) = &app.here.inspector.picker
        && p.version != doc_version(app, &p.field.file)
    {
        app.here.inspector.picker = None;
        app.status_note =
            Some("The file changed, so the image picker closed; nothing was written".into());
    }
}

/// One field of one entry: (file, entry start, canonical name). A theme or settings key is
/// (the file its edits go to, no entry, canonical key).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct FieldKey {
    file: PathBuf,
    start: Option<TextSize>,
    name: &'static str,
}

/// What is typed into a text-like field. Text that is one complete value is written at once, and
/// its draft lives while the field has focus (so a value that reads back differently does not
/// change under the caret). Text that is not is kept here only, shown with the reason, until it
/// is complete, the field's mode is switched, it is undone, the value changes in the file or
/// another entry is shown.
#[derive(Debug, Clone)]
struct Draft {
    mode: Mode,
    text: String,
    /// Why `text` is not in the file; `None` when it is.
    unapplied: Option<String>,
    /// The document version the draft was last checked against, and the value's source in it
    /// (outer `None`: not looked at since the draft was written).
    version: Option<u64>,
    written: Option<Option<String>>,
    /// The field had focus when last drawn.
    focused: bool,
}

/// What the status bar says when the unapplied `draft` of `key` goes.
fn dropped_note(key: &FieldKey, draft: &Draft) -> Option<String> {
    draft
        .unapplied
        .is_some()
        .then(|| format!("{}: unfinished text dropped: {}", key.name, draft.text))
}

impl InspectorState {
    /// `edits` changed `file`: what is remembered per entry moves with its entry, so that it is
    /// never shown for (or written to) another one that took its place. What belonged to an
    /// entry that is gone goes too; returns what to tell the user then.
    pub(crate) fn follow(&mut self, file: &Path, edits: &[TextEdit]) -> Option<String> {
        let moved = |f: &Path, start: TextSize| match f == file {
            true => map_range(TextRange::empty(start), edits).map(|r| r.start()),
            false => Some(start),
        };
        let moved_key = |key: FieldKey| match key.start {
            Some(start) => moved(&key.file, start).map(|start| FieldKey {
                start: Some(start),
                ..key
            }),
            None => Some(key),
        };
        if let (Some((f, start)), _) = &mut self.entry {
            match moved(f, *start) {
                Some(new) => *start = new,
                // The next frame starts afresh, whatever entry is there now.
                None => self.entry = (None, None),
            }
        }
        let mut note = None;
        for (key, draft) in std::mem::take(&mut self.drafts) {
            let old = key.clone();
            match moved_key(key) {
                Some(key) => {
                    if draft.focused && key != old {
                        self.refocus = Some((value_id(&old), value_id(&key)));
                    }
                    self.drafts.insert(key, draft);
                }
                None => note = dropped_note(&old, &draft).or(note),
            }
        }
        for keys in [&mut self.expr_mode, &mut self.opened] {
            *keys = std::mem::take(keys)
                .into_iter()
                .filter_map(moved_key)
                .collect();
        }
        self.focus_next = self
            .focus_next
            .take()
            .and_then(|(key, part)| Some((moved_key(key)?, part)));
        self.picker = self.picker.take().and_then(|p| {
            Some(OpenPicker {
                field: moved_key(p.field)?,
                ..p
            })
        });
        note
    }

    /// Drops the unapplied text of the focused field, which then shows the value in the file
    /// again: what Undo does first. False when there is none.
    pub(crate) fn discard_unapplied(&mut self) -> bool {
        let before = self.drafts.len();
        self.drafts
            .retain(|_, d| !d.focused || d.unapplied.is_none());
        self.drafts.len() < before
    }
}

fn doc_version(app: &App, file: &Path) -> Option<u64> {
    app.ws.as_ref()?.doc(file).map(|d| d.version())
}

/// Called before the field `key` is drawn, with its value's source in the live text (`None`:
/// not set). Drops its draft when the value changed under it, or once it is applied and the
/// field has lost focus.
fn keep_draft(app: &mut App, ui: &egui::Ui, key: &FieldKey, written: Option<String>) {
    let id = value_id(key);
    if let Some((old, _)) = app.here.inspector.refocus.take_if(|(_, new)| *new == id) {
        // The entry moved while its field was typed into: focus and caret move along.
        if let Some(state) = TextEditState::load(ui.ctx(), old) {
            state.store(ui.ctx(), id);
        }
        ui.memory_mut(|m| m.request_focus(id));
    }
    let version = doc_version(app, &key.file);
    let Some(draft) = app.here.inspector.drafts.get_mut(key) else {
        return;
    };
    let written = Some(written);
    let changed = draft.version != version && draft.written != written;
    draft.version = version;
    draft.written = written;
    draft.focused = ui.memory(|m| m.has_focus(id));
    if (changed || (!draft.focused && draft.unapplied.is_none()))
        && let Some(draft) = app.here.inspector.drafts.remove(key)
        && let Some(note) = dropped_note(key, &draft)
    {
        app.status_note = Some(note);
    }
}

/// Records `text`, just typed in `mode`, for the document as it is now. It counts as applied
/// until [`settle_draft`] says otherwise.
fn set_draft(app: &mut App, key: &FieldKey, mode: Mode, text: String) {
    let version = doc_version(app, &key.file);
    let written = app
        .here
        .inspector
        .drafts
        .remove(key)
        .and_then(|d| d.written);
    app.here.inspector.drafts.insert(
        key.clone(),
        Draft {
            mode,
            text,
            unapplied: None,
            version,
            written,
            focused: true,
        },
    );
}

/// After the draft of `key` was written, or refused (`result`): it goes with the new text, or is
/// marked with the reason. Without a draft (a button, a drag) a refusal goes to the status bar.
fn settle_draft(app: &mut App, ui: &egui::Ui, key: &FieldKey, result: Result<(), EditError>) {
    let version = doc_version(app, &key.file);
    let Some(draft) = app.here.inspector.drafts.get_mut(key) else {
        if let Err(e) = result {
            app.status_error = Some(format!("Could not change {}: {e}", key.name));
        }
        return;
    };
    match result {
        Ok(()) => {
            draft.version = version;
            draft.written = None;
        }
        Err(e) => draft.unapplied = Some(e.to_string()),
    }
    // The row's label, drawn before the field, shows it on the next frame.
    ui.ctx().request_repaint();
}

/// What to show in place of the evaluated value while the field holds unapplied text.
fn unapplied(app: &App, key: &FieldKey) -> Option<Shown> {
    let draft = app.here.inspector.drafts.get(key)?;
    draft.unapplied.clone().map(Shown::NotApplied)
}

/// [`App::edit_file`] for a plan that can be refused.
fn edit(
    app: &mut App,
    file: &Path,
    kind: EditKind,
    plan: impl FnOnce(&Root) -> Result<Vec<TextEdit>, EditError>,
) -> Result<(), EditError> {
    let mut refused = None;
    app.edit_file(file, kind, |root| {
        plan(root).unwrap_or_else(|e| {
            refused = Some(e);
            Vec::new()
        })
    })?;
    refused.map_or(Ok(()), Err)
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
            start: Some(self.start()),
            name,
        }
    }
}

const NOTHING: &str = "Select an entry to see and change it";

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    // The entry at the selection's start in the live text: the selected entry itself, or for a
    // problem's range the entry the problem is in.
    let at = app.here.selection.as_ref().map(|s| s.range.start());
    let current = app.current_entry();
    let here = current
        .as_ref()
        .map(|(f, e)| (f.clone(), e.syntax().text_range().start()));
    // A theme or settings section or assignment shows its section's form, as does the section's
    // outline group with nothing selected.
    let key_form = match &current {
        Some((file, entry)) => keys::section_of(app, file, entry),
        None if app.here.selection.is_none() => app.form_section(),
        None => None,
    };
    let state_for = match key_form {
        Some(_) => (None, key_form),
        None => (here, None),
    };
    if app.here.inspector.entry != state_for {
        let old = std::mem::replace(
            &mut app.here.inspector,
            InspectorState {
                entry: state_for,
                ..InspectorState::default()
            },
        );
        if let Some(note) = old.drafts.iter().find_map(|(k, d)| dropped_note(k, d)) {
            app.status_note = Some(note);
        }
    }
    // Enter on its row, which has the focus still.
    if std::mem::take(&mut app.columns.to_fields)
        && let (Some((file, start)), _) = &app.here.inspector.entry
        && let Some((_, entry)) = &current
        // A separator without any keeps the focus.
        && let Some(spec) = first_field(entry)
    {
        let key = FieldKey {
            file: file.clone(),
            start: Some(*start),
            name: spec.name,
        };
        app.here.inspector.focus_next = Some((key, rows::Part::Editor));
        ui.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
    }
    ui.scope_builder(
        egui::UiBuilder::new().accessibility_label("Inspector"),
        |ui| {
            ui.horizontal(|ui| {
                ui.label(subheading("INSPECTOR"));
                // The columns have their own.
                if app.tab() != Tab::Menu {
                    crate::ui::add_button(app, ui);
                }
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
                let why = app.windows_item_note().or_else(|| app.refused_note());
                ui.weak(why.unwrap_or_else(|| NOTHING.into()));
                return;
            };
            let refreshed = refreshed_entry(app, &file, entry.syntax().text_range().start());
            let name = crate::ui::outline::shown_name(app, &file, refreshed.as_ref())
                .unwrap_or_else(|| entry_label(&entry));
            ui.heading(format!("{}  \"{name}\"", entry.kind_name()));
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
                    clear_scroll_bar(ui);
                    form(app, ui, &cx);
                    ui.separator();
                    preview_section(ui, explain.as_ref().map(Option::as_ref));
                });
        },
    );
}

/// Keeps the form clear of the scroll bar, which floats over its right edge.
fn clear_scroll_bar(ui: &mut egui::Ui) {
    let width = ui.available_width() - ui.spacing().scroll.bar_width;
    ui.set_max_width(width);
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

/// Items, menus, separators and rules: the fields that are set, by section, and the rest in a
/// list to add from.
fn property_form(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    let mut sections: Vec<(Section, Vec<&'static FieldSpec>)> = Vec::new();
    let mut unset = Vec::new();
    for spec in fields_for(cx.entry.kind_name()) {
        let set = cx.entry.prop(spec.name).is_some();
        if !(set || always_shown(&cx.entry, spec) || app.here.inspector.in_use(&cx.key(spec.name)))
        {
            unset.push(spec);
            continue;
        }
        match sections.last_mut() {
            Some((s, list)) if *s == spec.section => list.push(spec),
            _ => sections.push((spec.section, vec![spec])),
        }
    }
    for (section, specs) in sections {
        let set = specs.iter().filter(|s| cx.entry.prop(s.name).is_some());
        let set = set.count();
        let open = specs
            .iter()
            .any(|s| app.here.inspector.opens(&cx.key(s.name)));
        let id = egui::Id::unique(("inspector_section", &cx.file, cx.start(), section));
        rows::group(ui, id, section_name(section), set, true, open, |ui| {
            for spec in specs {
                field_row(app, ui, cx, spec);
            }
        });
    }
    let choices: Vec<_> = unset
        .iter()
        .map(|spec| add::Choice {
            name: spec.name,
            label: spec.label,
            group: section_name(spec.section),
            about: spec.about(),
            aliases: aliases_of(spec.name).collect(),
        })
        .collect();
    if let Some(i) = add::show(app, ui, &choices) {
        add_field(app, ui, cx, unset[i]);
    }
    if let Entry::Item(item) = &cx.entry {
        let groups = item.command_groups();
        if !groups.is_empty() {
            ui.separator();
            ui.label(subheading("Body commands"));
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

/// What an entry is known by, and what an item does, show before they are set.
fn always_shown(entry: &Entry, spec: &FieldSpec) -> bool {
    match (spec.name, entry) {
        ("title" | "image", _) => true,
        ("cmd", Entry::Item(item)) => {
            item.command_groups().is_empty()
                && !fields_for("item")
                    .iter()
                    .any(|s| s.name.starts_with("cmd-") && entry.prop(s.name).is_some())
        }
        _ => false,
    }
}

/// The field that Enter on the entry's row goes to: its title, else the first one shown.
fn first_field(entry: &Entry) -> Option<&'static FieldSpec> {
    let is_shown = |s: &FieldSpec| entry.prop(s.name).is_some() || always_shown(entry, s);
    let mut fields = fields_for(entry.kind_name());
    fields.retain(|s| is_shown(s));
    let title = fields.iter().position(|s| s.name == "title");
    fields.get(title.unwrap_or(0)).copied()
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
    ui.label(subheading("In the preview"));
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
