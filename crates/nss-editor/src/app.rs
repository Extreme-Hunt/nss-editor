//! The eframe app: owns the workspace, the open tabs and the UI state, and
//! runs one frame of input handling, external-change syncing and drawing.

pub(crate) mod clipboard;
mod edits;
mod entries;
mod files;
mod install;
mod layout;
mod panels;
mod selection;
mod settings;
mod shortcuts;
mod watch;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{self, ViewportCommand};
use nss_eval::System;
use rowan::TextRange;

use crate::config::{IndentSetting, Look, PreviewPos, Settings, load_recent, read_settings};
use crate::fonts::ShellFont;
use crate::highlight::Highlighter;
use crate::icons::IconCache;
use crate::install::{Elevate, Install, Live, RealElevate};
use crate::preview_state::PreviewState;
use crate::projects::window_title;
use crate::recovery::Recovery;
use crate::ui;
use crate::ui::gutter::GutterCache;
use crate::watcher::{WatchDirs, Watcher};
use crate::workspace::Workspace;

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
    /// The tabs and the text; [`App::text_shown`] says whether they are on screen.
    pub text: bool,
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
    /// The Windows item that was clicked last in the preview, while no entry was selected since:
    /// it has no entry to act on (`selection` stays what it was).
    pub(crate) windows_item: Option<String>,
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
    /// The find bar above the editor, and the project search in the bottom panel.
    pub(crate) find: ui::find::FindBar,
    pub(crate) search: ui::find::ProjectSearch,
    /// The completion list, while it is up.
    pub(crate) complete: ui::complete::Completer,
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
    /// The fonts and both looks are set (once, on the first frame).
    styled: bool,
    /// Light, dark or as Windows (View menu; saved in `settings.json`).
    look: Look,
    /// Whether Shell loads the open project (see `refresh_active`).
    live: Live,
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
    /// The sizes the user gave the panels (`panels`; saved in `settings.json`).
    panel_sizes: BTreeMap<String, f32>,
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
    /// `project` is a project folder, or a `.nss` file in one. `config_dir` holds the recent list;
    /// `None` keeps no list.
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
            windows_item: None,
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
            find: ui::find::FindBar::default(),
            search: ui::find::ProjectSearch::default(),
            complete: ui::complete::Completer::default(),
            preview_rect: None,
            preview_stacked: false,
            panels: Panels {
                left: true,
                right: true,
                bottom: true,
                preview: true,
                text: settings.show_text,
                preview_pos: settings.preview_pos,
            },
            status_error: None,
            save_errors: Vec::new(),
            watch_error: None,
            status_note: None,
            format_note: None,
            sent_title: String::new(),
            styled: false,
            look: settings.look,
            live: Live::default(),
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
            panel_sizes: settings.panel_sizes,
            focus_before_dialog: None,
            restore_focus: false,
        };
        if let Some(path) = project {
            app.open_argument(&path);
        }
        if app.status_error.is_none() {
            app.status_error = settings_error;
        }
        app
    }

    /// The window title: project, `(active)` when Shell loads it, `•` when unsaved.
    pub fn window_title(&self) -> String {
        window_title(
            self.ws.as_ref().map(Workspace::root),
            self.is_live(),
            self.dirty_count() > 0,
        )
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

    /// Where the preview panel was drawn last frame; `None` when it is hidden.
    pub fn preview_rect(&self) -> Option<egui::Rect> {
        self.preview_rect
    }

    /// Makes the scenario named `name` current; false when there is none.
    pub fn set_scenario(&mut self, name: &str) -> bool {
        self.preview.select_scenario_named(name)
    }

    /// Overrides the project's `settings.showdelay` for opening submenus on hover.
    pub fn set_show_delay(&mut self, delay: Duration) {
        self.show_delay = Some(delay);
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
