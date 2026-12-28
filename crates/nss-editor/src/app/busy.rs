//! What the user waits for: a file to be chosen in Windows' own window, a project that opens, a
//! copy. One at a time. It runs beside the window (see [`Work`]), which goes on drawing but takes
//! no input for what is behind (see `ui::busy`). So nothing the work is about changes meanwhile, and
//! what it finds is still about the project that is open. What nobody waits for any more is dropped.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use crate::ask::{AskPath, Question};
use crate::install::state::config_dir;
use crate::projects::{
    CopyReport, copy_config, copy_project, export_zip, new_project, same_folder,
};
use crate::recovery::Kept;
use crate::ui::apply::copy_backup;
use crate::ui::image_picker::FILE_TYPES;
use crate::ui::over::Over;
use crate::ui::project_picture::why_unreadable;
use crate::ui::{file_name, install_folder};
use crate::work::Work;
use crate::workspace::{FromDisk, Workspace};

use super::{App, Pending};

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
    /// What to say.
    pub note: Option<String>,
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
    /// The same, of the config Shell loads now.
    Config,
    Folder,
    Zip,
}

enum Task {
    Asking {
        what: Ask,
        answer: Work<Option<PathBuf>>,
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
    pub path: PathBuf,
    /// Whether files are counted, and the ones done and all of them once that is known.
    pub is_copy: bool,
    pub files: Option<(usize, usize)>,
}

impl Busy {
    fn is_done(&mut self) -> bool {
        match &mut self.task {
            Task::Asking { answer, .. } => answer.is_done(),
            Task::Opening { work, .. } => work.is_done(),
            Task::Copying { work, .. } => work.is_done(),
        }
    }

    /// Nothing is said of a window of Windows' own: it is in sight.
    pub(crate) fn about(&self) -> Option<About> {
        match &self.task {
            Task::Asking { .. } => None,
            Task::Opening { root, .. } => Some(About {
                heading: "Opening the project",
                path: root.clone(),
                is_copy: false,
                files: None,
            }),
            Task::Copying { what, to, work, .. } => Some(About {
                heading: match what {
                    Copy::Project => "Copying the project",
                    Copy::Backup => "Copying the backup",
                    Copy::Config => "Copying Shell's current menu",
                    Copy::Folder | Copy::Zip => "Exporting the project",
                },
                path: to.clone(),
                is_copy: true,
                files: work.progress().so_far(),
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
        let answer = Work::start(&self.ctx, move |_| ask.ask(question, owner));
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
            return;
        }
        let asks = self.dirty_count() > 0;
        self.load(root, then, asks);
    }

    /// Reads `root` to open it, or with `asks` only looks whether it can be: a question about what
    /// is unsaved would be for nothing otherwise.
    pub(super) fn load(&mut self, root: &Path, mut then: Then, asks: bool) {
        let is_new = std::mem::take(&mut then.is_new);
        let open = self.ws.as_ref().filter(|_| then.unless_open);
        let open = open.map(|ws| ws.root().to_path_buf());
        let folder = root.to_path_buf();
        let work = Work::start(&self.ctx, move |_| {
            if is_new {
                new_project(&folder).map_err(|e| format!("Could not create a project: {e}"))?;
            }
            if open.is_some_and(|open| same_folder(&open, &folder)) {
                return Ok(Found::IsOpen);
            }
            if let Some(why) = why_unreadable(&folder) {
                let name = file_name(&folder);
                return Err(format!("Could not open '{name}'. {why}"));
            }
            if asks {
                return Ok(Found::Asks);
            }
            let read = Workspace::read(&folder);
            read.map(|read| Found::Read(Box::new(read)))
                .map_err(|e| format!("Could not open {}: {e}", folder.display()))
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

    /// The user has it stopped. A copy that was just finished stays: it is told as one that is.
    pub(crate) fn cancel_busy(&mut self) {
        if let Some(Busy { task, .. }) = &self.busy
            && let Task::Copying { work, .. } = task
            && !work.progress().stop()
        {
            return;
        }
        match self.busy.take().map(|busy| busy.task) {
            Some(Task::Copying { work, .. }) => {
                self.cancelled.add(work);
                self.status_note = Some("Cancelled; what was copied so far is deleted".into());
            }
            Some(Task::Opening { .. }) => self.status_note = Some("Opening cancelled".into()),
            Some(Task::Asking { .. }) | None => {}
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
        self.busy = None;
        true
    }

    /// Takes the result of what the user waits for, once it is there.
    pub(super) fn poll_busy(&mut self) {
        let Some(Busy { task, .. }) = self.busy.take_if(|busy| busy.is_done()) else {
            return;
        };
        self.ctx.request_repaint();
        match task {
            Task::Asking { what, answer } => {
                let answer = answer.result().ok().flatten();
                if let Some(path) = answer {
                    self.answered(what, &path);
                }
            }
            Task::Opening { root, then, work } => {
                let died = |e| format!("Could not open {}: {e}", root.display());
                match work.result().map_err(died).and_then(|found| found) {
                    Ok(Found::IsOpen) => self.close_over(),
                    Ok(Found::Asks) => self.dialogs.unsaved = Some(Pending::Open(root, then)),
                    Ok(Found::Read(read)) => self.opened(Workspace::new(*read), then),
                    Err(why) => {
                        self.add_error(why);
                        self.status_note = then.note.or(self.status_note.take());
                    }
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
                let from = self.install.as_ref().map(|i| config_dir(i).to_path_buf());
                if from.is_some() {
                    self.copy(Copy::Config, from, path);
                }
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

    fn not_copied(&mut self, what: Copy, why: &io::Error) {
        let what = match what {
            Copy::Project => "copy the project",
            Copy::Backup => "copy the backup",
            Copy::Config => "copy Shell's current menu",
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
            Copy::Backup => return self.open_project(to),
            Copy::Config => {
                let note = Some(config_note(report));
                return self.open_and(
                    to,
                    Then {
                        note,
                        ..Then::default()
                    },
                );
            }
            Copy::Folder => ("Exported", "to a folder"),
            Copy::Zip => ("Exported", "to a zip"),
        };
        let note = Some(report_note(verb, place, report, unsaved));
        if what != Copy::Project {
            self.status_note = note;
        } else {
            // Said once the copy is open.
            self.open_and(
                to,
                Then {
                    note,
                    ..Then::default()
                },
            );
        }
    }

    /// Waits until nothing runs beside the window, as a user would (tests). Whether something did.
    pub fn finish_work(&mut self) -> bool {
        let runs = self.is_busy() || self.is_scanning();
        while self.is_busy() || self.is_scanning() {
            self.poll_busy();
            self.poll_scan();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        runs
    }
}

/// The status note for the copy of Shell's config: that Shell doesn't use it yet, and what isn't in
/// it.
fn config_note(report: &CopyReport) -> String {
    let mut note =
        "This is a copy of Shell's menu. Shell uses it once you choose Apply".to_string();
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
    note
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
