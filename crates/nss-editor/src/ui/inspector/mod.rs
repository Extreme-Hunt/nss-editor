//! The inspector: the selected entry as a form (that of a menu entry is in `details`). It has the
//! fields that are set, each a bare flag, a literal value in a fitting widget or a raw expression
//! (ƒx), with what it evaluates to in the preview's scenario next to it. "Add property" lists the
//! others, on a page. Every change is a minimal text edit through [`App::edit_file`], planned on
//! the live text; looking never edits.

mod add;
mod details;
mod fields;
mod gradient;
mod icon;
mod keys;
mod lists;
mod places;
mod rows;
mod when;
mod widgets;
mod windows;
mod windows_facts;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use eframe::egui;
use eframe::egui::text_edit::TextEditState;
use nss_model::ast::AstNode;
use nss_model::edit::{EditError, TextEdit, apply_edits, map_range};
use nss_model::form::{FieldSpec, Section, fields_for};
use nss_model::imports::import_lines;
use nss_model::locate::entry_starting_at;
use nss_model::outline::entry_label;
use nss_model::{Entry, Root};
use nss_preview::columns::Nesting;
use nss_preview::{Explain, SourceRef};
use rowan::{TextRange, TextSize};

use crate::app::{App, Selection, Tab};
use crate::document::EditKind;
use crate::ui::over::Over;
use crate::ui::style::subheading;
use crate::workspace::norm;
pub(crate) use add::AddPage;
use add::AddTo;
use fields::{Mode, Shown, decl_form, field_row, value_id};
pub(crate) use icon::IconFor;
pub(crate) use keys::section_of;
pub(crate) use windows::{
    WindowsAction, finish_title, look_at, needs_a_look, row_menu_entries, start as start_windows,
    write_left_title,
};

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
    /// The control of a field's editor that has the focus, as last drawn.
    editing: Option<egui::Id>,
    /// The submenus around the entry, as of the last build that saw it.
    nesting: Option<Nesting>,
    /// "Shows on" has all of `type` below its five places.
    all_places: bool,
    /// The filter box of the variables and images lists.
    list_filter: String,
    /// While one of Windows' entries is selected.
    windows: windows::WindowsState,
}

impl InspectorState {
    /// Its tab is left: no field has the focus then, so Undo is not for one out of sight. What is
    /// half typed stays.
    pub(crate) fn leave(&mut self) {
        self.drafts.values_mut().for_each(|d| d.focused = false);
        self.focus_next = None;
        self.windows.leave();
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
        note
    }

    /// Forgets what is typed into `key`, which is about to be written another way.
    fn drop_draft(&mut self, key: &FieldKey) {
        self.drafts.remove(key);
        self.expr_mode.remove(key);
        self.opened.remove(key);
    }

    /// Drops the unapplied text of the focused field, which then shows the value in the file
    /// again: what Undo does first. False when there is none.
    pub(crate) fn discard_unapplied(&mut self) -> bool {
        if self.windows.discard_title() {
            return true;
        }
        let before = self.drafts.len();
        self.drafts
            .retain(|_, d| !d.focused || d.unapplied.is_none());
        self.drafts.len() < before
    }
}

pub(crate) fn doc_version(app: &App, file: &Path) -> Option<u64> {
    app.ws.as_ref()?.doc(file).map(|d| d.version())
}

/// The text field `from` goes by the id `to` now: focus and caret move along.
fn move_focus(ctx: &egui::Context, from: egui::Id, to: egui::Id) {
    if let Some(state) = TextEditState::load(ctx, from) {
        state.store(ctx, to);
    }
    ctx.memory_mut(|m| m.request_focus(to));
}

/// Called before the field `key` is drawn, with its value's source in the live text (`None`:
/// not set). Drops its draft when the value changed under it, or once it is applied and the
/// field has lost focus.
fn keep_draft(app: &mut App, ui: &egui::Ui, key: &FieldKey, written: Option<String>) {
    let id = value_id(key);
    if let Some((old, _)) = app.here.inspector.refocus.take_if(|(_, new)| *new == id) {
        // The entry moved while its field was typed into.
        move_focus(ui.ctx(), old, id);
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
    unapplied_text(app, key).map(Shown::NotApplied)
}

/// Why the text typed into the field is not applied.
fn unapplied_text(app: &App, key: &FieldKey) -> Option<String> {
    app.here.inspector.drafts.get(key)?.unapplied.clone()
}

/// The file's text as it is now, parsed.
fn live_root(app: &mut App, file: &Path) -> Option<Root> {
    let doc = app.ws.as_mut()?.doc_mut(file)?;
    Some(doc.parsed().root.clone())
}

/// What [`edit`] would do with this plan, on a copy: the text with it, parsed, and the edits.
fn trial(
    app: &mut App,
    file: &Path,
    plan: impl FnOnce(&Root) -> Result<Vec<TextEdit>, EditError>,
) -> Result<(Root, Vec<TextEdit>), EditError> {
    let doc = app.ws.as_mut().and_then(|ws| ws.doc_mut(file));
    let doc = doc.ok_or(EditError::UnknownFile)?;
    let edits = plan(&doc.parsed().root)?;
    let text = apply_edits(doc.text(), &edits)?;
    Ok((Root::parse(&text).0, edits))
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
#[derive(Clone)]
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

    /// The entry in the text the preview is built from now, which may be newer than `refreshed`.
    fn in_menu(&self, app: &mut App) -> InMenu {
        if !details::is_menu_entry(&self.entry) {
            return InMenu::No;
        }
        match refreshed_entry(app, &self.file, self.start()) {
            None => InMenu::Pending,
            Some(entry) => InMenu::At(SourceRef {
                file: self.file.clone(),
                range: entry.syntax().text_range(),
            }),
        }
    }

    /// Finds the entry again in `root`, the file's text after `edits`. `false`: it isn't there,
    /// and nothing changed here.
    fn follow(&mut self, root: &Root, edits: &[TextEdit]) -> bool {
        let moved = |at| map_range(TextRange::empty(at), edits).map(|r| r.start());
        let kind = std::mem::discriminant(&self.entry);
        let Some(entry) = moved(self.start())
            .and_then(|start| entry_starting_at(root, start))
            .filter(|e| std::mem::discriminant(e) == kind)
        else {
            return false;
        };
        let range = entry.syntax().text_range();
        let at = moved(self.at).filter(|at| range.contains(*at));
        self.at = at.unwrap_or(range.start());
        self.entry = entry;
        self.refreshed = None;
        true
    }
}

/// Whether what a page is about is something the menu can have, and where.
pub(crate) enum InMenu {
    No,
    /// The preview is not built from the live text yet.
    Pending,
    At(SourceRef),
}

/// The entry's name in the lists.
fn entry_name(app: &mut App, cx: &FormCx) -> String {
    crate::ui::outline::shown_name(app, &cx.file, cx.refreshed.as_ref())
        .unwrap_or_else(|| entry_label(&cx.entry))
}

const NOTHING: &str = "Select an entry to see and change it";

/// The form for what is selected.
pub(crate) fn details(app: &mut App, ui: &mut egui::Ui) {
    windows::follow_selection(app);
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
        let windows = std::mem::take(&mut app.here.inspector.windows);
        let old = std::mem::replace(
            &mut app.here.inspector,
            InspectorState {
                entry: state_for,
                windows,
                ..InspectorState::default()
            },
        );
        if let Some(note) = old.drafts.iter().find_map(|(k, d)| dropped_note(k, d)) {
            app.status_note = Some(note);
        }
    }
    // The text cursor says what is meant while the text has the focus.
    let windows = app.here.windows.clone();
    let windows = windows.filter(|_| current.is_none() && app.cursor_byte().is_none());
    if windows.is_some() && std::mem::take(&mut app.columns.to_fields) {
        app.here.inspector.windows.focus_first();
    }
    // Enter on its row, which has the focus still.
    if std::mem::take(&mut app.columns.to_fields)
        && let (Some((file, start)), _) = &app.here.inspector.entry
        && let Some((_, entry)) = &current
    {
        let key = FieldKey {
            file: file.clone(),
            start: Some(*start),
            name: details::first_field(entry),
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
            let menu_entry = matches!(&current, Some((_, e)) if details::is_menu_entry(e));
            if !menu_entry && windows.is_none() {
                ui.horizontal(|ui| {
                    ui.label(subheading("INSPECTOR"));
                    // The columns have their own.
                    if app.tab() != Tab::Menu {
                        crate::ui::add_button(app, ui);
                    }
                });
                ui.separator();
            }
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
            if let Some(key) = &windows {
                scrolled(ui, |ui| windows::show(app, ui, key));
                return;
            }
            let (Some((file, entry)), Some(at)) = (current, at) else {
                let why = app.refused_note();
                ui.weak(why.unwrap_or_else(|| NOTHING.into()));
                return;
            };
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
            if !menu_entry {
                let name = entry_name(app, &cx);
                ui.heading(format!("{}  \"{name}\"", cx.entry.kind_name()));
            }
            scrolled(ui, |ui| {
                let explain = explain.as_ref().map(Option::as_ref);
                if menu_entry {
                    details::form(app, ui, &cx, explain);
                    return;
                }
                form(app, ui, &cx);
                ui.separator();
                ui.label(subheading("In the preview"));
                preview_section(ui, explain);
            });
        },
    );
}

fn scrolled(ui: &mut egui::Ui, form: impl FnOnce(&mut egui::Ui)) {
    egui::ScrollArea::vertical()
        .id_salt("inspector_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            clear_scroll_bar(ui);
            form(ui);
        });
}

/// Keeps the form clear of the scroll bar, which floats over its right edge.
fn clear_scroll_bar(ui: &mut egui::Ui) {
    let width = ui.available_width() - ui.spacing().scroll.bar_width;
    ui.set_max_width(width);
}

/// The form for the entry's kind.
fn form(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    match &cx.entry {
        Entry::Modify(_) | Entry::Remove(_) => property_form(app, ui, cx),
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
        // These have the form in `details`.
        Entry::Item(_) | Entry::Menu(_) | Entry::Separator(_) => {}
    }
}

/// Rules: the fields that are set, by section, and the rest in a list to add from.
fn property_form(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    let mut sections: Vec<(Section, Vec<&'static FieldSpec>)> = Vec::new();
    let mut unset = Vec::new();
    for spec in fields_for(cx.entry.kind_name()) {
        let set = cx.entry.prop(spec.name).is_some();
        // What a rule changes most, shows before it is set.
        let always = matches!(spec.name, "title" | "image");
        if !(set || always || app.here.inspector.in_use(&cx.key(spec.name))) {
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
                ui.add_space(2.0);
            }
        });
    }
    add_property(app, ui, cx, unset);
}

/// The button that opens the page `what`. The id it gets the focus back by goes neither by the
/// place of its entry nor by what is drawn before it: both can change while the page is open.
fn opener(ui: &mut egui::Ui, what: &str, enabled: bool, text: &str) -> egui::Response {
    let s = ui.spacing();
    let (padding, height) = (2.0 * s.button_padding.x, s.interact_size.y);
    let size = egui::vec2((rows::text_width(ui, text) + padding).ceil(), height);
    let (_, rect) = ui.allocate_space(size);
    let place = egui::UiBuilder::new()
        .scope_id(egui::Id::unique(("opener", what)))
        .max_rect(rect)
        .layout(egui::Layout::centered_and_justified(
            egui::Direction::TopDown,
        ));
    let button = egui::Button::new(text).wrap_mode(egui::TextWrapMode::Extend);
    ui.new_child(place).add_enabled(enabled, button)
}

/// "Add property", which opens the page with the `unset` ones.
fn add_property(app: &mut App, ui: &mut egui::Ui, cx: &FormCx, unset: Vec<&'static FieldSpec>) {
    let offers = |name: &str| unset.iter().any(|s| s.name == name);
    if let Some(opener) = add::button(app, ui, !unset.is_empty(), offers) {
        let name = entry_name(app, cx);
        let page = AddPage::new(AddTo::Entry(cx.clone(), unset), name);
        app.open_over(Over::AddProperty(Box::new(page)), opener);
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

/// Whether the entry is in the menu for the current scenario, and why.
/// `None` while the preview is not built from the live text yet.
fn preview_section(ui: &mut egui::Ui, explain: Option<Option<&Explain>>) {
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

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// What a page is about can't be found again: nothing is formatted, and the page stays as it
    /// was.
    #[test]
    fn a_page_that_can_not_follow_an_edit_is_left_alone() {
        const TEXT: &str = "separator\nitem(title='x')\n";
        let td = tempfile::tempdir().unwrap();
        let file = td.path().join("shell.nss");
        std::fs::write(&file, TEXT).unwrap();
        let mut app = App::new(Some(td.path().to_path_buf()), None);
        let start = TextSize::new(10);
        let entry = entry_starting_at(&Root::parse(TEXT).0, start).unwrap();
        let cx = FormCx {
            file: file.clone(),
            at: start,
            entry,
            refreshed: None,
        };
        let page = AddPage::new(AddTo::Entry(cx, Vec::new()), "x".into());
        app.open_over(
            Over::AddProperty(Box::new(page)),
            egui::Id::unique("opener"),
        );
        let edit = |from: u32, to: u32, insert: &str| TextEdit {
            range: TextRange::new(from.into(), to.into()),
            insert: insert.into(),
        };
        // Over the item's start.
        let over = [edit(9, 12, "\n\nit")];
        assert_eq!(app.apply_format(&file, &over, Instant::now()), Ok(false));
        let text = |app: &App| {
            app.workspace()
                .unwrap()
                .doc(&file)
                .unwrap()
                .text()
                .to_string()
        };
        assert_eq!(text(&app), TEXT);
        crate::ui::over::close_stale(&mut app);
        assert!(app.over.is_some());
        // Before it.
        let before = [edit(9, 9, "\n")];
        assert_eq!(app.apply_format(&file, &before, Instant::now()), Ok(true));
        assert_eq!(text(&app), "separator\n\nitem(title='x')\n");
        crate::ui::over::close_stale(&mut app);
        assert!(app.over.is_some());
    }
}
