//! The theme and settings forms: the keys that are set anywhere, grouped, each as a row like an
//! entry's fields (see `rows`), with its effective value, the line that sets it and the lines it overrides.
//!
//! Where a key comes from is the preview build's answer (`key_values`), so it can lag the text
//! by a refresh. An edit therefore re-finds the winning assignment in the live text of its file
//! (at the same start with the same key; in a file not imported inside a section, else the
//! file's last assignment of the key) and is refused when it is not there. A key set nowhere
//! is added to the target file, never to a file imported inside a section.

use std::collections::HashMap;
use std::collections::hash_map::Entry as MapEntry;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Align, ComboBox, UiBuilder};
use nss_model::ast::{Assign, AstNode, Section};
use nss_model::edit::{EditError, TextEdit, map_range};
use nss_model::form::{ChoiceStyle, FieldState, Literal, Widget, key_edits, value_state};
use nss_model::keys::{KeyField, canonical_key, key_fields};
use nss_model::locate::entry_starting_at;
use nss_model::section_edit::{KeySite, key_sites};
use nss_model::{Entry, Root};
use nss_preview::{KeySource, KeyValue};
use nss_syntax::{SyntaxKind, SyntaxNode};
use rowan::{TextRange, TextSize};

use super::add::{self, AddPage, AddTo, Trial, no_value};
use super::fields::{Mode, Shown, default_literal, expr_field, value_id};
use super::icon::IconFor;
use super::rows::{self, Switch};
use super::widgets::{self, Numbers};
use super::{FieldKey, edit, keep_draft, settle_draft, trial as try_edits, unapplied};
use crate::app::{App, Selection};
use crate::document::EditKind;
use crate::drop::FILE_CHANGED;
use crate::preview_state::same_file;
use crate::ui::over::Over;
use crate::workspace::Workspace;

/// How deep partial imports are followed back to the section they sit in.
const MAX_PARTIAL_DEPTH: usize = 16;

/// The section (`theme` or `settings`) a theme or settings entry of `file` belongs to: the keys
/// of its enclosing sections, after those of the section a partial import of the file sits in.
pub(crate) fn section_of(app: &mut App, file: &Path, entry: &Entry) -> Option<&'static str> {
    let node = match entry {
        Entry::Section(s) => s.syntax().clone(),
        Entry::Assign(a) => a.syntax().clone(),
        _ => return None,
    };
    let mut path = partial_prefix(app.ws.as_mut()?, file, 0)?;
    path.extend(local_path(&node)?);
    let first = path.first()?;
    ["theme", "settings"]
        .into_iter()
        .find(|s| first.eq_ignore_ascii_case(s))
}

/// The key path of a section or assignment from its file's top level: the enclosing sections'
/// keys, then its own. `None` when it sits in anything but sections (a menu body).
fn local_path(node: &SyntaxNode) -> Option<Vec<String>> {
    let own = Section::cast(node.clone())
        .map(|s| s.key())
        .or_else(|| Assign::cast(node.clone()).map(|a| a.key()))?;
    let mut path = enclosing_sections(node)?;
    path.extend(own);
    Some(path)
}

/// The keys of the sections around `node`, outermost first; `None` when something else (a menu
/// body) encloses it.
fn enclosing_sections(node: &SyntaxNode) -> Option<Vec<String>> {
    let mut keys = Vec::new();
    for anc in node.ancestors().skip(1) {
        match anc.kind() {
            SyntaxKind::BLOCK => {}
            SyntaxKind::SECTION => keys.push(Section::cast(anc)?.key()),
            SyntaxKind::ROOT => break,
            _ => return None,
        }
    }
    keys.reverse();
    Some(keys.concat())
}

/// The section path `file`'s top level sits under: empty for a file imported at the top level
/// (or not at all), the enclosing sections' keys for a partial import (`theme{ import '…' }`).
/// `None` when a partial import of it sits in a menu body. From the last refresh's text.
fn partial_prefix(ws: &mut Workspace, file: &Path, depth: usize) -> Option<Vec<String>> {
    let edge = ws
        .project()
        .imports
        .iter()
        .find(|e| e.partial && same_file(&e.to, file))
        .cloned();
    let Some(edge) = edge else {
        return Some(Vec::new());
    };
    if depth >= MAX_PARTIAL_DEPTH {
        return None;
    }
    let root = ws.parsed(&edge.from)?;
    let import = root
        .syntax()
        .descendants()
        .find(|n| n.kind() == SyntaxKind::IMPORT && n.text_range() == edge.range)?;
    let mut prefix = partial_prefix(ws, &edge.from, depth + 1)?;
    prefix.extend(enclosing_sections(&import)?);
    Some(prefix)
}

/// The assignment of `key` that starts at `start` in `root` (a file whose top level sits under
/// `prefix`), as a key site of `section`; `None` when what starts there is not that key.
fn refind(
    root: &Root,
    section: &str,
    prefix: &[String],
    start: TextSize,
    key: &str,
) -> Option<KeySite> {
    let Entry::Assign(assign) = entry_starting_at(root, start)? else {
        return None;
    };
    let mut path = prefix.to_vec();
    path.extend(local_path(assign.syntax())?);
    if !path.first()?.eq_ignore_ascii_case(section) {
        return None;
    }
    let path = &path[1..];
    let canonical = canonical_key(path);
    (canonical == key).then(|| KeySite {
        canonical,
        written: path.join("."),
        value: assign.value(),
        assign,
    })
}

/// The last assignment of `key` in `root`: one added since the preview last read the project.
fn added_site(root: &Root, section: &str, key: &str) -> Option<KeySite> {
    key_sites(root, section)
        .into_iter()
        .rfind(|s| s.canonical == key)
}

/// The key's assignment in the live text of a file whose top level sits under `prefix`: the
/// winner at `start` when it is still there, else (an edit earlier in a non-partial file moved
/// it) the file's last assignment of the key, which `last` gives. With no winner known, one
/// added since the last build. `None`: not found (an edit then says `FILE_CHANGED`).
fn live_site(
    root: &Root,
    section: &str,
    prefix: &[String],
    start: Option<TextSize>,
    key: &str,
    last: impl FnOnce() -> Option<KeySite>,
) -> Option<KeySite> {
    let found = start.and_then(|start| refind(root, section, prefix, start, key));
    match found {
        Some(site) => Some(site),
        None if prefix.is_empty() => last(),
        None => None,
    }
}

/// What the rows of one frame share about one file: the section path its top level sits under,
/// and (per document version) its live parse and the last assignment of each key in it.
struct FileRead {
    prefix: Option<Vec<String>>,
    version: Option<u64>,
    root: Option<Root>,
    /// The last assignment of each key (canonical), built when a row first needs it.
    last: Option<HashMap<String, KeySite>>,
}

impl FileRead {
    /// The file's last assignment of `key` in `section`.
    fn last_site(&mut self, section: &str, key: &str) -> Option<KeySite> {
        let root = self.root.as_ref()?;
        let last = self.last.get_or_insert_with(|| {
            key_sites(root, section)
                .into_iter()
                .map(|s| (s.canonical.clone(), s))
                .collect()
        });
        last.get(key).cloned()
    }
}

/// One frame's [`FileRead`]s, so that no row walks a whole file.
#[derive(Default)]
struct FrameFiles(HashMap<PathBuf, FileRead>);

impl FrameFiles {
    fn read(&mut self, app: &mut App, file: &Path) -> &mut FileRead {
        let version = app
            .ws
            .as_ref()
            .and_then(|ws| ws.doc(file))
            .map(|d| d.version());
        let live = |app: &mut App| {
            app.ws
                .as_mut()
                .and_then(|ws| ws.doc_mut(file))
                .map(|d| d.parsed().root.clone())
        };
        match self.0.entry(file.to_path_buf()) {
            MapEntry::Occupied(o) => {
                let read = o.into_mut();
                if read.version != version {
                    // The file was edited this frame: read it again.
                    read.version = version;
                    read.root = live(app);
                    read.last = None;
                }
                read
            }
            MapEntry::Vacant(v) => {
                let prefix = app.ws.as_mut().and_then(|ws| partial_prefix(ws, file, 0));
                v.insert(FileRead {
                    prefix,
                    version,
                    root: live(app),
                    last: None,
                })
            }
        }
    }
}

/// What one key row edits: the winning assignment (re-found in the live text), or the target
/// file a new key goes to.
#[derive(Clone)]
pub(super) struct Row {
    /// The file an edit changes: the winner's, else the target.
    pub(super) file: PathBuf,
    /// Where the winning assignment starts, per the preview's build.
    winner: Option<TextSize>,
    /// The section path `file`'s top level sits under (`None`: in a menu body).
    prefix: Option<Vec<String>>,
    /// The assignment in the live text: the winner re-found, or one just added.
    site: Option<KeySite>,
}

impl Row {
    fn new(
        app: &mut App,
        section: &str,
        field: &KeyField,
        kv: Option<&KeyValue>,
        target: &Path,
        files: &mut FrameFiles,
    ) -> Row {
        let winner = kv.and_then(|kv| kv.sources.last());
        let file = winner.map_or_else(|| target.to_path_buf(), |w| w.file.clone());
        let read = files.read(app, &file);
        let prefix = read.prefix.clone();
        let root = read.root.clone();
        let start = winner.map(|w| w.site_start);
        let site = root
            .as_ref()
            .zip(prefix.as_ref())
            .and_then(|(root, prefix)| {
                live_site(root, section, prefix, start, field.key, || {
                    read.last_site(section, field.key)
                })
            });
        Row {
            file,
            winner: winner.map(|w| w.site_start),
            prefix,
            site,
        }
    }

    /// The value as written; empty when there is none.
    pub(super) fn value_text(&self) -> String {
        let site = self.site.as_ref();
        site.map(KeySite::value_text).unwrap_or_default()
    }

    pub(super) fn key(&self, field: &KeyField) -> FieldKey {
        FieldKey {
            file: self.file.clone(),
            start: None,
            name: field.key,
        }
    }

    /// The row in `root`, its file's text after `edits`; `None` when its assignment isn't there.
    pub(super) fn moved(
        &self,
        section: &str,
        field: &KeyField,
        root: &Root,
        edits: &[TextEdit],
    ) -> Option<Row> {
        let live = |s: &KeySite| s.assign.syntax().text_range().start();
        let start = self.site.as_ref().map(live).or(self.winner);
        let start = match start {
            Some(at) => Some(map_range(TextRange::empty(at), edits)?.start()),
            None => None,
        };
        let mut row = Row {
            winner: self.winner.and(start),
            site: None,
            ..self.clone()
        };
        if self.site.is_some() {
            row.site = Some(target(root, section, field, &row).ok()??);
        }
        Some(row)
    }

    /// The key's state in the live text; `None` while the winner is not where the preview
    /// says (the text changed since it was read).
    fn state(&self, field: &KeyField) -> Option<FieldState> {
        match &self.site {
            Some(site) if site.value.is_none() => Some(FieldState::Expr(String::new())),
            Some(site) => Some(value_state(
                site.value.as_ref(),
                &field.widget,
                field.default_word,
            )),
            None if self.winner.is_some() => None,
            None => Some(FieldState::Unset),
        }
    }
}

/// The form of `section`. `selected` is the selected assignment (file, start), if any: its row
/// is highlighted, and its group opened and scrolled to once.
pub(super) fn form(
    app: &mut App,
    ui: &mut egui::Ui,
    section: &'static str,
    selected: Option<(PathBuf, TextSize)>,
) {
    ui.heading(section);
    let Some(keys) = app.preview.keys(section).cloned() else {
        ui.weak("Reading the project…");
        return;
    };
    let target = app
        .key_targets
        .get(section)
        .cloned()
        .unwrap_or_else(|| keys.target.clone());
    target_picker(app, ui, section, &target);
    let highlight = selected.and_then(|(file, start)| {
        keys.values
            .values()
            .find(|kv| {
                kv.sources
                    .iter()
                    .any(|s| s.site_start == start && same_file(&s.file, &file))
            })
            .map(|kv| kv.canonical.clone())
    });
    // Once per selected key, and only once the build knows the assignment (one just added is
    // revealed when the build catches up). Remembered by key, not by place: an edit above the
    // assignment moves it, and must not scroll back to it.
    let reveal = highlight.is_some() && app.here.inspector.key_revealed != highlight;
    if reveal {
        app.here.inspector.key_revealed.clone_from(&highlight);
    }
    let fields = key_fields(section);
    let mut files = FrameFiles::default();
    let (mut shown, mut unset) = (Vec::new(), Vec::new());
    for field in fields {
        let kv = keys.values.get(field.key);
        let row = Row::new(app, section, field, kv, &target, &mut files);
        if kv.is_some() || row.site.is_some() || app.here.inspector.in_use(&row.key(field)) {
            shown.push((field, kv, row));
        } else {
            unset.push((field, row));
        }
    }
    // In view however long the form is.
    let offers = |name: &str| unset.iter().any(|(f, _)| f.key == name);
    if let Some(opener) = add::button(app, ui, !unset.is_empty(), offers) {
        let page = AddPage::new(AddTo::Section(section, unset), section.to_string());
        app.open_over(Over::AddProperty(Box::new(page)), opener);
    }
    ui.separator();
    egui::ScrollArea::vertical()
        .id_salt("inspector_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            super::clear_scroll_bar(ui);
            if shown.is_empty() {
                ui.weak("Nothing is set.");
            }
            for rows in shown.chunk_by(|a, b| a.0.group == b.0.group) {
                let group = rows[0].0.group;
                let set = rows.iter().filter(|(_, kv, _)| kv.is_some()).count();
                let lit = |field: &KeyField| highlight.as_deref() == Some(field.key);
                let open_now = rows
                    .iter()
                    .any(|(f, _, row)| (reveal && lit(f)) || app.here.inspector.opens(&row.key(f)));
                let label = format!("{group} group");
                ui.scope_builder(UiBuilder::new().accessibility_label(label), |ui| {
                    let id = egui::Id::unique(("inspector_key_group", section, group));
                    rows::group(ui, id, group, set, true, open_now, |ui| {
                        for (field, kv, row) in rows {
                            let response = key_row(app, ui, section, field, *kv, row, lit(field));
                            if lit(field) && reveal {
                                response.scroll_to_me(Some(Align::Center));
                            }
                        }
                    });
                });
            }
        });
}

/// "New keys go to: [file ▾]": the reachable files not imported inside a section.
fn target_picker(app: &mut App, ui: &mut egui::Ui, section: &'static str, target: &Path) {
    let Some(ws) = app.ws.as_mut() else { return };
    let root = ws.root().to_path_buf();
    let files: Vec<PathBuf> = ws
        .files()
        .filter(|f| ws.is_reachable(f))
        .map(Path::to_path_buf)
        .collect();
    let files: Vec<PathBuf> = files
        .into_iter()
        .filter(|f| partial_prefix(ws, f, 0).is_some_and(|p| p.is_empty()))
        .collect();
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.label("New keys go to:");
        ui.name_inputs("new keys target", |ui| {
            ComboBox::from_id_salt(("inspector_key_target", section))
                .selected_text(relative(&root, target))
                .show_ui(ui, |ui| {
                    for f in &files {
                        if ui
                            .selectable_label(same_file(f, target), relative(&root, f))
                            .clicked()
                        {
                            picked = Some(f.clone());
                        }
                    }
                });
        });
    });
    if let Some(f) = picked {
        app.key_targets.insert(section, f);
    }
}

/// `file` relative to the project root, with `/` separators.
pub(crate) fn relative(root: &Path, file: &Path) -> String {
    let rel = file.strip_prefix(root).unwrap_or(file);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// One key: its row, then where it is set.
fn key_row(
    app: &mut App,
    ui: &mut egui::Ui,
    section: &'static str,
    field: &'static KeyField,
    kv: Option<&KeyValue>,
    row: &Row,
    highlighted: bool,
) -> egui::Response {
    let key = row.key(field);
    let state = row.state(field);
    if state.is_some() {
        let written = row.site.as_ref().map(KeySite::value_text);
        keep_draft(app, ui, &key, written);
    }
    let shown = kv.map(|kv| {
        let current = kv
            .sources
            .last()
            .is_some_and(|w| app.row_is_current(&w.file, true));
        if current {
            Shown::Value(kv.value.clone())
        } else {
            Shown::Pending
        }
    });
    let shown = unapplied(app, &key).or(shown);
    let mut frame = egui::Frame::new().inner_margin(2.0);
    if highlighted {
        let v = ui.visuals();
        // The fill alone is too faint to see. The line takes its room from the margin.
        frame = frame
            .fill(v.selection.bg_fill.gamma_multiply(0.35))
            .stroke(v.widgets.inactive.bg_stroke)
            .inner_margin(1.0);
    }
    let inner = ui.scope_builder(UiBuilder::new().accessibility_label(field.key), |ui| {
        frame
            .show(ui, |ui| {
                match &state {
                    Some(state) => key_value(app, ui, section, field, row, state, shown),
                    None => {
                        ui.horizontal(|ui| {
                            ui.label(field.label);
                            ui.weak("…")
                                .on_hover_text("waiting for the preview to catch up with the text");
                        });
                    }
                }
                if let Some(kv) = kv {
                    sources_line(app, ui, &kv.sources);
                }
            })
            .response
    });
    ui.add_space(2.0);
    inner.inner
}

/// Shows the key as `to` asks, and writes it when that is more than another view of it: a value
/// starts as the widget's default.
fn switch(
    app: &mut App,
    ui: &egui::Ui,
    section: &'static str,
    field: &'static KeyField,
    row: &Row,
    to: Switch,
    state: &FieldState,
) {
    let key = row.key(field);
    if !app.here.inspector.switch(ui, &key, field.widget, state, to) {
        return;
    }
    let new = match to.to {
        Mode::Unset => Some(FieldState::Unset),
        Mode::Default => Some(FieldState::Literal(Literal::Default("default".into()))),
        Mode::Value => {
            default_literal(field.widget, || ChoiceStyle::Ident).map(FieldState::Literal)
        }
        _ => None,
    };
    commit(app, ui, section, field, row, EditKind::Other, |_| new);
}

/// The key's row and editor.
fn key_value(
    app: &mut App,
    ui: &mut egui::Ui,
    section: &'static str,
    field: &'static KeyField,
    row: &Row,
    state: &FieldState,
    shown: Option<Shown>,
) {
    let key = row.key(field);
    let mode = app.here.inspector.mode_of(&key, state);
    let line = rows::Row {
        key: &key,
        label: field.label,
        stacked: false,
        always: false,
        unwritten: false,
        alias: None,
        word: field.default_word.then_some((Mode::Default, "default")),
        widget: field.widget,
        numbers: Numbers::Live,
        mode,
        state,
    };
    let mut word = None;
    let switched = line.show(app, ui, shown, |app, ui| {
        if mode == Mode::Default {
            word = line.word_menu(app, ui);
        }
        key_editor(app, ui, section, field, row, mode, state);
    });
    if let Some(to) = switched.or(word) {
        switch(app, ui, section, field, row, to, state);
    }
}

/// The key's value in `mode`: its widget, and for an image the picker.
fn key_editor(
    app: &mut App,
    ui: &mut egui::Ui,
    section: &'static str,
    field: &'static KeyField,
    row: &Row,
    mode: Mode,
    state: &FieldState,
) {
    let key = row.key(field);
    match mode {
        Mode::Value => {
            let change =
                widgets::value_widget(app, ui, field.key, field.widget, &key, state, Numbers::Live);
            if let Some(c) = change {
                commit(app, ui, section, field, row, c.kind, c.new);
            }
        }
        Mode::Expr => {
            let value = row.site.as_ref().and_then(|s| s.value.as_ref());
            let current = row.value_text();
            if let Some(new) =
                expr_field(app, ui, &key, field.widget, current, value, key.name.into())
            {
                commit(app, ui, section, field, row, EditKind::Typing, |_| {
                    Some(new)
                });
            }
        }
        _ => {}
    }
    if field.widget == Widget::Image
        && let Some(opener) = widgets::pick_button(ui, field.key)
    {
        IconFor::key(section, field, row).open(app, opener);
    }
}

/// Why the key can't be written now.
pub(super) fn refusal(app: &App, section: &str, row: &Row, field: &KeyField) -> Option<String> {
    // Since a page was opened for it another file may have gained the key, and that one counts.
    let unset = row.winner.is_none() && row.site.is_none();
    let set = app.preview.keys(section);
    let set = set.and_then(|keys| keys.values.get(field.key)?.sources.last());
    if let Some(now) = set.filter(|now| unset || !same_file(&now.file, &row.file)) {
        let root = app.ws.as_ref().map_or(Path::new(""), |ws| ws.root());
        let file = relative(root, &now.file);
        return Some(format!("{} is set in {file} now", field.key));
    }
    match &row.prefix {
        None => Some(FILE_CHANGED.into()),
        Some(prefix) if row.winner.is_none() && !prefix.is_empty() => Some(format!(
            "Could not add {}: new keys can't go into a file imported inside a section; \
             choose another file under \"New keys go to\"",
            field.key
        )),
        Some(_) => None,
    }
}

/// Where an edit writes the key in `root`, the text of the row's file: `Ok(None)` when it is to
/// be added, an error when the assignment that sets it is not there any more.
fn target(
    root: &Root,
    section: &str,
    field: &KeyField,
    row: &Row,
) -> Result<Option<KeySite>, EditError> {
    let prefix = row.prefix.as_deref().unwrap_or_default();
    let site = live_site(root, section, prefix, row.winner, field.key, || {
        added_site(root, section, field.key)
    });
    match site {
        None if row.winner.is_some() => Err(EditError::InvalidValue(FILE_CHANGED.into())),
        site => Ok(site),
    }
}

/// What the text says with `new` in the key, written as [`commit`] does.
pub(super) fn trial(
    app: &mut App,
    section: &str,
    field: &KeyField,
    row: &Row,
    new: &FieldState,
) -> Result<Trial, EditError> {
    let mut added = false;
    let (root, edits) = try_edits(app, &row.file, |root| {
        let site = target(root, section, field, row)?;
        added = site.is_none();
        key_edits(root, section, field, site.as_ref(), new)
    })?;
    let site = target(&root, section, field, row)?.ok_or_else(no_value)?;
    let written = match &edits[..] {
        // With the section around it, when there was none.
        [edit] if added => edit.insert.trim().to_string(),
        _ => site.assign.syntax().text().to_string(),
    };
    Ok(Trial {
        written,
        raw: site.value_text(),
        state: value_state(site.value.as_ref(), &field.widget, field.default_word),
    })
}

/// Makes the key hold what `new` plans on the live parse of the row's file: the winning
/// assignment, re-found there (see `live_site`), is rewritten in place; with none the key is
/// added. A winner that can't be found is left alone (`FILE_CHANGED`).
pub(super) fn commit(
    app: &mut App,
    ui: &egui::Ui,
    section: &'static str,
    field: &'static KeyField,
    row: &Row,
    kind: EditKind,
    new: impl FnOnce(&Root) -> Option<FieldState>,
) {
    if let Some(why) = refusal(app, section, row, field) {
        match row.prefix {
            None => app.status_note = Some(why),
            Some(_) => app.status_error = Some(why),
        }
        return;
    }
    let key = row.key(field);
    if kind == EditKind::Typing {
        app.typing_into(&row.file, value_id(&key));
    }
    let mut moved = false;
    let result = edit(app, &row.file, kind, |root| {
        let Ok(site) = target(root, section, field, row) else {
            moved = true;
            return Ok(Vec::new());
        };
        match new(root) {
            Some(new) => key_edits(root, section, field, site.as_ref(), &new),
            None => Ok(Vec::new()),
        }
    });
    if moved {
        app.status_note = Some(FILE_CHANGED.into());
        return;
    }
    if result.is_ok() {
        // What Ctrl+Z and Ctrl+S act on.
        app.open_file(&row.file);
    }
    settle_draft(app, ui, &key, result);
}

/// "imports/theme.nss:7", and when it overrides others, "overrides themes/…:5": each a link
/// that selects its assignment.
fn sources_line(app: &mut App, ui: &mut egui::Ui, sources: &[KeySource]) {
    let Some((winner, overridden)) = sources.split_last() else {
        return;
    };
    ui.horizontal_wrapped(|ui| {
        // A link moves to the next line whole, never split across two.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        source_link(app, ui, winner);
        if !overridden.is_empty() {
            ui.weak("overrides");
            for s in overridden.iter().rev() {
                source_link(app, ui, s);
            }
        }
    });
}

fn source_link(app: &mut App, ui: &mut egui::Ui, source: &KeySource) {
    let Some(ws) = app.ws.as_ref() else { return };
    let line = ws
        .refreshed_text(&source.file)
        .and_then(|t| t.get(..usize::from(source.site_start)))
        .map(|before| before.matches('\n').count() + 1);
    let mut text = relative(ws.root(), &source.file);
    if let Some(line) = line {
        text = format!("{text}:{line}");
    }
    if ui.link(text).clicked() {
        app.open_text();
        app.click_row(
            Selection {
                file: source.file.clone(),
                range: source.range,
            },
            true,
        );
    }
}
