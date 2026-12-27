//! Which submenus are open in the Menu tab, and which of their rows is selected.
//!
//! The columns show the last build of the preview, so the path and the selected row name entries
//! by where they are in its text. Edits since are kept until a build has seen them, and move both
//! along then: they never name an entry that took the place of another.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Key};
use nss_model::edit::{TextEdit, map_range};
use nss_model::project::key_of;
use nss_model::templates::NewEntry;
use nss_preview::columns::{Row, RowKey};
use nss_preview::{NodeKind, SourceRef};

use crate::document::EditKind;
use crate::drop::FILE_CHANGED;
use crate::preview_state::same_file;
use crate::ui::columns::row_id;

use super::tab::Group;
use super::{App, Placement, Selection};

#[derive(Default)]
pub(crate) struct ColumnsState {
    /// The selected row, as the last build has it.
    selected: Option<RowKey>,
    /// What was selected in the app when `selected` was found, moved along with the edits since.
    synced: Option<Chosen>,
    /// The build, and the text it was made from, that `selected` and the path are of.
    build: u64,
    generation: u64,
    /// The edits that build has not seen, by file. Of a file with errors it shows the last good
    /// text, so these are kept until it has none.
    edits: Vec<(PathBuf, Vec<TextEdit>)>,
    /// Scroll to the selected row, and to the last column.
    pub(crate) reveal_row: bool,
    pub(crate) reveal_column: bool,
    /// The room beside the details, as of the last frame.
    pub(crate) width: Option<f32>,
    /// The window has room for one column only.
    pub(crate) narrow: bool,
    /// Then: the details are shown in its place.
    pub(crate) details: bool,
    /// Enter was pressed on a row: its title gets the focus.
    pub(crate) to_title: bool,
    /// The keyboard focus was in the details in the last frame, so that Escape leads back.
    in_details: bool,
}

/// The app's selection: an entry of the files, or one of Windows'.
type Chosen = (Option<Selection>, Option<RowKey>);

impl ColumnsState {
    /// `edits` changed `file`.
    pub(super) fn follow(&mut self, file: &Path, edits: &[TextEdit]) {
        self.edits.push((file.to_path_buf(), edits.to_vec()));
        if let Some((sel, _)) = &mut self.synced
            && let Some(s) = sel.take_if(|s| s.file == file)
        {
            *sel = map_range(s.range, edits).map(|range| Selection { range, ..s });
        }
    }

    /// Takes the edits that the build of `generation` has seen, all but those of `stale` files.
    fn take_seen(&mut self, generation: u64, stale: &[PathBuf]) -> Vec<(PathBuf, Vec<TextEdit>)> {
        // The same text again, for another situation.
        if std::mem::replace(&mut self.generation, generation) == generation {
            return Vec::new();
        }
        let is_stale = |file: &Path| stale.iter().any(|f| key_of(f) == key_of(file));
        let (kept, seen) = std::mem::take(&mut self.edits)
            .into_iter()
            .partition(|(file, _)| is_stale(file));
        self.edits = kept;
        seen
    }
}

/// `key` after `edits`, one after the other; `None` when they took its entry.
fn moved(key: RowKey, edits: &[(PathBuf, Vec<TextEdit>)]) -> Option<RowKey> {
    let RowKey::Own { mut source, nth } = key else {
        return Some(key);
    };
    for (file, edits) in edits {
        if same_file(file, &source.file) {
            source.range = map_range(source.range, edits)?;
        }
    }
    Some(RowKey::Own { source, nth })
}

impl App {
    fn chosen(&self) -> Chosen {
        (self.here.selection.clone(), self.here.windows.clone())
    }

    /// The selected row of the columns. `None` also while the build that has it is still to come.
    pub(crate) fn selected_row(&self) -> Option<&RowKey> {
        let current = self.columns.synced.as_ref() == Some(&self.chosen());
        self.columns.selected.as_ref().filter(|_| current)
    }

    /// The row the keyboard gets to in column `depth`: the selected one, or the one whose column
    /// is open.
    pub(crate) fn current_row(&self, depth: usize) -> Option<&RowKey> {
        let selected = || {
            let key = self.columns.selected.as_ref()?;
            let is_here = depth == self.column_path.len() && self.column_path.last() != Some(key);
            is_here.then_some(key)
        };
        self.column_path.get(depth).or_else(selected)
    }

    /// Call after the preview was built: the path and the selected row follow the text of the new
    /// build, and the app's selection when that changed.
    pub(super) fn sync_columns(&mut self, ctx: &egui::Context) {
        let Some(ws) = &self.ws else { return };
        let build = self.preview.rebuild_count();
        let rebuilt = build != self.columns.build;
        let before = self.columns.selected.clone();
        if rebuilt {
            self.columns.build = build;
            let stale = ws.stale_files();
            let seen = self.columns.take_seen(self.preview.built_for, &stale);
            let path = std::mem::take(&mut self.column_path).into_iter();
            self.column_path = path.map_while(|key| moved(key, &seen)).collect();
            while self.preview.column(&self.column_path).is_none()
                && self.column_path.pop().is_some()
            {}
            let selected = self.columns.selected.take();
            self.columns.selected = selected
                .and_then(|key| moved(key, &seen))
                .filter(|key| self.preview.row(key).is_some());
        }
        // The other tabs have a selection of their own.
        let is_open = self.tab.group() == Group::Entry;
        if is_open && (rebuilt || self.columns.synced.as_ref() != Some(&self.chosen())) {
            self.find_selected();
        }
        // The row has another place now: the keyboard focus goes along.
        if let (Some(old), Some(new)) = (before, &self.columns.selected)
            && old != *new
            && ctx.memory(|m| m.focused()) == Some(row_id(&old))
        {
            ctx.memory_mut(|m| m.request_focus(row_id(new)));
        }
    }

    /// Finds the row of the app's selection, and opens the menus it is in. When the build doesn't
    /// show the text the selection is of, that waits for the next one.
    fn find_selected(&mut self) {
        if let Some(key) = &self.here.windows {
            match self.preview.path_of(key) {
                Some(path) => self.open_to(path),
                None => self.here.windows = None,
            }
        }
        if self.here.windows.is_none() {
            let entry = self.current_entry();
            let source = entry.map(|(file, e)| SourceRef {
                file,
                range: e.syntax().text_range(),
            });
            if let Some(source) = &source
                && !self.files_current(std::slice::from_ref(&source.file), true)
            {
                return;
            }
            // Of an entry that is there twice, the one that was selected stays so.
            let same = self.columns.selected.as_ref().filter(|key| {
                matches!((key, &source), (RowKey::Own { source: s, .. }, Some(source))
                    if s.range.start() == source.range.start() && same_file(&s.file, &source.file))
            });
            let path = match same {
                Some(key) => self.preview.path_of(key),
                None => source.and_then(|s| self.preview.path_to(&s)),
            };
            match path {
                Some(path) => self.open_to(path),
                None => self.columns.selected = None,
            }
        }
        self.columns.synced = Some(self.chosen());
    }

    /// Opens the menus of `path`, whose last row is the selected one: its own column opens when it
    /// is a submenu, unless it was closed (see [`Self::select_row`]).
    fn open_to(&mut self, mut path: Vec<RowKey>) {
        let Some(key) = path.last().cloned() else {
            return;
        };
        let was_selected = self.columns.selected.as_ref() == Some(&key);
        let closed = was_selected && self.column_path[..] == path[..path.len() - 1];
        if closed || !self.is_menu(&key) {
            path.pop();
        }
        self.columns.reveal_row |= !was_selected;
        self.columns.selected = Some(key);
        self.open_columns(path);
    }

    fn open_columns(&mut self, path: Vec<RowKey>) {
        if self.column_path != path {
            self.column_path = path;
            self.columns.reveal_column = true;
        }
    }

    fn is_menu(&self, key: &RowKey) -> bool {
        let row = self.preview.row(key);
        row.is_some_and(|r| r.kind == NodeKind::Menu)
    }

    /// Selects `row` of the column of the menu at `list`; with `open` its own column opens when it
    /// is a submenu. False when the row does not match the text any more; the status line says so.
    pub(crate) fn select_row(&mut self, list: &[RowKey], row: &Row, open: bool) -> bool {
        let Some(key) = &row.key else { return false };
        match key {
            RowKey::Own { source, .. } => {
                if !self.click_shown(source) {
                    return false;
                }
            }
            RowKey::Windows { .. } => {
                self.select_windows(key.clone());
                self.status_note = None;
            }
        }
        self.columns.selected = Some(key.clone());
        self.columns.synced = Some(self.chosen());
        self.columns.reveal_row = true;
        let mut path = list.to_vec();
        if open && row.kind == NodeKind::Menu {
            path.push(key.clone());
        }
        self.open_columns(path);
        true
    }

    /// In a wide window the column of a selected submenu is always open.
    pub(crate) fn open_selected_menu(&mut self) {
        let last = self.current_row(self.column_path.len()).cloned();
        if let Some(key) = last.filter(|key| self.is_menu(key)) {
            let mut path = self.column_path.clone();
            path.push(key);
            self.open_columns(path);
        }
    }

    /// A click on something the build shows of `source`; whether it is the selection now. A file
    /// with errors is shown as it last was, and the row's place may be another entry's now.
    pub(crate) fn click_shown(&mut self, source: &SourceRef) -> bool {
        if let Some(ws) = &self.ws
            && let stale = ws.stale_files()
            && stale.iter().any(|f| key_of(f) == key_of(&source.file))
        {
            let shown = source.file.strip_prefix(ws.root());
            self.status_note = Some(format!(
                "{} has errors; the menu shows its last good version",
                shown.unwrap_or(&source.file).display()
            ));
            return false;
        }
        let sel = Selection {
            file: source.file.clone(),
            range: source.range,
        };
        self.click_row(sel, true)
    }

    /// Adds a new entry of `kind` to the menu whose column is number `depth`: below the row that is
    /// selected there (or whose column is open), else at the end. Where the text alone would put it
    /// somewhere else, it gets a `pos=` as from a drag.
    pub(crate) fn add_to_column(&mut self, depth: usize, kind: NewEntry) {
        let menu = &self.column_path[..depth];
        let below = self.current_row(depth).cloned();
        let planned = self.plan_add(menu, below.as_ref(), kind);
        let add = match planned {
            Ok(Some(add)) => add,
            // Typed or added a moment ago, and the build with it is still to come: the text alone
            // says where, when it is about the selected entry.
            Ok(None) => {
                let selected = self
                    .selected_row()
                    .filter(|_| self.here.selection.is_some());
                let placement = match selected {
                    Some(key) if below.as_ref() == Some(key) => Placement::After,
                    Some(key) if below.is_none() && menu.last() == Some(key) => Placement::Inside,
                    _ => {
                        self.status_note = Some(FILE_CHANGED.into());
                        return;
                    }
                };
                self.add_entry_at(kind, placement);
                return;
            }
            Err(why) => {
                self.status_note = Some(format!("Can't add here: {why}"));
                return;
            }
        };
        let changed = add
            .files
            .into_iter()
            .try_for_each(|(file, edits)| self.edit_file(&file, EditKind::Other, |_| edits));
        match changed {
            Ok(()) => {
                let (file, at) = add.entry;
                self.select_after_edit(&file, at);
                self.status_note = add.note;
                // There is only its title to give. A submenu's own column is what matters.
                self.columns.details = kind != NewEntry::Menu;
            }
            Err(e) => self.status_error = Some(format!("Could not add the entry: {e}")),
        }
    }

    /// Escape in the details goes back to the row they are of. Call after the tab was drawn;
    /// `details`: where they are.
    pub(super) fn escape_to_row(&mut self, ctx: &egui::Context, details: egui::Rect) {
        let focused = ctx.memory(|m| m.focused());
        let escape = ctx.input(|i| i.key_pressed(Key::Escape));
        if escape && self.columns.in_details && focused.is_none() {
            self.back_to_row(ctx);
        }
        let is_there = |id: egui::Id| {
            let place = ctx.read_response(id).map(|r| r.rect);
            place.is_some_and(|r| details.contains(r.center()))
        };
        let alone = self.columns.narrow && self.columns.details;
        // Escape closes these first.
        let popup = egui::Popup::is_any_open(ctx) || self.here.inspector.picker_open();
        self.columns.in_details = !popup && focused.map_or(alone, is_there);
    }

    /// The list again, with the keyboard focus on the selected row.
    pub(crate) fn back_to_row(&mut self, ctx: &egui::Context) {
        self.columns.details = false;
        self.columns.reveal_row = true;
        if let Some(key) = &self.columns.selected {
            ctx.memory_mut(|m| m.request_focus(row_id(key)));
        }
        ctx.request_repaint();
    }
}
