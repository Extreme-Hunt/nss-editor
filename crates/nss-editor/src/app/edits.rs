//! The one way text changes outside the code editor, and undo and redo.

use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui::{self};
use nss_model::Root;
use nss_model::edit::{EditError, TextEdit, apply_edits, diff_edit, map_range};
use nss_model::edit_entries::FileMove;
use nss_model::locate::entry_at;

use crate::document::{EditKind, History};
use crate::ui::file_name;
use crate::workspace::Workspace;
use nss_model::project::relative;

use super::{App, Selection, Tab};

/// Where the byte offset `byte` lands after `edits` (non-overlapping, any order). An insert at
/// `byte` counts as before it. Inside a replaced range it keeps its distance from that edit's
/// start, clamped to the end of the edit's new text: a caret at column 0 of a re-indented line
/// (just past the `\n` of the whitespace replaced) stays at column 0 of that line.
pub(super) fn map_offset(byte: usize, edits: &[TextEdit]) -> usize {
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

/// Where `sel` is after `edits` changed the text of `file`; `None` when its entry did not
/// survive (an edit took its start or ran past its end, or no entry holds it any more).
fn follow_selection(
    ws: Option<&mut Workspace>,
    sel: Selection,
    file: &Path,
    edits: &[TextEdit],
) -> Option<Selection> {
    if sel.file != file {
        return Some(sel);
    }
    let range = map_range(sel.range, edits)?;
    let past_end = edits.iter().any(|e| {
        let r = e.range;
        r.start() < sel.range.end() && r.end() > sel.range.end()
    });
    let entry = entry_at(&ws?.doc_mut(file)?.parsed().root, range.start())?;
    let holds = !past_end && entry.syntax().text_range().contains_range(range);
    holds.then_some(Selection { range, ..sel })
}

impl App {
    /// The files Undo, Redo and Save act on: those of the last change. Without one the file of the
    /// selected entry, in Text the one that is open.
    pub(crate) fn acts_on(&self) -> Vec<PathBuf> {
        let is_there = |f: &&PathBuf| self.ws.as_ref().is_some_and(|ws| ws.doc(f).is_some());
        let changed: Vec<PathBuf> = self.changed.iter().filter(is_there).cloned().collect();
        if !changed.is_empty() {
            return changed;
        }
        let selected = self.here.selection.as_ref().map(|s| &s.file);
        let selected = selected.filter(|_| self.tab != Tab::Text);
        let file = selected.or(self.active.as_ref()).filter(is_there);
        file.into_iter().cloned().collect()
    }

    /// The user opened `file`, selected an entry in it or went into its text: Undo, Redo and Save
    /// are for it now. A move between two files stays one step from both.
    pub(crate) fn turn_to(&mut self, file: &Path) {
        match self.changed.iter().position(|f| f == file) {
            Some(i) => self.changed.swap(0, i),
            None => self.changed.clear(),
        }
    }

    /// [`Self::turn_to`] for the entry that is selected.
    pub(crate) fn turn_to_selected(&mut self) {
        if let Some(file) = self.here.selection.as_ref().map(|s| s.file.clone()) {
            self.turn_to(&file);
        }
    }

    /// The last change was in `files`.
    pub(crate) fn changed_in(&mut self, files: Vec<PathBuf>) {
        self.changed = files;
    }

    /// Formats files with `format`. That the editor did it on the way does not make them what Undo
    /// and Save are for: the last change of the user stays that.
    pub(crate) fn formatting<T>(&mut self, format: impl FnOnce(&mut App) -> T) -> T {
        let changed = self.changed.clone();
        let done = format(self);
        self.changed = changed;
        done
    }

    /// Whether `file` is what the user looks at: its text, or the entry whose form is shown.
    fn is_in_sight(&self, file: &Path) -> bool {
        let shown = match self.tab {
            Tab::Text => self.active.as_ref(),
            _ => self.here.selection.as_ref().map(|s| &s.file),
        };
        shown.is_some_and(|f| f == file)
    }

    /// `files` by their places in the project: "shell.nss and imports/a.nss".
    pub(super) fn named(&self, files: &[PathBuf]) -> String {
        let name = |f: &PathBuf| match &self.ws {
            Some(ws) => relative(ws.root(), f),
            None => file_name(f),
        };
        files.iter().map(name).collect::<Vec<_>>().join(" and ")
    }

    /// Whether Undo or Redo has something to take back.
    pub(crate) fn can_step(&self, way: History) -> bool {
        if way == History::Undo && self.here.inspector.has_unapplied() {
            return true;
        }
        let file = self.acts_on().into_iter().next();
        let doc = file.and_then(|f| self.ws.as_ref()?.doc(&f));
        doc.is_some_and(|d| d.can_step(way))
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
            let paths = [target, source].map(|f| ws.doc(f).map(|d| d.path().to_path_buf()));
            self.changed = paths.into_iter().flatten().collect();
        }
        let names = self.named(&[source.to_path_buf(), target.to_path_buf()]);
        self.status_note = Some(format!(
            "moved between files: undo takes it back in {names}"
        ));
        Ok(())
    }

    /// What every edit outside the text goes through. The file is what Undo, Redo and Save act on
    /// from then on; the status line names it when it is out of sight.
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
        let before = doc.version();
        doc.apply_as(edits, kind, now)?;
        let path = doc.path().to_path_buf();
        let has_changed = doc.version() != before;
        ws.edited(now);
        self.edited();
        let in_sight = self.is_in_sight(&path);
        self.follow_edits(&path, edits, true);
        if has_changed {
            if !in_sight && self.status_note.is_none() {
                let name = self.named(std::slice::from_ref(&path));
                self.status_note = Some(format!("Changed {name}"));
            }
            self.changed = vec![path];
        }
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
        self.columns.follow(file, edits);
        // The tabs that are not open remember an entry and half-typed text, too.
        for state in std::iter::once(&mut self.here).chain(self.away.values_mut()) {
            if let Some(note) = state.inspector.follow(file, edits) {
                self.status_note = Some(note);
            }
        }
        for state in self.away.values_mut() {
            if let Some((f, byte)) = &mut state.caret
                && f == file
            {
                *byte = map_offset(*byte, edits);
            }
            let sel = state.selection.take();
            state.selection = sel.and_then(|s| follow_selection(self.ws.as_mut(), s, file, edits));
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
        let Some(sel) = self.here.selection.take() else {
            return;
        };
        let start_gone = sel.file == file && map_range(sel.range, edits).is_none();
        self.here.selection = follow_selection(self.ws.as_mut(), sel, file, edits);
        if start_gone && carets {
            // An edit from the UI took the selection's start: the entry at the edit is selected.
            // Typing leaves that to the caret (the cursor → selection sync).
            let first = edits.iter().map(|e| e.range.start()).min();
            self.select_neighbour(file, first.unwrap_or_default());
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

    /// What was typed into the last target goes on in `target`, as the same undo step.
    pub(crate) fn typing_goes_on(&mut self, file: &Path, target: egui::Id) {
        self.typing_target = Some((file.to_path_buf(), target));
    }

    /// The next `Typing` edit starts a new undo step, whatever it types into (a new drag of the
    /// same slider, say).
    pub(crate) fn end_typing(&mut self) {
        self.typing_target = None;
    }

    /// The user changed something (other than by typing in the editor): what was said before is
    /// about earlier text.
    pub(super) fn edited(&mut self) {
        self.succeeded();
        self.format_note = None;
    }

    /// Something the user asked for worked: messages about earlier attempts are over.
    pub(crate) fn succeeded(&mut self) {
        self.status_error = None;
        self.status_note = None;
    }

    pub(crate) fn undo(&mut self, now: Instant) {
        // Text typed into a form that is not in the document yet goes first.
        if self.here.inspector.discard_unapplied() {
            return;
        }
        self.history_step(now, History::Undo);
    }

    pub(crate) fn redo(&mut self, now: Instant) {
        self.history_step(now, History::Redo);
    }

    /// Undoes or redoes the next step of the file of the last change, in both files when it is a move
    /// between two.
    pub(super) fn history_step(&mut self, now: Instant, way: History) {
        let Some(path) = self.acts_on().into_iter().next() else {
            return;
        };
        // Other than an edit it can be made far from where it shows, so only the text itself says
        // enough.
        let in_text = self.tab == Tab::Text && self.is_in_sight(&path);
        let Some(ws) = self.ws.as_mut() else { return };
        let changes = match ws.step_history(&path, way) {
            Ok(changes) => changes,
            Err(why) => {
                self.status_note = Some(why);
                return;
            }
        };
        if changes.is_empty() {
            if !in_text {
                let verb = if way == History::Undo { "undo" } else { "redo" };
                let name = self.named(&[path]);
                self.status_note = Some(format!("Nothing to {verb} in {name}"));
            }
            return;
        }
        ws.edited(now);
        self.edited();
        let verb = if way == History::Undo {
            "Undid"
        } else {
            "Redid"
        };
        let files: Vec<PathBuf> = changes.iter().map(|(file, ..)| file.clone()).collect();
        let done = match files.as_slice() {
            [_, other] if in_text => Some(format!("{verb} the move in {} too", file_name(other))),
            [_] if in_text => None,
            [_] => Some(format!("{verb} a change in {}", self.named(&files))),
            _ => Some(format!("{verb} the move in {}", self.named(&files))),
        };
        self.changed = files;
        for (file, old, new) in changes {
            let edits: Vec<TextEdit> = diff_edit(&old, &new).into_iter().collect();
            self.follow_edits(&file, &edits, true);
        }
        // Typed text can have gone with it.
        let notes: Vec<String> = done.into_iter().chain(self.status_note.take()).collect();
        self.status_note = (!notes.is_empty()).then(|| notes.join("; "));
    }
}
