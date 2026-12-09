//! The eframe app: owns the workspace, the open tabs and the UI state, and
//! runs one frame of input handling, external-change syncing and drawing.

use std::collections::{BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, ViewportCommand};
use nss_eval::System;
use nss_model::edit::{EditError, TextEdit, apply_edits, diff_edit, map_range};
use nss_model::edit_entries::{Container, FileMove, allowed_in, delete_entry, insert_entry};
use nss_model::format::{FormatError, FormatOptions, format};
use nss_model::imports::{import_lines, set_import_enabled};
use nss_model::locate::{container_holding, entry_at};
use nss_model::templates::{NewEntry, entry_template, insertion_point};
use nss_model::{Entry, Root};
use rowan::{Direction, TextRange, TextSize};

use crate::config::{
    Backdrop, IndentSetting, PreviewPos, Settings, load_recent, load_settings, push_recent,
    save_settings,
};
use crate::document::EditKind;
use crate::fonts::{FontIndex, ShellFont, set_shell_font};
use crate::highlight::Highlighter;
use crate::icons::IconCache;
use crate::install::{Elevate, FoundBy, Install, RealElevate, active_project};
use crate::preview_cache::FontsPending;
use crate::preview_state::PreviewState;
use crate::projects::{same_folder, window_title};
use crate::ui;
use crate::ui::gutter::GutterCache;
use crate::watcher::{Watcher, watch_dirs};
use crate::workspace::{REFRESH_DELAY, Workspace};

/// The entry selected in the outline, problems list or text: the outline,
/// inspector and cursor all follow it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub file: PathBuf,
    pub range: TextRange,
}

/// The preview's smallest size along the split, and what the editor keeps.
const MIN_PREVIEW_WIDTH: f32 = 240.0;
const MIN_PREVIEW_HEIGHT: f32 = 120.0;
const MIN_EDITOR: f32 = 240.0;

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
    /// Runs relink plans as administrator (`with_elevator`; tests pass a fake).
    pub(crate) elevator: Arc<dyn Elevate>,
    /// Finds the install for the given settings (`with_detector`; `new` finds none, so it
    /// never reads the registry). Used when the user changes the Install folder setting.
    pub(crate) detector: Detector,
    /// The main window's raw handle (HWND), the owner of the UAC prompt; None in tests.
    pub(crate) owner_window: Option<isize>,
    pub(crate) highlighter: Highlighter,
    pub(crate) gutter: GutterCache,
    pub(crate) panels: Panels,
    preview_rect: Option<egui::Rect>,
    /// The last error, shown in the status bar.
    pub(crate) status_error: Option<String>,
    /// The last failed save, shown in the status bar until a save succeeds.
    pub(crate) save_error: Option<String>,
    /// A passing remark in the status bar (e.g. which system item was clicked).
    pub(crate) status_note: Option<String>,
    /// The title last sent to the window (it is sent only when it changes).
    sent_title: String,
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
    format_on_save: bool,
    /// The indent formatting uses (Edit menu; saved in `settings.json`).
    indent: IndentSetting,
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
        let settings = config_dir.as_deref().map(load_settings).unwrap_or_default();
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
            elevator: Arc::new(RealElevate),
            detector: Box::new(|_| None),
            owner_window: None,
            highlighter: Highlighter::default(),
            gutter: GutterCache::default(),
            preview_rect: None,
            panels: Panels {
                left: true,
                right: true,
                bottom: true,
                preview: true,
                preview_pos: settings.preview_pos,
            },
            status_error: None,
            save_error: None,
            status_note: None,
            sent_title: String::new(),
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
        };
        if let Some(root) = project {
            // A failure is already shown in the status bar.
            let _ = app.open_project(&root);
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

    /// Sets the folder for the link history, relink plans and backups.
    pub fn with_data_dir(mut self, dir: PathBuf) -> App {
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
        self.refresh_install_detected();
        self
    }

    /// Whether Shell loads the open project (as of the last `refresh_active`).
    pub(crate) fn project_is_active(&self) -> bool {
        self.root_is_active
    }

    /// Whether the install is the one found through the registry or the default folder, the
    /// only one the elevated helper applies to: Apply, Switch back and Restart Explorer need
    /// it. A hand-picked folder counts when it is that same folder.
    pub(crate) fn install_is_detected(&self) -> bool {
        self.install_detected
    }

    /// Recomputes [`install_is_detected`](Self::install_is_detected). For a hand-picked
    /// install this runs the detector with default settings, so it runs when the install or
    /// detector changes, not every frame.
    fn refresh_install_detected(&mut self) {
        self.install_detected = match &self.install {
            None => false,
            Some(i) if i.found_by != FoundBy::Manual => true,
            Some(i) => (self.detector)(&Settings::default())
                .is_some_and(|d| d.found_by != FoundBy::Manual && same_folder(&d.dir, &i.dir)),
        };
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
        self.refresh_active();
        self.watcher = None;
        self.watched.clear();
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

    /// Changes one setting in `settings.json`, keeping the others as saved (no config folder:
    /// nothing is saved).
    fn save_setting(&mut self, change: impl FnOnce(&mut Settings)) {
        let Some(dir) = &self.config_dir else { return };
        let mut settings = load_settings(dir);
        change(&mut settings);
        if let Err(e) = save_settings(dir, &settings) {
            self.status_error = Some(format!("Could not save the settings: {e}"));
        }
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

    /// The edits that format `file`'s current text with the chosen indent (none for a file the
    /// workspace doesn't hold).
    fn format_edits(&self, file: &Path) -> Result<Vec<TextEdit>, FormatError> {
        let opts = FormatOptions {
            indent: self.indent.indent(),
        };
        match self.ws.as_ref().and_then(|ws| ws.doc(file)) {
            Some(doc) => format(doc.text(), &opts),
            None => Ok(Vec::new()),
        }
    }

    /// Formats `file` as one undo step, through the normal edit path. True when the text
    /// changed.
    fn format_file(&mut self, file: &Path, now: Instant) -> Result<bool, FormatError> {
        let edits = self.format_edits(file)?;
        // The formatter's edits are made for this very text, so applying them cannot fail.
        Ok(!edits.is_empty()
            && self
                .apply_planned(file, &edits, EditKind::Other, now)
                .is_ok())
    }

    /// Edit → Format document: formats the active file as one undo step. A file that cannot be
    /// formatted (parse errors) is left as it is; the status bar says why.
    pub fn format_document(&mut self) {
        let Some(path) = self.active.clone() else {
            return;
        };
        self.status_note = match self.format_file(&path, Instant::now()) {
            Ok(true) => None,
            Ok(false) => Some("Already formatted".into()),
            Err(e) => Some(e.to_string()),
        };
    }

    /// Edit → Format all project files: every file the workspace holds, each as one undo step.
    /// A file with unsaved changes is formatted in the editor and stays unsaved; any other file
    /// is formatted and saved, so it ends formatted on disk. A file that cannot be formatted,
    /// or that would be written through a link out of the project, is skipped; the status bar
    /// lists what changed and what was skipped.
    pub fn format_all(&mut self) {
        let Some(ws) = self.ws.as_ref() else { return };
        let root = ws.root().to_path_buf();
        let real_root = std::fs::canonicalize(&root).ok();
        let files: Vec<PathBuf> = ws.files().map(Path::to_path_buf).collect();
        let now = Instant::now();
        let (mut changed, mut skipped, mut failed) = (Vec::new(), Vec::new(), Vec::new());
        for file in files {
            let name = file
                .strip_prefix(&root)
                .unwrap_or(&file)
                .display()
                .to_string();
            let edits = match self.format_edits(&file) {
                Ok(edits) if edits.is_empty() => continue,
                Ok(edits) => edits,
                Err(e) => {
                    skipped.push(format!("{name} ({})", format_refusal(&e)));
                    continue;
                }
            };
            let save = self
                .ws
                .as_ref()
                .and_then(|ws| ws.doc(&file))
                .is_some_and(|d| !d.is_dirty());
            if save && !resolves_inside(real_root.as_deref(), &file) {
                skipped.push(format!("{name} (a link out of the project)"));
                continue;
            }
            if self
                .apply_planned(&file, &edits, EditKind::Other, now)
                .is_err()
            {
                continue;
            }
            if save
                && let Some(ws) = self.ws.as_mut()
                && let Err(e) = ws.save(&file)
            {
                failed.push(format!("{name}: {e}"));
            }
            changed.push(name);
        }
        let mut note = match changed.len() {
            0 => "No file needed formatting".to_string(),
            1 => format!("Formatted 1 file ({})", changed[0]),
            n => format!("Formatted {n} files ({})", changed.join(", ")),
        };
        if !skipped.is_empty() {
            note.push_str(&format!(
                "; skipped {}: {}",
                skipped.len(),
                skipped.join(", ")
            ));
        }
        self.status_note = Some(note);
        if !failed.is_empty() {
            self.save_error = Some(format!("Could not save {}", failed.join("; ")));
        }
    }

    /// With format on save on, formats `files` before they are written, each as one undo step.
    /// A file that cannot be formatted is saved as it is (saving never fails because formatting
    /// does); the status bar says why.
    fn format_for_save(&mut self, files: &[PathBuf]) {
        if !self.format_on_save {
            return;
        }
        let now = Instant::now();
        let mut refused = Vec::new();
        for file in files {
            if let Err(e) = self.format_file(file, now) {
                refused.push((file, e));
            }
        }
        let root = self.ws.as_ref().map(|ws| ws.root().to_path_buf());
        let name = |f: &Path| {
            let rel = root.as_deref().and_then(|r| f.strip_prefix(r).ok());
            rel.unwrap_or(f).display().to_string()
        };
        self.status_note = match refused.as_slice() {
            [] => None,
            [(_, e)] if files.len() == 1 => Some(format!("Not formatted: {}", format_refusal(e))),
            _ => {
                let list: Vec<String> = refused
                    .iter()
                    .map(|(f, e)| format!("{}: {}", name(f), format_refusal(e)))
                    .collect();
                Some(format!("Not formatted: {}", list.join("; ")))
            }
        };
    }

    fn write_active(&mut self) {
        let (Some(ws), Some(path)) = (self.ws.as_mut(), self.active.as_ref()) else {
            return;
        };
        self.save_error = ws
            .save(path)
            .err()
            .map(|e| format!("Could not save {}: {e}", path.display()));
    }

    /// Save (or Save all) as the user asked for it: when that saved changes of the project
    /// Shell loads, the Reload Shell prompt opens (unless ticked off for the session).
    pub(crate) fn user_save(&mut self, all: bool) {
        // Formatted first, so a file only formatting changed counts as saved changes.
        let files = match &self.ws {
            Some(ws) if all => ws.dirty_files(),
            _ => self.active.iter().cloned().collect(),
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
            self.save_error.is_none()
        };
        if dirty && saved && self.root_is_active && !self.shell_log.dont_ask_after_save {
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
        let Some(doc) = ws.doc_mut(path) else {
            return;
        };
        let old = doc.text().to_string();
        if !step(doc) {
            return;
        }
        let edits: Vec<TextEdit> = diff_edit(&old, doc.text()).into_iter().collect();
        let path = doc.path().to_path_buf();
        ws.edited(now);
        self.follow_edits(&path, &edits, true);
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
        // A reload since the last frame (e.g. a conflict's "Reload") before any key acts.
        self.follow_reloads();
        // Before any TextEdit is drawn, so egui's own undo never sees these keys.
        self.handle_shortcuts(&ctx, now);
        self.sync_external(&ctx, now);
        self.follow_reloads();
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
            self.preview_rect = None;
            if self.panels.preview && self.ws.is_some() {
                self.show_preview_panel(ui);
            }
            ui::tabs::show(self, ui);
            ui::editor::show(self, ui, now);
        });
        // One modal at a time; a queued conflict waits for the unsaved prompt.
        if self.dialogs.unsaved.is_some() {
            ui::unsaved_prompt(self, &ctx);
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

        if self.ws.as_ref().is_some_and(Workspace::refresh_pending) {
            ctx.request_repaint_after(REFRESH_DELAY);
        }
    }

    /// The preview, docked to the chosen side of the central area. Each side has its own panel
    /// id, so egui remembers one size per orientation. The editor keeps `MIN_EDITOR` along the
    /// split axis; in a window too small for both, the preview keeps its minimum.
    fn show_preview_panel(&mut self, ui: &mut egui::Ui) {
        let pos = self.panels.preview_pos;
        let area = ui.available_size();
        let (min, default, along): (f32, f32, f32) = match pos {
            PreviewPos::Top | PreviewPos::Bottom => (MIN_PREVIEW_HEIGHT, 380.0, area.y),
            PreviewPos::Left | PreviewPos::Right => (MIN_PREVIEW_WIDTH, 420.0, area.x),
        };
        let max = (along - MIN_EDITOR).max(min);
        let panel = |id: &'static str, side: fn(&'static str) -> egui::Panel| {
            side(id)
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

    /// Whether a modal dialog (unsaved changes, Apply, Switch back, Reload, Install folder or
    /// a conflict) is up.
    fn modal_open(&self) -> bool {
        self.dialogs.unsaved.is_some()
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
        // Most specific first: `consume_shortcut` ignores extra Shift.
        let (redo, undo, save_all, save, format) = ctx.input_mut(|i| {
            let redo = i.consume_shortcut(&REDO_SHIFT_Z) | i.consume_shortcut(&REDO_Y);
            let undo = i.consume_shortcut(&UNDO);
            let save_all = i.consume_shortcut(&SAVE_ALL);
            let save = i.consume_shortcut(&SAVE);
            let format = i.consume_shortcut(&FORMAT);
            (redo, undo, save_all, save, format)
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

/// Why a file was not formatted, as the status bar puts it after "Not formatted: ".
fn format_refusal(e: &FormatError) -> String {
    match e {
        FormatError::ParseErrors { errors } => {
            format!(
                "fix {errors} error{} first",
                if *errors == 1 { "" } else { "s" }
            )
        }
        FormatError::BadIndent => "the indent must be at least one space".into(),
    }
}

/// Whether `file`, links resolved, lies inside the project folder `real_root` (also resolved).
fn resolves_inside(real_root: Option<&Path>, file: &Path) -> bool {
    match (real_root, std::fs::canonicalize(file)) {
        (Some(root), Ok(real)) => real.starts_with(root),
        _ => false,
    }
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
