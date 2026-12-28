//! Per-file editor state: text, saved text, snapshot undo/redo, lazy parse and
//! the disk-change rules. No GUI types, so it is fully testable.

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use nss_model::Root;
use nss_model::edit::{EditError, TextEdit, apply_edits};
use nss_model::edit_entries::newline_style;
use nss_model::project::{Encoding, SourceFile};
use nss_syntax::SyntaxError;

/// Document versions are drawn from one process-wide counter, so no two documents (e.g. the
/// old and the new one for a file deleted and created again) ever share a version: a cache
/// keyed by (path, version) cannot mistake one for the other.
static NEXT_VERSION: AtomicU64 = AtomicU64::new(0);

pub(crate) fn next_version() -> u64 {
    NEXT_VERSION.fetch_add(1, Ordering::Relaxed)
}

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

/// One half of moving an entry between two files, on the undo step it made in one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveHalf {
    /// The same in both files.
    pub id: u64,
    /// The step put the entry into this file (the other half took it out of the other).
    pub adds: bool,
}

/// Which way to go in the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum History {
    Undo,
    Redo,
}

/// The text on the other side of a step, and the move the step belongs to.
struct Step {
    text: String,
    half: Option<MoveHalf>,
}

pub struct Document {
    path: PathBuf,
    encoding: Encoding,
    text: String,
    /// The text on disk as far as the editor knows; `None` when the file was
    /// deleted and the user kept their text.
    saved: Option<String>,
    undo: VecDeque<Step>,
    redo: Vec<Step>,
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
            saved: Some(sf.text.clone()),
            undo: VecDeque::new(),
            redo: Vec::new(),
            last_typing: None,
            version: next_version(),
            parsed: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// What it is saved in.
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Changes on every text change (edit, undo, redo, reload). Unique across all documents
    /// of the process; not consecutive and not starting at 0.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The text on disk as far as the editor knows; `None` when the file was deleted and the
    /// user kept their text.
    pub fn saved_text(&self) -> Option<&str> {
        self.saved.as_deref()
    }

    pub fn is_dirty(&self) -> bool {
        self.saved.as_deref() != Some(self.text.as_str())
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
        self.apply_as(edits, EditKind::Other, now)
    }

    /// Applies `edits` as one undo step; `Typing` ones within a second of the last share it.
    pub fn apply_as(
        &mut self,
        edits: &[TextEdit],
        kind: EditKind,
        now: Instant,
    ) -> Result<(), EditError> {
        let new = apply_edits(&self.text, edits)?;
        self.set_text(new, kind, now);
        Ok(())
    }

    /// The next `Typing` edit starts a new undo step (typing moved to another field).
    pub fn break_coalescing(&mut self) {
        self.last_typing = None;
    }

    /// Whether there is an undo step.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether there is a step to go `way`.
    pub fn can_step(&self, way: History) -> bool {
        match way {
            History::Undo => self.can_undo(),
            History::Redo => !self.redo.is_empty(),
        }
    }

    /// Undoes this file's last step, whatever it belongs to (`Workspace::step_history` keeps the
    /// two halves of a move together).
    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop_back() else {
            return false;
        };
        self.redo.push(Step {
            text: std::mem::take(&mut self.text),
            half: prev.half,
        });
        self.last_typing = None;
        self.replace_text(prev.text);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        let current = std::mem::take(&mut self.text);
        self.push_step(Step {
            text: current,
            half: next.half,
        });
        self.last_typing = None;
        self.replace_text(next.text);
        true
    }

    /// Marks the last undo step as one half of a move between files.
    pub fn mark_move(&mut self, half: MoveHalf) {
        if let Some(step) = self.undo.back_mut() {
            step.half = Some(half);
        }
    }

    /// The move the next undo or redo step belongs to.
    pub fn next_half(&self, way: History) -> Option<MoveHalf> {
        match way {
            History::Undo => self.undo.back(),
            History::Redo => self.redo.last(),
        }
        .and_then(|s| s.half)
    }

    /// Whether the history still has a step of the move `id`.
    pub fn has_move(&self, id: u64) -> bool {
        let mut steps = self.undo.iter().chain(&self.redo);
        steps.any(|s| s.half.is_some_and(|h| h.id == id))
    }

    pub fn save(&mut self) -> io::Result<()> {
        SourceFile {
            path: self.path.clone(),
            text: self.text.clone(),
            encoding: self.encoding,
        }
        .save()?;
        self.saved = Some(self.text.clone());
        // The next keystroke starts a new undo step.
        self.last_typing = None;
        Ok(())
    }

    /// Take `disk` as what the file holds without adopting it as the text
    /// (the user kept theirs over an external change), except its encoding:
    /// saving keeps that. `None`: the file is gone, so every text is unsaved.
    pub fn acknowledge_disk(&mut self, disk: Option<SourceFile>) {
        if let Some(sf) = &disk {
            self.encoding = sf.encoding;
        }
        self.saved = disk.map(|sf| sf.text);
    }

    /// Classify new on-disk content. Our own save echoes back as `Unchanged`, and so does a
    /// changed encoding of the same text: it is adopted.
    pub fn on_disk_change(&mut self, disk: SourceFile) -> DiskChange {
        if self.saved.as_ref() == Some(&disk.text) || disk.text == self.text {
            self.acknowledge_disk(Some(disk));
            return DiskChange::Unchanged;
        }
        if !self.is_dirty() {
            self.reload(disk);
            return DiskChange::Reloaded;
        }
        DiskChange::Conflict
    }

    /// Adopt `disk` as the text and the saved baseline, as one undoable step.
    pub fn reload(&mut self, disk: SourceFile) {
        if disk.text != self.text {
            self.push_undo(self.text.clone());
            self.redo.clear();
            self.last_typing = None;
            self.replace_text(disk.text.clone());
        }
        self.acknowledge_disk(Some(disk));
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

    fn push_undo(&mut self, text: String) {
        self.push_step(Step { text, half: None });
    }

    fn push_step(&mut self, step: Step) {
        self.undo.push_back(step);
        if self.undo.len() > MAX_HISTORY {
            self.undo.pop_front();
        }
    }

    fn replace_text(&mut self, new: String) {
        self.text = new;
        self.version = next_version();
        self.parsed = None;
    }
}

/// Keeps a CRLF file's line endings whole across one text edit from `old` to
/// `new`: egui's `TextEdit` inserts a bare `"\n"` on Enter and deletes a
/// `"\r\n"` one char at a time. Inside the edited span an inserted `"\n"`
/// becomes `"\r\n"` and a `"\r"` without its `"\n"` is dropped; a `"\r\n"` the
/// edit cut in half at its border loses the other half too, so Backspace and
/// Delete join the lines. Text outside the edit, and files whose first newline
/// is LF, are left alone. `cursor`, a char index into `new`, moves with the
/// text. Returns the repaired text and cursor.
pub fn keep_crlf(old: &str, new: &str, cursor: usize) -> (String, usize) {
    if newline_style(old) != "\r\n" {
        return (new.to_string(), cursor);
    }
    let (o, n) = (old.as_bytes(), new.as_bytes());
    // The edited span: `new[start..end]` replaced `old[start..old_end]`.
    let mut start = o.iter().zip(n).take_while(|(a, b)| a == b).count();
    while !new.is_char_boundary(start) {
        start -= 1;
    }
    let mut suffix = o
        .iter()
        .rev()
        .zip(n.iter().rev())
        .take(o.len().min(n.len()) - start)
        .take_while(|(a, b)| a == b)
        .count();
    while !new.is_char_boundary(n.len() - suffix) {
        suffix -= 1;
    }
    let end = n.len() - suffix;
    let old_end = o.len() - suffix;
    // Only an edit that removed text can have cut a "\r\n" in half; a pure
    // insertion never drops a neighbour.
    let removed = old_end > start;
    // The edit took the "\n" after the "\r" just before it ...
    let lone_cr_before = removed
        && start > 0
        && n[start - 1] == b'\r'
        && o.get(start) == Some(&b'\n')
        && n.get(start) != Some(&b'\n');
    // ... or the "\r" before the "\n" just after it.
    let lone_lf_after = removed
        && n.get(end) == Some(&b'\n')
        && o[old_end - 1] == b'\r'
        && (end == 0 || n[end - 1] != b'\r');

    let mut out = String::with_capacity(new.len() + 2);
    let mut out_chars = 0;
    let mut out_cursor = None;
    for (i, (b, ch)) in new.char_indices().enumerate() {
        if i == cursor {
            out_cursor = Some(out_chars);
        }
        let edited = (start..end).contains(&b);
        let drop = match ch {
            '\r' => (lone_cr_before && b + 1 == start) || (edited && n.get(b + 1) != Some(&b'\n')),
            '\n' => lone_lf_after && b == end,
            _ => false,
        };
        if drop {
            continue;
        }
        if edited && ch == '\n' && (b == 0 || n[b - 1] != b'\r') {
            out.push('\r');
            out_chars += 1;
        }
        out.push(ch);
        out_chars += 1;
    }
    (out, out_cursor.unwrap_or(out_chars))
}
