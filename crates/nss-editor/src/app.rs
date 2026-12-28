//! The eframe app: owns the workspace, the open tabs and the UI state, and
//! runs one frame of input handling, external-change syncing and drawing.

pub(crate) mod busy;
pub(crate) mod clipboard;
pub(crate) mod columns;
mod edits;
mod entries;
mod files;
mod imports;
mod in_view;
mod install;
mod layout;
pub(crate) mod lists;
mod panels;
mod selection;
mod settings;
mod shortcuts;
mod tab;
mod watch;
mod windows;

use busy::{Answer, Busy, Then};
pub(crate) use columns::Chosen;
pub(crate) use entries::placement_point;
pub(crate) use layout::MIN_WIDTH_WITH_COLUMNS;
pub use tab::Tab;
use tab::{Group, TabState};

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{self, ViewportCommand};
use nss_eval::System;
use nss_preview::columns::RowKey;
use rowan::TextRange;

use crate::ask::{AskPath, RealAsk};
use crate::config::{IndentSetting, Look, Settings, load_recent, open_settings};
use crate::fonts::ShellFont;
use crate::highlight::Highlighter;
use crate::icons::{FRAME_PATIENCE, IconCache};
use crate::install::{Elevate, Install, Live, RealElevate};
use crate::preview_state::PreviewState;
use crate::projects::window_title;
use crate::recovery::Recovery;
use crate::ui;
use crate::ui::gutter::GutterCache;
use crate::watcher::{WatchDirs, Watcher};
use crate::work::{Cancelled, Work};
use crate::workspace::Workspace;

/// An entry selected in a list, the preview or the text: the lists, the inspector and the cursor
/// of its tab follow it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub file: PathBuf,
    pub range: TextRange,
}

/// What the "unsaved changes" prompt is asked before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pending {
    /// Closing the window.
    Close,
    /// Opening another project folder.
    Open(PathBuf, Box<Then>),
}

#[derive(Default)]
pub(crate) struct Dialogs {
    /// The "unsaved changes" prompt, and what runs after it.
    pub unsaved: Option<Pending>,
    /// The user chose to close; the next close request is let through.
    pub closing: bool,
    /// The conflict prompt's "View diff", while shown.
    pub diff: Option<DiffView>,
    /// The Switch back list, while shown.
    pub switch_back: Option<ui::switch_back::SwitchBack>,
    /// The Reload Shell prompt is shown.
    pub reload: bool,
    /// The Install folder dialog, while shown.
    pub install_folder: Option<ui::install_folder::InstallFolder>,
    /// Unsaved changes earlier sessions left behind, and the file they are in, while offered: the
    /// first one, then the next.
    pub recover: Vec<(PathBuf, crate::recovery::Kept)>,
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
    /// The window's: what runs beside it (see `work`) has it draw a frame.
    ctx: egui::Context,
    /// What the user waits for.
    pub(crate) busy: Option<Busy>,
    cancelled: Cancelled,
    /// Questions that were given up while Windows was still opening its dialog.
    late: Vec<Work<Answer>>,
    /// Has the user choose files and folders (`with_ask`; tests pass a fake).
    ask: Arc<dyn AskPath>,
    /// The tab that is open.
    tab: Tab,
    /// The tab Ctrl+E goes back to from Text.
    before_text: Tab,
    /// What the open tab has selected, and its form.
    pub(crate) here: TabState,
    /// The same of the others that were open.
    away: HashMap<Group, TabState>,
    pub(crate) ws: Option<Workspace>,
    watcher: Option<Watcher>,
    /// The folders the current watcher watches.
    watched: WatchDirs,
    /// The look at the files on disk that is under way, and the next one (see `watch`).
    scan: Option<watch::Scan>,
    scan_due: Option<watch::Reach>,
    /// The workspace's `file_set` the last look was started for; `None`: none was yet.
    scanned_for: Option<u64>,
    /// When to try again after a folder could not be watched.
    watch_retry: Option<Instant>,
    pub(crate) tabs: Vec<PathBuf>,
    pub(crate) active: Option<PathBuf>,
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
    /// The files the last change was in, two after a move between them: Undo, Redo and Save act on
    /// them (see `acts_on`) until the user turns to another file (`turn_to`). None: not known.
    changed: Vec<PathBuf>,
    /// What the last `Typing` edit typed into: a document coalesces typing into one undo step
    /// only while the target stays the same.
    typing_target: Option<(PathBuf, egui::Id)>,
    /// Where new keys of a section go, when the user chose another file than the default; kept
    /// for the project's session.
    pub(crate) key_targets: HashMap<&'static str, PathBuf>,
    /// The open submenus of the Menu tab, outermost first, as the last build of the preview has
    /// them. It follows the selection and edits (see `columns`).
    pub column_path: Vec<RowKey>,
    pub(crate) columns: columns::ColumnsState,
    /// The list of the Rules, Theme or Settings tab, while that is open.
    pub(crate) list: lists::ListState,
    /// A title typed for one of Windows' entries whose field was left, until the end of the frame.
    pub(crate) left_title: Option<(RowKey, String)>,
    pub(crate) dialogs: Dialogs,
    /// The page over the open tab, what gets the focus back when it is left, and the version of
    /// its file it is about.
    pub(crate) over: Option<ui::over::Over>,
    pub(crate) over_opener: Option<egui::Id>,
    pub(crate) over_version: Option<u64>,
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
    /// Kept by `ui::files_tab::project_files`.
    pub(crate) project_files: Option<ui::files_tab::ProjectFiles>,
    /// What the Text tab shows beside the text.
    pub(crate) text: ui::text_tab::TextState,
    /// The find bar above the editor, and the search of the project, which has a page.
    pub(crate) find: ui::find::FindBar,
    pub(crate) search: ui::find::ProjectSearch,
    /// The completion list, while it is up.
    pub(crate) complete: ui::complete::Completer,
    pub(crate) preview_rect: Option<egui::Rect>,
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
    /// Light, dark or as Windows (the top bar and More; saved in `settings.json`).
    look: Look,
    /// Whether Shell loads the open project (see `refresh_active`).
    live: Live,
    /// The project Shell loads (see `refresh_active`).
    pub(crate) active_project: Option<PathBuf>,
    /// The page to open a project from, which the window shows while there is none.
    pub(crate) start: ui::start::StartState,
    /// The install is the one the elevated helper finds (see `install_is_detected`).
    install_detected: bool,
    /// More was open last frame (it refreshes the install's state as it opens).
    pub(crate) more_open: bool,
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
    /// Saving formats the file first (More; saved in `settings.json`).
    pub(crate) format_on_save: bool,
    /// The indent formatting uses (More; saved in `settings.json`).
    pub(crate) indent: IndentSetting,
    /// The zoom factor as last seen; a change (More, Ctrl+Plus and so on) is saved in
    /// `settings.json`.
    zoom: f32,
    /// The sizes the user gave the panels (`panels`; saved in `settings.json`).
    panel_sizes: BTreeMap<String, f32>,
    /// What had the keyboard focus before a dialog opened; it gets it back once the dialog is
    /// gone (`restore_focus`).
    focus_before_dialog: Option<egui::Id>,
    restore_focus: bool,
    kept_focus: layout::KeptFocus,
    focus_in_view: in_view::FocusInView,
    press: layout::Press,
    /// The button of the open tab gets the keyboard focus.
    pub(crate) focus_tab: bool,
    /// What has the focus then went with a page, so it does not keep it (`return_focus`).
    focus_is_gone: bool,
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
    /// `project` is a project folder, or a `.nss` file in one; it is read beside the window.
    /// `config_dir` holds the recent list;
    /// `None` keeps no list.
    pub fn new(project: Option<PathBuf>, config_dir: Option<PathBuf>) -> App {
        let recent = config_dir.as_deref().map(load_recent).unwrap_or_default();
        let settings = config_dir.as_deref().map(open_settings);
        let (settings, settings_error) = match settings.transpose() {
            Ok(settings) => settings.unwrap_or_default(),
            Err(e) => {
                let why = format!("Could not read the settings, using the defaults: {e}");
                (Settings::default(), Some(why))
            }
        };
        let (system, real_system) = default_system();
        let mut app = App {
            ctx: egui::Context::default(),
            busy: None,
            cancelled: Cancelled::default(),
            late: Vec::new(),
            ask: Arc::new(RealAsk),
            tab: Tab::Menu,
            before_text: Tab::Menu,
            here: TabState::default(),
            away: HashMap::new(),
            ws: None,
            watcher: None,
            watched: WatchDirs::default(),
            scan: None,
            scan_due: None,
            scanned_for: None,
            watch_retry: None,
            tabs: Vec::new(),
            active: None,
            pending_cursor: None,
            pending_anchor: None,
            pending_focus: false,
            cursor: None,
            caret: None,
            synced_cursor: None,
            cursor_fix: None,
            changed: Vec::new(),
            typing_target: None,
            key_targets: HashMap::new(),
            column_path: Vec::new(),
            left_title: None,
            columns: columns::ColumnsState::default(),
            list: lists::ListState::default(),
            dialogs: Dialogs::default(),
            over: None,
            over_opener: None,
            over_version: None,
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
            project_files: None,
            text: ui::text_tab::TextState::default(),
            search: ui::find::ProjectSearch::default(),
            complete: ui::complete::Completer::default(),
            preview_rect: None,
            status_error: None,
            save_errors: Vec::new(),
            watch_error: None,
            status_note: None,
            format_note: None,
            sent_title: String::new(),
            styled: false,
            look: settings.look,
            live: Live::default(),
            active_project: None,
            start: ui::start::StartState::default(),
            install_detected: false,
            more_open: false,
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
            kept_focus: Default::default(),
            focus_in_view: Default::default(),
            press: Default::default(),
            focus_tab: false,
            focus_is_gone: false,
        };
        if let Some(why) = settings_error {
            app.add_error(why);
        }
        app.icons.set_patience(FRAME_PATIENCE);
        if let Some(path) = project {
            app.open_argument(&path);
        }
        app
    }

    /// Sets the window's context.
    pub fn with_context(mut self, ctx: egui::Context) -> App {
        self.ctx = ctx;
        self
    }

    /// Says `why` in the status bar, after what is said there already.
    pub(crate) fn add_error(&mut self, why: String) {
        self.status_error = Some(match self.status_error.take() {
            Some(before) => format!("{before}; {why}"),
            None => why,
        });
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

    /// The open tab's selection.
    pub fn selection(&self) -> Option<&Selection> {
        self.here.selection.as_ref()
    }

    pub fn preview(&self) -> &PreviewState {
        &self.preview
    }

    /// How many icons were rasterised (icon cache misses) so far.
    pub fn icon_raster_attempts(&self) -> usize {
        self.icons.raster_attempts()
    }

    /// How long a frame waits for icons that aren't drawn yet (tests, so that what a frame shows
    /// doesn't depend on the machine's speed).
    pub fn set_icon_patience(&mut self, patience: Duration) {
        self.icons.set_patience(patience);
    }

    /// How many pictures of the menu the icon picker laid out so far.
    pub fn pictures_made(&self) -> u64 {
        self.preview.pictures_made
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

    /// Where the preview was drawn last frame; `None` while its tab is not open.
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
            Pending::Open(root, then) => self.load(&root, *then, false),
        }
    }

    /// What has to go on without a frame, too: closing the window, the copy of the unsaved texts,
    /// what the user waits for and what the administrator's part did.
    fn go_on(&mut self, ctx: &egui::Context) {
        // First: a finished one no longer keeps the window open.
        ui::apply::poll(self, ctx);
        self.poll_busy();
        if ctx.input(|i| i.viewport().minimized) == Some(true) {
            // No frame does it.
            self.sync_external(ctx, Instant::now());
            self.follow_reloads();
        }
        self.handle_close_request(ctx);
        self.keep_unsaved(ctx, Instant::now());
    }

    /// Lets the window close, or keeps it open and in sight for what is to be asked or said first.
    fn handle_close_request(&mut self, ctx: &egui::Context) {
        let window = ctx.input(|i| i.viewport().clone());
        if !window.close_requested() || self.dialogs.closing || self.can_close() {
            return;
        }
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        if window.minimized == Some(true) {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        }
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        ctx.request_repaint();
    }

    /// Whether nothing is lost by closing now; if not, the window says why or asks.
    fn can_close(&mut self) -> bool {
        // The elevated helper may be changing the install: its outcome must be seen.
        if self.is_applying() {
            self.status_note = Some("Apply is still running; close once it has finished".into());
            return false;
        }
        if !self.leave_busy() || !ui::inspector::finish_title(self) {
            return false;
        }
        if self.dirty_count() > 0 {
            self.dialogs.unsaved = Some(Pending::Close);
            return false;
        }
        true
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
    /// Before each frame; while the window is minimised this is all that runs.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        #[cfg(windows)]
        if self.owner_window.is_none() {
            self.owner_window = main_hwnd(frame);
        }
        #[cfg(not(windows))]
        let _ = frame;
        self.ctx = ctx.clone();
        self.go_on(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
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
