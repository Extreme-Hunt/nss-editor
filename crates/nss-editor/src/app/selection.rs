//! The selected entry, and the caret that follows it (and leads it).

use std::path::{Path, PathBuf};

use nss_model::Entry;
use nss_model::locate::entry_at;
use nss_preview::columns::RowKey;
use rowan::TextSize;

use super::{App, Selection, Tab};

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
    /// into view. The editor does not take keyboard focus. When the open tab's list has no
    /// entries of its kind, the tab whose list has opens.
    pub fn select(&mut self, sel: Selection) {
        let Some(file) = self
            .ws
            .as_ref()
            .and_then(|ws| ws.doc(&sel.file))
            .map(|d| d.path().to_path_buf())
        else {
            return;
        };
        let sel = Selection { file, ..sel };
        if !self.tab_shows(&sel) {
            let tab = self.tab_of(&sel);
            self.set_tab(tab);
        }
        self.select_here(sel);
    }

    /// [`Self::select`] in the open tab, also when its list doesn't have the entry: a rule in a menu,
    /// say. Its file is one of the project's.
    pub(crate) fn select_here(&mut self, sel: Selection) {
        let file = sel.file.clone();
        self.open_file(&file);
        let byte = usize::from(sel.range.start());
        self.pending_cursor = Some((file.clone(), byte));
        self.pending_anchor = None;
        self.pending_focus = false;
        // The cursor arriving there must not re-derive the selection.
        self.synced_cursor = Some((file, byte));
        self.here.selection = Some(sel);
        self.here.windows = None;
        self.here.key_form = None;
    }

    /// Shows the form of `section` (`theme` or `settings`) or the list of `variables` or `images`
    /// in its tab, as when its outline group is chosen: the tab's selection is cleared.
    pub fn show_key_form(&mut self, section: &'static str) {
        self.set_tab(match section {
            "theme" => Tab::Theme,
            "settings" => Tab::Settings,
            _ => Tab::Rules,
        });
        self.here.selection = None;
        self.here.windows = None;
        self.here.key_form = Some(section);
    }

    /// Selects one of Windows' own entries.
    pub fn select_windows(&mut self, key: RowKey) {
        self.here.selection = None;
        self.here.key_form = None;
        self.here.windows = Some(key);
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

    /// The editor leaves the screen: it has no focus, and its find bar is closed.
    pub(super) fn leave_text(&mut self) {
        self.cursor = None;
        self.pending_focus = false;
        self.find.close();
    }

    /// While the text is not on screen, the caret goes along with the selection. The move itself waits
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
        self.here.selection = entry_at(&root, offset).map(|e| Selection {
            file: file.clone(),
            range: e.syntax().text_range(),
        });
        self.here.windows = None;
        self.here.key_form = None;
        self.synced_cursor = Some((file, byte));
    }

    /// The entry the selection starts at, in the live parse (not the refresh's).
    pub fn current_entry(&mut self) -> Option<(PathBuf, Entry)> {
        let sel = self.here.selection.clone()?;
        let doc = self.ws.as_mut()?.doc_mut(&sel.file)?;
        let entry = entry_at(&doc.parsed().root, sel.range.start())?;
        Some((sel.file, entry))
    }

    /// Selects the entry at `offset` in `file`'s live parse, a new one or one that was moved, in
    /// a tab that can show it; clears the selection when none is.
    pub fn select_after_edit(&mut self, file: &Path, offset: TextSize) {
        match self.live_entry(file, offset) {
            Some(sel) => self.select(sel),
            None => self.here.selection = None,
        }
    }

    /// After the selected entry went: selects the one at `offset`, unless that is another tab's.
    pub(super) fn select_neighbour(&mut self, file: &Path, offset: TextSize) {
        match self.live_entry(file, offset) {
            Some(sel) if self.tab_shows(&sel) => self.select(sel),
            _ => self.here.selection = None,
        }
    }

    fn live_entry(&mut self, file: &Path, offset: TextSize) -> Option<Selection> {
        let doc = self.ws.as_mut()?.doc_mut(file)?;
        let entry = entry_at(&doc.parsed().root, offset)?;
        Some(Selection {
            file: file.to_path_buf(),
            range: entry.syntax().text_range(),
        })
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
