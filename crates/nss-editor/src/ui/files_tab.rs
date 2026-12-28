//! The Files tab: the project's folders, the files of the chosen one, what is known of the chosen
//! file with the entries in it, and the chosen entry's form. A file Shell doesn't read has all of
//! that too.
//!
//! What is chosen is a file or, where there is none of the project, an import. The app's selection
//! is the entry, and always one of the chosen file.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use eframe::egui::containers::menu::MenuButton;
use eframe::egui::{
    self, Checkbox, Id, Key, Label, Rect, RichText, ScrollArea, Sense, TextEdit, UiBuilder, Vec2,
    pos2, vec2,
};
use nss_model::locate::entry_starting_at;
use nss_model::outline::{OutlineKind, OutlineNode, file_outline};
use nss_model::{AstNode, Entry};
use nss_preview::shown_title;
use rowan::TextSize;

use super::columns::{back_button, named};
use super::image_picker::{NEW_IMAGES_PER_FRAME, paint_budgeted};
use super::inspector::{self, text_line};
use super::over::{self, INSET, Item, Listed, MARGIN, Place, Rows, row_id};
use super::rules::heading;
use super::style::{self, palette, subheading};
use super::top_bar::flat;
use super::{MenuOf, file_name, problems, row_menu};
use crate::app::columns::is_in;
use crate::app::{App, Selection, Tab};
use crate::import_places::{ImportAt, NoRow};
use crate::ui::direction::{cut, in_field, shown};
use crate::workspace::{Workspace, norm};
use nss_model::project::relative;

const PROJECT: &str = "Project";
const FOLDER: &str = "Files in folder";
const IN_FILE: &str = "In this file";
/// The imports that are of no file of the project have this for a folder.
const OTHERS: &str = "Other imports";
/// The least width with room for the form beside three columns.
const MIN_WIDTH_WITH_FORM: f32 = 1100.0;
/// The icon of an entry's row, and how much further in the rows of a submenu are.
const ICON: f32 = 16.0;
const INDENT: f32 = 16.0;
/// As many names a file's sentence has at most.
const NAMES: usize = 5;
/// What the facts of a file leave of a low window for its entries.
const ROOM_FOR_ENTRIES: f32 = 90.0;

/// The columns, in a narrow window one at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Step {
    #[default]
    Project,
    Folder,
    File,
    Entry,
}

/// What is chosen: a file, there or not, or an import that is of none.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Chosen {
    File(PathBuf),
    /// By its file, its place among the imports there, and its path.
    Import(PathBuf, usize, String),
}

struct NewFile {
    name: String,
    focus: bool,
}

#[derive(Default)]
pub(crate) struct FilesState {
    /// The chosen folder, as the list calls it; `None`: a file of the project's own folder.
    folder: Option<String>,
    chosen: Option<Chosen>,
    /// The name asked for, in the place of the chosen file.
    new_file: Option<NewFile>,
    step: Step,
    /// The column that gets the focus once it is drawn: its chosen row or its first control.
    focus: Option<Step>,
    /// Scroll to the chosen rows.
    reveal: bool,
    /// The column that had the focus when last drawn, so that Escape leads back from it.
    focused: Option<Step>,
    list: Option<(Built, Rc<Listing>)>,
    entries: Option<(Built, PathBuf, Rc<Vec<EntryRow>>)>,
    /// The selection's row in `entries`; after an edit it stays until they have that edit.
    entry: Option<usize>,
}

impl FilesState {
    /// Whether a narrow window shows the entries of the chosen file, or the form of one.
    pub(crate) fn shows_entries(&self) -> bool {
        matches!(self.step, Step::File | Step::Entry)
    }
}

/// The refresh and the set of files that something is of.
type Built = (u64, u64);

/// The project's files, the main one first, and what they are of: the project's folder and that.
pub(crate) type ProjectFiles = (PathBuf, Built, Rc<Vec<PathBuf>>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Main,
    On,
    Off,
    NotImported,
    Missing,
    Unreadable,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            State::Main => "Main file",
            State::On => "On",
            State::Off => "Off",
            State::NotImported => "Not imported",
            State::Missing => "Missing",
            State::Unreadable => "Can't be read",
        }
    }
}

struct FileRow {
    chosen: Chosen,
    name: String,
    state: State,
    /// What it holds, for its row and as a sentence.
    about: String,
    holds: String,
    imports: Vec<ImportAt>,
    /// Why an import is of no file.
    why: Option<&'static str>,
}

impl FileRow {
    fn path(&self) -> Option<&Path> {
        match &self.chosen {
            Chosen::File(path) => Some(path),
            Chosen::Import(..) => None,
        }
    }

    fn is(&self, chosen: &Chosen) -> bool {
        let has = |at: &ImportAt| *chosen == import_key(at);
        self.chosen == *chosen || self.imports.iter().any(has)
    }
}

struct Folder {
    name: String,
    files: Vec<FileRow>,
}

/// The project's files as of a refresh.
struct Listing {
    project: String,
    root: Vec<FileRow>,
    folders: Vec<Folder>,
}

impl Listing {
    /// The folder of a file, if it is in one, and its row.
    fn find(&self, chosen: &Chosen) -> Option<(Option<&Folder>, &FileRow)> {
        let in_root = self.root.iter().find(|r| r.is(chosen));
        in_root.map(|row| (None, row)).or_else(|| {
            let mut all = self
                .folders
                .iter()
                .flat_map(|f| f.files.iter().map(move |r| (Some(f), r)));
            all.find(|(_, row)| row.is(chosen))
        })
    }
}

/// An entry of the chosen file.
struct EntryRow {
    sel: Selection,
    title: String,
    kind: &'static str,
    depth: usize,
    /// The first name of an image.
    image: Option<String>,
}

fn import_key(at: &ImportAt) -> Chosen {
    Chosen::Import(at.file.clone(), at.index, at.line.path.clone())
}

/// `shell.nss:12`
fn place_of(ws: &Workspace, at: &ImportAt) -> String {
    format!("{}:{}", relative(ws.root(), &at.file), at.line_number)
}

/// `a, b and c`
fn join_and(names: &[String]) -> String {
    match names {
        [first @ .., last] if !first.is_empty() => format!("{} and {last}", first.join(", ")),
        _ => names.concat(),
    }
}

/// What `file` holds: for its row, and as a sentence.
fn holds(app: &mut App, file: &Path) -> (String, String) {
    let Some(root) = app.ws.as_mut().and_then(|ws| ws.parsed(file)) else {
        return Default::default();
    };
    let mut names = Vec::new();
    let mut kinds = [false; 7];
    for node in file_outline(file, &root) {
        let kind = match node.kind {
            OutlineKind::Item | OutlineKind::Menu => {
                names.push(shown_title(&node.label));
                continue;
            }
            OutlineKind::Modify | OutlineKind::Remove => 0,
            OutlineKind::Variable => 1,
            OutlineKind::Image => 2,
            OutlineKind::Section | OutlineKind::Assign => {
                let entry = entry_starting_at(&root, node.range.start());
                match entry.and_then(|e| inspector::section_of(app, file, &e)) {
                    Some("theme") => 3,
                    Some(_) => 4,
                    None => continue,
                }
            }
            OutlineKind::Import => 5,
            OutlineKind::Separator => 6,
            OutlineKind::Error => continue,
        };
        kinds[kind] = true;
    }
    let said = [
        ("Rules", "rules"),
        ("Variables", "variables"),
        ("Images", "images"),
        ("Theme", "theme properties"),
        ("Settings", "settings"),
        ("Imports", "imports"),
        ("Separators", "separators"),
    ];
    let said: Vec<_> = said.iter().zip(kinds).filter(|(_, has)| *has).collect();
    if names.is_empty() && said.is_empty() {
        return ("Empty".into(), "Holds nothing yet.".into());
    }
    let short = names.iter().cloned();
    let short = short.chain(said.iter().map(|((short, _), _)| short.to_string()));
    let short = short.collect::<Vec<_>>().join(", ");
    let more = names.len().saturating_sub(NAMES);
    names.truncate(NAMES);
    names.extend((more > 0).then(|| format!("{more} more")));
    names.extend(said.iter().map(|((_, long), _)| long.to_string()));
    (short, format!("Holds {}.", join_and(&names)))
}

fn is_nss(file: &Path) -> bool {
    file.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("nss"))
}

fn built(ws: &Workspace) -> Built {
    (ws.generation(), ws.file_set())
}

/// The files of the project, the main one first, with those that can't be read. Kept until they
/// change.
pub(crate) fn project_files(app: &mut App) -> Rc<Vec<PathBuf>> {
    let Some(ws) = &app.ws else {
        return Rc::default();
    };
    let built = built(ws);
    if let Some((root, of, files)) = &app.project_files
        && (root.as_path(), *of) == (ws.root(), built)
    {
        return files.clone();
    }
    let unopened = ws.unreadable().keys().map(PathBuf::as_path);
    let unopened = unopened.filter(|f| ws.doc(f).is_none() && is_nss(f));
    let mut files: Vec<PathBuf> = ws.files().chain(unopened).map(Path::to_path_buf).collect();
    let main = norm(&ws.root().join("shell.nss"));
    files.sort_by_cached_key(|f| {
        let key = norm(f);
        (key != main, key)
    });
    let files = Rc::new(files);
    app.project_files = Some((ws.root().to_path_buf(), built, files.clone()));
    files
}

fn listing(app: &mut App) -> Option<Listing> {
    let files = project_files(app);
    let ws = app.ws.as_ref()?;
    let root = ws.root().to_path_buf();
    let main = norm(&root.join("shell.nss"));
    // The files that aren't there, and the imports of files that several lines import.
    let mut missing: BTreeMap<String, (PathBuf, Vec<ImportAt>)> = BTreeMap::new();
    let mut several: BTreeMap<String, Vec<ImportAt>> = BTreeMap::new();
    let mut others = Vec::new();
    for (at, why) in ws.import_places().others() {
        let target = at.line.target(&at.file);
        let why = match (why, target) {
            (NoRow::Several, Some(target)) => {
                several.entry(norm(&target)).or_default().push(at.clone());
                continue;
            }
            (NoRow::Missing, Some(target)) if target.starts_with(&root) && is_nss(&target) => {
                let of = missing.entry(norm(&target));
                of.or_insert((target, Vec::new())).1.push(at.clone());
                continue;
            }
            (NoRow::Missing, _) => "The file doesn't exist.",
            (NoRow::Expression, _) => {
                "The path is not a plain string, so which file it is isn't known here."
            }
            (NoRow::Main, _) => "This is the project's main file.",
            (NoRow::Several | NoRow::Elsewhere, _) => "Not one of the project's files.",
        };
        others.push(FileRow {
            chosen: import_key(at),
            name: at.line.path.clone(),
            state: if at.line.enabled {
                State::On
            } else {
                State::Off
            },
            about: why.into(),
            holds: String::new(),
            imports: vec![at.clone()],
            why: Some(why),
        });
    }
    let mut rows: Vec<(PathBuf, FileRow)> = Vec::new();
    for file in files.iter() {
        let ws = app.ws.as_ref()?;
        let imports = match several.remove(&norm(file)) {
            Some(several) => several,
            None => ws
                .import_places()
                .of_file(file)
                .cloned()
                .into_iter()
                .collect(),
        };
        let is_main = norm(file) == main;
        let on = |at: &ImportAt| at.line.enabled;
        let unreadable = ws.unreadable().get(file).filter(|_| ws.doc(file).is_none());
        let state = match () {
            () if unreadable.is_some() => State::Unreadable,
            () if is_main => State::Main,
            () if imports.iter().any(on) => State::On,
            () if imports.is_empty() => State::NotImported,
            () => State::Off,
        };
        let why = unreadable.map(|why| why.error.to_string());
        let (about, holds) = match why {
            Some(why) => (why.clone(), format!("This file can't be read: {why}.")),
            None => holds(app, file),
        };
        rows.push((
            file.clone(),
            file_row(file.clone(), state, about, holds, imports),
        ));
    }
    for (file, imports) in missing.into_values() {
        let about = "An import asks for it".into();
        let row = file_row(file.clone(), State::Missing, about, String::new(), imports);
        rows.push((file, row));
    }
    rows.sort_by_key(|(file, row)| (row.state != State::Main, norm(file)));
    let mut listing = Listing {
        project: file_name(&root),
        root: Vec::new(),
        folders: Vec::new(),
    };
    let mut folders: BTreeMap<String, Vec<FileRow>> = BTreeMap::new();
    for (file, row) in rows {
        match file.parent().filter(|dir| *dir != root) {
            Some(dir) => folders.entry(relative(&root, dir)).or_default().push(row),
            None => listing.root.push(row),
        }
    }
    let folders = folders.into_iter();
    listing.folders = folders
        .map(|(name, files)| Folder { name, files })
        .collect();
    if !others.is_empty() {
        listing.folders.push(Folder {
            name: OTHERS.into(),
            files: others,
        });
    }
    Some(listing)
}

fn file_row(
    file: PathBuf,
    state: State,
    about: String,
    holds: String,
    imports: Vec<ImportAt>,
) -> FileRow {
    FileRow {
        name: file_name(&file),
        chosen: Chosen::File(file),
        state,
        about,
        holds,
        imports,
        why: None,
    }
}

/// The entries of `file` as rows, those of a submenu below it. Of a section it is what it sets.
fn entries_of(app: &mut App, file: &Path) -> Vec<EntryRow> {
    let Some(root) = app.ws.as_mut().and_then(|ws| ws.parsed(file)) else {
        return Vec::new();
    };
    // Of two that start at one place the inner one counts, as in `entry_starting_at`.
    let entries = root.syntax().descendants().filter_map(Entry::cast);
    let entries: HashMap<TextSize, Entry> = entries
        .map(|e| (e.syntax().text_range().start(), e))
        .collect();
    let mut out = Vec::new();
    let mut waiting: Vec<(OutlineNode, usize)> = Vec::new();
    let push = |waiting: &mut Vec<_>, nodes: Vec<OutlineNode>, depth: usize| {
        waiting.extend(nodes.into_iter().rev().map(|n| (n, depth)));
    };
    push(&mut waiting, file_outline(file, &root), 0);
    while let Some((node, depth)) = waiting.pop() {
        let entry = entries.get(&node.range.start());
        let mut row = EntryRow {
            title: shown_title(&node.label),
            sel: Selection {
                file: file.to_path_buf(),
                range: node.range,
            },
            kind: "",
            depth,
            image: None,
        };
        let inner = depth + usize::from(node.kind == OutlineKind::Menu);
        match (node.kind, entry) {
            (OutlineKind::Item, _) => row.kind = "Item",
            (OutlineKind::Menu, _) => row.kind = "Menu",
            (OutlineKind::Separator, _) => row.title = "Separator".into(),
            (OutlineKind::Modify | OutlineKind::Remove, Some(rule)) => {
                row.kind = "Rule";
                row.title = app.says(file, rule, false).title;
            }
            (OutlineKind::Variable, _) => row.kind = "Variable",
            (OutlineKind::Image, Some(Entry::ImageDecl(d))) => {
                row.kind = "Image";
                row.image = d.names().first().cloned();
            }
            (OutlineKind::Import, _) => {
                row.kind = "Import";
                if let Some(path) = node.label.strip_prefix("import ") {
                    row.title = path.into();
                }
            }
            (OutlineKind::Assign, Some(entry)) => {
                if let Some((section, keys)) = inspector::keys_of(app, file, entry) {
                    row.kind = if section == "theme" {
                        "Theme"
                    } else {
                        "Settings"
                    };
                    row.title = keys.into_iter().next().map_or(row.title, |(key, _)| key);
                }
            }
            (OutlineKind::Section, _) if !node.children.is_empty() => {
                push(&mut waiting, node.children, depth);
                continue;
            }
            (OutlineKind::Error, _) => continue,
            _ => {}
        }
        out.push(row);
        push(&mut waiting, node.children, inner);
    }
    out
}

/// The files as of the last refresh. What is chosen goes along with it and with the selection.
fn sync(app: &mut App) -> Option<Rc<Listing>> {
    let ws = app.ws.as_ref()?;
    let built = built(ws);
    let list = match &app.here.files.list {
        Some((of, list)) if *of == built => list.clone(),
        _ => {
            let list = Rc::new(listing(app)?);
            app.here.files.list = Some((built, list.clone()));
            list
        }
    };
    // Selected by something else than a click here.
    let selected = app.here.selection.as_ref().map(|s| s.file.clone());
    let files = &mut app.here.files;
    if let Some(file) = selected.map(Chosen::File)
        && files.chosen.as_ref() != Some(&file)
        && list.find(&file).is_some()
    {
        (files.chosen, files.reveal) = (Some(file), true);
        files.new_file = None;
    }
    if let Some(chosen) = &files.chosen {
        match list.find(chosen) {
            Some((folder, _)) => files.folder = folder.map(|f| f.name.clone()),
            None => files.chosen = None,
        }
    }
    let has = |name: &String| list.folders.iter().any(|f| f.name == *name);
    files.folder.take_if(|f| !has(f));
    if files.folder.is_none() && files.chosen.is_none() {
        files.chosen = list.root.first().map(|row| row.chosen.clone());
    }
    sync_entries(app, built);
    Some(list)
}

fn sync_entries(app: &mut App, built: Built) {
    let Some(Chosen::File(file)) = app.here.files.chosen.clone() else {
        app.here.files.entries = None;
        app.here.files.entry = None;
        return;
    };
    let current = app.here.files.entries.as_ref();
    if current.is_none_or(|(of, f, _)| *of != built || *f != file) {
        let rows = Rc::new(entries_of(app, &file));
        app.here.files.entries = Some((built, file, rows));
    }
    if app.ws.as_ref().is_some_and(Workspace::refresh_pending) {
        return;
    }
    let Some((_, _, rows)) = &app.here.files.entries else {
        return;
    };
    let is_it = |r: &EntryRow, sel: &Selection| r.sel.range.start() == sel.range.start();
    let selected = app.here.selection.as_ref();
    let row = selected.and_then(|sel| rows.iter().position(|r| is_it(r, sel)));
    let files = &mut app.here.files;
    files.reveal |= row.is_some() && row != files.entry;
    files.entry = row;
}

/// Chooses a file or an import, with none of its entries.
fn choose(app: &mut App, chosen: Chosen) {
    if app.here.files.chosen.as_ref() == Some(&chosen) && app.here.files.new_file.is_none() {
        return;
    }
    app.select_nothing();
    app.here.inspector.leave();
    let files = &mut app.here.files;
    files.chosen = Some(chosen);
    files.new_file = None;
}

fn choose_folder(app: &mut App, name: &str) {
    if app.here.files.folder.as_deref() == Some(name) {
        return;
    }
    app.select_nothing();
    app.here.inspector.leave();
    let files = &mut app.here.files;
    files.folder = Some(name.into());
    (files.chosen, files.new_file) = (None, None);
}

/// `again`: also when it seems chosen. After a deletion the next one is, not the one still seen.
fn choose_entry(app: &mut App, i: usize, again: bool) {
    let Some((_, _, rows)) = app.here.files.entries.clone() else {
        return;
    };
    if !again && app.here.files.entry == Some(i) && app.here.selection.is_some() {
        return;
    }
    let Some(row) = rows.get(i) else { return };
    if app.click_row(row.sel.clone(), false) {
        app.here.files.entry = Some(i);
    } else {
        // No key acts on an entry that was left.
        app.select_nothing();
    }
}

/// See `App::select_focused`.
pub(crate) fn choose_focused(app: &mut App, focused: Id) {
    if app.tab() == Tab::Files
        && let Some(i) = entry_with(app, focused)
    {
        choose_entry(app, i, false);
    }
}

/// The entry whose row is the widget `focused`.
fn entry_with(app: &App, focused: Id) -> Option<usize> {
    let (_, _, rows) = app.here.files.entries.as_ref()?;
    (0..rows.len()).find(|i| row_id(IN_FILE, *i) == focused)
}

/// Whether a new file is being named, in the place of the chosen one with its entries.
pub(crate) fn is_making(app: &App) -> bool {
    app.here.files.new_file.is_some()
}

/// The chosen file, when it is there and can be read.
pub(crate) fn chosen_file(app: &App) -> Option<&Path> {
    match app.here.files.chosen.as_ref()? {
        Chosen::File(path) => app.ws.as_ref()?.doc(path).map(|_| path.as_path()),
        Chosen::Import(..) => None,
    }
}

/// Whether the keyboard is at a file and not at one of the entries.
pub(crate) fn is_at_file(app: &App, ctx: &egui::Context) -> bool {
    let focused = ctx.memory(|m| m.focused());
    match app.here.files.focused {
        Some(Step::Project | Step::Folder) => true,
        Some(Step::File) => focused.is_none_or(|id| entry_with(app, id).is_none()),
        Some(Step::Entry) | None => false,
    }
}

/// Escape goes a column back. Call before the tab is drawn.
fn escape(app: &mut App, ctx: &egui::Context) {
    let pressed = ctx.input(|i| i.key_pressed(Key::Escape));
    if !pressed || ctx.memory(|m| m.focused().is_some()) || app.modal_open() {
        return;
    }
    let files = &mut app.here.files;
    match files.focused {
        Some(Step::File) if files.new_file.take().is_some() => back_to(files, Step::Project),
        Some(from) if from != Step::Project => back(files, from),
        _ => return,
    }
    ctx.request_repaint();
}

fn back(files: &mut FilesState, from: Step) {
    let to = match from {
        Step::Entry => Step::File,
        Step::File if files.folder.is_some() => Step::Folder,
        _ => Step::Project,
    };
    back_to(files, to);
}

fn back_to(files: &mut FilesState, step: Step) {
    files.step = step;
    files.focus = Some(step);
    files.reveal = true;
}

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    let Some(list) = sync(app) else { return };
    let ctx = ui.ctx().clone();
    escape(app, &ctx);
    let narrow = over::is_narrow(&ctx);
    let width = ui.available_width();
    let files = &mut app.here.files;
    let has_entry = app.here.selection.is_some() && files.new_file.is_none();
    if files.step == Step::Entry && !has_entry {
        files.step = Step::File;
    }
    let in_folder = files.folder.is_some();
    let form_beside = !narrow && (width >= MIN_WIDTH_WITH_FORM || !in_folder);
    let mut steps = vec![Step::Project];
    steps.extend(in_folder.then_some(Step::Folder));
    if !(files.step == Step::Entry && !form_beside && !narrow) {
        steps.push(Step::File);
    }
    if has_entry && (form_beside || files.step == Step::Entry) {
        steps.push(Step::Entry);
    }
    let share = |share: f32, least: f32, most: f32| (width * share).clamp(least, most);
    let four = steps.len() == 4 && !narrow;
    let widths: Vec<f32> = steps[..steps.len() - 1]
        .iter()
        .map(|step| match step {
            Step::Project if four => share(0.18, 190.0, 260.0),
            Step::Project => share(0.255, 200.0, 326.0),
            Step::Folder if four => share(0.22, 220.0, 320.0),
            Step::Folder => share(0.325, 250.0, 416.0),
            _ => share(0.3, 290.0, 420.0),
        })
        .collect();
    let step = steps.iter().position(|s| *s == files.step);
    let step = step.unwrap_or_default();
    let mut areas = vec![Rect::NOTHING; steps.len()];
    over::columns(ui, &widths, step, |ui, i| {
        areas[i] = ui.max_rect();
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        match steps[i] {
            Step::Project => project(app, ui, &list),
            Step::Folder => folder(app, ui, &list, narrow),
            Step::File => file(app, ui, &list, narrow),
            Step::Entry => entry(app, ui, &list, !form_beside),
        }
    });
    let focused = ctx.memory(|m| m.focused());
    let column = match focused {
        // Escape closes these first.
        _ if egui::Popup::is_any_open(&ctx) || app.complete.is_open(&ctx) => None,
        Some(id) => (0..areas.len()).find(|i| is_in(&ctx, id, areas[*i])),
        None => narrow.then_some(step),
    };
    app.here.files.focused = column.map(|i| steps[i]);
}

/// A row of the first two columns.
#[derive(Clone, Copy)]
enum Listable<'a> {
    File(&'a FileRow),
    Folder(&'a Folder),
}

fn project(app: &mut App, ui: &mut egui::Ui, list: &Listing) {
    heading(ui, &list.project, |_| {}, |ui| add_menu(app, ui, list));
    let rows: Vec<Listable> = list
        .root
        .iter()
        .map(Listable::File)
        .chain(list.folders.iter().map(Listable::Folder))
        .collect();
    let files = &app.here.files;
    let chosen = rows.iter().position(|row| match (row, &files.folder) {
        (Listable::Folder(f), Some(name)) => f.name == *name,
        (Listable::File(f), None) => files.chosen.as_ref().is_some_and(|c| f.is(c)),
        _ => false,
    });
    let did = list_of(app, ui, PROJECT, Step::Project, &rows, chosen);
    if let Some(i) = did.chosen {
        match rows[i] {
            Listable::File(row) => {
                choose(app, row.chosen.clone());
                app.here.files.folder = None;
            }
            Listable::Folder(folder) => choose_folder(app, &folder.name),
        }
    }
    let on_folder = app.here.files.folder.is_some();
    go_on(
        app,
        ui,
        &did,
        if on_folder { Step::Folder } else { Step::File },
    );
}

fn folder(app: &mut App, ui: &mut egui::Ui, list: &Listing, narrow: bool) {
    let files = &app.here.files;
    let name = files.folder.clone().unwrap_or_default();
    let mut to_project = false;
    let before = |ui: &mut egui::Ui| {
        if narrow {
            ui.scope(|ui| {
                ui.set_max_width(ui.available_width() * 0.45);
                to_project = back_button(ui, &list.project).clicked();
            });
        }
    };
    heading(ui, &name, before, |_| {});
    if to_project {
        back(&mut app.here.files, Step::Folder);
        ui.ctx().request_repaint();
    }
    let Some(of) = list.folders.iter().find(|f| f.name == name) else {
        return;
    };
    let rows: Vec<Listable> = of.files.iter().map(Listable::File).collect();
    let chosen = app.here.files.chosen.as_ref();
    let chosen = chosen.and_then(|c| of.files.iter().position(|f| f.is(c)));
    let did = list_of(app, ui, FOLDER, Step::Folder, &rows, chosen);
    if let Some(i) = did.chosen {
        choose(app, of.files[i].chosen.clone());
    }
    go_on(app, ui, &did, Step::File);
}

/// A click or Enter in a list leads to the column `next`; Enter takes the focus there.
fn go_on(app: &mut App, ui: &egui::Ui, did: &Listed, next: Step) {
    if did.click || did.enter {
        app.here.files.step = next;
        if did.enter {
            app.here.files.focus = Some(next);
        }
    }
    if did.click || did.enter || did.chosen.is_some() {
        ui.ctx().request_repaint();
    }
}

fn list_of(
    app: &mut App,
    ui: &mut egui::Ui,
    name: &str,
    step: Step,
    rows: &[Listable],
    chosen: Option<usize>,
) -> Listed {
    let stop = chosen.unwrap_or(0);
    let list = Rows {
        name,
        count: rows.len(),
        tall: rows
            .iter()
            .filter(|r| matches!(r, Listable::File(_)))
            .count(),
        stop,
        reveal: app.here.files.reveal.then_some(stop),
        heading: None,
    };
    let focus = app.here.files.focus.take_if(|f| *f == step).is_some();
    if focus {
        ui.memory_mut(|m| m.request_focus(row_id(name, stop)));
    }
    let mut go_to = None;
    let mut did = over::rows(ui, &list, |ui, place| {
        let is_chosen = chosen == Some(place.index);
        let row = match rows[place.index] {
            Listable::Folder(folder) => return folder_row(ui, &place, folder, is_chosen),
            Listable::File(row) => row,
        };
        let r = draw_file(app, ui, &place, row, is_chosen);
        if !row.imports.is_empty() {
            let menu = row_menu(
                ui,
                &r,
                MenuOf::File(egui::Id::unique(("file", &row.chosen))),
                |ui, focus| go_to_buttons(ui, &row.imports, focus),
            );
            if let Some(at) = menu.action {
                go_to = Some(at);
            }
        }
        r
    });
    if focus && chosen.is_none() && !rows.is_empty() {
        did.chosen = did.chosen.or(Some(stop));
    }
    if let Some(at) = go_to {
        app.go_to_import(at);
    }
    did
}

fn go_to_buttons(ui: &mut egui::Ui, imports: &[ImportAt], focus: bool) -> Option<ImportAt> {
    let mut go_to = None;
    for (i, at) in imports.iter().enumerate() {
        let mut text = format!("Go to import in {}", file_name(&at.file));
        if imports.len() > 1 {
            text = format!("{text}, line {}", at.line_number);
        }
        let button = ui.button(shown(ui, text));
        if focus && i == 0 {
            button.request_focus();
        }
        if button.clicked() {
            ui.close();
            go_to = Some(at.clone());
        }
    }
    go_to
}

fn draw_file(
    app: &App,
    ui: &mut egui::Ui,
    place: &Place,
    row: &FileRow,
    chosen: bool,
) -> egui::Response {
    let ws = app.ws.as_ref();
    let doc = row.path().and_then(|path| ws?.doc(path));
    let mut title = row.name.clone();
    if doc.is_some_and(|d| d.is_dirty()) {
        title.push_str(" ●");
    }
    let of_file = row.path().map_or(0, |path| problems::count_in(app, path));
    let mut about = row.about.clone();
    let mut said = format!("{}: {about}", row.state.name());
    let mut aside = Some(row.state.name().to_string());
    if row.state == State::Main {
        (about, said) = (State::Main.name().into(), State::Main.name().into());
        aside = None;
    }
    if of_file > 0 {
        let n = problems::number(of_file);
        aside = Some(aside.map_or(n.clone(), |state| format!("{n} · {state}")));
        said = format!("{said}. {n}");
    }
    let hint = row.path().map(Path::display).map(|p| p.to_string());
    let item = Item {
        title: &title,
        name: title.clone(),
        description: said,
        about: Some(&about),
        aside,
        hint: hint.as_deref(),
        ..Item::default()
    };
    over::row(ui, place, &item, chosen, Sense::CLICK)
}

fn folder_row(ui: &mut egui::Ui, place: &Place, folder: &Folder, chosen: bool) -> egui::Response {
    let count = folder.files.len();
    let is_missing = |r: &&FileRow| {
        r.state == State::Missing || (r.path().is_none() && r.about.contains("doesn't exist"))
    };
    let missing = folder.files.iter().filter(is_missing).count();
    let what = match (folder.name.as_str(), count) {
        (OTHERS, 1) => "import",
        (OTHERS, _) => "imports",
        (_, 1) => "file",
        _ => "files",
    };
    let (mut description, mut aside) = (format!("{count} {what}"), count.to_string());
    if missing > 0 {
        description = format!("{description}, {missing} missing");
        aside = format!("{missing} missing · {count}");
    }
    let item = Item {
        title: &folder.name,
        name: folder.name.clone(),
        description,
        aside: Some(aside),
        ..Item::default()
    };
    over::row(ui, place, &item, chosen, Sense::CLICK)
}

/// "Add": a new file, or an import of one that nothing imports.
fn add_menu(app: &mut App, ui: &mut egui::Ui, list: &Listing) {
    let can: Vec<&FileRow> = list
        .root
        .iter()
        .chain(list.folders.iter().flat_map(|f| &f.files))
        .filter(|row| row.state == State::NotImported)
        .collect();
    let root = app.ws.as_ref().map(|ws| ws.root().to_path_buf());
    let root = root.unwrap_or_default();
    let mut import = None;
    let add = MenuButton::from_button(flat("Add")).config(style::menu_config());
    let (button, _) = add.ui(ui, |ui| {
        if ui.button("New file…").clicked() {
            let folder = app.here.files.folder.as_ref().filter(|f| *f != OTHERS);
            let name = folder.map_or(String::new(), |f| format!("{f}/"));
            let files = &mut app.here.files;
            files.new_file = Some(NewFile { name, focus: true });
            files.step = Step::File;
            ui.close();
        }
        ui.add_enabled_ui(!can.is_empty(), |ui| {
            let menu = ui.menu_button("Import a file", |ui| {
                let rows = ScrollArea::vertical().max_height(320.0);
                rows.show(ui, |ui| {
                    for path in can.iter().filter_map(|row| row.path()) {
                        if ui.button(shown(ui, relative(&root, path))).clicked() {
                            import = Some(path.to_path_buf());
                            ui.close();
                        }
                    }
                });
            });
            menu.response
                .on_disabled_hover_text("Every file of the project is imported");
        });
    });
    named(button, "Add to the project".into());
    if let Some(path) = import
        && app.import_file(&path)
    {
        choose(app, Chosen::File(path));
        app.here.files.step = Step::File;
        app.here.files.reveal = true;
    }
}

/// The place of the new file `name` in the project; why there can't be one.
fn new_path(ws: &Workspace, name: &str) -> Result<PathBuf, String> {
    let name = name.trim().replace('\\', "/");
    if name.is_empty() || name.ends_with('/') {
        return Err("Type a name, for example imports/tools.nss".into());
    }
    let mut path = ws.root().to_path_buf();
    let parts: Vec<&str> = name.split('/').collect();
    if name.contains(':') || parts.iter().any(|p| matches!(*p, "" | "." | "..")) {
        return Err("The file has to be in the project's folder".into());
    }
    let bad = |c: char| "<>\"|?*".contains(c) || c.is_control();
    if let Some(c) = name.chars().find(|c| bad(*c)) {
        return Err(format!("A file's name can't have {c} in it"));
    }
    if parts.iter().any(|p| p.ends_with([' ', '.'])) {
        return Err("A name can't end with a dot or a space".into());
    }
    path.extend(&parts);
    let is_nss = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("nss"));
    if !is_nss {
        path.as_mut_os_string().push(".nss");
    }
    if ws.doc(&path).is_some() || ws.unreadable().keys().any(|f| norm(f) == norm(&path)) {
        return Err(format!("{} is there already", relative(ws.root(), &path)));
    }
    Ok(path)
}

fn new_file_form(app: &mut App, ui: &mut egui::Ui) {
    let (Some(ws), Some(new)) = (&app.ws, &mut app.here.files.new_file) else {
        return;
    };
    ui.label(RichText::new("New file").heading());
    let label = over::field_label(ui, "Name of the file");
    let mut layouter = in_field(egui::FontSelection::Default);
    let field = TextEdit::singleline(&mut new.name)
        .layouter(&mut layouter)
        .hint_text("imports/tools.nss")
        .desired_width(f32::INFINITY);
    let field = ui.add(field).labelled_by(label);
    if std::mem::take(&mut new.focus) {
        field.request_focus();
    }
    let path = new_path(ws, &new.name);
    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let note = match &path {
        Ok(_) => "shell.nss imports it, after the imports it has. Save writes both.",
        Err(why) => why,
    };
    ui.label(shown(
        ui,
        RichText::new(note).color(palette(ui.visuals()).muted),
    ));
    let why_not = path.as_ref().err().map(String::as_str);
    let (create, cancel) = over::end_buttons(ui, "Create", why_not);
    match path {
        Ok(path) if create || enter => create_file(app, path),
        Err(_) if enter => field.request_focus(),
        _ if cancel => {
            app.here.files.new_file = None;
            back_to(&mut app.here.files, Step::Project);
        }
        _ => return,
    }
    ui.ctx().request_repaint();
}

/// Makes the file, and has `shell.nss` import it unless something does.
fn create_file(app: &mut App, path: PathBuf) {
    let asked_for = app.here.files.list.as_ref().is_some_and(|(_, list)| {
        let row = list.find(&Chosen::File(path.clone()));
        row.is_some_and(|(_, row)| !row.imports.is_empty())
    });
    if !app.create_file(&path) {
        return;
    }
    if !asked_for {
        app.import_new_file(&path);
    }
    // It is in the list with the next refresh.
    if let Some(ws) = &mut app.ws {
        ws.refresh();
    }
    choose(app, Chosen::File(path));
    app.here.files.focus = Some(Step::File);
}

fn file(app: &mut App, ui: &mut egui::Ui, list: &Listing, narrow: bool) {
    let place = ui.max_rect();
    let label = UiBuilder::new().accessibility_label("File");
    ui.scope_builder(label.max_rect(place), |ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(INSET);
        let chosen = app.here.files.chosen.clone();
        let found = chosen.as_ref().and_then(|c| list.find(c));
        if narrow {
            let to = app.here.files.folder.as_ref().unwrap_or(&list.project);
            ui.add_space(INSET);
            let bar = ui.horizontal(|ui| {
                ui.add_space(INSET);
                let back = ui.scope(|ui| {
                    ui.set_max_width(ui.available_width() * 0.45);
                    back_button(ui, to).clicked()
                });
                if let Some((_, row)) = found.filter(|_| app.here.files.new_file.is_none()) {
                    cut(ui, subheading(&row.name));
                }
                back.inner
            });
            if bar.inner {
                app.here.files.new_file = None;
                back(&mut app.here.files, Step::File);
                ui.ctx().request_repaint();
            }
        } else {
            ui.add_space(INSET);
        }
        let inside = |ui: &mut egui::Ui, content: &mut dyn FnMut(&mut egui::Ui)| {
            let room = (ui.available_height() - ROOM_FOR_ENTRIES).max(ROOM_FOR_ENTRIES);
            ScrollArea::vertical()
                .id_salt("file_facts")
                .auto_shrink([false, true])
                .max_height(room)
                .show(ui, |ui| {
                    let frame = egui::Frame::new().inner_margin(egui::Margin::symmetric(20, 0));
                    frame.show(ui, content);
                });
        };
        if app.here.files.new_file.is_some() {
            inside(ui, &mut |ui| new_file_form(app, ui));
            return;
        }
        let Some((_, row)) = found else {
            inside(ui, &mut |ui| {
                let text = "Choose a file to see what is in it.";
                ui.label(RichText::new(text).color(palette(ui.visuals()).muted));
            });
            return;
        };
        inside(ui, &mut |ui| facts(app, ui, row, !narrow));
        if row.path().is_some() && !matches!(row.state, State::Missing | State::Unreadable) {
            in_this_file(app, ui);
        }
    });
}

/// What is known of a file or import, and what can be done with it.
/// `title`: with its path as a heading.
fn facts(app: &mut App, ui: &mut egui::Ui, row: &FileRow, title: bool) {
    let Some(ws) = &app.ws else { return };
    let shell = relative(ws.root(), Path::new("shell.nss"));
    if title {
        let text = match row.path() {
            Some(path) => relative(ws.root(), path),
            None => row.name.clone(),
        };
        cut(ui, RichText::new(text).heading());
    }
    if let Some(path) = row.path() {
        problems::link(app, ui, path);
    }
    let muted = palette(ui.visuals()).muted;
    let say = |ui: &mut egui::Ui, text: &str| {
        ui.add(Label::new(shown(ui, RichText::new(text).color(muted))).wrap());
    };
    match row.state {
        State::Main => say(ui, "Shell reads the project from this file."),
        State::NotImported => say(ui, "No file imports it, so Shell doesn't use it."),
        State::Missing => say(ui, "This file doesn't exist, and an import asks for it."),
        _ => {}
    }
    if let Some(why) = row.why {
        say(ui, why);
    }
    match row.imports.as_slice() {
        [] => {}
        [at] => {
            let text = match row.path() {
                Some(_) if row.state != State::Missing => "Shell uses this file",
                _ => "Import it",
            };
            import_box(app, ui, at, text);
        }
        several => {
            say(ui, "It is imported more than once:");
            for at in several {
                let Some(place) = app.ws.as_ref().map(|ws| place_of(ws, at)) else {
                    continue;
                };
                import_box(app, ui, at, &format!("Imported in {place}"));
            }
        }
    }
    let mut go_to = None;
    text_line(ui, |ui| {
        let holds = &row.holds;
        if !holds.is_empty() {
            cut(ui, RichText::new(holds).color(muted));
        }
        let imports = row.imports.iter().enumerate();
        for (i, at) in imports {
            let before = match (i, holds.is_empty()) {
                (0, true) => "Imported in ",
                (0, false) => " Imported in ",
                _ if i + 1 == row.imports.len() => " and ",
                _ => ", ",
            };
            ui.label(RichText::new(before).color(muted));
            let Some(ws) = &app.ws else { continue };
            let link = crate::ui::link(ui, RichText::new(place_of(ws, at)));
            if link.on_hover_text("Go to the import in the text").clicked() {
                go_to = Some(at.clone());
            }
        }
        if !row.imports.is_empty() {
            ui.label(RichText::new(".").color(muted));
        }
    });
    // What imports it is not read either.
    if let Some(ws) = &app.ws
        && row.state == State::On
        && row.path().is_some_and(|path| !ws.is_reachable(path))
        && let Some(at) = row.imports.iter().find(|at| at.line.enabled)
    {
        let by = relative(ws.root(), &at.file);
        say(
            ui,
            &format!("Shell doesn't read {by}, so it doesn't use this file either."),
        );
    }
    ui.horizontal_wrapped(|ui| buttons(app, ui, row, &shell));
    if let Some(at) = go_to {
        app.go_to_import(at);
    }
}

fn import_box(app: &mut App, ui: &mut egui::Ui, at: &ImportAt, text: &str) {
    let mut on = at.line.enabled;
    if ui.add(Checkbox::new(&mut on, shown(ui, text))).changed() {
        app.toggle_import(&at.file, at.index, &at.line.path, on);
        if app.here.files.new_file.is_none() && !matches!(on_file(app), Some(true)) {
            // An import that is off is of no file when there is none.
            app.here.files.chosen = Some(import_key(at));
        }
    }
}

/// Whether what is chosen is a file that is there.
fn on_file(app: &App) -> Option<bool> {
    match app.here.files.chosen.as_ref()? {
        Chosen::File(path) => {
            let ws = app.ws.as_ref()?;
            Some(ws.doc(path).is_some() || ws.unreadable().contains_key(path))
        }
        Chosen::Import(..) => Some(false),
    }
}

fn buttons(app: &mut App, ui: &mut egui::Ui, row: &FileRow, shell: &str) {
    let missing = row.state == State::Missing;
    if missing
        && let Some(path) = row.path()
        && ui.button("Create the file").clicked()
    {
        create_file(app, path.to_path_buf());
    }
    if missing || row.path().is_none() {
        for at in &row.imports {
            let button = ui.button("Remove the import");
            let place = app.ws.as_ref().map(|ws| place_of(ws, at));
            let place = place.unwrap_or_default();
            if button.on_hover_text(shown(ui, place)).clicked() {
                app.remove_import(at);
            }
        }
        return;
    }
    let Some(path) = row.path() else { return };
    if row.state == State::NotImported
        && ui
            .button(shown(ui, format!("Import it in {shell}")))
            .clicked()
    {
        app.import_file(path);
    }
    let readable = row.state != State::Unreadable;
    let open = ui.add_enabled(readable, egui::Button::new("Open as text"));
    if app.here.files.focus == Some(Step::File)
        && app
            .here
            .files
            .entries
            .as_ref()
            .is_none_or(|e| e.2.is_empty())
    {
        app.here.files.focus = None;
        open.request_focus();
    }
    if open.clicked() {
        app.open_text();
        app.open_file(path);
    }
    if ui
        .add_enabled(readable, egui::Button::new("Format"))
        .clicked()
    {
        app.open_file(path);
        app.format_files(&[path.to_path_buf()]);
    }
}

fn in_this_file(app: &mut App, ui: &mut egui::Ui) {
    let Some((_, _, rows)) = app.here.files.entries.clone() else {
        return;
    };
    text_line(ui, |ui| {
        ui.add_space(20.0);
        ui.label(subheading(IN_FILE));
    });
    if rows.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            let text = "Nothing yet. Open it as text to write something.";
            ui.label(RichText::new(text).color(palette(ui.visuals()).muted));
        });
        return;
    }
    let chosen = app
        .here
        .files
        .entry
        .filter(|_| app.here.selection.is_some());
    let stop = chosen.unwrap_or(0).min(rows.len() - 1);
    let files = &mut app.here.files;
    let shown = Rows {
        name: IN_FILE,
        count: rows.len(),
        tall: 0,
        stop,
        reveal: std::mem::take(&mut files.reveal).then_some(stop),
        heading: None,
    };
    let mut first = None;
    if files.focus.take_if(|f| *f == Step::File).is_some() {
        ui.memory_mut(|m| m.request_focus(row_id(IN_FILE, stop)));
        first = chosen.is_none().then_some(stop);
    }
    let icons = rows
        .iter()
        .any(|r| matches!(r.kind, "Item" | "Menu" | "Image"));
    let mut budget = NEW_IMAGES_PER_FRAME;
    // Its rows are as far in as the text above them.
    let place = ui.available_rect_before_wrap();
    let place = place.with_min_x(place.left() + 20.0 - INSET - MARGIN);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(place));
    let did = over::rows(&mut ui, &shown, |ui, place| {
        let row = &rows[place.index];
        let indent = row.depth as f32 * INDENT;
        let is_chosen = chosen == Some(place.index);
        let item = Item {
            title: &row.title,
            name: row.title.clone(),
            description: row.kind.into(),
            aside: Some(row.kind.into()),
            // The margin after a picture is there without one, too.
            picture: if icons { indent + ICON } else { indent },
            ..Item::default()
        };
        let r = over::row(ui, &place, &item, is_chosen, Sense::CLICK);
        if icons {
            let left = place.rect.left() + INSET + MARGIN + indent;
            let corner = pos2(left, place.rect.center().y - ICON / 2.0);
            let at = Rect::from_min_size(corner, Vec2::splat(ICON));
            entry_icon(app, ui, row, at, is_chosen, &mut budget);
        }
        r
    });
    if budget == 0 {
        ui.ctx().request_repaint();
    }
    if let Some(i) = did.chosen.or(first) {
        choose_entry(app, i, did.click);
        ui.ctx().request_repaint();
    }
    if (did.click || did.enter) && app.here.selection.is_some() {
        app.here.files.step = Step::Entry;
        if did.enter {
            focus_form(app);
        }
        ui.ctx().request_repaint();
    }
}

fn entry_icon(
    app: &mut App,
    ui: &egui::Ui,
    row: &EntryRow,
    at: Rect,
    chosen: bool,
    budget: &mut usize,
) {
    let (sel, name) = (&row.sel, row.image.as_deref());
    let icon = app
        .preview
        .icon(app.system.as_ref(), &sel.file, sel.range, name);
    let Some(icon) = icon else { return };
    let look = palette(ui.visuals());
    let back = if chosen { look.soft_accent } else { look.panel };
    paint_budgeted(app, ui, at, &icon, [back, look.text], budget);
}

/// Shows the form of the entry that was added to the chosen file.
pub(crate) fn show_form(app: &mut App) {
    (app.here.files.step, app.here.files.reveal) = (Step::Entry, true);
}

/// The row of the chosen entry gets the focus.
pub(crate) fn focus_entry(app: &mut App) {
    back_to(&mut app.here.files, Step::File);
}

/// The first field of the selected entry's form gets the focus.
fn focus_form(app: &mut App) {
    let current = app.current_entry();
    let keys = current.and_then(|(file, entry)| inspector::keys_of(app, &file, &entry));
    match keys {
        Some((section, names)) => {
            if let Some((name, _)) = names.first() {
                inspector::focus_editor(app, section, inspector::key_field(section, name));
            }
        }
        None => app.columns.to_fields = true,
    }
}

/// The form of the selected entry, which is that of the other tabs.
fn entry(app: &mut App, ui: &mut egui::Ui, list: &Listing, alone: bool) {
    let Some(sel) = app.here.selection.clone() else {
        return;
    };
    let reads = app.ws.as_ref().is_some_and(|ws| ws.is_reachable(&sel.file));
    let to = app.tab_of(&sel);
    let to = Some(to).filter(|to| reads && *to != Tab::Text);
    let place = ui.max_rect().shrink2(vec2(16.0, 0.0));
    let label = UiBuilder::new().accessibility_label("Entry");
    ui.scope_builder(label.max_rect(place), |ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(INSET);
        ui.add_space(INSET);
        let (mut go_back, mut go_there) = (false, false);
        if alone || to.is_some() {
            ui.horizontal(|ui| {
                if alone {
                    let found = list.find(&Chosen::File(sel.file.clone()));
                    let name = found.map_or("the file", |(_, row)| &row.name);
                    ui.scope(|ui| {
                        ui.set_max_width(ui.available_width() * 0.6);
                        go_back = back_button(ui, name).clicked();
                    });
                }
                if let Some(to) = to {
                    go_there = ui.button(format!("Show in {}", to.name())).clicked();
                }
            });
        }
        if !reads {
            let text = "Shell doesn't read this file, so this is not in the menu.";
            let text = RichText::new(text).color(palette(ui.visuals()).muted);
            ui.add(Label::new(text).wrap());
        }
        inspector::details(app, ui);
        if go_back {
            back(&mut app.here.files, Step::Entry);
            ui.ctx().request_repaint();
        }
        if let Some(to) = to.filter(|_| go_there) {
            app.set_tab(to);
            app.click_row(sel, false);
        }
    });
}
