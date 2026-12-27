//! Adding and deleting entries, and switching imports on and off.

use std::path::{Path, PathBuf};

use nss_model::edit::{TextEdit, map_range};
use nss_model::edit_entries::{Container, allowed_in, delete_entry, insert_entry};
use nss_model::imports::{import_lines, set_import_enabled};
use nss_model::locate::{container_holding, entry_at};
use nss_model::templates::{NewEntry, entry_template, insertion_point};
use nss_model::{Entry, Root};
use nss_preview::columns::RowKey;
use rowan::{Direction, TextSize};

use crate::document::EditKind;

use super::lists::RuleKind;
use super::{App, Placement, Selection, Tab};

/// The container and index for a new entry of `kind` under `placement`; where the placement
/// does not fit, the way `Auto` would do it.
pub(crate) fn placement_point(
    root: &Root,
    at: Option<TextSize>,
    kind: NewEntry,
    placement: Placement,
) -> (Container, usize) {
    let entry = at.and_then(|o| entry_at(root, o));
    let name = kind.kind_name();
    let fitted = match (placement, entry) {
        (Placement::Inside, Some(Entry::Menu(m))) => {
            let c = Container::Menu(m.clone());
            allowed_in(name, &c).then(|| (c, m.body().len()))
        }
        (Placement::After, Some(e)) => container_holding(&e)
            .filter(|(c, _)| allowed_in(name, c))
            .map(|(c, i)| (c, i + 1)),
        _ => None,
    };
    fitted.unwrap_or_else(|| insertion_point(root, at, kind))
}

/// The entry to select once `entry` is gone: next sibling, else previous, else parent.
fn neighbour(entry: &Entry) -> Option<Entry> {
    let node = entry.syntax();
    node.siblings(Direction::Next)
        .skip(1)
        .find_map(Entry::cast)
        .or_else(|| node.siblings(Direction::Prev).skip(1).find_map(Entry::cast))
        .or_else(|| node.ancestors().skip(1).find_map(Entry::cast))
}

/// [`neighbour`] in a list of the entries like `entry`, wherever they are in the file.
fn neighbour_in_list(entry: &Entry, kind: RuleKind) -> Option<Entry> {
    let range = entry.syntax().text_range();
    let root = entry.syntax().ancestors().last()?;
    let alike = root.descendants().filter_map(Entry::cast);
    let alike = alike.filter(|e| RuleKind::of(e) == Some(kind));
    let (before, after): (Vec<_>, Vec<_>) = alike
        .filter(|e| e.syntax().text_range() != range)
        .partition(|e| e.syntax().text_range().start() < range.start());
    after
        .into_iter()
        .next()
        .or_else(|| before.into_iter().last())
}

/// The entry to select once `edits` took `entry` out of `file`: the `row` of the list that comes
/// next, if there is one. Without, of a `kind` with a list the one beside it in the file.
pub(super) fn after_removal(
    file: &Path,
    entry: &Entry,
    kind: Option<RuleKind>,
    row: Option<Selection>,
    edits: &[TextEdit],
) -> Option<Selection> {
    let range = match (row, kind) {
        (Some(row), _) if row.file != file => return Some(row),
        (Some(row), _) => row.range,
        (None, Some(kind)) => neighbour_in_list(entry, kind)?.syntax().text_range(),
        (None, None) => neighbour(entry)?.syntax().text_range(),
    };
    Some(Selection {
        file: file.to_path_buf(),
        range: map_range(range, edits)?,
    })
}

impl App {
    /// The file an add goes to: the selection's, else the active tab's, else the root
    /// `shell.nss`.
    pub(super) fn add_target_file(&self) -> Option<PathBuf> {
        self.here
            .selection
            .as_ref()
            .map(|s| s.file.clone())
            .or_else(|| self.active.clone())
            .or_else(|| self.ws.as_ref().map(|ws| ws.root().join("shell.nss")))
    }

    /// Adds a new entry of `kind` where the selection says (inside a selected menu, else right
    /// after the selected entry; see `insertion_point`) and selects it.
    pub fn add_entry(&mut self, kind: NewEntry) {
        self.add_entry_at(kind, Placement::Auto);
    }

    /// [`Self::add_entry`] with the place spelled out relative to the selected entry.
    pub fn add_entry_at(&mut self, kind: NewEntry, placement: Placement) {
        let Some(file) = self.add_target_file() else {
            return;
        };
        let at = self
            .here
            .selection
            .as_ref()
            .filter(|s| s.file == file)
            .map(|s| s.range.start());
        let how = (kind, placement, EditKind::Other);
        self.insert_new(&file, at, how, |root| entry_template(kind, root));
    }

    /// Inserts the entry `text` of `kind` into `file`, where `placement` puts it relative to the
    /// entry at `at`, and selects it; `false`, with the reason, when that can't be.
    pub(super) fn insert_new(
        &mut self,
        file: &Path,
        at: Option<TextSize>,
        (kind, placement, edit): (NewEntry, Placement, EditKind),
        text: impl FnOnce(&Root) -> String,
    ) -> bool {
        let mut inserted_at = None;
        let mut failed = None;
        let result = self.edit_file(file, edit, |root| {
            let (container, index) = placement_point(root, at, kind, placement);
            match insert_entry(&container, index, &text(root)) {
                Ok(edits) => {
                    inserted_at = crate::drop::inserted_entry_start(&edits);
                    edits
                }
                Err(e) => {
                    failed = Some(e);
                    Vec::new()
                }
            }
        });
        if let Some(e) = result.err().or(failed) {
            self.status_error = Some(format!("Could not add the entry: {e}"));
        } else if let Some(offset) = inserted_at {
            self.select_after_edit(file, offset);
        }
        inserted_at.is_some()
    }

    /// Deletes the selected entry. The selection moves to its next sibling, else the previous
    /// one, else its parent, else nothing.
    pub fn delete_selected(&mut self) {
        let why = self
            .no_entries_here()
            .or_else(|| self.windows_delete_note());
        if let Some(why) = why {
            self.status_note = Some(why);
            return;
        }
        let Some(sel) = self.here.selection.clone() else {
            return;
        };
        let mut deleted = false;
        let mut next = None;
        let kind = self.list_kind();
        let row = self.next_in_list();
        let result = self.edit_file(&sel.file, EditKind::Other, |root| {
            let Some(entry) = entry_at(root, sel.range.start()) else {
                return Vec::new();
            };
            let edits = delete_entry(&entry);
            // Decided on the live parse, found again in the new text through the edit.
            next = after_removal(&sel.file, &entry, kind, row, &edits);
            deleted = !edits.is_empty();
            edits
        });
        if let Err(e) = result {
            self.status_error = Some(format!("Could not delete the entry: {e}"));
        } else if deleted {
            self.select_next(&sel.file, next);
        }
    }

    /// The kind whose list is open.
    pub(super) fn list_kind(&self) -> Option<RuleKind> {
        (self.tab == Tab::Rules).then_some(self.list.kind)
    }

    /// Selects `next` after the selected entry of `file` went.
    pub(super) fn select_next(&mut self, file: &Path, next: Option<Selection>) {
        match next {
            Some(sel) if sel.file == file => self.select_neighbour(file, sel.range.start()),
            Some(sel) => self.select(sel),
            None => self.here.selection = None,
        }
    }

    /// Why one of Windows' own entries isn't deleted, and what does that.
    fn windows_delete_note(&self) -> Option<String> {
        let note = self.windows_item_note()?;
        let is_line = matches!(&self.here.windows, Some(RowKey::Windows { origin, .. })
            if origin.title.is_empty());
        Some(match is_line || self.absent_windows().is_some() {
            true => note,
            false => format!("{note}. Hide it takes it out of the menu"),
        })
    }

    /// Switches the import that is number `index` among the file's `import_lines` (and has
    /// `path`) on or off, as one undo step. The import is found again in the live parse by both
    /// its position and its path, never by a range from an earlier frame: when they disagree
    /// (the text changed since the row was drawn) nothing is edited and the status bar says so.
    pub fn toggle_import(&mut self, file: &Path, index: usize, path: &str, enabled: bool) {
        let mut found = false;
        // Not `row_is_current`: that refuses any row while the file differs from the last
        // refresh. An import line is found again in the live parse by its place and its path, so
        // a toggle works right after typing elsewhere (no wait for the refresh) and still never
        // switches another import.
        let result = self.edit_file(file, EditKind::Other, |root| {
            let lines = import_lines(root);
            match lines.get(index).filter(|l| l.path == path) {
                Some(line) => {
                    found = true;
                    set_import_enabled(root, line, enabled)
                }
                None => Vec::new(),
            }
        });
        if let Err(e) = result {
            self.status_error = Some(format!("Could not switch the import: {e}"));
        } else if !found {
            self.status_note = Some(crate::drop::FILE_CHANGED.into());
        }
    }
}
