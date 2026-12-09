//! The eframe app: owns the workspace, the open tabs and the UI state, and
//! runs one frame of input handling, external-change syncing and drawing.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, ViewportCommand};
use nss_eval::System;
use nss_model::ast::entry_at;
use nss_model::edit::{
    EditError, QuoteStyle, TextEdit, apply_edits, map_range, preferred_quote, string_literal_styled,
};
use nss_model::edit_entries::{
    Container, FileMove, allowed_in, delete_entry, insert_entry, move_entry, move_entry_between,
};
use nss_model::form::{
    FieldSpec, FieldState, Literal, field_edits, field_state, fields_for, preferred_choice_style,
    render_literal,
};
use nss_model::project::key_of;
use nss_model::templates::{NewEntry, entry_template, insertion_point};
use nss_model::{AstNode, Entry, Root};
use nss_preview::{
    Dragged, DropPlan, DropTarget, MenuTree, Placement as DropPlace, describe, plan_drop,
};
use nss_syntax::SyntaxKind;
use rowan::{Direction, TextRange, TextSize};

use crate::document::EditKind;
use crate::fonts::FontIndex;
use crate::highlight::Highlighter;
use crate::icons::IconCache;
use crate::preview_state::{FontsPending, PreviewState};
use crate::recent::{load_recent, push_recent};
use crate::ui;
use crate::watcher::{Watcher, watch_dirs};
use crate::workspace::{REFRESH_DELAY, Workspace};

/// The entry selected in the outline, problems list or text: the outline,
/// inspector and cursor all follow it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub file: PathBuf,
    pub range: TextRange,
}

/// Which docked panels are shown (View menu).
pub(crate) struct Panels {
    pub left: bool,
    pub right: bool,
    pub bottom: bool,
    pub preview: bool,
}

/// What the "unsaved changes" prompt is asked before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pending {
    /// Closing the window.
    Close,
    /// Opening another project folder.
    Open(PathBuf),
}

#[derive(Default)]
pub(crate) struct Dialogs {
    /// The "unsaved changes" prompt, and what runs after it.
    pub unsaved: Option<Pending>,
    /// The user chose to close; the next close request is let through.
    pub closing: bool,
    /// The conflict prompt's "View diff", while shown.
    pub diff: Option<DiffView>,
}

/// A unified diff of a document against its file on disk.
pub(crate) struct DiffView {
    pub path: PathBuf,
    /// The disk version it was made from (modification time, length).
    pub stamp: Option<(SystemTime, u64)>,
    pub text: String,
}

/// What the outline shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutlineMode {
    Project,
    File,
}

const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
const REDO_Y: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Y);
const REDO_SHIFT_Z: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);
const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const SAVE_ALL: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);

pub struct App {
    pub(crate) ws: Option<Workspace>,
    watcher: Option<Watcher>,
    /// The folders the current watcher watches (empty: none built yet).
    watched: BTreeSet<PathBuf>,
    pub(crate) tabs: Vec<PathBuf>,
    pub(crate) active: Option<PathBuf>,
    pub(crate) selection: Option<Selection>,
    /// A cursor move for a file's editor, applied when that editor is drawn.
    pub(crate) pending_cursor: Option<(PathBuf, usize)>,
    /// With `pending_cursor`: the other end of a text range to select (the caret stays at
    /// `pending_cursor`).
    pub(crate) pending_anchor: Option<(PathBuf, usize)>,
    /// The active editor's cursor as of the last frame, as a byte offset, while the editor
    /// has focus. This is what drives the cursor → selection sync.
    pub(crate) cursor: Option<(PathBuf, usize)>,
    /// The active editor's caret as of the last frame, focused or not. Only used to move the
    /// caret along with edits made elsewhere.
    pub(crate) caret: Option<(PathBuf, usize)>,
    /// The cursor position the selection was last derived from (or moved to).
    synced_cursor: Option<(PathBuf, usize)>,
    /// Where an edit outside the editor moved the active editor's caret (a byte offset in the
    /// new text): the editor puts it there without taking focus or scrolling.
    pub(crate) cursor_fix: Option<(PathBuf, usize)>,
    /// What the last `Typing` edit typed into: a document coalesces typing into one undo step
    /// only while the target stays the same.
    typing_target: Option<(PathBuf, egui::Id)>,
    /// The inspector form's drafts and chosen modes.
    pub(crate) inspector: ui::inspector::InspectorState,
    /// The selection the outline last revealed (opened parents, scrolled to).
    pub(crate) revealed: Option<Selection>,
    pub(crate) outline_mode: OutlineMode,
    pub(crate) dialogs: Dialogs,
    pub(crate) recent: Vec<PathBuf>,
    config_dir: Option<PathBuf>,
    pub(crate) highlighter: Highlighter,
    pub(crate) panels: Panels,
    /// The last error, shown in the status bar.
    pub(crate) status_error: Option<String>,
    /// The last failed save, shown in the status bar until a save succeeds.
    pub(crate) save_error: Option<String>,
    /// A passing remark in the status bar (e.g. which system item was clicked).
    pub(crate) status_note: Option<String>,
    pub(crate) preview: PreviewState,
    /// What the preview's evaluation asks about the machine.
    pub(crate) system: Box<dyn System>,
    /// `system` is the real machine: its font checks need the font index.
    real_system: bool,
    pub(crate) icons: IconCache,
    /// Overrides `settings.showdelay` for the preview's submenus (tests).
    pub(crate) show_delay: Option<Duration>,
    /// The last drop planned for the tooltip, for the hover target it was planned for.
    drop_cache: Option<DropCache>,
}

/// The machine the app evaluates against.
fn default_system() -> (Box<dyn System>, bool) {
    #[cfg(windows)]
    {
        (Box::new(crate::real_system::RealSystem), true)
    }
    #[cfg(not(windows))]
    {
        (Box::new(nss_eval::NoSystem), false)
    }
}

impl App {
    /// `config_dir` holds the recent list; `None` keeps no list.
    pub fn new(project: Option<PathBuf>, config_dir: Option<PathBuf>) -> App {
        let recent = config_dir.as_deref().map(load_recent).unwrap_or_default();
        let (system, real_system) = default_system();
        let mut app = App {
            ws: None,
            watcher: None,
            watched: BTreeSet::new(),
            tabs: Vec::new(),
            active: None,
            selection: None,
            pending_cursor: None,
            pending_anchor: None,
            cursor: None,
            caret: None,
            synced_cursor: None,
            cursor_fix: None,
            typing_target: None,
            inspector: ui::inspector::InspectorState::default(),
            revealed: None,
            outline_mode: OutlineMode::Project,
            dialogs: Dialogs::default(),
            recent,
            config_dir,
            highlighter: Highlighter::default(),
            panels: Panels {
                left: true,
                right: true,
                bottom: true,
                preview: true,
            },
            status_error: None,
            save_error: None,
            status_note: None,
            preview: PreviewState::new(None),
            system,
            real_system,
            icons: IconCache::default(),
            show_delay: None,
            drop_cache: None,
        };
        if let Some(root) = project {
            // A failure is already shown in the status bar.
            let _ = app.open_project(&root);
        }
        app
    }

    /// Opens `root` as the project, replacing the current one. While the
    /// current project has unsaved changes it first asks (Save all, Discard,
    /// Cancel) and opens after the answer; `Ok` then means the question is up.
    /// Errors also go to the status bar.
    pub fn open_project(&mut self, root: &Path) -> io::Result<()> {
        if self.dirty_count() > 0 {
            self.dialogs.unsaved = Some(Pending::Open(root.to_path_buf()));
            return Ok(());
        }
        self.open_project_now(root)
    }

    /// Opens `root`, dropping any unsaved changes of the current project.
    fn open_project_now(&mut self, root: &Path) -> io::Result<()> {
        let result = self.try_open_project(root);
        if let Err(e) = &result {
            self.status_error = Some(format!("Could not open {}: {e}", root.display()));
        }
        result
    }

    fn try_open_project(&mut self, root: &Path) -> io::Result<()> {
        let ws = Workspace::open(root)?;
        self.status_error = None;
        self.save_error = None;
        if let Some(dir) = &self.config_dir {
            match push_recent(dir, ws.root()) {
                Ok(list) => self.recent = list,
                Err(e) => self.status_error = Some(format!("Could not save the recent list: {e}")),
            }
        }
        let budget = self.preview.build_budget();
        self.preview = PreviewState::new(Some(ws.root()));
        self.preview.set_build_budget(budget);
        self.icons.clear();
        self.status_note = None;
        self.ws = Some(ws);
        self.watcher = None;
        self.watched.clear();
        self.tabs.clear();
        self.active = None;
        self.selection = None;
        self.pending_cursor = None;
        self.pending_anchor = None;
        self.cursor = None;
        self.caret = None;
        self.synced_cursor = None;
        self.cursor_fix = None;
        self.typing_target = None;
        self.inspector = ui::inspector::InspectorState::default();
        self.revealed = None;
        self.dialogs.diff = None;
        Ok(())
    }

    /// Opens a tab for a project file (or activates its tab).
    pub fn open_file(&mut self, path: &Path) {
        let Some(doc) = self.ws.as_ref().and_then(|ws| ws.doc(path)) else {
            return;
        };
        let path = doc.path().to_path_buf();
        if !self.tabs.contains(&path) {
            self.tabs.push(path.clone());
        }
        self.active = Some(path);
    }

    pub(crate) fn close_tab(&mut self, path: &Path) {
        let Some(i) = self.tabs.iter().position(|t| t == path) else {
            return;
        };
        self.tabs.remove(i);
        self.pending_cursor.take_if(|(file, _)| file == path);
        self.pending_anchor.take_if(|(file, _)| file == path);
        if self.active.as_deref() == Some(path) {
            self.active = self
                .tabs
                .get(i.min(self.tabs.len().saturating_sub(1)))
                .cloned();
        }
    }

    pub fn active(&self) -> Option<&Path> {
        self.active.as_deref()
    }

    pub fn workspace(&self) -> Option<&Workspace> {
        self.ws.as_ref()
    }

    pub fn workspace_mut(&mut self) -> Option<&mut Workspace> {
        self.ws.as_mut()
    }

    pub fn selection(&self) -> Option<&Selection> {
        self.selection.as_ref()
    }

    pub fn preview(&self) -> &PreviewState {
        &self.preview
    }

    /// Sets the overall time budget of preview builds; `None` is unlimited (tests, so a slow
    /// machine never changes what a build decides).
    pub fn set_build_budget(&mut self, budget: Option<Duration>) {
        self.preview.set_build_budget(budget);
        self.preview.invalidate();
    }

    /// Evaluates the preview against `system` from now on (tests use a fake).
    pub fn set_system(&mut self, system: Box<dyn System>) {
        self.system = system;
        self.real_system = false;
        self.preview.invalidate();
    }

    /// Makes the scenario named `name` current; false when there is none.
    pub fn set_scenario(&mut self, name: &str) -> bool {
        self.preview.select_scenario_named(name)
    }

    /// Overrides the project's `settings.showdelay` for opening submenus on hover.
    pub fn set_show_delay(&mut self, delay: Duration) {
        self.show_delay = Some(delay);
    }

    /// Builds the preview when the text (a refresh) or the scenario changed since the last
    /// build, or when it was built before the font index was ready. With the real system the
    /// font index is warmed on a background thread first; until it is ready the build is
    /// provisional (font checks answer false) and is redone once the scan finishes.
    fn update_preview(&mut self, ctx: &egui::Context) {
        if !self.panels.preview {
            return;
        }
        let Some(ws) = self.ws.as_ref() else { return };
        if self.real_system {
            let wake = ctx.clone();
            FontIndex::warm_in_background(move || wake.request_repaint());
        }
        let fonts_pending = self.real_system && FontIndex::ready().is_none();
        let fonts_arrived = self.preview.is_provisional() && !fonts_pending;
        if !self.preview.needs_rebuild(ws) && !fonts_arrived {
            return;
        }
        let refreshed = self.preview.built_for != ws.generation();
        if fonts_pending {
            self.preview
                .rebuild(ws, &FontsPending(self.system.as_ref()));
        } else {
            self.preview.rebuild(ws, self.system.as_ref());
        }
        self.preview.set_provisional(fonts_pending);
        if fonts_pending {
            self.preview.note_fonts_pending();
        } else if self.real_system && FontIndex::scan_failed() {
            self.preview
                .add_note("the font scan failed; font checks answer false".into());
        }
        if refreshed {
            // Edited SVGs and image files must not pile up as stale textures.
            self.icons.clear();
        }
        if let Some(theme) = &self.preview.theme {
            self.icons.set_image_colors(theme.image_colors);
        }
    }

    pub fn cursor_byte(&self) -> Option<usize> {
        match (&self.cursor, &self.active) {
            (Some((file, byte)), Some(active)) if file == active => Some(*byte),
            _ => None,
        }
    }

    /// Selects an entry (or any range, e.g. a problem's): opens its file and
    /// moves the cursor to the range's start (clamped to the text), scrolled
    /// into view.
    pub fn select(&mut self, sel: Selection) {
        let Some(file) = self
            .ws
            .as_ref()
            .and_then(|ws| ws.doc(&sel.file))
            .map(|d| d.path().to_path_buf())
        else {
            return;
        };
        self.open_file(&file);
        let byte = usize::from(sel.range.start());
        self.pending_cursor = Some((file.clone(), byte));
        self.pending_anchor = None;
        // The cursor arriving there must not re-derive the selection.
        self.synced_cursor = Some((file.clone(), byte));
        self.selection = Some(Selection { file, ..sel });
    }

    /// [`Self::select`], and the range is also selected in the text (the caret at its start),
    /// e.g. a value the inspector cannot edit.
    pub fn select_text(&mut self, sel: Selection) {
        let end = usize::from(sel.range.end());
        self.select(sel);
        if let Some((file, _)) = &self.pending_cursor {
            self.pending_anchor = Some((file.clone(), end));
        }
    }

    /// Text → selection: once the cursor has moved, the entry under it
    /// becomes the selection. Waits out a pending refresh, so the parse
    /// matches the text the cursor is in.
    fn sync_selection(&mut self) {
        let Some(ws) = self.ws.as_mut() else { return };
        if self.cursor == self.synced_cursor || ws.refresh_pending() {
            return;
        }
        let Some((file, byte)) = self.cursor.clone() else {
            return;
        };
        let Some(root) = ws.parsed(&file) else { return };
        let offset = TextSize::new(u32::try_from(byte).unwrap_or(u32::MAX));
        self.selection = entry_at(&root, offset).map(|e| Selection {
            file: file.clone(),
            range: e.syntax().text_range(),
        });
        self.synced_cursor = Some((file, byte));
    }

    /// The entry the selection starts at, in the live parse (not the refresh's).
    pub fn current_entry(&mut self) -> Option<(PathBuf, Entry)> {
        let sel = self.selection.clone()?;
        let doc = self.ws.as_mut()?.doc_mut(&sel.file)?;
        let entry = entry_at(&doc.parsed().root, sel.range.start())?;
        Some((sel.file, entry))
    }

    /// Selects the entry at `offset` in `file`'s live parse; clears the selection when none is.
    pub fn select_after_edit(&mut self, file: &Path, offset: TextSize) {
        let range = self
            .ws
            .as_mut()
            .and_then(|ws| ws.doc_mut(file))
            .and_then(|doc| entry_at(&doc.parsed().root, offset))
            .map(|e| e.syntax().text_range());
        match range {
            Some(range) => self.select(Selection {
                file: file.to_path_buf(),
                range,
            }),
            None => self.selection = None,
        }
    }

    /// The one way to edit a file from the UI: `plan` sees the document's current parse (never
    /// the refresh's, up to 150 ms old), its edits are applied as one undo step (`Typing` ones
    /// coalesce), and the selection follows its entry. No edits: nothing happens.
    pub fn edit_file(
        &mut self,
        file: &Path,
        kind: EditKind,
        plan: impl FnOnce(&Root) -> Vec<TextEdit>,
    ) -> Result<(), EditError> {
        let doc = self
            .ws
            .as_mut()
            .and_then(|ws| ws.doc_mut(file))
            .ok_or(EditError::UnknownFile)?;
        let edits = plan(&doc.parsed().root);
        self.apply_planned(file, &edits, kind, Instant::now())
    }

    /// The file an add goes to: the selection's, else the active tab's, else the root
    /// `shell.nss`.
    fn add_target_file(&self) -> Option<PathBuf> {
        self.selection
            .as_ref()
            .map(|s| s.file.clone())
            .or_else(|| self.active.clone())
            .or_else(|| self.ws.as_ref().map(|ws| ws.root().join("shell.nss")))
    }

    /// Adds a new entry of `kind` where the selection says (inside a selected menu, else right
    /// after the selected entry; see `insertion_point`) and selects it.
    pub fn add_entry(&mut self, kind: NewEntry) {
        self.add_entry_at(kind, Placement::Auto);
    }

    /// [`Self::add_entry`] with the place spelled out relative to the selected entry.
    pub fn add_entry_at(&mut self, kind: NewEntry, placement: Placement) {
        let Some(file) = self.add_target_file() else {
            return;
        };
        let at = self
            .selection
            .as_ref()
            .filter(|s| s.file == file)
            .map(|s| s.range.start());
        let mut inserted_at = None;
        let mut failed = None;
        let result = self.edit_file(&file, EditKind::Other, |root| {
            let (container, index) = placement_point(root, at, kind, placement);
            match insert_entry(&container, index, &entry_template(kind, root)) {
                Ok(edits) => {
                    inserted_at = edits.first().map(|e| {
                        // The entry starts after the newline and indentation the edit adds.
                        let lead = e.insert.len() - e.insert.trim_start().len();
                        e.range.start() + TextSize::new(u32::try_from(lead).unwrap_or(0))
                    });
                    edits
                }
                Err(e) => {
                    failed = Some(e);
                    Vec::new()
                }
            }
        });
        if let Some(e) = result.err().or(failed) {
            self.status_error = Some(format!("Could not add the entry: {e}"));
        } else if let Some(offset) = inserted_at {
            self.select_after_edit(&file, offset);
        }
    }

    /// Deletes the selected entry. The selection moves to its next sibling, else the previous
    /// one, else its parent, else nothing.
    pub fn delete_selected(&mut self) {
        let Some(sel) = self.selection.clone() else {
            return;
        };
        let mut deleted = false;
        let mut next = None;
        let result = self.edit_file(&sel.file, EditKind::Other, |root| {
            let Some(entry) = entry_at(root, sel.range.start()) else {
                return Vec::new();
            };
            let edits = delete_entry(&entry);
            // Decided on the live parse, found again in the new text through the edit.
            next = neighbour(&entry)
                .and_then(|n| map_range(n.syntax().text_range(), &edits))
                .map(|r| r.start());
            deleted = !edits.is_empty();
            edits
        });
        if let Err(e) = result {
            self.status_error = Some(format!("Could not delete the entry: {e}"));
        } else if deleted {
            match next {
                Some(offset) => self.select_after_edit(&sel.file, offset),
                None => self.selection = None,
            }
        }
    }

    /// Applies a move between two files as one undo step in each, the source first. Both halves
    /// are checked against their documents before either is applied, so a failure changes
    /// nothing (no half-applied move, no stray redo step).
    pub fn edit_two_files(
        &mut self,
        mv: FileMove,
        source: &Path,
        target: &Path,
    ) -> Result<(), EditError> {
        for (file, edits) in [(source, &mv.source), (target, &mv.target)] {
            let doc = self
                .ws
                .as_ref()
                .and_then(|ws| ws.doc(file))
                .ok_or(EditError::UnknownFile)?;
            apply_edits(doc.text(), edits)?;
        }
        let now = Instant::now();
        self.apply_planned(source, &mv.source, EditKind::Other, now)?;
        self.apply_planned(target, &mv.target, EditKind::Other, now)?;
        self.status_note = Some("moved between files: undo in each file".into());
        Ok(())
    }

    fn apply_planned(
        &mut self,
        file: &Path,
        edits: &[TextEdit],
        kind: EditKind,
        now: Instant,
    ) -> Result<(), EditError> {
        let ws = self.ws.as_mut().ok_or(EditError::UnknownFile)?;
        let doc = ws.doc_mut(file).ok_or(EditError::UnknownFile)?;
        if edits.is_empty() {
            return Ok(());
        }
        doc.apply_as(edits, kind, now)?;
        let path = doc.path().to_path_buf();
        ws.edited(now);
        // The caret moves with the text, so the cursor → selection sync never re-derives the
        // selection from where the caret's old offset now points.
        for slot in [
            &mut self.cursor,
            &mut self.caret,
            &mut self.synced_cursor,
            &mut self.pending_cursor,
            &mut self.pending_anchor,
        ] {
            if let Some((f, byte)) = slot
                && *f == path
            {
                *byte = map_offset(*byte, edits);
            }
        }
        if self.caret.as_ref().is_some_and(|(f, _)| *f == path) {
            self.cursor_fix = self.caret.clone();
        }
        let Some(sel) = self.selection.as_mut().filter(|s| s.file == path) else {
            return Ok(());
        };
        match map_range(sel.range, edits) {
            Some(range) => sel.range = range,
            None => {
                let first = edits
                    .iter()
                    .map(|e| e.range.start())
                    .min()
                    .unwrap_or_default();
                self.select_after_edit(&path, first);
            }
        }
        Ok(())
    }

    pub fn set_cursor_byte(&mut self, byte: usize) {
        if let Some(active) = &self.active {
            self.pending_cursor = Some((active.clone(), byte));
            self.pending_anchor = None;
        }
    }

    /// Call before a `Typing` edit of `file` typed into `target` (the text editor or one form
    /// field): typing into another target than the last one starts a new undo step.
    pub(crate) fn typing_into(&mut self, file: &Path, target: egui::Id) {
        let key = (file.to_path_buf(), target);
        if self.typing_target.as_ref() == Some(&key) {
            return;
        }
        if let Some(doc) = self.ws.as_mut().and_then(|ws| ws.doc_mut(file)) {
            doc.break_coalescing();
        }
        self.typing_target = Some(key);
    }

    pub(crate) fn save_active(&mut self) {
        let (Some(ws), Some(path)) = (self.ws.as_mut(), self.active.as_ref()) else {
            return;
        };
        self.save_error = ws
            .save(path)
            .err()
            .map(|e| format!("Could not save {}: {e}", path.display()));
    }

    /// Saves every dirty file; true when all of them were saved.
    pub(crate) fn save_all(&mut self) -> bool {
        let Some(ws) = self.ws.as_mut() else {
            return true;
        };
        let failed = ws.save_all();
        if failed.is_empty() {
            self.save_error = None;
            return true;
        }
        let list: Vec<String> = failed
            .iter()
            .map(|(p, e)| format!("{}: {e}", p.display()))
            .collect();
        self.save_error = Some(format!("Could not save {}", list.join("; ")));
        false
    }

    pub(crate) fn undo(&mut self, now: Instant) {
        self.history_step(now, |doc| doc.undo());
    }

    pub(crate) fn redo(&mut self, now: Instant) {
        self.history_step(now, |doc| doc.redo());
    }

    fn history_step(
        &mut self,
        now: Instant,
        step: impl FnOnce(&mut crate::document::Document) -> bool,
    ) {
        let (Some(ws), Some(path)) = (self.ws.as_mut(), self.active.as_ref()) else {
            return;
        };
        if ws.doc_mut(path).is_some_and(step) {
            ws.edited(now);
        }
    }

    pub(crate) fn dirty_count(&self) -> usize {
        self.ws.as_ref().map_or(0, |ws| ws.dirty_files().len())
    }

    /// Runs what the "unsaved changes" prompt was asked before.
    pub(crate) fn proceed(&mut self, ctx: &egui::Context, pending: Pending) {
        match pending {
            Pending::Close => {
                // Let the window close: the next close request is not cancelled.
                self.dialogs.closing = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            Pending::Open(root) => {
                // A failure is shown in the status bar.
                let _ = self.open_project_now(&root);
            }
        }
    }

    /// The whole UI, one frame.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        // Before any TextEdit is drawn, so egui's own undo never sees these keys.
        self.handle_shortcuts(&ctx, now);
        self.sync_external(&ctx, now);
        self.handle_close_request(&ctx);
        self.sync_selection();
        self.update_preview(&ctx);
        self.preview.sync_selection(self.selection.as_ref());

        ui::menu_bar::show(self, ui);
        ui::status::show(self, ui);
        if self.panels.bottom {
            egui::Panel::bottom("problems_panel")
                .resizable(true)
                .show(ui, |ui| ui::problems::show(self, ui));
        }
        if self.panels.left {
            egui::Panel::left("project_panel")
                .resizable(true)
                .default_size(240.0)
                .show(ui, |ui| {
                    ui::file_tree::show(self, ui);
                    ui.separator();
                    ui::outline::show(self, ui);
                });
        }
        if self.panels.right {
            egui::Panel::right("inspector_panel")
                .resizable(true)
                .default_size(340.0)
                .show(ui, |ui| ui::inspector::show(self, ui));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            if self.panels.preview && self.ws.is_some() {
                egui::Panel::top("preview_panel")
                    .resizable(true)
                    .default_size(380.0)
                    .min_size(120.0)
                    .show(ui, |ui| ui::preview::show(self, ui));
            }
            ui::tabs::show(self, ui);
            ui::editor::show(self, ui, now);
        });
        // One modal at a time; a queued conflict waits for the unsaved prompt.
        if self.dialogs.unsaved.is_some() {
            ui::unsaved_prompt(self, &ctx);
        } else {
            ui::conflict::show(self, &ctx);
        }

        if self.ws.as_ref().is_some_and(Workspace::refresh_pending) {
            ctx.request_repaint_after(REFRESH_DELAY);
        }
    }

    /// Whether the unsaved-changes or the conflict prompt is up.
    fn modal_open(&self) -> bool {
        self.dialogs.unsaved.is_some()
            || self
                .ws
                .as_ref()
                .is_some_and(|ws| !ws.conflicts().is_empty())
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context, now: Instant) {
        // Most specific first: `consume_shortcut` ignores extra Shift.
        let (redo, undo, save_all, save) = ctx.input_mut(|i| {
            let redo = i.consume_shortcut(&REDO_SHIFT_Z) | i.consume_shortcut(&REDO_Y);
            let undo = i.consume_shortcut(&UNDO);
            let save_all = i.consume_shortcut(&SAVE_ALL);
            let save = i.consume_shortcut(&SAVE);
            (redo, undo, save_all, save)
        });
        // Behind a modal prompt the keys are swallowed: the document must not
        // change, or be saved, while the prompt asks about it.
        if self.modal_open() {
            return;
        }
        // Del deletes the entry only when no widget is taking keyboard input (the text editor and
        // the form's text fields keep it as a text delete).
        let delete = !ctx.egui_wants_keyboard_input()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete));
        if delete {
            self.delete_selected();
        }
        if undo {
            self.undo(now);
        }
        if redo {
            self.redo(now);
        }
        if save_all {
            self.save_all();
        }
        if save {
            self.save_active();
        }
    }

    /// Applies file-system events and the debounced refresh, keeps the watcher
    /// covering every project folder, and drops tabs of files that left.
    fn sync_external(&mut self, ctx: &egui::Context, now: Instant) {
        let Some(ws) = self.ws.as_mut() else {
            return;
        };
        let mut changed = self.watched.is_empty();
        if let Some(w) = &self.watcher {
            for c in w.poll() {
                ws.handle_fs_change(c);
                changed = true;
            }
        }
        if ws.tick(now) {
            changed = true;
            // The text may have changed under a cursor that didn't move
            // (undo, reload, forward delete): derive the selection again.
            self.synced_cursor = None;
        }
        if changed {
            let dirs = watch_dirs(ws);
            if dirs != self.watched {
                let wake = ctx.clone();
                match Watcher::new(&dirs, move || wake.request_repaint()) {
                    Ok(w) => self.watcher = Some(w),
                    Err(e) => {
                        self.watcher = None;
                        self.status_error = Some(format!("Could not watch for changes: {e}"));
                    }
                }
                self.watched = dirs;
            }
        }
        self.tabs.retain(|t| ws.doc(t).is_some());
        if let Some(active) = &self.active
            && !self.tabs.contains(active)
        {
            self.active = self.tabs.last().cloned();
        }
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.dialogs.closing {
            return;
        }
        if self.dirty_count() > 0 {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.dialogs.unsaved = Some(Pending::Close);
        }
    }
}

/// What the outline and the preview carry while an entry is dragged.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DragPayload {
    pub dragged: Dragged,
    /// Picked up in the preview: its source comes from the preview's tree.
    pub from_preview: bool,
}

/// What dropping here would do, for the drag tooltip.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DropHint {
    pub text: String,
    pub refused: bool,
}

const FILE_CHANGED: &str = "The file changed; try again";

/// A plan and its description, for one hover target, workspace generation and preview build.
struct DropCache {
    key: (DragPayload, DropTarget, u64, u64),
    plan: DropPlan,
    text: String,
}

impl App {
    /// Whether a drop of `payload` on `target` reads the preview's tree.
    fn drop_uses_preview(payload: &DragPayload, target: &DropTarget) -> bool {
        payload.from_preview || matches!(target, DropTarget::Preview { .. })
    }

    /// The files a drop reads or edits: the dragged entry's (or a system item's last rule's),
    /// an outline target's, and every file the plan touches.
    fn drop_files(
        payload: &DragPayload,
        target: &DropTarget,
        plan: Option<&DropPlan>,
    ) -> Vec<PathBuf> {
        let mut files = Vec::new();
        match &payload.dragged {
            Dragged::Entry(src) => files.push(src.file.clone()),
            Dragged::System { modified_by, .. } => {
                files.extend(modified_by.last().map(|r| r.file.clone()));
            }
        }
        if let DropTarget::Source { file, .. } = target {
            files.push(file.clone());
        }
        match plan {
            Some(DropPlan::Move { from, file, .. }) => {
                files.push(from.file.clone());
                files.push(file.clone());
            }
            Some(
                DropPlan::SetPlacement { entry: src, .. } | DropPlan::EditRule { rule: src, .. },
            ) => files.push(src.file.clone()),
            Some(DropPlan::NewModify { file, .. }) => files.push(file.clone()),
            Some(DropPlan::Refused(_)) | None => {}
        }
        files
    }

    /// Whether every file of the drop is still what its rows describe (see `row_is_current`);
    /// for a drop that reads the preview, also not shown from a last good version.
    fn drop_is_current(
        &self,
        payload: &DragPayload,
        target: &DropTarget,
        plan: Option<&DropPlan>,
    ) -> bool {
        let Some(ws) = self.ws.as_ref() else {
            return false;
        };
        let preview = Self::drop_uses_preview(payload, target);
        let stale: Vec<_> = ws.stale_files().iter().map(|f| key_of(f)).collect();
        Self::drop_files(payload, target, plan)
            .iter()
            .all(|f| self.row_is_current(f, preview) && !(preview && stale.contains(&key_of(f))))
    }

    /// The plan for dropping `payload` on `target` and its description, planned on the project
    /// (whose offsets equal the live text, as the drop is current) and the current tree; `None`
    /// when a file changed. Cached per target, generation and preview build.
    fn current_drop_plan(
        &mut self,
        payload: &DragPayload,
        target: &DropTarget,
    ) -> Option<(DropPlan, String)> {
        if !self.drop_is_current(payload, target, None) {
            return None;
        }
        let ws = self.ws.as_ref()?;
        let key = (
            payload.clone(),
            target.clone(),
            ws.generation(),
            self.preview.rebuild_count(),
        );
        let (plan, text) = match self.drop_cache.as_ref().filter(|c| c.key == key) {
            Some(c) => (c.plan.clone(), c.text.clone()),
            None => {
                let empty = MenuTree::default();
                // Away from the preview the tree only names entries: only when its offsets are
                // the project's.
                let tree = match &self.preview.tree {
                    Some(t)
                        if self.preview.built_for == ws.generation()
                            && (Self::drop_uses_preview(payload, target)
                                || ws.stale_files().is_empty()) =>
                    {
                        t
                    }
                    _ => &empty,
                };
                let plan = plan_drop(ws.project(), tree, &payload.dragged, target);
                let text = describe(ws.project(), tree, &plan);
                self.drop_cache = Some(DropCache {
                    key,
                    plan: plan.clone(),
                    text: text.clone(),
                });
                (plan, text)
            }
        };
        self.drop_is_current(payload, target, Some(&plan))
            .then_some((plan, text))
    }

    /// What dropping `payload` on `target` would do, for the tooltip.
    pub(crate) fn drop_hint(&mut self, payload: &DragPayload, target: &DropTarget) -> DropHint {
        match self.current_drop_plan(payload, target) {
            Some((plan, text)) => DropHint {
                refused: matches!(plan, DropPlan::Refused(_)),
                text,
            },
            None => DropHint {
                text: FILE_CHANGED.into(),
                refused: true,
            },
        }
    }

    /// Drops `payload` on `target`: planned again on the current text (never a plan from an
    /// earlier frame), applied as minimal edits (one undo step per file), and the moved or
    /// edited entry selected. A refused drop, or one whose files changed, edits nothing.
    pub(crate) fn apply_drop(&mut self, payload: &DragPayload, target: &DropTarget) {
        self.drop_cache = None;
        let Some((plan, _)) = self.current_drop_plan(payload, target) else {
            self.status_note = Some(FILE_CHANGED.into());
            return;
        };
        self.drop_cache = None;
        match self.apply_drop_plan(plan) {
            Ok(Some((file, at))) => self.select_after_edit(&file, at),
            Ok(None) => {}
            Err(e) => self.status_error = Some(format!("Could not drop the entry: {e}")),
        }
    }

    /// Applies `plan`; where the entry to select starts afterwards.
    fn apply_drop_plan(
        &mut self,
        plan: DropPlan,
    ) -> Result<Option<(PathBuf, TextSize)>, EditError> {
        match plan {
            DropPlan::Move {
                from,
                file,
                menu_start,
                index,
                ..
            } if key_of(&from.file) == key_of(&file) => {
                let mut failed = None;
                let mut moved = None;
                self.edit_file(&file, EditKind::Other, |root| {
                    let planned = entry_starting(root, from.range.start())
                        .zip(container_in(root, menu_start))
                        .map_or(Ok(Vec::new()), |(e, c)| move_entry(&e, &c, index));
                    match planned {
                        Ok(edits) => {
                            moved = inserted_entry_start(&edits);
                            edits
                        }
                        Err(e) => {
                            failed = Some(e);
                            Vec::new()
                        }
                    }
                })?;
                failed.map_or(Ok(moved.map(|at| (file, at))), Err)
            }
            DropPlan::Move {
                from,
                file,
                menu_start,
                index,
                ..
            } => {
                let ws = self.ws.as_mut().ok_or(EditError::UnknownFile)?;
                let mut root_of = |f: &Path| {
                    ws.doc_mut(f)
                        .map(|d| d.parsed().root.clone())
                        .ok_or(EditError::UnknownFile)
                };
                let (source, target) = (root_of(&from.file)?, root_of(&file)?);
                let (Some(e), Some(c)) = (
                    entry_starting(&source, from.range.start()),
                    container_in(&target, menu_start),
                ) else {
                    return Ok(None);
                };
                let mv = move_entry_between(&e, &c, index)?;
                if mv.target.is_empty() {
                    return Ok(None);
                }
                let moved = inserted_entry_start(&mv.target);
                self.edit_two_files(mv, &from.file, &file)?;
                Ok(moved.map(|at| (file, at)))
            }
            DropPlan::SetPlacement {
                entry: src,
                menu,
                pos,
            }
            | DropPlan::EditRule {
                rule: src,
                menu,
                pos,
            } => {
                let start = src.range.start();
                self.edit_file(&src.file, EditKind::Other, |root| {
                    placement_edits(root, start, &menu, &pos)
                })?;
                // The edits are inside the entry: it still starts there.
                Ok(Some((src.file, start)))
            }
            DropPlan::NewModify {
                file,
                find,
                menu,
                pos,
            } => {
                let mut failed = None;
                let mut added = None;
                self.edit_file(&file, EditKind::Other, |root| {
                    let rule = new_modify_text(root, &find, &menu, &pos);
                    let end = root.entries().count();
                    match insert_entry(&Container::Root(root.clone()), end, &rule) {
                        Ok(edits) => {
                            added = inserted_entry_start(&edits);
                            edits
                        }
                        Err(e) => {
                            failed = Some(e);
                            Vec::new()
                        }
                    }
                })?;
                failed.map_or(Ok(added.map(|at| (file, at))), Err)
            }
            DropPlan::Refused(_) => Ok(None),
        }
    }
}

/// The entry starting exactly at `start`.
fn entry_starting(root: &Root, start: TextSize) -> Option<Entry> {
    entry_at(root, start).filter(|e| e.syntax().text_range().start() == start)
}

/// The root (`menu_start` `None`) or the menu starting at `menu_start`.
fn container_in(root: &Root, menu_start: Option<TextSize>) -> Option<Container> {
    match menu_start {
        None => Some(Container::Root(root.clone())),
        Some(s) => match entry_starting(root, s)? {
            Entry::Menu(m) => Some(Container::Menu(m)),
            _ => None,
        },
    }
}

/// Where the entry that `edits` insert (the edit with text) starts once they are applied: the
/// first entry of the inserted text, shifted by the edits before it.
fn inserted_entry_start(edits: &[TextEdit]) -> Option<TextSize> {
    let ins = edits.iter().find(|e| !e.insert.is_empty())?;
    let lead = Root::parse(&ins.insert)
        .0
        .entries()
        .next()?
        .syntax()
        .text_range()
        .start();
    let len = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
    let shift: i64 = edits
        .iter()
        .filter(|e| !std::ptr::eq(*e, ins) && e.range.end() <= ins.range.start())
        .map(|e| len(e.insert.len()) - i64::from(u32::from(e.range.len())))
        .sum();
    let at = i64::from(u32::from(ins.range.start())) + shift + i64::from(u32::from(lead));
    u32::try_from(at).ok().map(TextSize::new)
}

/// The form field `name` of an entry kind.
fn field(entry_kind: &str, name: &str) -> Option<&'static FieldSpec> {
    fields_for(entry_kind).into_iter().find(|f| f.name == name)
}

/// `pos=` text as a literal: a decimal integer is a number; anything else a choice, written as
/// `entry`'s current choice is, else as the file mostly writes `pos`.
fn pos_literal(root: &Root, entry: Option<&Entry>, spec: &FieldSpec, text: &str) -> Literal {
    if !text.is_empty()
        && text.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = text.parse::<u32>()
    {
        return Literal::Number(f64::from(n));
    }
    let style = match entry.map(|e| field_state(e, spec)) {
        Some(FieldState::Literal(Literal::Choice(_, style))) => style,
        _ => preferred_choice_style(root, "pos"),
    };
    Literal::Choice(text.to_string(), style)
}

/// The edits that make `entry`'s `name` (`menu` or `pos`) follow `place`.
fn placement_field(root: &Root, entry: &Entry, name: &str, place: &DropPlace) -> Vec<TextEdit> {
    let Some(spec) = field(entry.kind_name(), name) else {
        return Vec::new();
    };
    let new = match place {
        DropPlace::Keep => return Vec::new(),
        DropPlace::Remove => FieldState::Unset,
        DropPlace::Set(s) if name == "pos" => {
            FieldState::Literal(pos_literal(root, Some(entry), spec, s))
        }
        DropPlace::Set(s) => FieldState::Literal(Literal::Text(s.clone())),
    };
    field_edits(root, entry, spec, &new)
}

/// `menu=` and `pos=` of the entry starting at `start`, as one list of edits (one undo step).
/// Both are planned on `root`; where they would overlap (e.g. removing a `menu=` that is the
/// only property while adding `pos=`), `pos=` is planned on the text with `menu=` changed and
/// the two become one edit spanning both.
fn placement_edits(
    root: &Root,
    start: TextSize,
    menu: &DropPlace,
    pos: &DropPlace,
) -> Vec<TextEdit> {
    let Some(entry) = entry_starting(root, start) else {
        return Vec::new();
    };
    let menu_edits = placement_field(root, &entry, "menu", menu);
    let both: Vec<TextEdit> = menu_edits
        .iter()
        .cloned()
        .chain(placement_field(root, &entry, "pos", pos))
        .collect();
    let text = root.syntax().text().to_string();
    if apply_edits(&text, &both).is_ok() {
        return both;
    }
    let Ok(step) = apply_edits(&text, &menu_edits) else {
        return Vec::new();
    };
    let next = Root::parse(&step).0;
    let Some(entry) = entry_starting(&next, start) else {
        return Vec::new();
    };
    apply_edits(&step, &placement_field(&next, &entry, "pos", pos))
        .ok()
        .and_then(|done| diff_edit(&text, &done))
        .into_iter()
        .collect()
}

/// One edit turning `old` into `new`: the span between their common prefix and suffix.
fn diff_edit(old: &str, new: &str) -> Option<TextEdit> {
    if old == new {
        return None;
    }
    let mut prefix = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(prefix) || !new.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let room = old.len().min(new.len()) - prefix;
    let mut suffix = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    let size = |n: usize| TextSize::new(u32::try_from(n).unwrap_or(u32::MAX));
    Some(TextEdit {
        range: TextRange::new(size(prefix), size(old.len() - suffix)),
        insert: new[prefix..new.len() - suffix].to_string(),
    })
}

/// `modify(find=… menu=… pos=…)` for a new rule, without the parts it keeps or removes. Strings
/// take the file's usual quote for the property, unless that needs escapes to hold the text.
fn new_modify_text(root: &Root, find: &str, menu: &DropPlace, pos: &DropPlace) -> String {
    let quoted = |text: &str, prop: &str| {
        let quote = match preferred_quote(root, prop) {
            QuoteStyle::Double if text.contains(['"', '\\']) => QuoteStyle::Single,
            q => q,
        };
        string_literal_styled(text, quote)
    };
    let mut parts = vec![format!("find={}", quoted(find, "find"))];
    if let DropPlace::Set(m) = menu {
        parts.push(format!("menu={}", quoted(m, "menu")));
    }
    if let (DropPlace::Set(p), Some(spec)) = (pos, field("modify", "pos")) {
        let lit = pos_literal(root, None, spec, p);
        parts.push(format!("pos={}", render_literal(root, spec, &lit, None)));
    }
    format!("modify({})", parts.join(" "))
}

/// Where a new entry goes relative to the selected entry (`at` is its start).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// Inside a selected menu, else after the selection.
    Auto,
    /// Right after the entry, in its container.
    After,
    /// At the end of the entry's body (a menu).
    Inside,
}

/// The container and index for a new entry of `kind` under `placement`; where the placement
/// does not fit, the way `Auto` would do it.
fn placement_point(
    root: &Root,
    at: Option<TextSize>,
    kind: NewEntry,
    placement: Placement,
) -> (Container, usize) {
    let entry = at.and_then(|o| entry_at(root, o));
    let name = kind.kind_name();
    let fitted = match (placement, entry) {
        (Placement::Inside, Some(Entry::Menu(m))) => {
            let c = Container::Menu(m.clone());
            allowed_in(name, &c).then(|| (c, m.body().len()))
        }
        (Placement::After, Some(e)) => {
            let parent = e.syntax().parent();
            let own = match parent.as_ref().map(|p| p.kind()) {
                Some(SyntaxKind::ROOT) => Some((
                    Container::Root(root.clone()),
                    root.entries().collect::<Vec<_>>(),
                )),
                Some(SyntaxKind::MENU_BODY) => parent
                    .and_then(|p| p.parent())
                    .and_then(Entry::cast)
                    .and_then(|m| match m {
                        Entry::Menu(m) => {
                            let body = m.body();
                            Some((Container::Menu(m), body))
                        }
                        _ => None,
                    }),
                _ => None,
            };
            own.filter(|(c, _)| allowed_in(name, c))
                .and_then(|(c, all)| {
                    let i = all
                        .iter()
                        .position(|x| x.syntax().text_range() == e.syntax().text_range())?;
                    Some((c, i + 1))
                })
        }
        _ => None,
    };
    fitted.unwrap_or_else(|| insertion_point(root, at, kind))
}

/// The entry to select once `entry` is gone: next sibling, else previous, else parent.
fn neighbour(entry: &Entry) -> Option<Entry> {
    let node = entry.syntax();
    node.siblings(Direction::Next)
        .skip(1)
        .find_map(Entry::cast)
        .or_else(|| node.siblings(Direction::Prev).skip(1).find_map(Entry::cast))
        .or_else(|| node.ancestors().skip(1).find_map(Entry::cast))
}

/// Where the byte offset `byte` lands after `edits`; inside a replaced range, at the start of
/// the first edit.
fn map_offset(byte: usize, edits: &[TextEdit]) -> usize {
    let at = TextSize::new(u32::try_from(byte).unwrap_or(u32::MAX));
    map_range(TextRange::empty(at), edits)
        .map(|r| r.start())
        .or_else(|| edits.iter().map(|e| e.range.start()).min())
        .map_or(byte, usize::from)
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.show(ui)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(s: &str) -> DropPlace {
        DropPlace::Set(s.into())
    }

    /// `placement_edits` on the first entry of `text`, applied.
    fn placed(text: &str, menu: &DropPlace, pos: &DropPlace) -> String {
        let root = Root::parse(text).0;
        let start = root.entries().next().unwrap().syntax().text_range().start();
        apply_edits(text, &placement_edits(&root, start, menu, pos)).unwrap()
    }

    #[test]
    fn placement_sets_both_in_one_list() {
        assert_eq!(
            placed("item(title='a')", &set("Develop/git"), &set("2")),
            "item(title='a' menu='Develop/git' pos=2)"
        );
        // An existing choice keeps its style; a number replaces it.
        assert_eq!(
            placed(
                "item(pos=\"top\" menu=\"x\")",
                &DropPlace::Keep,
                &set("bottom")
            ),
            "item(pos=\"bottom\" menu=\"x\")"
        );
        assert_eq!(
            placed("item(pos=pos.top)", &DropPlace::Keep, &set("bottom")),
            "item(pos=pos.bottom)"
        );
    }

    #[test]
    fn overlapping_menu_and_pos_become_one_edit() {
        // Removing the only property drops its `( … )`, where `pos=` would be added.
        let text = "item(menu='x')\n";
        let root = Root::parse(text).0;
        let edits = placement_edits(&root, TextSize::new(0), &DropPlace::Remove, &set("top"));
        assert_eq!(edits.len(), 1, "{edits:?}");
        assert_eq!(apply_edits(text, &edits).unwrap(), "item(pos=top)\n");
    }

    #[test]
    fn new_rule_text() {
        let root = Root::parse("modify(find=\"a\" menu=\"b\" pos=\"top\")\n").0;
        assert_eq!(
            new_modify_text(&root, "\"send to\"", &set("More"), &set("1")),
            "modify(find='\"send to\"' menu=\"More\" pos=1)"
        );
        assert_eq!(
            new_modify_text(&root, "\"x\"", &DropPlace::Remove, &set("bottom")),
            "modify(find='\"x\"' pos=\"bottom\")"
        );
        let root = Root::parse("").0;
        assert_eq!(
            new_modify_text(&root, "\"x\"", &set("M"), &DropPlace::Keep),
            "modify(find='\"x\"' menu='M')"
        );
    }

    #[test]
    fn diff_edit_is_minimal() {
        let e = diff_edit("abcXdef", "abcYYdef").unwrap();
        assert_eq!(u32::from(e.range.start()), 3);
        assert_eq!(u32::from(e.range.end()), 4);
        assert_eq!(e.insert, "YY");
        assert_eq!(diff_edit("same", "same"), None);
        // Never splits a character.
        let e = diff_edit("aé", "aè").unwrap();
        assert_eq!(apply_edits("aé", &[e]).unwrap(), "aè");
    }
}
