//! Opening projects and files, saving, and the copy kept for after a crash.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui::{self};

use crate::config::push_recent;
use crate::preview_state::PreviewState;
use crate::recovery::{self};
use crate::ui;
use crate::workspace::Workspace;

use super::columns::ColumnsState;
use super::{App, Pending, SaveError, Tab, TabState};

/// The nearest folder above `file` that holds a `shell.nss`.
fn project_root_of(file: &Path) -> Option<&Path> {
    file.ancestors()
        .skip(1)
        // Not where it leads: that is checked when it is opened.
        .find(|dir| {
            let shell = dir.join("shell.nss").symlink_metadata();
            shell.is_ok_and(|m| !m.is_dir())
        })
}

impl App {
    /// Opens what the command line names: a project folder, or a file (as "Open with" passes it)
    /// with the project it belongs to. A failure is shown in the status bar.
    pub(super) fn open_argument(&mut self, path: &Path) {
        if !path.is_file() {
            let _ = self.open_project(path);
            return;
        }
        let file = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        match project_root_of(&file) {
            Some(root) => {
                if self.open_project(root).is_ok() {
                    self.open_file(&file);
                }
            }
            None => {
                self.status_error = Some(format!(
                    "Could not open {}: it belongs to no project (no shell.nss in its folder or above)",
                    file.display()
                ));
            }
        }
    }

    /// Opens `root` as the project, replacing the current one. While the
    /// current project has unsaved changes it first asks (Save all, Discard,
    /// Cancel) and opens after the answer; `Ok` then means the question is up.
    /// Errors also go to the status bar. A title typed for one of Windows' entries is written
    /// first; one that is refused is said there, and nothing is opened.
    pub fn open_project(&mut self, root: &Path) -> io::Result<()> {
        if self.is_applying() {
            // Nothing in the window asks for it then.
            return Ok(());
        }
        if !ui::inspector::finish_title(self) {
            return Ok(());
        }
        if self.dirty_count() > 0 {
            self.dialogs.unsaved = Some(Pending::Open(root.to_path_buf(), None));
            return Ok(());
        }
        self.open_project_now(root)
    }

    /// Opens `root`, dropping any unsaved changes of the current project.
    pub(super) fn open_project_now(&mut self, root: &Path) -> io::Result<()> {
        let result = self.try_open_project(root);
        if let Err(e) = &result {
            self.status_error = Some(format!("Could not open {}: {e}", root.display()));
        }
        result
    }

    pub(super) fn try_open_project(&mut self, root: &Path) -> io::Result<()> {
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
        self.drop_over();
        self.here = TabState::default();
        self.away.clear();
        self.column_path.clear();
        self.columns = ColumnsState::default();
        self.left_title = None;
        self.text = Default::default();
        self.search.forget();
        self.pending_cursor = None;
        self.pending_anchor = None;
        self.pending_focus = false;
        self.cursor = None;
        self.caret = None;
        self.synced_cursor = None;
        self.cursor_fix = None;
        self.changed.clear();
        self.typing_target = None;
        self.key_targets.clear();
        self.dialogs.diff = None;
        if self.tab == Tab::Text {
            self.open_some_file();
        }
        Ok(())
    }

    /// Opens a tab for a project file (or activates its tab), as the user's choice: Undo, Redo and
    /// Save are for it then.
    pub fn open_file(&mut self, path: &Path) {
        if let Some(path) = self.show_file(path) {
            self.turn_to(&path);
        }
    }

    /// [`Self::open_file`] on the way to something else. The file, if there is one.
    pub(super) fn show_file(&mut self, path: &Path) -> Option<PathBuf> {
        let path = self.ws.as_ref()?.doc(path)?.path().to_path_buf();
        if !self.tabs.contains(&path) {
            self.tabs.push(path.clone());
        }
        self.active = Some(path.clone());
        Some(path)
    }

    pub(crate) fn close_tab(&mut self, path: &Path) {
        let Some(i) = self.tabs.iter().position(|t| t == path) else {
            return;
        };
        self.tabs.remove(i);
        self.pending_cursor.take_if(|(file, _)| file == path);
        self.pending_anchor.take_if(|(file, _)| file == path);
        // Opened again later, it is not what another tab goes back to.
        for state in self.away.values_mut() {
            if state.active.take_if(|file| file == path).is_some() {
                state.caret = None;
            }
        }
        if self.active.as_deref() == Some(path) {
            self.active = self
                .tabs
                .get(i.min(self.tabs.len().saturating_sub(1)))
                .cloned();
        }
    }

    fn write_file(&mut self, path: &Path) {
        let Some(ws) = self.ws.as_mut() else { return };
        let dirty = ws.doc(path).is_some_and(|d| d.is_dirty());
        let order = ws.save_order(path);
        match ws.save(path) {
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
            Err(e) => self.save_failed(path, &e),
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

    /// Save (the files of the last change) or Save all as the user asked for it: when that saved
    /// changes of the project
    /// Shell loads, the Reload Shell prompt opens (unless ticked off for the session).
    pub(crate) fn user_save(&mut self, all: bool) {
        // What is meant: a title that is written is the last change then, in the file with its rule.
        let mut meant = self.acts_on();
        // Refused, it stays in its field with the reason, and the rest is saved.
        let refused = !ui::inspector::finish_title(self);
        let refused = self.status_note.clone().filter(|_| refused);
        let mut others = self.acts_on();
        others.retain(|f| !meant.contains(f));
        meant.extend(others);
        // Formatted first, so a file only formatting changed counts as saved changes.
        let files = match &self.ws {
            Some(ws) if all => ws.dirty_files(),
            Some(ws) => meant.iter().flat_map(|f| ws.save_order(f)).collect(),
            None => Vec::new(),
        };
        self.format_for_save(&files);
        let is_dirty = |f: &PathBuf| {
            let doc = self.ws.as_ref().and_then(|ws| ws.doc(f));
            doc.is_some_and(|d| d.is_dirty())
        };
        let dirty = match all {
            true => self.dirty_count() > 0,
            false => meant.iter().any(is_dirty),
        };
        // Saving clears the notes about what went before.
        let mut notes: Vec<String> = refused.into_iter().collect();
        let saved = if all {
            let saved = self.write_all();
            notes.extend(self.status_note.take());
            saved
        } else {
            for file in &meant {
                self.write_file(file);
                notes.extend(self.status_note.take());
            }
            !self.save_errors.iter().any(|e| meant.contains(&e.file))
        };
        notes.dedup();
        self.status_note = (!notes.is_empty()).then(|| notes.join("; "));
        if dirty && saved {
            self.offer_reload();
        }
    }

    /// Changes of the project Shell loads were saved: the Reload Shell prompt opens (unless
    /// ticked off for the session).
    pub(crate) fn offer_reload(&mut self) {
        if self.is_live() && !self.shell_log.dont_ask_after_save {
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

    pub(super) fn write_all(&mut self) -> bool {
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

    pub(crate) fn dirty_count(&self) -> usize {
        self.ws.as_ref().map_or(0, |ws| ws.dirty_files().len())
    }

    /// Keeps the recovery copy up to date, at the end of the frame: every edit of the frame is
    /// complete then.
    pub(super) fn keep_unsaved(&mut self, ctx: &egui::Context, now: Instant) {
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

    /// Drops the failed saves there is nothing left to save of.
    pub(super) fn forget_settled_saves(&mut self) {
        let Some(ws) = &self.ws else { return };
        self.save_errors.retain(|e| {
            ws.doc(&e.file)
                .is_some_and(|d| d.is_dirty() || e.version == Some(d.version()))
        });
    }
}
