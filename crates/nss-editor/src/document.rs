//! Per-file editor state: text, saved text, snapshot undo/redo, lazy parse and
//! the disk-change rules. No GUI types, so it is fully testable.

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use nss_model::Root;
use nss_model::edit::{EditError, TextEdit, apply_edits};
use nss_model::project::{Encoding, SourceFile};
use nss_syntax::SyntaxError;

/// Maximum number of undo steps kept per file; the oldest are dropped.
const MAX_HISTORY: usize = 500;
/// Typing edits closer together than this share one undo step.
const COALESCE_WINDOW: Duration = Duration::from_millis(1000);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    Typing,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskChange {
    Unchanged,
    Reloaded,
    Conflict,
}

pub struct Parsed {
    pub root: Root,
    pub errors: Vec<SyntaxError>,
    /// The document version this parse was derived from.
    pub version: u64,
}

pub struct Document {
    path: PathBuf,
    encoding: Encoding,
    text: String,
    saved: String,
    undo: VecDeque<String>,
    redo: Vec<String>,
    /// Time of the last `Typing` edit, while it can still absorb the next one.
    last_typing: Option<Instant>,
    version: u64,
    parsed: Option<Parsed>,
}

impl Document {
    pub fn from_source(sf: &SourceFile) -> Self {
        Document {
            path: sf.path.clone(),
            encoding: sf.encoding,
            text: sf.text.clone(),
            saved: sf.text.clone(),
            undo: VecDeque::new(),
            redo: Vec::new(),
            last_typing: None,
            version: 0,
            parsed: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Increases by one on every text change (edit, undo, redo, reload).
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn is_dirty(&self) -> bool {
        self.text != self.saved
    }

    pub fn set_text(&mut self, new: String, kind: EditKind, now: Instant) {
        if new == self.text {
            return;
        }
        let coalesce = kind == EditKind::Typing
            && self
                .last_typing
                .is_some_and(|t| now.saturating_duration_since(t) < COALESCE_WINDOW);
        if !coalesce {
            self.push_undo(self.text.clone());
        }
        self.last_typing = (kind == EditKind::Typing).then_some(now);
        self.redo.clear();
        self.replace_text(new);
    }

    pub fn apply(&mut self, edits: &[TextEdit], now: Instant) -> Result<(), EditError> {
        let new = apply_edits(&self.text, edits)?;
        self.set_text(new, EditKind::Other, now);
        Ok(())
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop_back() else {
            return false;
        };
        self.redo.push(std::mem::take(&mut self.text));
        self.last_typing = None;
        self.replace_text(prev);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let current = std::mem::take(&mut self.text);
        self.push_undo(current);
        self.last_typing = None;
        self.replace_text(next);
        true
    }

    pub fn save(&mut self) -> io::Result<()> {
        SourceFile {
            path: self.path.clone(),
            text: self.text.clone(),
            encoding: self.encoding,
        }
        .save()?;
        self.saved = self.text.clone();
        Ok(())
    }

    /// Classify new on-disk content. Our own save echoes back as `Unchanged`.
    pub fn on_disk_change(&mut self, disk: String) -> DiskChange {
        if disk == self.saved {
            return DiskChange::Unchanged;
        }
        if disk == self.text {
            self.saved = disk;
            return DiskChange::Unchanged;
        }
        if !self.is_dirty() {
            self.reload(disk);
            return DiskChange::Reloaded;
        }
        DiskChange::Conflict
    }

    /// Adopt `disk` as the text and the saved baseline, as one undoable step.
    pub fn reload(&mut self, disk: String) {
        if disk != self.text {
            self.push_undo(self.text.clone());
            self.redo.clear();
            self.last_typing = None;
            self.replace_text(disk.clone());
        }
        self.saved = disk;
    }

    /// The parse of the current text, recomputed only when the version changed.
    pub fn parsed(&mut self) -> &Parsed {
        let version = self.version;
        let text = &self.text;
        self.parsed.get_or_insert_with(|| {
            let (root, errors) = Root::parse(text);
            Parsed {
                root,
                errors,
                version,
            }
        })
    }

    fn push_undo(&mut self, snapshot: String) {
        self.undo.push_back(snapshot);
        if self.undo.len() > MAX_HISTORY {
            self.undo.pop_front();
        }
    }

    fn replace_text(&mut self, new: String) {
        self.text = new;
        self.version += 1;
        self.parsed = None;
    }
}
