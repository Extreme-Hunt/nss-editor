//! The selected entry, and the caret that follows it (and leads it).

use std::path::{Path, PathBuf};

use nss_model::Entry;
use nss_model::locate::entry_at;
use rowan::TextSize;

use super::{App, Selection};

impl App {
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
        self.windows_item = None;
        self.key_form = None;
    }

    /// Shows the form of `section` (`theme` or `settings`) in the inspector, as when its
    /// outline group is chosen: the selection is cleared.
    pub fn show_key_form(&mut self, section: &'static str) {
        self.selection = None;
        self.windows_item = None;
        self.key_form = Some(section);
    }

    /// [`Self::select`], and the range is also selected in the text (the caret at its start)
    /// with the editor focused, e.g. a value the inspector cannot edit.
    pub fn select_text(&mut self, sel: Selection) {
        let end = usize::from(sel.range.end());
        self.open_text();
        self.select(sel);
        if let Some((file, _)) = &self.pending_cursor {
            self.pending_anchor = Some((file.clone(), end));
            self.pending_focus = true;
        }
    }

    /// With no file open: opens the main one, for the text to show something.
    pub(crate) fn open_some_file(&mut self) {
        if self.active.is_none()
            && let Some(ws) = &self.ws
        {
            let main = ws.root().join("shell.nss");
            self.open_file(&main);
        }
    }

    /// The editor is not on screen: it has no focus, and its find bar is closed.
    pub(super) fn leave_text(&mut self) {
        self.cursor = None;
        self.pending_focus = false;
        self.find.close();
    }

    /// While the text is hidden, the caret goes along with the selection. The move itself waits
    /// in `pending_cursor` for the editor, which then scrolls there.
    pub(super) fn follow_hidden_caret(&mut self) {
        if let Some(at) = &self.pending_cursor {
            self.caret = Some(at.clone());
        }
    }

    /// Text → selection: once the cursor has moved, the entry under it
    /// becomes the selection. Waits out a pending refresh, so the parse
    /// matches the text the cursor is in.
    pub(super) fn sync_selection(&mut self) {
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
        self.windows_item = None;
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

    /// Moves the active editor's caret to `byte` and focuses the editor.
    pub fn set_cursor_byte(&mut self, byte: usize) {
        if let Some(active) = &self.active {
            self.pending_cursor = Some((active.clone(), byte));
            self.pending_anchor = None;
            self.pending_focus = true;
        }
    }
}
