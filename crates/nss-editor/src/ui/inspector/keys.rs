//! The theme and settings keys: which there are, and the form of one: its effective value, the
//! line that sets it and the lines it overrides. The Theme and Settings tabs show one key at a
//! time (see `ui::keys_tab`), the form of a statement in the text those it sets.
//!
//! Where a key comes from is the preview build's answer (`key_values`), so it can lag the text
//! by a refresh. An edit therefore re-finds the winning assignment in the live text of its file
//! (at the same start with the same key; in a file not imported inside a section, else the
//! file's last assignment of the key) and is refused when it is not there. A key set nowhere
//! is added to the target file, never to a file imported inside a section.

use std::collections::HashMap;
use std::collections::hash_map::Entry as MapEntry;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use eframe::egui::{self, ComboBox, Label, RichText, UiBuilder, vec2};
use nss_eval::Rgba;
use nss_model::ast::{Assign, AstNode, Section};
use nss_model::edit::{EditError, TextEdit, map_range};
use nss_model::form::{
    BoolStyle, ChoiceStyle, FieldState, Literal, Stop, Widget, key_edits, value_state,
};
use nss_model::keys::{KeyField, canonical_key, key_fields};
use nss_model::locate::{entry_at, entry_starting_at};
use nss_model::project::relative;
use nss_model::schema::{KeyLookup, section_key};
use nss_model::section_edit::{KeySite, key_sites};
use nss_model::{Entry, Root};
use nss_preview::{KeySource, KeyValue};
use nss_syntax::{SyntaxKind, SyntaxNode};
use rowan::{TextRange, TextSize};

use super::add::{AddPage, AddTo, Trial, no_value};
use super::fields::{Mode, Shown, default_literal, expr_field, first_way, value_id, value_label};
use super::icon::IconFor;
use super::rows::{self, Part, Switch};
use super::widgets::{self, Numbers};
use super::{FieldKey, edit, keep_draft, settle_draft, trial as try_edits, unapplied};
use crate::app::{App, Selection};
use crate::document::EditKind;
use crate::drop::FILE_CHANGED;
use crate::preview_state::same_file;
use crate::ui::columns::named;
use crate::ui::direction::{in_box, shown};
use crate::ui::link;
use crate::ui::over::field_label;
use crate::ui::property_search::Choice;
use crate::ui::style::{palette, subheading};
use crate::ui::{drop_down, option};
use crate::workspace::Workspace;

/// How deep partial imports are followed back to the section they sit in.
const MAX_PARTIAL_DEPTH: usize = 16;

/// The section (`theme` or `settings`) a theme or settings entry of `file` belongs to, and its key
/// path in it: the keys of its enclosing sections, after those of the section a partial import of
/// the file sits in.
fn path_of(app: &mut App, file: &Path, entry: &Entry) -> Option<(&'static str, Vec<String>)> {
    let node = match entry {
        Entry::Section(s) => s.syntax().clone(),
        Entry::Assign(a) => a.syntax().clone(),
        _ => return None,
    };
    let mut path = import_prefix(app.ws.as_mut()?, file)?;
    path.extend(local_path(&node)?);
    let first = path.first()?;
    let section = ["theme", "settings"]
        .into_iter()
        .find(|s| first.eq_ignore_ascii_case(s))?;
    path.remove(0);
    Some((section, path))
}

pub(crate) fn section_of(app: &mut App, file: &Path, entry: &Entry) -> Option<&'static str> {
    path_of(app, file, entry).map(|(section, _)| section)
}

/// The keys (canonical) that a theme or settings entry of `file` sets, in the order written, each
/// with the assignment that counts in it (the last one), and their section.
pub(crate) fn keys_of(
    app: &mut App,
    file: &Path,
    entry: &Entry,
) -> Option<(&'static str, Vec<(String, TextRange)>)> {
    let (section, path) = path_of(app, file, entry)?;
    let mut keys: Vec<(String, TextRange)> = Vec::new();
    match entry {
        Entry::Section(s) => {
            for a in s.syntax().descendants().filter_map(Assign::cast) {
                let range = a.syntax().text_range();
                let Some((_, path)) = path_of(app, file, &Entry::Assign(a)) else {
                    continue;
                };
                let key = canonical_key(&path);
                match keys.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, at)) => *at = range,
                    None => keys.push((key, range)),
                }
            }
        }
        _ => keys.push((canonical_key(&path), entry.syntax().text_range())),
    }
    Some((section, keys))
}

/// The statement that is shown when `sel` is gone to in Theme or Settings: the one of the first key
/// for a whole section, `None` when that sets nothing.
pub(crate) fn statement_at(app: &mut App, sel: &Selection) -> Option<Selection> {
    let doc = app.ws.as_mut()?.doc_mut(&sel.file)?;
    let entry = entry_at(&doc.parsed().root, sel.range.start());
    let Some(entry @ Entry::Section(_)) = entry else {
        return Some(sel.clone());
    };
    let (_, keys) = keys_of(app, &sel.file, &entry)?;
    let (_, range) = keys.first()?;
    Some(Selection {
        file: sel.file.clone(),
        range: *range,
    })
}

/// The selected assignment, as it is in the text now, when it is one of the key `field`.
pub(crate) fn selected_statement(
    app: &mut App,
    section: &str,
    field: &KeyField,
) -> Option<Selection> {
    let (file, entry) = app.current_entry()?;
    let Entry::Assign(_) = &entry else {
        return None;
    };
    let (of, keys) = keys_of(app, &file, &entry)?;
    let (name, range) = keys.into_iter().next()?;
    (of == section && name == field.key).then_some(Selection { file, range })
}

/// The keys written that the reference doesn't have, as [`field`] made them. Fields are handed
/// around for good, so it is only asked for keys that are in a build or were gone to, not for each
/// name on the way to the one being typed.
static UNLISTED: Mutex<Vec<(&str, &KeyField)>> = Mutex::new(Vec::new());

/// The field of the key `name` (canonical) of `section`. One that the reference doesn't have is
/// in the group its first word is of, and is only an expression.
pub(crate) fn field(section: &'static str, name: &str) -> &'static KeyField {
    let all = key_fields(section);
    if let Some(known) = all.iter().find(|f| f.key == name) {
        return known;
    }
    let mut unlisted = UNLISTED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, made)) = unlisted
        .iter()
        .find(|(s, f)| *s == section && f.key == name)
    {
        return made;
    }
    let first = |key: &str| key.split('.').next().map(str::to_string);
    let alike = all.iter().find(|f| first(f.key) == first(name));
    let key: &'static str = Box::leak(name.to_string().into_boxed_str());
    let made: &'static KeyField = Box::leak(Box::new(KeyField {
        key,
        write_as: key,
        label: key,
        group: alike.or(all.first()).map_or("", |f| f.group),
        widget: Widget::ExprOnly,
        default_word: false,
    }));
    unlisted.push((section, made));
    made
}

/// The field of the key `name`, unless it would have to be made for a name no build has.
fn known_field(app: &App, section: &'static str, name: &str) -> Option<&'static KeyField> {
    let keys = app.preview.keys(section);
    let is_built = keys.is_some_and(|k| k.values.contains_key(name));
    let is_known = is_built || key_fields(section).iter().any(|f| f.key == name);
    is_known.then(|| field(section, name))
}

/// A key of a list.
pub(crate) struct KeyRow {
    pub field: &'static KeyField,
    pub choice: Choice,
    /// Its value as written; `None` while it is not set.
    pub text: Option<String>,
}

/// The keys of a section, group by group, as of a build of the preview.
pub(crate) struct KeyList {
    pub rows: Vec<KeyRow>,
    /// Each with how many of its keys are set.
    pub groups: Vec<(&'static str, usize)>,
}

/// Whether Shell doesn't know the key that `source` sets, which is what the problems say of it.
fn is_unknown(app: &mut App, section: &str, source: &KeySource) -> bool {
    let path = app
        .built_root(&source.file)
        .and_then(|root| entry_starting_at(&root, source.site_start))
        .and_then(|entry| path_of(app, &source.file, &entry));
    path.is_some_and(|(_, path)| matches!(section_key(section, &path), KeyLookup::Unknown { .. }))
}

/// What `source` sets its key to, as written.
fn written(app: &mut App, source: &KeySource) -> Option<String> {
    let root = app.built_root(&source.file)?;
    match entry_starting_at(&root, source.site_start)? {
        Entry::Assign(a) => Some(super::value_text(a.value())),
        _ => None,
    }
}

const UNKNOWN: &str = "Shell doesn't know this key";

/// What `field` does.
fn about(
    app: &mut App,
    section: &str,
    field: &KeyField,
    winner: Option<&KeySource>,
) -> &'static str {
    if key_fields(section).iter().any(|f| f.key == field.key) {
        return field.about(section);
    }
    match winner.is_some_and(|w| is_unknown(app, section, w)) {
        true => UNKNOWN,
        false => "",
    }
}

/// All keys of `section`: those of the reference in its order, and after those of each group the
/// others that are written. `None` before the first build.
pub(crate) fn list(app: &mut App, section: &'static str) -> Option<KeyList> {
    let keys = app.preview.keys(section)?.values.clone();
    let mut fields: Vec<_> = key_fields(section).iter().collect();
    for name in keys.keys() {
        let field = field(section, name);
        if !fields.iter().any(|f| f.key == field.key) {
            let last = fields.iter().rposition(|f| f.group == field.group);
            fields.insert(last.map_or(fields.len(), |i| i + 1), field);
        }
    }
    let mut list = KeyList {
        rows: Vec::new(),
        groups: Vec::new(),
    };
    for field in fields {
        let winner = keys.get(field.key).and_then(|kv| kv.sources.last());
        match list.groups.last_mut().filter(|(g, _)| *g == field.group) {
            Some((_, set)) => *set += usize::from(winner.is_some()),
            None => list
                .groups
                .push((field.group, usize::from(winner.is_some()))),
        }
        let about = about(app, section, field, winner);
        list.rows.push(KeyRow {
            field,
            choice: Choice::key(field, about),
            text: winner.map(|w| written(app, w).unwrap_or_default()),
        });
    }
    Some(list)
}

/// The assignment that sets the key `name`, as of the last build.
pub(crate) fn winner(app: &App, section: &str, name: &str) -> Option<Selection> {
    let keys = app.preview.keys(section)?;
    let source = keys.values.get(name)?.sources.last()?;
    Some(Selection {
        file: source.file.clone(),
        range: source.range,
    })
}

/// The page to add one of the keys of `section` that are not set to; `None` when all are.
pub(crate) fn add_page(app: &mut App, section: &'static str) -> Option<AddPage> {
    let target = target_file(app, section)?;
    let keys = app.preview.keys(section)?.values.clone();
    let mut files = FrameFiles::default();
    let mut unset = Vec::new();
    for field in key_fields(section) {
        let kv = keys.get(field.key);
        let row = Row::new(app, section, field, kv, &target, &mut files);
        if kv.is_none() && row.site.is_none() {
            unset.push((field, row));
        }
    }
    if unset.is_empty() {
        return None;
    }
    let to = AddTo::Section(section, unset);
    Some(AddPage::new(to, section.to_string()))
}

/// The file that keys of `section` go to which are not set yet.
fn target_file(app: &App, section: &str) -> Option<PathBuf> {
    let chosen = app.key_targets.get(section);
    chosen
        .or_else(|| app.preview.keys(section).map(|k| &k.target))
        .cloned()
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

/// [`partial_prefix`], worked out once per refresh.
fn import_prefix(ws: &mut Workspace, file: &Path) -> Option<Vec<String>> {
    if let Some(prefix) = ws.import_prefixes.get(file) {
        return prefix.clone();
    }
    let prefix = partial_prefix(ws, file, 0);
    ws.import_prefixes
        .insert(file.to_path_buf(), prefix.clone());
    prefix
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
                let prefix = app.ws.as_mut().and_then(|ws| import_prefix(ws, file));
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
    /// It is of the assignment at `winner`, though that sets nothing, and never of another one.
    alone: bool,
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
            alone: false,
        }
    }

    /// The row of the assignment at `at` in the live text, which Shell doesn't read.
    fn alone(
        app: &mut App,
        section: &str,
        field: &KeyField,
        at: &Selection,
        files: &mut FrameFiles,
    ) -> Row {
        let read = files.read(app, &at.file);
        let start = at.range.start();
        let site = read.root.as_ref().zip(read.prefix.as_ref());
        let site = site.and_then(|(root, prefix)| refind(root, section, prefix, start, field.key));
        Row {
            file: at.file.clone(),
            winner: Some(start),
            prefix: read.prefix.clone(),
            site,
            alone: true,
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
            // There can be another one of the same key, with a form of its own.
            start: self.winner.filter(|_| self.alone),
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

/// What an assignment does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Standing {
    Wins,
    Overridden,
    /// Shell doesn't read it.
    Unread,
    /// Not known before the preview has caught up with the text.
    Pending,
}

/// What the assignment at `at` in the live text does to its key, which has the value `kv`.
fn standing(app: &App, kv: Option<&KeyValue>, at: &Selection) -> Standing {
    if !is_reachable(app, &at.file) {
        return Standing::Unread;
    }
    if app.row_refusal(&at.file, true).is_some() {
        return Standing::Pending;
    }
    let sources = kv.map_or(&[][..], |kv| &kv.sources);
    match sources.iter().rposition(|s| is_source(s, at)) {
        Some(i) if i + 1 == sources.len() => Standing::Wins,
        Some(_) => Standing::Overridden,
        None => Standing::Unread,
    }
}

fn is_reachable(app: &App, file: &Path) -> bool {
    app.ws.as_ref().is_some_and(|ws| ws.is_reachable(file))
}

fn is_source(source: &KeySource, at: &Selection) -> bool {
    source.site_start == at.range.start() && same_file(&source.file, &at.file)
}

/// Says that `file` has a statement which sets nothing.
fn unread_note(app: &App, ui: &mut egui::Ui, file: &Path) {
    let root = app.ws.as_ref().map_or(Path::new(""), |ws| ws.root());
    let name = relative(root, file);
    let note = match is_reachable(app, file) {
        true => format!("Shell doesn't read this in {name}, so it sets nothing."),
        false => format!("{name} isn't read through shell.nss, so this sets nothing."),
    };
    ui.label(shown(ui, note));
}

/// The form of a statement of `file` in the text: what each of the keys `names` that it sets has.
pub(super) fn statement(
    app: &mut App,
    ui: &mut egui::Ui,
    section: &'static str,
    file: &Path,
    names: &[(String, TextRange)],
) {
    ui.heading(section);
    ui.separator();
    super::scrolled(ui, |ui| {
        if names.is_empty() {
            ui.weak("Nothing is set.");
        }
        let mut files = FrameFiles::default();
        for (i, (name, range)) in names.iter().enumerate() {
            if i > 0 {
                ui.separator();
            }
            let at = Selection {
                file: file.to_path_buf(),
                range: *range,
            };
            match known_field(app, section, name) {
                Some(field) => {
                    ui.label(subheading(field.label));
                    key_form(app, ui, section, field, Some(&at), &mut files);
                }
                None => unbuilt(app, ui, section, name, &at),
            }
        }
    });
}

/// A key that neither the reference nor the last build has: only what is written.
fn unbuilt(app: &mut App, ui: &mut egui::Ui, section: &str, name: &str, at: &Selection) {
    ui.label(subheading(name));
    let doc = app.ws.as_mut().and_then(|ws| ws.doc_mut(&at.file));
    let entry = doc.and_then(|d| entry_starting_at(&d.parsed().root, at.range.start()));
    if let Some(Entry::Assign(a)) = entry {
        let value = RichText::new(super::value_text(a.value())).monospace();
        ui.add(Label::new(shown(ui, value)).wrap());
    }
    let path: Vec<String> = name.split('.').map(str::to_string).collect();
    if matches!(section_key(section, &path), KeyLookup::Unknown { .. }) {
        ui.weak(format!("{UNKNOWN}."));
    }
    if standing(app, None, at) == Standing::Unread {
        unread_note(app, ui, &at.file);
    }
}

/// The form of the key `field` alone, below its heading: of the assignment that is selected, or of
/// the one that counts.
pub(crate) fn form(
    app: &mut App,
    ui: &mut egui::Ui,
    section: &'static str,
    field: &'static KeyField,
) {
    let at = selected_statement(app, section, field);
    key_form(
        app,
        ui,
        section,
        field,
        at.as_ref(),
        &mut FrameFiles::default(),
    );
}

/// The editor of `name` gets the focus once it is drawn.
pub(crate) fn focus_editor(app: &mut App, section: &str, field: &KeyField) {
    let file = winner(app, section, field.key).map(|s| s.file);
    let key = FieldKey {
        file: file.unwrap_or_default(),
        start: None,
        name: field.key,
    };
    app.here.inspector.focus_next = Some((key, Part::Editor));
}

/// "New keys go to" and the reachable files not imported inside a section.
pub(crate) fn target_picker(app: &mut App, ui: &mut egui::Ui, section: &'static str) {
    let Some(target) = target_file(app, section) else {
        return;
    };
    let Some(ws) = app.ws.as_mut() else { return };
    let root = ws.root().to_path_buf();
    let files: Vec<PathBuf> = ws
        .files()
        .filter(|f| ws.is_reachable(f))
        .map(Path::to_path_buf)
        .collect();
    let files: Vec<PathBuf> = files
        .into_iter()
        .filter(|f| import_prefix(ws, f).is_some_and(|p| p.is_empty()))
        .collect();
    let mut picked = None;
    let label = field_label(ui, "New keys go to");
    let width = ui.available_width();
    let combo = ComboBox::from_id_salt(("key_target", section))
        .width(width)
        .truncate()
        .selected_text(in_box(ui, relative(&root, &target), width));
    drop_down(ui, combo, |ui| {
        for f in &files {
            if option(ui, same_file(f, &target), &relative(&root, f)).clicked() {
                picked = Some(f.clone());
            }
        }
    })
    .labelled_by(label);
    if let Some(f) = picked {
        app.key_targets.insert(section, f);
    }
}

/// One key: its value and what that comes to, what it does and where it is set. `at`: the
/// assignment of it that the form is of, in the live text. One that is overridden shows what counts
/// instead; one that Shell doesn't read has its own value.
fn key_form(
    app: &mut App,
    ui: &mut egui::Ui,
    section: &'static str,
    field: &'static KeyField,
    at: Option<&Selection>,
    files: &mut FrameFiles,
) {
    let Some(target) = target_file(app, section) else {
        ui.weak("Reading the project…");
        return;
    };
    let keys = app.preview.keys(section);
    let kv = keys.and_then(|k| k.values.get(field.key)).cloned();
    let kv = kv.as_ref();
    let at = at.map(|at| (at, standing(app, kv, at)));
    let unread = at.filter(|(_, s)| *s == Standing::Unread).map(|(at, _)| at);
    let row = match unread {
        Some(at) => Row::alone(app, section, field, at, files),
        None => Row::new(app, section, field, kv, &target, files),
    };
    let winner = kv.and_then(|kv| kv.sources.last());
    let label = UiBuilder::new().accessibility_label(field.key);
    ui.scope_builder(label.id_salt(field.key), |ui| {
        // What is shown of a file with errors is its last good version.
        let errors = app.errors_note(&row.file);
        if let Some(why) = &errors {
            let value = match unread {
                Some(_) => Some(row.value_text()),
                None => winner.and_then(|w| written(app, w)),
            };
            if let Some(value) = value {
                ui.add(Label::new(shown(ui, RichText::new(value).monospace())).wrap());
            }
            ui.label(shown(
                ui,
                RichText::new(why).color(palette(ui.visuals()).danger),
            ));
        } else {
            // What the key comes to is not of this one.
            let kv = kv.filter(|_| unread.is_none());
            key_value(app, ui, section, field, &row, kv);
        }
        let own = unread.map(|at| KeySource {
            file: at.file.clone(),
            site_start: at.range.start(),
            range: at.range,
        });
        let about = about(app, section, field, own.as_ref().or(winner));
        if !about.is_empty() {
            let text = format!("{}.", about.trim_end_matches('.'));
            ui.label(RichText::new(text).color(palette(ui.visuals()).muted));
        }
        if let Some(at) = unread {
            unread_note(app, ui, &at.file);
        }
        if let Some(kv) = kv {
            let overridden = at.filter(|(_, s)| *s == Standing::Overridden);
            sources_line(app, ui, &kv.sources, overridden.map(|(at, _)| at));
        }
        if errors.is_none() && row.site.is_some() {
            ui.add_space(4.0);
            let clear = named(ui.button("Clear"), format!("Clear {}", field.label));
            let root = app.ws.as_ref().map_or(Path::new(""), |ws| ws.root());
            let from = format!("Take it out of {}", relative(root, &row.file));
            if clear.on_hover_text(shown(ui, from)).clicked()
                && let Some(state) = row.state(field)
            {
                let to = Switch {
                    to: Mode::Unset,
                    focus: Some(Part::Editor),
                };
                switch(app, ui, section, field, &row, to, &state);
            }
        }
    });
}

/// Whether the preview is of the text as it is now.
fn is_built(app: &App) -> bool {
    let ws = app.ws.as_ref();
    ws.is_some_and(|ws| !ws.refresh_pending() && app.preview.built_for == ws.generation())
}

/// Whether the editor of a field, as last drawn, has the focus.
fn has_focus(app: &App, ui: &egui::Ui) -> bool {
    let editing = app.here.inspector.editing;
    editing.is_some() && ui.memory(|m| m.focused()) == editing
}

/// The key's value: its editor, and below it what an expression comes to.
fn key_value(
    app: &mut App,
    ui: &mut egui::Ui,
    section: &'static str,
    field: &'static KeyField,
    row: &Row,
    kv: Option<&KeyValue>,
) {
    const WAITING: &str = "waiting for the preview to catch up with the text";
    let state = row.state(field);
    // Another file may have gained the key since the last build. The editor that is typed into
    // stays all the same: an undo can have taken what it wrote.
    let state = match state {
        None | Some(FieldState::Unset) if has_focus(app, ui) => Some(FieldState::Unset),
        state => state.filter(|s| *s != FieldState::Unset || is_built(app)),
    };
    let Some(state) = state else {
        ui.weak("…").on_hover_text(WAITING);
        return;
    };
    let key = row.key(field);
    let written = row.site.as_ref().map(KeySite::value_text);
    keep_draft(app, ui, &key, written);
    let shown = kv.map(|kv| {
        let winner = kv.sources.last();
        match winner.is_some_and(|w| app.row_is_current(&w.file, true)) {
            true => Shown::Value(kv.value.clone()),
            false => Shown::Pending,
        }
    });
    let is_expr = app.here.inspector.mode_of(&key, &state) == Mode::Expr;
    let (now, shown) = match shown {
        Some(shown) if is_expr => (Some(shown), None),
        shown => (None, shown),
    };
    let shown = unapplied(app, &key).or(shown);
    editor_row(app, ui, section, field, row, &state, shown);
    if let Some(now) = now {
        text_line(ui, |ui| {
            ui.weak("Now:");
            ui.add_space(SPACE);
            value_label(ui, Some(now));
        });
    }
}

/// What setting a key to a value writes. Colours start as those the menu has now, so that nothing
/// jumps before one is chosen.
pub(super) fn first_literal(app: &App, field: &KeyField) -> Option<Literal> {
    let Some(theme) = &app.preview.theme else {
        return default_literal(field.widget, || ChoiceStyle::Ident);
    };
    let background = theme.colors_of("background.color");
    let hex = |c: &Rgba| {
        // What shows through nothing is the menu itself; no colour could be chosen there.
        let shown = background.first().filter(|_| c.a == 0).unwrap_or(c);
        shown.to_hex()
    };
    let stop = |(offset, c): (f32, Rgba)| Stop {
        offset: (f64::from(offset) * 100.0).round() / 100.0,
        color: c.to_hex(),
        opacity: None,
    };
    let colors = theme.colors_of(field.key);
    match (field.widget, colors) {
        (Widget::Color, [c, ..]) => Some(Literal::Color(hex(c))),
        (Widget::ColorList(_), [_, ..]) => Some(Literal::Colors(colors.iter().map(hex).collect())),
        (Widget::Gradient, _) => {
            let stops = match &theme.gradient {
                Some(g) => g.stops.clone(),
                None => vec![(0.0, *background.first()?), (1.0, *background.first()?)],
            };
            Some(Literal::Stops(stops.into_iter().map(stop).collect()))
        }
        (widget, _) => default_literal(widget, || ChoiceStyle::Ident),
    }
}

/// Shows the key as `to` asks, and writes it when that is more than another view of it: a value
/// starts as [`first_literal`].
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
    let writes = app.here.inspector.switch(ui, &key, field.widget, state, to);
    // Without a value yet, only the editor changes.
    if !writes || (*state == FieldState::Unset && to.to == Mode::Value) {
        return;
    }
    let new = match to.to {
        Mode::Unset => Some(FieldState::Unset),
        Mode::Default => Some(FieldState::Literal(Literal::Default("default".into()))),
        Mode::Value => first_literal(app, field).map(FieldState::Literal),
        _ => None,
    };
    commit(app, ui, section, field, row, EditKind::Other, |_| new);
}

/// What the editor of a key that is not set starts with. A box to tick starts empty: ticking it is
/// what sets it.
fn start_literal(app: &App, field: &KeyField) -> Option<Literal> {
    match field.widget {
        Widget::Bool => Some(Literal::Bool(false, BoolStyle::Word)),
        _ => first_literal(app, field),
    }
}

/// The key's editor with the other ways to write it. One that is not set has its editor too, and
/// a button for what that starts with.
fn editor_row(
    app: &mut App,
    ui: &mut egui::Ui,
    section: &'static str,
    field: &'static KeyField,
    row: &Row,
    state: &FieldState,
    shown: Option<Shown>,
) {
    let key = row.key(field);
    let mode = match app.here.inspector.mode_of(&key, state) {
        Mode::Unset => first_way(field.widget).to,
        mode => mode,
    };
    let start = (*state == FieldState::Unset && mode == Mode::Value)
        .then(|| start_literal(app, field))
        .flatten();
    // What is typed needs no button.
    let settable = start
        .clone()
        .filter(|_| !matches!(field.widget, Widget::Text | Widget::Image));
    let drawn = start.map_or_else(|| state.clone(), FieldState::Literal);
    let line = rows::Row {
        key: &key,
        label: field.label,
        caption: Some("Value"),
        stacked: true,
        always: true,
        unwritten: true,
        alias: None,
        word: field.default_word.then_some((Mode::Default, "default")),
        widget: field.widget,
        numbers: Numbers::Live,
        mode,
        state: &drawn,
    };
    let mut word = None;
    let switched = line.show(app, ui, shown, |app, ui| {
        if mode == Mode::Default {
            word = line.word_menu(app, ui);
        }
        key_editor(app, ui, section, field, row, mode, &drawn);
    });
    if *state == FieldState::Unset {
        ui.horizontal(|ui| {
            if let Some(start) = settable {
                let set = named(ui.button("Set"), format!("Set {}", field.label));
                if set.on_hover_text("Write what is shown").clicked() {
                    let new = FieldState::Literal(start);
                    commit(app, ui, section, field, row, EditKind::Other, |_| Some(new));
                }
            }
            ui.weak("Not set: Shell's default counts");
        });
    }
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
    if row.alone {
        return None;
    }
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
        (!row.alone)
            .then(|| added_site(root, section, field.key))
            .flatten()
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
        if app.here.inspector.drafts.contains_key(&key) {
            // What was typed isn't lost, and says that it isn't written.
            settle_draft(
                app,
                ui,
                &key,
                Err(EditError::InvalidValue(FILE_CHANGED.into())),
            );
        }
        return;
    }
    settle_draft(app, ui, &key, result);
}

/// "Set in imports/theme.nss:7, instead of themes/…:5": each a link that selects its assignment.
/// `of_form`: the one that the form is of, when it is overridden; that is said first.
fn sources_line(
    app: &mut App,
    ui: &mut egui::Ui,
    sources: &[KeySource],
    of_form: Option<&Selection>,
) {
    let Some((winner, overridden)) = sources.split_last() else {
        return;
    };
    let of_form = of_form.and_then(|at| overridden.iter().find(|s| is_source(s, at)));
    if let Some(of_form) = of_form {
        let [this, winner] = [of_form, winner].map(|s| place(app, s).unwrap_or_default());
        ui.label(shown(ui, format!("{this} sets nothing: {winner} wins")));
    }
    text_line(ui, |ui| {
        ui.weak("Set in");
        ui.add_space(SPACE);
        source_link(app, ui, winner);
        for (i, s) in overridden.iter().rev().enumerate() {
            if i == 0 {
                ui.weak(",");
            }
            ui.add_space(SPACE);
            ui.weak(if i == 0 { "instead of" } else { "and" });
            ui.add_space(SPACE);
            source_link(app, ui, s);
        }
    });
}

/// The room between two words of a [`text_line`]. Not part of the words, so that no line starts
/// with it.
const SPACE: f32 = 4.0;

/// Labels and links as one text: its lines are as high as that, not as a button. What doesn't fit
/// goes to the next line whole.
pub(crate) fn text_line(ui: &mut egui::Ui, parts: impl FnOnce(&mut egui::Ui)) {
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 0.0;
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            parts(ui);
        });
    });
}

/// `source` as it is said: its file and line.
fn place(app: &App, source: &KeySource) -> Option<String> {
    let ws = app.ws.as_ref()?;
    let line = ws
        .refreshed_text(&source.file)
        .and_then(|t| t.get(..usize::from(source.site_start)))
        .map(|before| before.matches('\n').count() + 1);
    let file = relative(ws.root(), &source.file);
    Some(match line {
        Some(line) => format!("{file}:{line}"),
        None => file,
    })
}

fn source_link(app: &mut App, ui: &mut egui::Ui, source: &KeySource) {
    let Some(text) = place(app, source) else {
        return;
    };
    if link(ui, RichText::new(text)).clicked() {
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
