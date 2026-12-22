//! The eframe app: owns the workspace, the open tabs and the UI state, and
//! runs one frame of input handling, external-change syncing and drawing.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{self, Event, InputState, Key, KeyboardShortcut, Modifiers, ViewportCommand};
use nss_eval::System;
use nss_model::edit::{EditError, TextEdit, apply_edits, diff_edit, map_range};
use nss_model::edit_entries::{Container, FileMove, allowed_in, delete_entry, insert_entry};
use nss_model::imports::{import_lines, set_import_enabled};
use nss_model::locate::{container_holding, entry_at};
use nss_model::templates::{NewEntry, entry_template, insertion_point};
use nss_model::{Entry, Root};
use rowan::{Direction, TextRange, TextSize};

use crate::config::{
    Backdrop, IndentSetting, PreviewPos, Settings, load_recent, push_recent, read_settings,
    save_settings,
};
use crate::document::{EditKind, History};
use crate::fonts::{FontIndex, ShellFont, set_shell_font};
use crate::highlight::Highlighter;
use crate::icons::IconCache;
use crate::install::{Elevate, Install, RealElevate, active_project};
use crate::preview_cache::FontsPending;
use crate::preview_state::PreviewState;
use crate::projects::{same_folder, window_title};
use crate::recovery::{self, Recovery};
use crate::ui;
use crate::ui::gutter::GutterCache;
use crate::watcher::{WatchDirs, Watcher};
use crate::workspace::{REFRESH_DELAY, RETRY_DELAY, Workspace};

/// The entry selected in the outline, problems list or text: the outline,
/// inspector and cursor all follow it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub file: PathBuf,
    pub range: TextRange,
}

/// The project panel's width at first; its header row needs it.
const LEFT_WIDTH: f32 = 240.0;
/// The largest share of the window's width each side panel takes.
const MAX_LEFT_SHARE: f32 = 0.3;
const MAX_RIGHT_SHARE: f32 = 0.4;

/// What the side panels leave for the preview and the editor.
const MIN_CENTER: f32 = 340.0;
/// In a narrower window the project panel and the inspector share one column, the inspector
/// below: beside each other they would leave too little for the preview and the code.
const SPLIT_WIDTH: f32 = 960.0;
/// That column's width, at first and at least.
const COLUMN_WIDTH: f32 = 280.0;
const MIN_COLUMN_WIDTH: f32 = 240.0;
/// What the problems panel leaves of the height for everything above it.
const MIN_MAIN_HEIGHT: f32 = 300.0;

/// The preview's smallest size along the split, its size at first, and what the editor keeps.
const MIN_PREVIEW_WIDTH: f32 = 240.0;
const MIN_PREVIEW_HEIGHT: f32 = 120.0;
const PREVIEW_WIDTH: f32 = 420.0;
const PREVIEW_HEIGHT: f32 = 380.0;
const MIN_EDITOR: f32 = 240.0;

/// How long after a folder could not be watched it is tried again.
const WATCH_RETRY: Duration = Duration::from_secs(3);

/// Which docked panels are shown (View menu).
pub(crate) struct Panels {
    pub left: bool,
    pub right: bool,
    pub bottom: bool,
    pub preview: bool,
    pub preview_pos: PreviewPos,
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
    /// The Apply dialog, while shown (and while its Apply runs).
    pub apply: Option<ui::apply::ApplyDialog>,
    /// The Switch back list, while shown.
    pub switch_back: Option<ui::switch_back::SwitchBack>,
    /// The Reload Shell prompt is shown.
    pub reload: bool,
    /// The Install folder dialog, while shown.
    pub install_folder: Option<ui::install_folder::InstallFolder>,
    /// Unsaved changes an earlier session left behind, and the file they are in, while offered.
    pub recover: Option<(PathBuf, crate::recovery::Kept)>,
}

/// Finds the Shell install for the given settings.
pub(crate) type Detector = Box<dyn Fn(&Settings) -> Option<Install>>;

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

/// A save that failed.
pub(crate) struct SaveError {
    file: PathBuf,
    /// The document's version then: once the text changed and nothing is unsaved (undone,
    /// reloaded), there is nothing left to save.
    version: Option<u64>,
    /// `imports\develop.nss: Access is denied.`
    why: String,
}

const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
const REDO_Y: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Y);
const REDO_SHIFT_Z: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);
const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const SAVE_ALL: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
const FORMAT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::SHIFT.plus(Modifiers::ALT), Key::F);

pub struct App {
    pub(crate) ws: Option<Workspace>,
    watcher: Option<Watcher>,
    /// The folders the current watcher watches, and the workspace's `file_set` they are for;
    /// `None`: none built yet.
    watched: Option<(WatchDirs, u64)>,
    /// When to try again after a folder could not be watched.
    watch_retry: Option<Instant>,
    pub(crate) tabs: Vec<PathBuf>,
    pub(crate) active: Option<PathBuf>,
    pub(crate) selection: Option<Selection>,
    /// A cursor move for a file's editor, applied when that editor is drawn.
    pub(crate) pending_cursor: Option<(PathBuf, usize)>,
    /// With `pending_cursor`: the other end of a text range to select (the caret stays at
    /// `pending_cursor`).
    pub(crate) pending_anchor: Option<(PathBuf, usize)>,
    /// With `pending_cursor`: the editor also takes keyboard focus ("Edit in text"). A row click
    /// only moves the caret, so Del still deletes the selected entry.
    pub(crate) pending_focus: bool,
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
    /// The section (`theme` or `settings`) whose form the inspector shows while no entry is
    /// selected: its outline group or View menu entry was chosen.
    pub(crate) key_form: Option<&'static str>,
    /// The inspector showed a theme or settings form last frame (it needs the preview's build
    /// for its sources, even with the preview hidden).
    pub(crate) key_form_shown: bool,
    /// Where new keys of a section go, when the user chose another file than the default; kept
    /// for the project's session.
    pub(crate) key_targets: HashMap<&'static str, PathBuf>,
    /// The selection the outline last revealed (opened parents, scrolled to).
    pub(crate) revealed: Option<Selection>,
    pub(crate) outline_mode: OutlineMode,
    pub(crate) dialogs: Dialogs,
    pub(crate) recent: Vec<PathBuf>,
    pub(crate) config_dir: Option<PathBuf>,
    /// The Shell install, detected by the caller (`with_install`); `new` never reads the registry.
    pub(crate) install: Option<Install>,
    /// `%LOCALAPPDATA%\nss-editor` (`with_data_dir`): link history, relink plans, backups.
    /// `new` sets none, and Apply then refuses rather than guess.
    pub(crate) data_dir: Option<PathBuf>,
    /// The copy of the unsaved texts for after a crash (`with_data_dir`).
    pub(crate) recovery: Option<Recovery>,
    /// Runs relink plans as administrator (`with_elevator`; tests pass a fake).
    pub(crate) elevator: Arc<dyn Elevate>,
    /// Finds the install for the given settings (`with_detector`; `new` finds none, so it
    /// never reads the registry). Used when the user changes the Install folder setting.
    pub(crate) detector: Detector,
    /// Finds the install the elevated helper applies to (`with_helper_detector`; `new` finds
    /// none, so nothing is offered that runs as administrator).
    helper_detector: Box<dyn Fn() -> Option<Install>>,
    /// The main window's raw handle (HWND), the owner of the UAC prompt; None in tests.
    pub(crate) owner_window: Option<isize>,
    pub(crate) highlighter: Highlighter,
    pub(crate) gutter: GutterCache,
    pub(crate) panels: Panels,
    preview_rect: Option<egui::Rect>,
    /// The preview is above the editor because the window is too narrow for the chosen side.
    pub(crate) preview_stacked: bool,
    /// The last error, shown in the status bar until something succeeds (see `succeeded`) or the
    /// user dismisses it.
    pub(crate) status_error: Option<String>,
    /// The files whose last save failed, shown in the status bar until each is saved.
    save_errors: Vec<SaveError>,
    /// Why files are not watched for changes, shown in the status bar while they aren't.
    pub(crate) watch_error: Option<String>,
    /// A passing remark in the status bar (e.g. which system item was clicked).
    pub(crate) status_note: Option<String>,
    /// What the last format said (refused, or what Format all changed and skipped); its own
    /// field, so a format that has nothing to say never clears another note.
    pub(crate) format_note: Option<String>,
    /// The title last sent to the window (it is sent only when it changes).
    sent_title: String,
    /// The text colours are set (once, on the first frame).
    styled: bool,
    /// Shell loads the open project (see `refresh_active`).
    root_is_active: bool,
    /// The install is the one the elevated helper finds (see `install_is_detected`).
    install_detected: bool,
    /// The Project menu was open last frame (it refreshes the install's state as it opens).
    pub(crate) project_menu_open: bool,
    pub(crate) preview: PreviewState,
    /// What the preview's evaluation asks about the machine.
    pub(crate) system: Box<dyn System>,
    /// `system` is the real machine: its font checks need the font index.
    real_system: bool,
    pub(crate) icons: IconCache,
    /// Overrides `settings.showdelay` for the preview's submenus (tests).
    pub(crate) show_delay: Option<Duration>,
    /// The last drop planned for the tooltip, for the hover target it was planned for.
    pub(crate) drop_cache: Option<crate::drop::DropCache>,
    /// `shell.log` lines for the problems list, and the Reload prompt's session state.
    pub(crate) shell_log: ui::reload::ShellLog,
    /// Shell's own glyph font, from the install's `shell.dll` (read when the install is set).
    pub(crate) shell_font: Option<Arc<ShellFont>>,
    /// What the preview draws behind the menu, and its image work.
    pub(crate) backdrop: ui::backdrop::BackdropView,
    /// Saving formats the file first (Edit menu; saved in `settings.json`).
    pub(crate) format_on_save: bool,
    /// The indent formatting uses (Edit menu; saved in `settings.json`).
    pub(crate) indent: IndentSetting,
    /// The zoom factor as last seen; a change (View menu, Ctrl+Plus and so on) is saved in
    /// `settings.json`.
    zoom: f32,
    /// What had the keyboard focus before a dialog opened; it gets it back once the dialog is
    /// gone (`restore_focus`).
    focus_before_dialog: Option<egui::Id>,
    restore_focus: bool,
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
        let settings = config_dir
            .as_deref()
            .map(read_settings)
            .unwrap_or(Ok(Settings::default()));
        let settings_error = settings
            .as_ref()
            .err()
            .map(|e| format!("Could not read the settings, using the defaults: {e}"));
        let settings = settings.unwrap_or_default();
        let (system, real_system) = default_system();
        let mut app = App {
            ws: None,
            watcher: None,
            watched: None,
            watch_retry: None,
            tabs: Vec::new(),
            active: None,
            selection: None,
            pending_cursor: None,
            pending_anchor: None,
            pending_focus: false,
            cursor: None,
            caret: None,
            synced_cursor: None,
            cursor_fix: None,
            typing_target: None,
            inspector: ui::inspector::InspectorState::default(),
            key_form: None,
            key_form_shown: false,
            key_targets: HashMap::new(),
            revealed: None,
            outline_mode: OutlineMode::Project,
            dialogs: Dialogs::default(),
            recent,
            config_dir,
            install: None,
            data_dir: None,
            recovery: None,
            elevator: Arc::new(RealElevate),
            detector: Box::new(|_| None),
            helper_detector: Box::new(|| None),
            owner_window: None,
            highlighter: Highlighter::default(),
            gutter: GutterCache::default(),
            preview_rect: None,
            preview_stacked: false,
            panels: Panels {
                left: true,
                right: true,
                bottom: true,
                preview: true,
                preview_pos: settings.preview_pos,
            },
            status_error: None,
            save_errors: Vec::new(),
            watch_error: None,
            status_note: None,
            format_note: None,
            sent_title: String::new(),
            styled: false,
            root_is_active: false,
            install_detected: false,
            project_menu_open: false,
            preview: PreviewState::new(None),
            system,
            real_system,
            icons: IconCache::default(),
            show_delay: None,
            drop_cache: None,
            shell_log: ui::reload::ShellLog::default(),
            shell_font: None,
            backdrop: ui::backdrop::BackdropView::new(settings.preview_backdrop),
            format_on_save: settings.format_on_save,
            indent: settings.indent,
            zoom: settings.zoom.unwrap_or(1.0).clamp(0.2, 5.0),
            focus_before_dialog: None,
            restore_focus: false,
        };
        if let Some(root) = project {
            // A failure is already shown in the status bar.
            let _ = app.open_project(&root);
        }
        if app.status_error.is_none() {
            app.status_error = settings_error;
        }
        app
    }

    /// Sets the detected Shell install (the caller detects it; see `install::detect`).
    pub fn with_install(mut self, install: Option<Install>) -> App {
        self.install = install;
        self.load_shell_font();
        self.refresh_install_detected();
        self.refresh_active();
        self
    }

    /// Sets the folder for the link history, relink plans, backups and the recovery copy. Unsaved
    /// changes an earlier session left there are offered.
    pub fn with_data_dir(mut self, dir: PathBuf) -> App {
        let recovery = Recovery::new(&dir);
        self.dialogs.recover = recovery.left_behind().into_iter().next();
        self.recovery = Some(recovery);
        self.data_dir = Some(dir);
        self
    }

    /// Sets what runs relink plans as administrator (tests pass a fake that never elevates).
    pub fn with_elevator(mut self, elevator: Box<dyn Elevate>) -> App {
        self.elevator = Arc::from(elevator);
        self
    }

    /// Sets how the install is found again after the user changes the Install folder setting
    /// (`main` passes `install::detect` with the registry; tests a fake).
    pub fn with_detector(
        mut self,
        detector: impl Fn(&Settings) -> Option<Install> + 'static,
    ) -> App {
        self.detector = Box::new(detector);
        self
    }

    /// Sets how the install the elevated helper applies to is found (`main` passes
    /// `install::detect_for_helper`, which reads nothing the user can write; tests a fake).
    pub fn with_helper_detector(mut self, detector: impl Fn() -> Option<Install> + 'static) -> App {
        self.helper_detector = Box::new(detector);
        self.refresh_install_detected();
        self
    }

    /// Whether the install is the one the elevated helper finds (registered for all users, or in
    /// the default folder), the only one it applies to: Apply, Switch back and Restart Explorer
    /// need it. A hand-picked folder, or one a per-user registration names, counts when it is
    /// that same folder.
    pub(crate) fn install_is_detected(&self) -> bool {
        self.install_detected
    }

    /// Recomputes [`install_is_detected`](Self::install_is_detected). This reads the
    /// registry, so it runs when the install or detector changes, not every frame.
    fn refresh_install_detected(&mut self) {
        self.install_detected = self
            .install
            .as_ref()
            .is_some_and(|i| (self.helper_detector)().is_some_and(|d| same_folder(&d.dir, &i.dir)));
    }

    /// Reads Shell's glyph font from the install's `shell.dll` (read as data, never loaded);
    /// without an install or the font, glyphs use the Segoe icon fonts.
    fn load_shell_font(&mut self) {
        self.shell_font = self
            .install
            .as_ref()
            .and_then(|i| ShellFont::load(&i.dir.join("shell.dll")))
            .map(Arc::new);
    }

    /// Replaces the detected Shell install (e.g. after the user picks another).
    pub fn set_install(&mut self, install: Option<Install>) {
        self.install = install;
        self.load_shell_font();
        // The recorded length was of the old install's shell.log.
        self.shell_log.forget_mark();
        self.refresh_install_detected();
        self.refresh_active();
    }

    /// Reads the install's state again: the registry's `config` override (through the
    /// detector, for this install's folder) and whether Shell loads the open project (one link
    /// read). Shell or another program may have changed either since; the Project menu calls
    /// this as it opens.
    pub(crate) fn refresh_install_state(&mut self) {
        if let Some(install) = &mut self.install {
            let settings = Settings {
                install_dir: Some(install.dir.clone()),
                ..Settings::default()
            };
            if let Some(found) = (self.detector)(&settings)
                && same_folder(&found.dir, &install.dir)
            {
                install.config_override = found.config_override;
            }
        }
        self.refresh_active();
    }

    /// Recomputes whether Shell loads the open project. This reads the install's link, so it
    /// runs when the install or project changes (and after an Apply), not every frame.
    pub fn refresh_active(&mut self) {
        self.root_is_active = match (&self.ws, self.install.as_ref().and_then(active_project)) {
            (Some(ws), Some(active)) => same_folder(&active, ws.root()),
            _ => false,
        };
    }

    /// The window title: project, `(active)` when Shell loads it, `•` when unsaved.
    pub fn window_title(&self) -> String {
        window_title(
            self.ws.as_ref().map(Workspace::root),
            self.root_is_active,
            self.dirty_count() > 0,
        )
    }

    /// The detected Shell install, when there is one.
    pub fn install(&self) -> Option<&Install> {
        self.install.as_ref()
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
        self.save_errors.clear();
        self.watch_error = None;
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
        self.format_note = None;
        self.ws = Some(ws);
        self.refresh_active();
        self.watcher = None;
        self.watched = None;
        self.watch_retry = None;
        self.tabs.clear();
        self.active = None;
        self.selection = None;
        self.pending_cursor = None;
        self.pending_anchor = None;
        self.pending_focus = false;
        self.cursor = None;
        self.caret = None;
        self.synced_cursor = None;
        self.cursor_fix = None;
        self.typing_target = None;
        self.inspector = ui::inspector::InspectorState::default();
        self.key_form = None;
        self.key_targets.clear();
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

    /// How many icons were rasterised (icon cache misses) so far.
    pub fn icon_raster_attempts(&self) -> usize {
        self.icons.raster_attempts()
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
        self.backdrop.reset();
        self.preview.invalidate();
    }

    /// Draws `backdrop` behind the preview's menu and saves the choice in `settings.json`.
    pub fn set_backdrop(&mut self, backdrop: Backdrop) {
        self.backdrop.set(backdrop.clone());
        self.save_setting(|s| s.preview_backdrop = backdrop);
    }

    /// Docks the preview to `pos` and saves the choice in `settings.json`.
    pub fn set_preview_pos(&mut self, pos: PreviewPos) {
        self.panels.preview_pos = pos;
        self.save_setting(|s| s.preview_pos = pos);
    }

    /// Turns format on save on or off and saves the choice in `settings.json`.
    pub fn set_format_on_save(&mut self, on: bool) {
        self.format_on_save = on;
        self.save_setting(|s| s.format_on_save = on);
    }

    pub fn format_on_save(&self) -> bool {
        self.format_on_save
    }

    /// Sets the indent formatting uses and saves the choice in `settings.json`.
    pub fn set_indent(&mut self, indent: IndentSetting) {
        self.indent = indent;
        self.save_setting(|s| s.indent = indent);
    }

    pub fn indent(&self) -> IndentSetting {
        self.indent
    }

    /// Changes one setting in `settings.json`, keeping the others as saved; a failure goes to
    /// the status bar. No config folder: nothing is saved.
    fn save_setting(&mut self, change: impl FnOnce(&mut Settings)) {
        if let Err(e) = self.update_settings(change) {
            self.status_error = Some(e);
        }
    }

    /// Loads `settings.json`, applies `change` and saves it; returns the saved settings.
    /// `Ok(None)` without a config folder (nothing is saved). A `settings.json` that can't be read
    /// is never saved over.
    pub(crate) fn update_settings(
        &self,
        change: impl FnOnce(&mut Settings),
    ) -> Result<Option<Settings>, String> {
        let Some(dir) = &self.config_dir else {
            return Ok(None);
        };
        let mut settings = read_settings(dir).map_err(|e| {
            let file = dir.join("settings.json");
            format!("Settings not saved: could not read {}: {e}", file.display())
        })?;
        change(&mut settings);
        save_settings(dir, &settings).map_err(|e| format!("Could not save the settings: {e}"))?;
        Ok(Some(settings))
    }

    /// Where the preview panel was drawn last frame; `None` when it is hidden.
    pub fn preview_rect(&self) -> Option<egui::Rect> {
        self.preview_rect
    }

    pub fn preview_pos(&self) -> PreviewPos {
        self.panels.preview_pos
    }

    pub fn backdrop(&self) -> &Backdrop {
        self.backdrop.choice()
    }

    /// Why the chosen backdrop image is not drawn (the checkerboard is, instead).
    pub fn backdrop_note(&self) -> Option<&str> {
        self.backdrop.note()
    }

    /// The backdrop's image is still being read or prepared off the UI thread.
    pub fn backdrop_loading(&self) -> bool {
        self.backdrop.loading()
    }

    /// How many times a backdrop image was scaled and blurred (once per image and size).
    pub fn backdrop_blurs(&self) -> usize {
        self.backdrop.blurs()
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
        // The inspector says again this frame whether it shows a form (it may be hidden now).
        let key_form = std::mem::take(&mut self.key_form_shown);
        if !self.panels.preview && !key_form {
            return;
        }
        let Some(ws) = self.ws.as_ref() else { return };
        // Back from another program, which may have saved an icon file.
        if ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true))) {
            self.icons.recheck_files();
        }
        self.preview
            .set_install_dir(self.install.as_ref().map(|i| i.dir.as_path()));
        if self.real_system {
            let wake = ctx.clone();
            FontIndex::warm_in_background(move || wake.request_repaint());
        }
        let fonts_pending = self.real_system && FontIndex::ready().is_none();
        let fonts_arrived = self.preview.is_provisional() && !fonts_pending;
        if !self.preview.needs_rebuild(ws) && !fonts_arrived {
            return;
        }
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
        self.icons.next_build();
        if let Some(theme) = &self.preview.theme {
            self.icons.set_image_colors(theme.image_colors);
        }
    }

    /// The active editor's caret, focused or not, as a byte offset.
    pub fn caret_byte(&self) -> Option<usize> {
        match (&self.caret, &self.active) {
            (Some((file, byte)), Some(active)) if file == active => Some(*byte),
            _ => None,
        }
    }

    /// The active editor's cursor while it has keyboard focus, as a byte offset.
    pub fn cursor_byte(&self) -> Option<usize> {
        match (&self.cursor, &self.active) {
            (Some((file, byte)), Some(active)) if file == active => Some(*byte),
            _ => None,
        }
    }

    /// Selects an entry (or any range, e.g. a problem's): opens its file and
    /// moves the text caret to the range's start (clamped to the text), scrolled
    /// into view. The editor does not take keyboard focus.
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
        self.pending_focus = false;
        // The cursor arriving there must not re-derive the selection.
        self.synced_cursor = Some((file.clone(), byte));
        self.selection = Some(Selection { file, ..sel });
        self.key_form = None;
    }

    /// Shows the form of `section` (`theme` or `settings`) in the inspector, as when its
    /// outline group is chosen: the selection is cleared.
    pub fn show_key_form(&mut self, section: &'static str) {
        self.selection = None;
        self.key_form = Some(section);
    }

    /// [`Self::select`], and the range is also selected in the text (the caret at its start)
    /// with the editor focused, e.g. a value the inspector cannot edit.
    pub fn select_text(&mut self, sel: Selection) {
        let end = usize::from(sel.range.end());
        self.select(sel);
        if let Some((file, _)) = &self.pending_cursor {
            self.pending_anchor = Some((file.clone(), end));
            self.pending_focus = true;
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
        self.key_form = None;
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
                    inserted_at = crate::drop::inserted_entry_start(&edits);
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

    /// Switches the import that is number `index` among the file's `import_lines` (and has
    /// `path`) on or off, as one undo step. The import is found again in the live parse by both
    /// its position and its path, never by a range from an earlier frame: when they disagree
    /// (the text changed since the row was drawn) nothing is edited and the status bar says so.
    pub fn toggle_import(&mut self, file: &Path, index: usize, path: &str, enabled: bool) {
        let mut found = false;
        // Not `row_is_current`: that refuses any row while the file differs from the last
        // refresh. An import line is found again in the live parse by its place and its path, so
        // a toggle works right after typing elsewhere (no wait for the refresh) and still never
        // switches another import.
        let result = self.edit_file(file, EditKind::Other, |root| {
            let lines = import_lines(root);
            match lines.get(index).filter(|l| l.path == path) {
                Some(line) => {
                    found = true;
                    set_import_enabled(root, line, enabled)
                }
                None => Vec::new(),
            }
        });
        if let Err(e) = result {
            self.status_error = Some(format!("Could not switch the import: {e}"));
        } else if !found {
            self.status_note = Some(crate::drop::FILE_CHANGED.into());
        }
    }

    /// Applies a move between two files as one undo step in each, the source first; undo and redo
    /// then take both together. Both halves are checked against their documents before either is
    /// applied, so a failure changes nothing (no half-applied move, no stray redo step).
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
        let versions =
            |app: &App| [source, target].map(|f| app.ws.as_ref()?.doc(f).map(|d| d.version()));
        let before = versions(self);
        self.apply_planned(source, &mv.source, EditKind::Other, now)?;
        self.apply_planned(target, &mv.target, EditKind::Other, now)?;
        // Only when each made its own step.
        let after = versions(self);
        if before[0] != after[0]
            && before[1] != after[1]
            && after[0] != after[1]
            && let Some(ws) = self.ws.as_mut()
        {
            ws.link_move(source, target);
        }
        self.status_note = Some("moved between files: undo takes it back in both".into());
        Ok(())
    }

    pub(crate) fn apply_planned(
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
        self.edited();
        self.follow_edits(&path, edits, true);
        Ok(())
    }

    /// After `edits` changed `file`'s text (an edit from the UI, undo, redo or typing in the
    /// editor), what points into the old text moves with it. With `carets`, the editor's caret
    /// and the cursor offsets do (typing in the editor has already put them in the new text):
    /// the cursor → selection sync then never re-derives the selection from where an old offset
    /// now points. The selection follows its entry; it is dropped when the entry did not
    /// survive (an edit ran past its end, or no entry holds it any more), so nothing acts on
    /// whatever took its place.
    pub(crate) fn follow_edits(&mut self, file: &Path, edits: &[TextEdit], carets: bool) {
        if edits.is_empty() {
            return;
        }
        if let Some(note) = self.inspector.follow(file, edits) {
            self.status_note = Some(note);
        }
        if carets {
            for slot in [
                &mut self.cursor,
                &mut self.caret,
                &mut self.synced_cursor,
                &mut self.pending_cursor,
                &mut self.pending_anchor,
            ] {
                if let Some((f, byte)) = slot
                    && f == file
                {
                    *byte = map_offset(*byte, edits);
                }
            }
            if self.caret.as_ref().is_some_and(|(f, _)| f == file) {
                self.cursor_fix = self.caret.clone();
            }
        }
        let Some(sel) = self.selection.clone().filter(|s| s.file == file) else {
            return;
        };
        let Some(range) = map_range(sel.range, edits) else {
            // An edit took the selection's start. An edit from the UI selects the entry at the
            // edit; typing leaves it to the caret (the cursor → selection sync).
            self.selection = None;
            if carets {
                let first = edits.iter().map(|e| e.range.start()).min();
                self.select_after_edit(file, first.unwrap_or_default());
            }
            return;
        };
        let past_end = edits.iter().any(|e| {
            let r = e.range;
            r.start() < sel.range.end() && r.end() > sel.range.end()
        });
        let holds = !past_end
            && self
                .ws
                .as_mut()
                .and_then(|ws| ws.doc_mut(file))
                .and_then(|doc| entry_at(&doc.parsed().root, range.start()))
                .is_some_and(|e| e.syntax().text_range().contains_range(range));
        self.selection = holds.then_some(Selection { range, ..sel });
    }

    /// Moves the active editor's caret to `byte` and focuses the editor.
    pub fn set_cursor_byte(&mut self, byte: usize) {
        if let Some(active) = &self.active {
            self.pending_cursor = Some((active.clone(), byte));
            self.pending_anchor = None;
            self.pending_focus = true;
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

    /// The next `Typing` edit starts a new undo step, whatever it types into (a new drag of the
    /// same slider, say).
    pub(crate) fn end_typing(&mut self) {
        self.typing_target = None;
    }

    fn write_active(&mut self) {
        let (Some(ws), Some(path)) = (self.ws.as_mut(), self.active.clone()) else {
            return;
        };
        let dirty = ws.doc(&path).is_some_and(|d| d.is_dirty());
        let order = ws.save_order(&path);
        match ws.save(&path) {
            Ok(()) => {
                self.save_errors
                    .retain(|e| e.file != path && !order.contains(&e.file));
                if dirty {
                    self.succeeded();
                }
                if let Some((_, first)) = order.split_last()
                    && !first.is_empty()
                {
                    let names: Vec<_> = first
                        .iter()
                        .filter_map(|f| f.file_name())
                        .map(|n| n.to_string_lossy())
                        .collect();
                    self.status_note = Some(format!(
                        "Saved {} too: an entry was moved there",
                        names.join(", ")
                    ));
                }
            }
            Err(e) => self.save_failed(&path, &e),
        }
    }

    /// Records that saving `path` failed; it shows until the file is saved.
    pub(crate) fn save_failed(&mut self, path: &Path, why: &io::Error) {
        let Some(ws) = &self.ws else { return };
        let shown = ui::shown_path(path.strip_prefix(ws.root()).unwrap_or(path));
        let doc = ws.doc(path);
        let file = doc.map_or(path, |d| d.path()).to_path_buf();
        let version = doc.map(|d| d.version());
        self.save_errors.retain(|e| e.file != file);
        self.save_errors.push(SaveError {
            file,
            version,
            why: format!("{shown}: {why}"),
        });
    }

    /// The failed saves as one message.
    pub(crate) fn save_error(&self) -> Option<String> {
        let list: Vec<&str> = self.save_errors.iter().map(|e| e.why.as_str()).collect();
        (!list.is_empty()).then(|| format!("Could not save {}", list.join("; ")))
    }

    /// The user changed something (other than by typing in the editor): what was said before is
    /// about earlier text.
    fn edited(&mut self) {
        self.succeeded();
        self.format_note = None;
    }

    /// Something the user asked for worked: messages about earlier attempts are over.
    pub(crate) fn succeeded(&mut self) {
        self.status_error = None;
        self.status_note = None;
    }

    /// Save (or Save all) as the user asked for it: when that saved changes of the project
    /// Shell loads, the Reload Shell prompt opens (unless ticked off for the session).
    pub(crate) fn user_save(&mut self, all: bool) {
        // Formatted first, so a file only formatting changed counts as saved changes.
        let files = match &self.ws {
            Some(ws) if all => ws.dirty_files(),
            Some(ws) => self
                .active
                .as_ref()
                .map(|f| ws.save_order(f))
                .unwrap_or_default(),
            None => Vec::new(),
        };
        self.format_for_save(&files);
        let dirty = match (&self.ws, &self.active) {
            _ if all => self.dirty_count() > 0,
            (Some(ws), Some(path)) => ws.doc(path).is_some_and(|d| d.is_dirty()),
            _ => false,
        };
        let saved = if all {
            self.write_all()
        } else {
            self.write_active();
            !self
                .save_errors
                .iter()
                .any(|e| self.active.as_ref() == Some(&e.file))
        };
        if dirty && saved {
            self.offer_reload();
        }
    }

    /// Changes of the project Shell loads were saved: the Reload Shell prompt opens (unless
    /// ticked off for the session).
    pub(crate) fn offer_reload(&mut self) {
        if self.root_is_active && !self.shell_log.dont_ask_after_save {
            ui::reload::open(self);
        }
    }

    /// Saves every dirty file (formatted first, with format on save on); true when all of them
    /// were saved.
    pub(crate) fn save_all(&mut self) -> bool {
        let dirty = self.ws.as_ref().map(Workspace::dirty_files);
        self.format_for_save(&dirty.unwrap_or_default());
        self.write_all()
    }

    fn write_all(&mut self) -> bool {
        let Some(ws) = self.ws.as_mut() else {
            return true;
        };
        let dirty = !ws.dirty_files().is_empty();
        let failed = ws.save_all();
        self.save_errors.clear();
        for (path, why) in &failed {
            self.save_failed(path, why);
        }
        if dirty && failed.is_empty() {
            self.succeeded();
        }
        failed.is_empty()
    }

    pub(crate) fn undo(&mut self, now: Instant) {
        // Text typed into a form that is not in the document yet goes first.
        if self.inspector.discard_unapplied() {
            return;
        }
        self.history_step(now, History::Undo);
    }

    pub(crate) fn redo(&mut self, now: Instant) {
        self.history_step(now, History::Redo);
    }

    /// Undoes or redoes the active file's next step, in both files when it is a move between two.
    fn history_step(&mut self, now: Instant, way: History) {
        let (Some(ws), Some(path)) = (self.ws.as_mut(), self.active.as_ref()) else {
            return;
        };
        let changes = match ws.step_history(path, way) {
            Ok(changes) => changes,
            Err(why) => {
                self.status_note = Some(why);
                return;
            }
        };
        if changes.is_empty() {
            return;
        }
        ws.edited(now);
        self.edited();
        if let [_, (other, ..)] = changes.as_slice() {
            let verb = if way == History::Undo {
                "Undid"
            } else {
                "Redid"
            };
            let name = other.file_name().unwrap_or_default().to_string_lossy();
            self.status_note = Some(format!("{verb} the move in {name} too"));
        }
        for (file, old, new) in changes {
            let edits: Vec<TextEdit> = diff_edit(&old, &new).into_iter().collect();
            self.follow_edits(&file, &edits, true);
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
                // Saved or discarded: nothing to offer at the next start.
                if let Some(recovery) = &mut self.recovery {
                    recovery.clear();
                }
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
        if !self.styled {
            self.styled = true;
            ui::style::apply(&ctx);
            ctx.set_zoom_factor(self.zoom);
        } else if ctx.zoom_factor() != self.zoom {
            self.zoom = ctx.zoom_factor();
            self.save_setting(|s| s.zoom = Some(ctx.zoom_factor()));
        }
        let dialog = self.modal_open() || self.inspector.picker_open();
        if !dialog && !self.restore_focus {
            self.focus_before_dialog = ctx.memory(|m| m.focused());
        }
        // A reload since the last frame (e.g. a conflict's "Reload") before any key acts.
        self.follow_reloads();
        // Before any TextEdit is drawn, so egui's own undo never sees these keys.
        self.handle_shortcuts(&ctx, now);
        self.sync_external(&ctx, now);
        self.follow_reloads();
        ui::inspector::close_stale_picker(self);
        self.handle_close_request(&ctx);
        ui::reload::tick(self, &ctx);
        self.sync_selection();
        set_shell_font(&ctx, self.shell_font.as_ref());
        self.update_preview(&ctx);
        self.preview.sync_selection(self.selection.as_ref());

        let title = self.window_title();
        if title != self.sent_title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.sent_title = title;
        }

        self.forget_settled_saves();
        ui::menu_bar::show(self, ui);
        ui::status::show(self, ui);
        if self.panels.bottom {
            egui::Panel::bottom("problems_panel")
                .resizable(true)
                .max_size((ui.available_height() - MIN_MAIN_HEIGHT).max(60.0))
                .show(ui, |ui| ui::problems::show(self, ui));
        }
        // Capped, so neither what the side panels show nor a small window squeezes the preview
        // and the editor out.
        let width = ui.available_width();
        let one_column = self.panels.left && self.panels.right && width < SPLIT_WIDTH;
        if one_column {
            self.show_side_column(ui);
        }
        if self.panels.left && !one_column {
            egui::Panel::left("project_panel")
                .resizable(true)
                .default_size(LEFT_WIDTH)
                .max_size((width * MAX_LEFT_SHARE).max(LEFT_WIDTH))
                .show(ui, |ui| self.show_project_panel(ui));
        }
        if self.panels.right && !one_column {
            egui::Panel::right("inspector_panel")
                .resizable(true)
                .default_size(340.0)
                .max_size((width * MAX_RIGHT_SHARE).min(ui.available_width() - MIN_CENTER))
                .show(ui, |ui| ui::inspector::show(self, ui));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            self.preview_rect = None;
            if self.panels.preview && self.ws.is_some() {
                self.show_preview_panel(ui);
            }
            ui::tabs::show(self, ui);
            ui::editor::show(self, ui, now);
        });
        self.inspector.close_lost_picker();
        // One modal at a time; a queued conflict waits for the unsaved prompt.
        if self.dialogs.unsaved.is_some() {
            ui::unsaved_prompt(self, &ctx);
        } else if self.dialogs.recover.is_some() {
            ui::recover::show(self, &ctx);
        } else if self.dialogs.apply.is_some() {
            ui::apply::show(self, &ctx);
        } else if self.dialogs.switch_back.is_some() {
            ui::switch_back::show(self, &ctx);
        } else if self.dialogs.reload {
            ui::reload::show(self, &ctx);
        } else if self.dialogs.install_folder.is_some() {
            ui::install_folder::show(self, &ctx);
        } else {
            ui::conflict::show(self, &ctx);
        }
        self.restore_focus |= dialog;
        if self.restore_focus && !self.modal_open() && !self.inspector.picker_open() {
            self.give_focus_back(&ctx);
        }

        self.keep_unsaved(&ctx, now);
        if self.ws.as_ref().is_some_and(Workspace::refresh_pending) {
            ctx.request_repaint_after(REFRESH_DELAY);
        }
        if self.ws.as_ref().is_some_and(Workspace::retry_pending) {
            ctx.request_repaint_after(RETRY_DELAY);
        }
        if self.watch_retry.is_some() {
            ctx.request_repaint_after(WATCH_RETRY);
        }
    }

    /// Keeps the recovery copy up to date, at the end of the frame: every edit of the frame is
    /// complete then.
    fn keep_unsaved(&mut self, ctx: &egui::Context, now: Instant) {
        let Some(recovery) = self.recovery.as_mut().filter(|_| !self.dialogs.closing) else {
            return;
        };
        if let Err(e) = recovery.tick(self.ws.as_ref(), now) {
            self.status_error = Some(format!(
                "Unsaved changes can't be kept in case of a crash: {e}"
            ));
        }
        if recovery.pending() {
            ctx.request_repaint_after(recovery::DELAY);
        }
    }

    /// After a dialog: the focus goes back to what had it. egui keeps everything behind a dialog
    /// from having the focus until the frame after next.
    fn give_focus_back(&mut self, ctx: &egui::Context) {
        if ctx.memory(|m| m.top_modal_layer().is_some()) {
            ctx.request_repaint();
            return;
        }
        self.restore_focus = false;
        if let Some(id) = self.focus_before_dialog.take()
            && ctx.memory(|m| m.focused().is_none())
        {
            ctx.memory_mut(|m| m.request_focus(id));
        }
    }

    fn show_project_panel(&mut self, ui: &mut egui::Ui) {
        ui::file_tree::show(self, ui);
        ui.separator();
        ui::outline::show(self, ui);
    }

    /// The project panel with the inspector below it, for a narrow window.
    fn show_side_column(&mut self, ui: &mut egui::Ui) {
        let max = (ui.available_width() - MIN_CENTER).clamp(MIN_COLUMN_WIDTH, LEFT_WIDTH * 1.5);
        egui::Panel::left("side_column")
            .resizable(true)
            .default_size(COLUMN_WIDTH)
            .size_range(MIN_COLUMN_WIDTH..=max)
            .show(ui, |ui| {
                // The same height with or without a selection, so a click in the outline does not
                // move the row clicked.
                let height = ui.available_height();
                egui::Panel::bottom("side_column_inspector")
                    .frame(egui::Frame::NONE)
                    .resizable(true)
                    .default_size(height * 0.55)
                    .size_range(height * 0.3..=height * 0.75)
                    .show(ui, |ui| {
                        ui.set_min_height(ui.available_height());
                        ui::inspector::show(self, ui);
                    });
                egui::CentralPanel::no_frame().show(ui, |ui| self.show_project_panel(ui));
            });
    }

    /// The preview, docked to the chosen side of the central area, or above the editor while the
    /// area is too narrow for both side by side. Each side has its own panel id, so egui
    /// remembers one size per orientation; so does a small area, whose sizes would otherwise
    /// stay behind when the window grows again. The editor keeps `MIN_EDITOR` along the split
    /// axis; in a window too small for that, the two share it.
    fn show_preview_panel(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_size();
        let chosen = self.panels.preview_pos;
        self.preview_stacked = matches!(chosen, PreviewPos::Left | PreviewPos::Right)
            && area.x < MIN_PREVIEW_WIDTH + MIN_EDITOR;
        let pos = if self.preview_stacked {
            PreviewPos::Top
        } else {
            chosen
        };
        let (min, default, along) = match pos {
            PreviewPos::Top | PreviewPos::Bottom => (MIN_PREVIEW_HEIGHT, PREVIEW_HEIGHT, area.y),
            PreviewPos::Left | PreviewPos::Right => (MIN_PREVIEW_WIDTH, PREVIEW_WIDTH, area.x),
        };
        let max = (along - MIN_EDITOR).max(along / 2.0).max(min);
        let small = max < default;
        let panel = |id: &'static str, side: fn(egui::Id) -> egui::Panel| {
            side(egui::Id::unique((id, small)))
                .resizable(true)
                .default_size(default.clamp(min, max))
                .size_range(min..=max)
        };
        let body = |ui: &mut egui::Ui| ui::preview::show(self, ui);
        let shown = match pos {
            PreviewPos::Top => panel("preview_panel_top", egui::Panel::top).show(ui, body),
            PreviewPos::Bottom => panel("preview_panel_bottom", egui::Panel::bottom).show(ui, body),
            PreviewPos::Left => panel("preview_panel_left", egui::Panel::left).show(ui, body),
            PreviewPos::Right => panel("preview_panel_right", egui::Panel::right).show(ui, body),
        };
        self.preview_rect = Some(shown.response.rect);
    }

    /// A reload from disk replaced a document's text behind the app's back: the selection and
    /// caret move with it as with any other edit, so nothing acts on a stale offset.
    fn follow_reloads(&mut self) {
        let Some(ws) = self.ws.as_mut() else { return };
        for (file, old, new) in ws.take_reloads() {
            let edits: Vec<TextEdit> = diff_edit(&old, &new).into_iter().collect();
            self.follow_edits(&file, &edits, true);
        }
    }

    /// Whether a modal dialog (unsaved changes, Restore, Apply, Switch back, Reload, Install
    /// folder or a conflict) is up. The image picker is modal too, but has text fields (see
    /// `handle_shortcuts`).
    fn modal_open(&self) -> bool {
        self.dialogs.unsaved.is_some()
            || self.dialogs.recover.is_some()
            || self.dialogs.apply.is_some()
            || self.dialogs.switch_back.is_some()
            || self.dialogs.reload
            || self.dialogs.install_folder.is_some()
            || self
                .ws
                .as_ref()
                .is_some_and(|ws| !ws.conflicts().is_empty())
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context, now: Instant) {
        // Behind the image picker nothing may act on the document either, but undo and redo stay
        // for the picker's own text fields.
        if self.inspector.picker_open() && !self.modal_open() {
            return;
        }
        // Most specific first: `consume_shortcut` ignores extra Shift.
        let (redo, undo, save_all, save, format) = ctx.input_mut(|i| {
            let redo = i.consume_shortcut(&REDO_SHIFT_Z) | i.consume_shortcut(&REDO_Y);
            let undo = i.consume_shortcut(&UNDO);
            let save_all = i.consume_shortcut(&SAVE_ALL);
            let save = i.consume_shortcut(&SAVE);
            let format = consume_shortcut_and_text(i, &FORMAT);
            (redo, undo, save_all, save, format)
        });
        // Behind a modal prompt the keys are swallowed: the document must not
        // change, or be saved, while the prompt asks about it.
        if self.modal_open() {
            return;
        }
        // Del deletes the entry unless a text field has the focus (the text editor and the form's
        // text fields keep it as a text delete). A focused row or button does not count: a row
        // selected with the keyboard keeps the focus.
        let delete = !ctx.text_edit_focused()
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
        if format {
            self.format_document();
        }
        if save_all {
            self.user_save(true);
        } else if save {
            self.user_save(false);
        }
    }

    /// Applies file-system events and the debounced refresh, keeps the watcher
    /// covering every project folder, and drops tabs of files that left.
    fn sync_external(&mut self, ctx: &egui::Context, now: Instant) {
        let Some(ws) = self.ws.as_mut() else {
            return;
        };
        let mut changed = false;
        let mut again = self.watched.is_none() || self.watch_retry.is_some_and(|at| now >= at);
        if let Some(w) = &self.watcher {
            for c in w.poll() {
                changed = true;
                if ws.handle_fs_change(c) {
                    // Every file was looked at again, so the other changes are in too.
                    again = true;
                    break;
                }
            }
        }
        if ws.tick(now) {
            // The text may have changed under a cursor that didn't move
            // (undo, reload, forward delete): derive the selection again.
            self.synced_cursor = None;
        }
        let files = ws.file_set();
        if again || changed || self.watched.as_ref().is_none_or(|(_, f)| *f != files) {
            let (before, _) = self.watched.take().unwrap_or_default();
            let dirs = WatchDirs::of(ws, &before);
            if again || dirs != before {
                self.watch(&dirs, ctx, now);
            }
            self.watched = Some((dirs, files));
        }
        let Some(ws) = &self.ws else { return };
        self.tabs.retain(|t| ws.doc(t).is_some());
        if let Some(active) = &self.active
            && !self.tabs.contains(active)
        {
            self.active = self.tabs.last().cloned();
        }
    }

    /// Watches `dirs` from now on. A folder that can't be watched is reported and tried again
    /// every few seconds.
    fn watch(&mut self, dirs: &WatchDirs, ctx: &egui::Context, now: Instant) {
        let wake = ctx.clone();
        let result = Watcher::new(dirs, move || wake.request_repaint());
        let failure = match &result {
            Err(e) => Some(e.to_string()),
            Ok(w) => w
                .failed()
                .first()
                .map(|(dir, e)| format!("{}: {e}", dir.display())),
        };
        self.watcher = result.ok();
        // What happened before the new watches were up.
        if let Some(ws) = self.ws.as_mut() {
            ws.rescan();
        }
        self.watch_retry = failure.is_some().then(|| now + WATCH_RETRY);
        self.watch_error =
            failure.map(|why| format!("Changes by other programs may go unnoticed: {why}"));
    }

    /// Drops the failed saves there is nothing left to save of.
    fn forget_settled_saves(&mut self) {
        let Some(ws) = &self.ws else { return };
        self.save_errors.retain(|e| {
            ws.doc(&e.file)
                .is_some_and(|d| d.is_dirty() || e.version == Some(d.version()))
        });
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.dialogs.closing {
            return;
        }
        // The elevated helper may be changing the install: its outcome must be seen.
        if self
            .dialogs
            .apply
            .as_ref()
            .is_some_and(ui::apply::ApplyDialog::is_running)
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.status_note = Some("Apply is still running; close once it has finished".into());
            return;
        }
        if self.dirty_count() > 0 {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.dialogs.unsaved = Some(Pending::Close);
        }
    }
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
        (Placement::After, Some(e)) => container_holding(&e)
            .filter(|(c, _)| allowed_in(name, c))
            .map(|(c, i)| (c, i + 1)),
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

/// Where the byte offset `byte` lands after `edits` (non-overlapping, any order). An insert at
/// `byte` counts as before it. Inside a replaced range it keeps its distance from that edit's
/// start, clamped to the end of the edit's new text: a caret at column 0 of a re-indented line
/// (just past the `\n` of the whitespace replaced) stays at column 0 of that line.
fn map_offset(byte: usize, edits: &[TextEdit]) -> usize {
    let mut sorted: Vec<&TextEdit> = edits.iter().collect();
    sorted.sort_by_key(|e| (e.range.start(), e.range.end()));
    let mut delta = 0isize;
    for e in sorted {
        let (start, end) = (usize::from(e.range.start()), usize::from(e.range.end()));
        if end <= byte {
            delta += e.insert.len() as isize - (end - start) as isize;
        } else if start <= byte {
            let into = (byte - start).min(e.insert.len());
            return start.saturating_add_signed(delta) + into;
        } else {
            break;
        }
    }
    byte.saturating_add_signed(delta)
}

/// `consume_shortcut` for a shortcut without Ctrl. For those the window also sends the text the
/// key types (`F` for Shift+Alt+F), right after the key: it goes too, or the focused text field
/// would type it.
fn consume_shortcut_and_text(i: &mut InputState, shortcut: &KeyboardShortcut) -> bool {
    let mut pressed = false;
    let mut after_key = false;
    i.events.retain(|event| {
        let its_text = after_key && matches!(event, Event::Text(_));
        after_key = matches!(
            event,
            Event::Key { key, modifiers, pressed: true, .. }
                if *key == shortcut.logical_key && modifiers.matches_logically(shortcut.modifiers)
        );
        pressed |= after_key;
        !after_key && !its_text
    });
    pressed
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        #[cfg(windows)]
        if self.owner_window.is_none() {
            self.owner_window = main_hwnd(frame);
        }
        #[cfg(not(windows))]
        let _ = frame;
        self.show(ui)
    }
}

/// The raw HWND of the app's window.
#[cfg(windows)]
fn main_hwnd(frame: &eframe::Frame) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match frame.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}
