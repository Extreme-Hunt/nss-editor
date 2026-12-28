//! What the user waits for: a file to be chosen in Windows' own window, a project that opens, a
//! copy. One at a time. It runs beside the window (see [`Work`]), which goes on drawing but takes
//! no input for what is behind (see `ui::busy`). So nothing the work is about changes meanwhile, and
//! what it finds is still about the project that is open. What nobody waits for any more is dropped.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::ask::{self, AskPath, Question};
use crate::config_file::copy_config_file;
use crate::projects::{
    CopyReport, copy_backup, copy_config, copy_project, export_zip, new_project, require_empty,
    same_folder,
};
use crate::recovery::Kept;
use crate::ui::image_picker::FILE_TYPES;
use crate::ui::over::Over;
use crate::ui::project_picture::why_unreadable;
use crate::ui::{file_name, install_folder};
use crate::work::{Progress, Work};
use crate::workspace::{FromDisk, Workspace};

use super::{App, Pending};

/// How long Windows may take to open its dialog before it is said that it is awaited: a drive that
/// doesn't answer can hold it up for good.
pub(crate) const DIALOG_WAIT: Duration = Duration::from_secs(5);

/// The file or folder that was chosen, if any.
pub(crate) type Answer = io::Result<Option<PathBuf>>;

/// What a file or folder is chosen for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ask {
    OpenFolder,
    NewProject,
    CopyProject,
    /// Where Shell's config is copied to.
    ShellConfig,
    ExportFolder,
    ExportZip,
    /// The backup folder that is copied to a new project.
    CopyBackup(PathBuf),
    InstallFolder,
    /// The icon file on the open page.
    Icon,
    Backdrop,
}

impl Ask {
    fn question(&self) -> Question {
        match self {
            Ask::ExportZip => Question::Save {
                name: "Zip archive",
                types: &["zip"],
                file: "project.zip",
            },
            Ask::Icon => Question::File {
                name: "Images and icons",
                types: &FILE_TYPES,
            },
            Ask::Backdrop => Question::File {
                name: "Images",
                types: &["png", "jpg", "jpeg", "bmp"],
            },
            _ => Question::Folder,
        }
    }
}

/// What else is done with a project that is opened.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Then {
    /// It is made first, in an empty folder.
    pub is_new: bool,
    /// The project that is open is not opened again: the page it was chosen on goes.
    pub unless_open: bool,
    /// The file to show.
    pub file: Option<PathBuf>,
    /// The unsaved texts to put back, and the file they are kept in.
    pub restore: Option<(PathBuf, Kept)>,
    /// What to say once it is open, and what when it isn't after all.
    pub note: Option<String>,
    pub unopened: Option<String>,
}

/// What became of opening a project.
enum Found {
    /// It is the one that is open.
    IsOpen,
    /// It can be opened, once the user was asked about what is unsaved.
    Asks,
    Read(Box<FromDisk>),
}

/// What a copy is made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Copy {
    /// To go on in it.
    Project,
    /// The same, of a backup of the install's.
    Backup,
    /// The same, of the config in Shell's folder.
    Config,
    /// The same, of the file that the registry says Shell loads.
    ConfigFile,
    Folder,
    Zip,
}

enum Task {
    Asking {
        what: Ask,
        answer: Work<Answer>,
    },
    Opening {
        root: PathBuf,
        then: Then,
        work: Work<Result<Found, String>>,
    },
    Copying {
        what: Copy,
        to: PathBuf,
        /// Unsaved changes, which are not in it.
        unsaved: bool,
        work: Work<io::Result<CopyReport>>,
    },
}

pub(crate) struct Busy {
    task: Task,
    pub since: Instant,
    /// The user tried to close the window.
    pub keeps_open: bool,
}

/// What `ui::busy` says of the work.
pub(crate) struct About {
    pub heading: &'static str,
    pub what: What,
}

pub(crate) enum What {
    /// Windows' dialog, which isn't there yet.
    Dialog,
    Opening(PathBuf),
    /// Where to, and the files done and all of them once that is known.
    Copying(PathBuf, Option<(usize, usize)>),
}

impl Busy {
    fn is_done(&mut self) -> bool {
        match &mut self.task {
            Task::Asking { answer, .. } => answer.is_done(),
            Task::Opening { work, .. } => work.is_done(),
            Task::Copying { work, .. } => work.is_done(),
        }
    }

    /// How long Windows' dialog is awaited. `None` once it is in sight, or when none is.
    pub(crate) fn waits_for_dialog(&self) -> Option<Duration> {
        match &self.task {
            Task::Asking { answer, .. } if !answer.progress().is_in_sight() => {
                Some(self.since.elapsed())
            }
            _ => None,
        }
    }

    /// Nothing is said of a dialog of Windows' own that is in sight, or may be in a moment.
    pub(crate) fn about(&self) -> Option<About> {
        match &self.task {
            Task::Asking { .. } => {
                let is_late = self.waits_for_dialog().is_some_and(|w| w >= DIALOG_WAIT);
                is_late.then_some(About {
                    heading: "Waiting for Windows",
                    what: What::Dialog,
                })
            }
            Task::Opening { root, .. } => Some(About {
                heading: "Opening the project",
                what: What::Opening(root.clone()),
            }),
            Task::Copying { what, to, work, .. } => Some(About {
                heading: match what {
                    Copy::Project => "Copying the project",
                    Copy::Backup => "Copying the backup",
                    Copy::Config | Copy::ConfigFile => "Copying Shell's current menu",
                    Copy::Folder | Copy::Zip => "Exporting the project",
                },
                what: What::Copying(to.clone(), work.progress().so_far()),
            }),
        }
    }
}

impl App {
    /// Sets what asks for files and folders (tests pass one that answers without a window).
    pub fn with_ask(mut self, ask: Box<dyn AskPath>) -> App {
        self.ask = Arc::from(ask);
        self
    }

    /// Whether the window waits for something it was asked to do.
    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }

    fn start(&mut self, task: Task) {
        self.busy = Some(Busy {
            task,
            since: Instant::now(),
            keeps_open: false,
        });
        self.ctx.request_repaint();
    }

    /// Has the user choose a file or folder for `what`.
    pub(crate) fn ask(&mut self, what: Ask) {
        if self.is_busy() || self.is_applying() {
            return;
        }
        let (ask, owner, question) = (self.ask.clone(), self.owner_window, what.question());
        let answer = Work::start(&self.ctx, move |progress| {
            ask.ask(question, owner, progress)
        });
        self.start(Task::Asking { what, answer });
    }

    /// Opens `root` as the project; the current one stays until it is there. While that one has
    /// unsaved changes it first asks (Save all, Discard, Cancel). Errors go to the status bar. A
    /// title typed for one of Windows' entries is written first; one that is refused is said there,
    /// and nothing is opened.
    pub fn open_project(&mut self, root: &Path) {
        self.open_and(root, Then::default());
    }

    pub(crate) fn open_and(&mut self, root: &Path, then: Then) {
        // Nothing in the window asks for it while it is applying or busy.
        if self.is_applying() || self.is_busy() || !crate::ui::inspector::finish_title(self) {
            return self.not_opened(then);
        }
        let asks = self.dirty_count() > 0;
        self.load(root, then, asks);
    }

    /// Reads `root` to open it, or with `asks` only looks whether it can be: a question about what
    /// is unsaved would be for nothing otherwise.
    pub(super) fn load(&mut self, root: &Path, then: Then, asks: bool) {
        let is_new = then.is_new;
        let open = self.ws.as_ref().filter(|_| then.unless_open);
        let open = open.map(|ws| ws.root().to_path_buf());
        let folder = root.to_path_buf();
        let work = Work::start(&self.ctx, move |progress| match is_new {
            true => find_new(&folder, asks, progress),
            false => find(&folder, open.as_deref(), asks),
        });
        // What is found meanwhile is not about the project before.
        self.status_error = None;
        let root = root.to_path_buf();
        self.start(Task::Opening { root, then, work });
    }

    /// Copies the project into `dir` and opens the copy.
    pub fn copy_and_open(&mut self, dir: &Path) {
        self.copy(Copy::Project, None, dir);
    }

    /// Copies the open project, or the folder `from`, to `to`. It is what is on disk, so unsaved
    /// changes are left out (and the note says so).
    fn copy(&mut self, what: Copy, from: Option<PathBuf>, to: &Path) {
        let project = self.ws.as_ref().map(|ws| ws.root().to_path_buf());
        let Some(from) = from.or(project).filter(|_| !self.is_busy()) else {
            return;
        };
        let to = to.to_path_buf();
        let dest = to.clone();
        let work = Work::start(&self.ctx, move |progress| match what {
            Copy::Project | Copy::Folder => copy_project(&from, &dest, progress),
            Copy::Backup => copy_backup(&from, &dest, progress),
            Copy::Config => copy_config(&from, &dest, progress),
            Copy::ConfigFile => copy_config_file(&from, &dest, progress),
            Copy::Zip => export_zip(&from, &dest, progress),
        });
        let unsaved = self.dirty_count() > 0;
        self.start(Task::Copying {
            what,
            to,
            unsaved,
            work,
        });
    }

    /// The user has it stopped. A copy or a new project that was just finished stays: it is told as
    /// one that is.
    pub(crate) fn cancel_busy(&mut self) {
        let (stopped, note) = match self.busy.as_ref().map(|busy| &busy.task) {
            Some(Task::Copying { work, .. }) => (
                work.progress().stop(),
                Some("Cancelled; what was copied so far is deleted"),
            ),
            Some(Task::Opening { work, .. }) => (work.progress().stop(), Some("Opening cancelled")),
            Some(Task::Asking { .. }) | None => (true, None),
        };
        if stopped {
            self.status_note = note.map(Into::into).or(self.status_note.take());
            self.give_up();
        }
    }

    /// Nobody waits any more for what runs. What it made is taken away before the app ends, and
    /// Windows' dialog closed should it still come.
    fn give_up(&mut self) {
        match self.busy.take().map(|busy| busy.task) {
            Some(Task::Copying { work, .. }) => self.cancelled.add(work),
            Some(Task::Opening { work, then, .. }) => {
                if then.is_new {
                    self.cancelled.add(work);
                }
                self.not_opened(then);
            }
            Some(Task::Asking { answer, .. }) => {
                answer.progress().stop();
                ask::let_go(self.owner_window);
                self.late.push(answer);
            }
            None => {}
        }
    }

    /// Says what is so without the project that was to be opened.
    pub(crate) fn not_opened(&mut self, then: Then) {
        let note = then.unopened.or(then.note);
        self.status_note = note.or(self.status_note.take());
    }

    /// Keeps Windows from taking the window's input away for a dialog that isn't there: one that is
    /// awaited for long, or was given up.
    fn stay_usable(&mut self) {
        const LOOK_EVERY: Duration = Duration::from_millis(500);
        self.late.retain_mut(|answer| !answer.is_done());
        let waits = self.busy.as_ref().and_then(Busy::waits_for_dialog);
        if !self.late.is_empty() || waits.is_some_and(|w| w >= DIALOG_WAIT) {
            ask::let_go(self.owner_window);
            self.ctx.request_repaint_after(LOOK_EVERY);
        } else if let Some(waited) = waits {
            self.ctx.request_repaint_after(DIALOG_WAIT - waited);
        }
    }

    /// Whether the window can close as far as this goes: a copy would be left half done. A file
    /// or project nobody waits for any more is none.
    pub(super) fn leave_busy(&mut self) -> bool {
        if let Some(busy) = &mut self.busy
            && let Task::Copying { .. } = busy.task
        {
            busy.keeps_open = true;
            return false;
        }
        self.give_up();
        true
    }

    /// Takes the result of what the user waits for, once it is there.
    pub(super) fn poll_busy(&mut self) {
        self.stay_usable();
        let Some(Busy { task, .. }) = self.busy.take_if(|busy| busy.is_done()) else {
            return;
        };
        self.ctx.request_repaint();
        match task {
            Task::Asking { what, answer } => {
                // Windows does so itself, unless the thread stopped before.
                ask::let_go(self.owner_window);
                match answer.result().and_then(|answer| answer) {
                    Ok(Some(path)) => self.answered(what, &path),
                    Ok(None) => {}
                    Err(why) => self.not_asked(&why),
                }
            }
            Task::Opening { root, then, work } => {
                let died = |e| format!("Could not open {}: {e}", root.display());
                match work.result().map_err(died).and_then(|found| found) {
                    Ok(Found::IsOpen) => self.close_over(),
                    Ok(Found::Asks) => {
                        self.dialogs.unsaved = Some(Pending::Open(root, Box::new(then)))
                    }
                    Ok(Found::Read(read)) => self.opened(Workspace::new(*read), then),
                    Err(why) => match then.unopened {
                        // Not as a note, which is cut off at the end of its line.
                        Some(more) => {
                            let why = why.trim_end_matches('.');
                            self.add_error(format!("{why}. {more}"));
                        }
                        None => {
                            self.add_error(why);
                            self.not_opened(then);
                        }
                    },
                }
            }
            Task::Copying {
                what,
                to,
                unsaved,
                work,
            } => match work.result().and_then(|report| report) {
                Ok(report) => self.copied(what, &to, &report, unsaved),
                Err(e) => self.not_copied(what, &e),
            },
        }
    }

    fn answered(&mut self, what: Ask, path: &Path) {
        match what {
            Ask::OpenFolder => self.open_project(path),
            Ask::NewProject => self.open_and(
                path,
                Then {
                    is_new: true,
                    ..Then::default()
                },
            ),
            Ask::CopyProject => self.copy_and_open(path),
            Ask::ShellConfig => {
                let Some(install) = &self.install else { return };
                let (what, from) = match &install.config_override {
                    Some(file) => (Copy::ConfigFile, file),
                    None => (Copy::Config, &install.dir),
                };
                let from = from.clone();
                self.copy(what, Some(from), path);
            }
            Ask::ExportFolder => self.copy(Copy::Folder, None, path),
            Ask::ExportZip => self.copy(Copy::Zip, None, path),
            Ask::CopyBackup(backup) => self.copy(Copy::Backup, Some(backup), path),
            Ask::InstallFolder => install_folder::chosen(self, path),
            Ask::Icon => {
                if let Some(Over::Icon(page)) = &mut self.over {
                    page.file_chosen(path);
                }
            }
            Ask::Backdrop => self.set_backdrop(crate::config::Backdrop::Image(path.into())),
        }
    }

    /// Says that Windows' dialog could not be opened, where the user asked for it.
    fn not_asked(&mut self, why: &io::Error) {
        let why = format!("Windows could not open its file dialog: {why}");
        match (&mut self.dialogs.install_folder, &mut self.over) {
            (Some(dialog), _) => dialog.error = Some(why),
            (None, Some(Over::Apply(page))) => page.copy_failed(why),
            _ => self.add_error(why),
        }
    }

    fn not_copied(&mut self, what: Copy, why: &io::Error) {
        let what = match what {
            Copy::Project => "copy the project",
            Copy::Backup => "copy the backup",
            Copy::Config | Copy::ConfigFile => "copy Shell's current menu",
            Copy::Folder | Copy::Zip => "export",
        };
        let why = format!("Could not {what}: {why}");
        match &mut self.over {
            Some(Over::Apply(page)) => page.copy_failed(why),
            _ => self.status_error = Some(why),
        }
    }

    fn copied(&mut self, what: Copy, to: &Path, report: &CopyReport, unsaved: bool) {
        self.succeeded();
        let (verb, place) = match what {
            Copy::Project => ("Copied", "to the new project"),
            Copy::Backup => return self.open_copy(to, None, "The backup was copied"),
            Copy::Config | Copy::ConfigFile => {
                let install = self.install.as_ref();
                let file = install.and_then(|install| install.config_override.as_deref());
                let note = config_note(report, file);
                return self.open_copy(to, Some(note), "Shell's menu was copied");
            }
            Copy::Folder => ("Exported", "to a folder"),
            Copy::Zip => ("Exported", "to a zip"),
        };
        let note = report_note(verb, place, report, unsaved);
        if what != Copy::Project {
            self.status_note = Some(note);
        } else {
            let copied = note.clone();
            self.open_copy(to, Some(note), &copied);
        }
    }

    /// Opens the copy in `to`, and says `note` then. When it isn't opened after all, `copied` is said
    /// with where it is: `note` would be taken for the project that stays open.
    fn open_copy(&mut self, to: &Path, note: Option<String>, copied: &str) {
        let unopened = format!("{copied} to {}, which is not open", to.display());
        self.open_and(
            to,
            Then {
                note,
                unopened: Some(unopened),
                ..Then::default()
            },
        );
    }

    /// Waits until nothing runs beside the window, as a user would (tests). Whether something did.
    ///
    /// # Panics
    /// When it takes longer than a minute, saying what still runs.
    pub fn finish_work(&mut self) -> bool {
        self.finish_work_within(Duration::from_secs(60))
    }

    fn finish_work_within(&mut self, limit: Duration) -> bool {
        let started = Instant::now();
        let runs = self.is_busy() || self.is_scanning();
        while self.is_busy() || self.is_scanning() {
            let still = started.elapsed() < limit;
            assert!(still, "after {limit:?} this still runs: {}", self.running());
            self.poll_busy();
            self.poll_scan();
            std::thread::sleep(Duration::from_millis(1));
        }
        runs
    }

    fn running(&self) -> String {
        let task = self.busy.as_ref().map(|busy| match &busy.task {
            Task::Asking { what, .. } => format!("asking for {what:?}"),
            Task::Opening { root, .. } => format!("opening {}", root.display()),
            Task::Copying { what, to, .. } => format!("copying ({what:?}) to {}", to.display()),
        });
        let scan = self.is_scanning().then(|| "looking at the files".into());
        task.into_iter().chain(scan).collect::<Vec<_>>().join(", ")
    }
}

/// The status note for the copy of Shell's config: that Shell doesn't use it yet, what isn't in it,
/// and what came from elsewhere. With a `file` that the registry names Apply changes nothing.
fn config_note(report: &CopyReport, file: Option<&Path>) -> String {
    let mut note = match file {
        None => "This is a copy of Shell's menu. Shell uses it once you choose Apply".to_string(),
        Some(file) => format!(
            "This is a copy of Shell's menu. Shell goes on reading {}, as the config value in the \
             registry says",
            file.display()
        ),
    };
    if !report.linked.is_empty() {
        let linked = few_names(&report.linked);
        note.push_str(&format!(
            ". It holds files from elsewhere, which these link to: {linked}"
        ));
    }
    if !report.skipped.is_empty() {
        let skipped = few_names(&report.skipped);
        note.push_str(&format!(
            ". Not copied, as these links lead back or can't be read: {skipped}"
        ));
    }
    if !report.left_out.is_empty() {
        let left_out: Vec<_> = report.left_out.iter().map(PathBuf::from).collect();
        note.push_str(&format!(
            ". Left out, as they are no part of the menu: {}",
            few_names(&left_out)
        ));
    }
    if file.is_some() {
        note.push_str(
            ". Only the files that the config names by a relative path were copied; others it needs \
             may be missing",
        );
    }
    note
}

/// Reads the project in `folder`, unless it is the one that is `open`; with `asks` only looks whether
/// it can be read.
fn find(folder: &Path, open: Option<&Path>, asks: bool) -> Result<Found, String> {
    if open.is_some_and(|open| same_folder(open, folder)) {
        return Ok(Found::IsOpen);
    }
    if let Some(why) = why_unreadable(folder) {
        let name = file_name(folder);
        return Err(format!("Could not open '{name}'. {why}"));
    }
    if asks {
        return Ok(Found::Asks);
    }
    let read = Workspace::read(folder);
    read.map(|read| Found::Read(Box::new(read)))
        .map_err(|e| format!("Could not open {}: {e}", folder.display()))
}

/// Makes a project in `folder` and reads it; with `asks` only looks whether it can be made. One that
/// can't be opened or was cancelled meanwhile is taken away again.
fn find_new(folder: &Path, asks: bool, progress: &Progress) -> Result<Found, String> {
    let not_made = |e| format!("Could not create a project: {e}");
    if asks {
        return require_empty(folder)
            .map(|()| Found::Asks)
            .map_err(not_made);
    }
    let made = new_project(folder).map_err(not_made)?;
    let found = find(folder, None, false);
    let found = found.and_then(|found| progress.finish().map(|()| found).map_err(not_made));
    if found.is_err() {
        made.take_away();
    }
    found
}

/// The status note for a finished copy or export: what was done, what was left out, and what came
/// from outside of the project.
fn report_note(verb: &str, to: &str, report: &CopyReport, unsaved: bool) -> String {
    let mut note = format!("{verb} {} files {to}", report.files.len());
    if !report.skipped.is_empty() {
        let left_out = few_names(&report.skipped);
        note.push_str(&format!(
            ", without {left_out} (links that lead back or can't be read)"
        ));
    }
    if unsaved {
        note.push_str(" (unsaved changes are not included)");
    }
    if !report.linked.is_empty() {
        let linked = few_names(&report.linked);
        note.push_str(&format!(
            ". It holds files from outside the project, which these link to: {linked}"
        ));
    }
    note
}

/// The first of `paths` by name, and how many more there are.
fn few_names(paths: &[PathBuf]) -> String {
    const SHOWN: usize = 5;
    let names = paths.iter().take(SHOWN).map(|p| p.display().to_string());
    let mut out = names.collect::<Vec<_>>().join(", ");
    if let Some(more) = paths.len().checked_sub(SHOWN).filter(|n| *n > 0) {
        out.push_str(&format!(" and {more} more"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Never answers, as when Windows' dialog hangs.
    struct Hangs;

    impl AskPath for Hangs {
        fn ask(&self, _: Question, _: Option<isize>, progress: &Arc<Progress>) -> Answer {
            while progress.go_on().is_ok() {
                std::thread::sleep(Duration::from_millis(1));
            }
            std::thread::sleep(Duration::from_millis(200));
            Ok(None)
        }
    }

    #[test]
    #[should_panic(expected = "this still runs: asking for OpenFolder")]
    fn waiting_for_what_never_ends_says_what_it_is() {
        let mut app = App::new(None, None).with_ask(Box::new(Hangs));
        app.ask(Ask::OpenFolder);
        app.finish_work_within(Duration::from_millis(50));
    }

    #[cfg(windows)]
    #[test]
    fn a_window_without_its_dialog_takes_input_again() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled};
        use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow};
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let none = std::ptr::null_mut();
        let no_name = std::ptr::null();
        // SAFETY: a NUL-terminated class of Windows' own, and a window that is never shown.
        let window = unsafe {
            let class = class.as_ptr();
            CreateWindowExW(
                0,
                class,
                no_name,
                0,
                0,
                0,
                1,
                1,
                none,
                none,
                none,
                no_name.cast(),
            )
        };
        assert!(!window.is_null());
        // SAFETY: the window is there until the end of the test.
        let disable = || unsafe { EnableWindow(window, 0) };
        let is_enabled = || unsafe { IsWindowEnabled(window) != 0 };

        let mut app = App::new(None, None).with_ask(Box::new(Hangs));
        app.owner_window = Some(window as isize);
        app.ask(Ask::OpenFolder);
        disable();
        app.poll_busy();
        assert!(!is_enabled(), "it may still come in a moment");
        app.busy.as_mut().unwrap().since -= DIALOG_WAIT;
        app.poll_busy();
        assert!(is_enabled() && app.is_busy());
        disable();
        app.cancel_busy();
        assert!(is_enabled() && !app.is_busy());
        // Windows may only come to it now.
        disable();
        app.poll_busy();
        assert!(is_enabled());
        while !app.late.is_empty() {
            app.poll_busy();
        }
        // SAFETY: made above, on this thread.
        unsafe { DestroyWindow(window) };
    }

    #[test]
    fn a_cancelled_new_project_is_taken_away() {
        let td = tempfile::tempdir().unwrap();
        // One folder the app makes, and one that was there.
        let (made, there) = (td.path().join("new"), td.path().join("there"));
        std::fs::create_dir(&there).unwrap();
        let cancelled = Progress::default();
        cancelled.stop();
        for folder in [&made, &there] {
            assert!(find_new(folder, false, &cancelled).is_err());
        }
        assert!(!made.exists());
        assert_eq!(std::fs::read_dir(&there).unwrap().count(), 0);
        let progress = Progress::default();
        assert!(matches!(find_new(&made, true, &progress), Ok(Found::Asks)));
        assert!(!made.exists());
        assert!(find_new(&made, false, &progress).is_ok());
        assert!(made.join("shell.nss").exists() && !progress.stop());
    }
}
