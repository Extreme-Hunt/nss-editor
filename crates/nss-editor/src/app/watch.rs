//! Changes on disk: watching for them and taking them in.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use nss_model::edit::{TextEdit, diff_edit, map_range};
use nss_model::project::read_files;

use crate::watcher::{WatchDirs, Watcher};
use crate::work::Work;
use crate::workspace::{Files, Workspace};

use super::App;

/// How long after a folder could not be watched it is tried again.
pub(super) const WATCH_RETRY: Duration = Duration::from_secs(3);

/// What a look at the disk is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Reach {
    /// Whether other folders are to be watched: links may lead elsewhere.
    Links,
    /// The files, too.
    Files,
}

/// A look under way. `None`: what is watched is still right.
pub(super) type Scan = Work<Option<Scanned>>;

pub(super) struct Scanned {
    dirs: WatchDirs,
    watcher: notify::Result<Watcher>,
    files: Files,
}

impl App {
    /// A reload from disk replaced a document's text behind the app's back: the selection and
    /// caret move with it as with any other edit, so nothing acts on a stale offset. An entry that
    /// is gone, or can't be told from what changed around it (above it and inside it at once), was
    /// not deleted here: no other one is selected for it.
    pub(super) fn follow_reloads(&mut self) {
        let Some(ws) = self.ws.as_mut() else { return };
        for (file, old, new) in ws.take_reloads() {
            let edits: Vec<TextEdit> = diff_edit(&old, &new).into_iter().collect();
            self.here
                .selection
                .take_if(|s| s.file == file && map_range(s.range, &edits).is_none());
            self.follow_edits(&file, &edits, true);
        }
    }

    /// What is about a file whose folder was renamed goes on with it: its tab, the selection and the
    /// failed save.
    fn follow_moves(&mut self) {
        let moves = self.ws.as_mut().map(Workspace::take_moves);
        for (old, new) in moves.unwrap_or_default() {
            let follow = |file: &mut PathBuf| {
                if *file == old {
                    file.clone_from(&new);
                }
            };
            let files = self.tabs.iter_mut().chain(&mut self.active);
            files.chain(&mut self.changed).for_each(follow);
            for state in std::iter::once(&mut self.here).chain(self.away.values_mut()) {
                state.follow(follow);
            }
            let places = [&mut self.cursor, &mut self.caret, &mut self.synced_cursor];
            let places = places.into_iter().flatten();
            places.for_each(|(file, _)| follow(file));
            self.save_errors.retain(|e| e.file != old);
        }
    }

    /// Applies file-system events and the debounced refresh, keeps the watcher
    /// covering every project folder, and drops tabs of files that left. While a press of a button may
    /// still be a click nothing changes, so that it is for the row that was pressed.
    pub(super) fn sync_external(&mut self, ctx: &egui::Context, now: Instant) {
        let waits = self.press.is_on();
        if !waits {
            self.poll_scan();
        }
        let Some(ws) = self.ws.as_mut() else {
            return;
        };
        let watcher = self.watcher.as_ref().filter(|_| !waits);
        let changes = watcher.map(Watcher::poll).unwrap_or_default();
        let changed = !changes.is_empty();
        let mut whole = self.scanned_for.is_none() || self.watch_retry.is_some_and(|at| now >= at);
        // A look at the whole folder finds the other changes, too.
        whole = whole || changes.into_iter().any(|c| ws.handle_fs_change(c));
        if !waits && ws.tick(now) {
            // The text may have changed under a cursor that didn't move
            // (undo, reload, forward delete): derive the selection again.
            self.synced_cursor = None;
        }
        // Its files say nothing until it is back: that is looked for every few seconds.
        whole = whole || (ws.missing().is_some() && self.watch_error.is_none());
        let new_files = self.scanned_for.is_some_and(|f| f != ws.file_set());
        let focused = ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true)));
        // The renaming of the project folder itself is reported by nobody.
        if whole || changed || new_files || focused {
            let reach = if whole { Reach::Files } else { Reach::Links };
            self.scan_due = self.scan_due.max(Some(reach));
        }
        if self.scan.is_none()
            && let Some(reach) = self.scan_due.take()
        {
            self.start_scan(reach);
        }
        if whole || new_files || focused {
            self.refresh_active();
        }
        self.follow_moves();
        let Some(ws) = &self.ws else { return };
        self.tabs.retain(|t| ws.doc(t).is_some());
        if let Some(active) = &self.active
            && !self.tabs.contains(active)
        {
            self.active = self.tabs.last().cloned();
        }
    }

    /// Whether the project's files are being looked at.
    pub(super) fn is_scanning(&self) -> bool {
        self.scan.is_some()
    }

    /// Finds out beside the window which folders to watch. When they are others than before, or
    /// everything is to be looked at (`reach`), watches are set up and then all files read: what
    /// happened before the watches were up is found so.
    fn start_scan(&mut self, reach: Reach) {
        let Some(ws) = &mut self.ws else { return };
        // What went wrong before is over only when all of it goes well.
        let reach = match &self.watch_error {
            Some(_) => Reach::Files,
            None => reach,
        };
        ws.start_look();
        self.scanned_for = Some(ws.file_set());
        self.watch_retry = None;
        let root = ws.root().to_path_buf();
        let unreadable = ws.unreadable().keys().map(PathBuf::as_path);
        let files: Vec<_> = ws
            .files()
            .chain(unreadable)
            .map(Path::to_path_buf)
            .collect();
        let (before, wake) = (self.watched.clone(), self.ctx.clone());
        self.scan = Some(Work::start(&self.ctx, move |_| {
            let dirs = WatchDirs::of(&root, &files, &before);
            if reach == Reach::Links && dirs == before {
                return None;
            }
            let watcher = Watcher::new(&dirs, move || wake.request_repaint());
            Some(Scanned {
                dirs,
                watcher,
                files: read_files(&root),
            })
        }));
    }

    /// Takes in what a look found, once it is done. A folder that can't be watched is reported and
    /// tried again every few seconds.
    pub(super) fn poll_scan(&mut self) {
        let Some(scan) = self.scan.take_if(|scan| scan.is_done()) else {
            return;
        };
        let unseen = |why: String| format!("Changes by other programs may go unnoticed: {why}");
        let failure = match scan.result() {
            Ok(None) => return,
            Ok(Some(found)) => {
                let failure = match &found.watcher {
                    Err(e) => Some(e.to_string()),
                    Ok(w) => w
                        .failed()
                        .first()
                        .map(|(dir, e)| format!("{}: {e}", dir.display())),
                };
                self.watched = found.dirs;
                self.watcher = found.watcher.ok();
                let missing = self.ws.as_mut().and_then(|ws| {
                    ws.take_files(found.files);
                    ws.missing()
                });
                missing.or(failure.map(unseen))
            }
            Err(e) => Some(unseen(e.to_string())),
        };
        self.watch_retry = failure.is_some().then(|| Instant::now() + WATCH_RETRY);
        self.watch_error = failure;
    }
}
