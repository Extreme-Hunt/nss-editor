//! Changes on disk: watching for them and taking them in.

use std::time::{Duration, Instant};

use eframe::egui::{self};
use nss_model::edit::{TextEdit, diff_edit, map_range};

use crate::watcher::{WatchDirs, Watcher};

use super::App;
use super::layout::click_is_on;

/// How long after a folder could not be watched it is tried again.
pub(super) const WATCH_RETRY: Duration = Duration::from_secs(3);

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

    /// Applies file-system events and the debounced refresh, keeps the watcher
    /// covering every project folder, and drops tabs of files that left.
    pub(super) fn sync_external(&mut self, ctx: &egui::Context, now: Instant) {
        let Some(ws) = self.ws.as_mut() else {
            return;
        };
        let mut changed = false;
        let mut again = self.watched.is_none() || self.watch_retry.is_some_and(|at| now >= at);
        let waits = click_is_on(ctx);
        if let Some(w) = self.watcher.as_ref().filter(|_| !waits) {
            for c in w.poll() {
                changed = true;
                if ws.handle_fs_change(c) {
                    // Every file was looked at again, so the other changes are in too.
                    again = true;
                    break;
                }
            }
        }
        if !waits && ws.tick(now) {
            // The text may have changed under a cursor that didn't move
            // (undo, reload, forward delete): derive the selection again.
            self.synced_cursor = None;
        }
        let files = ws.file_set();
        let new_files = self.watched.as_ref().is_some_and(|(_, f)| *f != files);
        let focused = ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true)));
        if again || changed || self.watched.as_ref().is_none_or(|(_, f)| *f != files) {
            let (before, _) = self.watched.take().unwrap_or_default();
            let dirs = WatchDirs::of(ws, &before);
            if again || dirs != before {
                self.watch(&dirs, ctx, now);
            }
            self.watched = Some((dirs, files));
        }
        if again || new_files || focused {
            self.refresh_active();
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
    pub(super) fn watch(&mut self, dirs: &WatchDirs, ctx: &egui::Context, now: Instant) {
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
}
