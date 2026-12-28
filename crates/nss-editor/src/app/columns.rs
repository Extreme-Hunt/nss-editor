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

use crate::drop::FILE_CHANGED;
use crate::preview_state::same_file;
use crate::ui::columns::row_id;
use crate::ui::follow_row_menu;
use crate::workspace::Workspace;

use super::tab::{Group, Tab};
use super::{App, Placement, Selection};

#[derive(Default)]
pub(crate) struct ColumnsState {
    /// The row of the app's selection, as the last build has it. Only kept from one build to the
    /// next: the app's selection says what is selected (see [`App::held_row`]).
    selected: Option<RowKey>,
    /// What was selected in the app when `selected` was found, moved along with the edits since.
    synced: Option<Chosen>,
    /// The build, and the text it was made from, that `selected` and the path are of.
    build: u64,
    generation: u64,
    /// The edits that build has not seen, by file. Of a file with errors it shows the last good
    /// text, so these are kept until it has none.
    edits: Vec<(PathBuf, Vec<TextEdit>)>,
    /// The row that was gone to last, when it can't be selected: its file has errors, or was
    /// edited since the build. Nothing else is selected meanwhile, and it is as soon as it can be,
    /// while the tab is open.
    refused: Option<RowKey>,
    /// What was asked for with the refused row, here or in a list.
    pub(super) late: Option<Late>,
    /// Windows' entry that was last selected and found.
    windows: Option<Found>,
    /// Scroll to this row, and to the last column.
    pub(crate) reveal_row: Option<RowKey>,
    pub(crate) reveal_column: bool,
    /// The selected row is about to get another place: scroll to it once the menu has it there.
    pub(crate) reveal_moved: bool,
    /// The width of the details beside the columns or the preview, as of the last frame.
    pub(crate) details_width: Option<f32>,
    /// The window has room for one column only.
    pub(crate) narrow: bool,
    /// Then: the details are shown in its place.
    pub(crate) details: bool,
    /// Enter was pressed on a row: its first field gets the focus.
    pub(crate) to_fields: bool,
    /// All of that field's text is selected then: the title of a new entry is there to be typed
    /// over.
    pub(crate) name_it: bool,
    /// The keyboard focus goes to the chosen row once the menu has it (see [`App::focus_rows`]).
    pub(super) to_row: bool,
    /// What adds an entry gets the focus: there is no row.
    pub(crate) to_add: bool,
    /// The Details button of the open column gets the focus: the details it opened are closed.
    pub(crate) to_details_button: bool,
    /// How often rules were tried for what is said of one of Windows' entries.
    pub(crate) windows_lookups: u64,
    /// The keyboard focus was in the details in the last frame, so that Escape leads back.
    in_details: bool,
}

/// The details of a row are to open once it can be selected.
#[derive(Clone, Copy)]
pub(super) struct Late {
    /// With the focus in the first field.
    to_fields: bool,
}

/// One of Windows' entries as the menu had it.
struct Found {
    key: RowKey,
    /// `'Cut'`, or "The separator".
    name: String,
    /// The text of that menu. Another situation's menu of the same text may not have the entry; it
    /// stays selected, for when one has it again.
    generation: u64,
    /// The app changed the text for this entry since: the next text counts as that one.
    edited: bool,
}

fn quoted(title: &str) -> String {
    format!("'{}'", title.trim())
}

fn not_in_menu(name: &str) -> String {
    format!("{name} isn't in this menu")
}

/// The app's selection: an entry of the files, or one of Windows'.
pub(crate) type Chosen = (Option<Selection>, Option<RowKey>);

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

    /// Opens the details of the row that was just gone to, whose first field gets the focus with
    /// `to_fields`. When the row was refused (not `selected`) that is done once it is selected.
    pub(crate) fn open_details(&mut self, selected: bool, to_fields: bool) {
        self.details = selected;
        self.to_fields = selected && to_fields;
        self.late = (!selected).then_some(Late { to_fields });
    }

    /// The refused row is selected now. `has_focus`: the keyboard is still at it.
    pub(super) fn open_late(&mut self, late: Option<Late>, has_focus: bool) {
        if let Some(late) = late {
            self.open_details(true, late.to_fields && has_focus);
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

/// Whether the widget `id` is in `area`, as last drawn.
pub(crate) fn is_in(ctx: &egui::Context, id: egui::Id, area: egui::Rect) -> bool {
    // Not `read_response`, which takes the focus from a row that a click elsewhere gave it.
    let place = ctx.viewport(|v| {
        let passes = [&v.this_pass, &v.prev_pass];
        let mut found = passes.iter().filter_map(|p| p.widgets.get(id));
        found.next().map(|w| w.rect)
    });
    place.is_some_and(|r| area.contains(r.center()))
}

impl App {
    pub(super) fn chosen(&self) -> Chosen {
        (self.here.selection.clone(), self.here.windows.clone())
    }

    /// The selected row of the columns. `None` also while the build that has it is still to come.
    pub(crate) fn selected_row(&self) -> Option<&RowKey> {
        let current = self.columns.synced.as_ref() == Some(&self.chosen());
        self.columns.selected.as_ref().filter(|_| current)
    }

    /// The selected row or, while the build with an edit made in the columns is still to come, the
    /// one the edit was for: the selection may have moved on (to a copy, say), and the row and the
    /// keyboard focus follow with that build.
    fn held_row(&self) -> Option<&RowKey> {
        let pending = |ws: &Workspace| ws.refresh_pending() || self.preview.needs_rebuild(ws);
        let waits = || self.tab.shows_menu() && self.ws.as_ref().is_some_and(pending);
        self.selected_row()
            .or_else(|| self.columns.selected.as_ref().filter(|_| waits()))
    }

    /// The row the keyboard gets to in column `depth`: the selected one, or the one whose column
    /// is open.
    pub(crate) fn current_row(&self, depth: usize) -> Option<&RowKey> {
        let selected = || {
            let here = depth == self.column_path.len() && self.selected_is_in_last();
            self.held_row().filter(|_| here)
        };
        self.column_path.get(depth).or_else(selected)
    }

    /// The first row of the last column that can be selected.
    fn first_row(&mut self) -> Option<RowKey> {
        let rows = self.preview.column(&self.column_path)?;
        rows.iter().find_map(|r| r.key.clone())
    }

    /// The number of the open column the selected row is in.
    pub(crate) fn selected_depth(&self) -> Option<usize> {
        let path = self.preview.path_of(self.selected_row()?)?;
        let depth = path.len() - 1;
        (self.column_path.get(..depth)? == &path[..depth]).then_some(depth)
    }

    /// Whether the selected row is in the last column.
    pub(super) fn selected_is_in_last(&self) -> bool {
        let path = self.held_row().and_then(|key| self.preview.path_of(key));
        path.is_some_and(|p| p[..p.len() - 1] == self.column_path[..])
    }

    /// Whether an open menu of the preview has the selected row.
    pub(super) fn selected_is_shown(&self) -> bool {
        // One that was selected in this very frame is not held yet.
        let is_new = self.columns.synced.is_none();
        let new = self.columns.selected.as_ref().filter(|_| is_new);
        let is_shown = |row| self.preview.shown_row(|key| key == row).is_some();
        self.held_row().or(new).is_some_and(is_shown)
    }

    /// Call after the preview was built: the columns and the menu in the preview follow the selection
    /// and the new build.
    pub(super) fn sync_rows(&mut self, ctx: &egui::Context) {
        if self.tab.group() != Group::Entry {
            self.sync_columns(ctx);
            self.preview.sync_selection((None, None), None);
            return;
        }
        // An edit moves `synced` along, so this is about another entry.
        self.preview.reveal |= self.columns.synced.as_ref() != Some(&self.chosen());
        self.sync_columns(ctx);
        // Else the build that has it is still to come: places in this one could be another's.
        let chosen = self.chosen();
        if self.columns.synced.as_ref() == Some(&chosen) {
            let row = self.selected_row().cloned();
            self.preview.sync_selection(chosen, row.as_ref());
        }
    }

    /// The path and the selected row follow the text of the new build, and the app's selection when
    /// that changed.
    fn sync_columns(&mut self, ctx: &egui::Context) {
        let Some(ws) = &self.ws else { return };
        let build = self.preview.rebuild_count();
        let rebuilt = build != self.columns.build;
        let reached = |c: &ColumnsState| c.refused.clone().or_else(|| c.selected.clone());
        let before = reached(&self.columns);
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
            let refused = self.columns.refused.take();
            let follow = |key: Option<RowKey>| {
                key.and_then(|key| moved(key, &seen))
                    .filter(|key| self.preview.row(key).is_some())
            };
            self.columns.selected = follow(selected);
            self.columns.refused = follow(refused);
            if let Some(refused) = &mut self.list.refused {
                refused.key = refused.key.take().and_then(|key| moved(key, &seen));
            }
            follow_row_menu(ctx, |key| moved(key, &seen));
        }
        // The other tabs have a selection of their own.
        let is_open = self.tab.group() == Group::Entry;
        if is_open && (rebuilt || self.columns.synced.as_ref() != Some(&self.chosen())) {
            self.find_selected();
        } else if rebuilt && self.columns.selected.is_none() {
            // To be looked for once their tab is open.
            self.columns.synced = None;
        }
        let widget = self.row_widget();
        let focused = ctx.memory(|m| m.focused());
        let has_focus = |key: &RowKey| focused.is_some() && widget.map(|id| id(key)) == focused;
        if self.tab.shows_menu() {
            self.select_refused(before.as_ref().is_some_and(has_focus));
        }
        // The row has another place now: the keyboard focus goes along.
        if let (Some(old), Some(new)) = (before, reached(&self.columns))
            && old != new
            && let Some(widget) = widget
            && has_focus(&old)
            // The Preview has only what the menu shows, for one no copies (`modify.remove.duplicate`).
            && (self.tab == Tab::Menu || self.preview.shown_row(|key| *key == new).is_some())
        {
            ctx.memory_mut(|m| m.request_focus(widget(&new)));
        }
    }

    /// The widget a row is in the open tab.
    fn row_widget(&self) -> Option<fn(&RowKey) -> egui::Id> {
        match self.tab {
            Tab::Menu => Some(row_id),
            Tab::Preview => Some(crate::ui::preview::row_id),
            _ => None,
        }
    }

    /// Selects the refused row once it can be, unless something else was selected since.
    /// `has_focus`: the keyboard is at it.
    fn select_refused(&mut self, has_focus: bool) {
        let Some(key) = self.columns.refused.take() else {
            return;
        };
        if self.chosen() != (None, None) {
            return;
        }
        if self.refusal(&key).is_some() {
            self.columns.refused = Some(key);
        } else if let RowKey::Own { source, .. } = &key
            && self.click_shown(source)
        {
            self.columns.selected = Some(key);
            self.columns.synced = Some(self.chosen());
            let late = self.columns.late.take();
            self.columns.open_late(late, has_focus);
        }
    }

    fn refusal(&self, key: &RowKey) -> Option<String> {
        match key {
            RowKey::Own { source, .. } => self.row_refusal(&source.file, true),
            RowKey::Windows { .. } => None,
        }
    }

    /// Call when a tab is left: what is chosen elsewhere counts then.
    pub(super) fn forget_refused(&mut self) {
        if self
            .refused_note()
            .is_some_and(|why| self.status_note.as_ref() == Some(&why))
        {
            self.status_note = None;
        }
        self.columns.refused = None;
        self.list.leave();
    }

    /// Why nothing is selected, when a row was gone to that can't be.
    pub(crate) fn refused_note(&self) -> Option<String> {
        let why = self
            .refused_row_note()
            .or_else(|| crate::ui::keys_tab::refused_note(self));
        if why.is_some() {
            return why;
        }
        let key = self.columns.refused.as_ref()?;
        let here = self.tab.shows_menu() && self.chosen() == (None, None);
        here.then(|| self.refusal(key).unwrap_or_else(|| FILE_CHANGED.into()))
    }

    /// Call before a key acts on the selected entry: it is for the row that has the focus, which
    /// Tab, a screen reader or a right-click may have given it without selecting it. When that
    /// can't be selected nothing is, and the status line says why.
    pub(super) fn select_focused(&mut self, ctx: &egui::Context) {
        let Some(focused) = ctx.memory(|m| m.focused()) else {
            return;
        };
        self.select_focused_row(focused);
        crate::ui::keys_tab::choose_focused(self, focused);
        crate::ui::files_tab::choose_focused(self, focused);
        if self.tab == Tab::Preview {
            self.select_focused_shown(focused);
        }
        if self.tab != Tab::Menu {
            return;
        }
        if self.held_row().map(row_id) == Some(focused) {
            return;
        }
        for depth in 0..=self.column_path.len() {
            let list = self.column_path[..depth].to_vec();
            let has_focus = |r: &&Row| r.key.as_ref().map(row_id) == Some(focused);
            let rows = self.preview.column(&list);
            if let Some(row) = rows.and_then(|rows| rows.iter().find(has_focus)).cloned() {
                self.select_row(&list, &row, false);
                return;
            }
        }
    }

    /// [`Self::select_focused`] for the menu in the preview.
    fn select_focused_shown(&mut self, focused: egui::Id) {
        let Some(key) = self
            .preview
            .shown_row(|key| crate::ui::preview::row_id(key) == focused)
        else {
            return;
        };
        if self.held_row() != Some(&key) {
            self.select_shown(key);
        }
    }

    pub(crate) fn select_nothing(&mut self) {
        self.here.selection = None;
        self.here.windows = None;
        self.here.new_rule = None;
    }

    /// Call when Windows' entry `key` is selected, and after each build while it is: keeps what
    /// there is to say of it when a menu doesn't have it.
    fn note_found(&mut self, key: &RowKey) {
        let generation = self.preview.built_for;
        let Some(row) = self.preview.row(key) else {
            let found = self.columns.windows.as_mut().filter(|f| f.key == *key);
            if let Some(found) = found.filter(|f| f.edited && f.generation != generation) {
                (found.generation, found.edited) = (generation, false);
            }
            return;
        };
        let name = match row.kind {
            NodeKind::Separator => "The separator".to_string(),
            _ => quoted(&row.title),
        };
        let absent = not_in_menu(&name);
        self.status_note.take_if(|note| *note == absent);
        self.columns.windows = Some(Found {
            key: key.clone(),
            name,
            generation,
            edited: false,
        });
    }

    /// Call when the text was changed for Windows' entry `key`, which got this `title` if any.
    pub(super) fn follow_windows(&mut self, key: &RowKey, title: Option<&str>) {
        if let Some(found) = self.columns.windows.as_mut().filter(|f| f.key == *key) {
            found.edited = true;
            if let Some(title) = title {
                found.name = quoted(title);
            }
        }
    }

    /// What is said of the selected entry of Windows when this right-click's menu doesn't have it.
    pub(crate) fn absent_windows(&self) -> Option<String> {
        let key = self.here.windows.as_ref()?;
        let found = self.columns.windows.as_ref().filter(|f| f.key == *key)?;
        let is_absent =
            found.generation == self.preview.built_for && self.preview.row(key).is_none();
        is_absent.then(|| not_in_menu(&found.name))
    }

    /// Finds the row of the app's selection, and opens the menus it is in. When the build doesn't
    /// show the text the selection is of, that waits for the next one, and no row that isn't the
    /// selection's stands for it meanwhile.
    fn find_selected(&mut self) {
        if let Some(key) = self.here.windows.clone() {
            self.note_found(&key);
            match self.preview.path_of(&key) {
                Some(path) => self.open_to(path),
                None if self.absent_windows().is_some() => self.columns.selected = None,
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
                && !self.files_current(std::slice::from_ref(&source.file))
            {
                self.columns.selected = self.held_row().cloned();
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
        if std::mem::take(&mut self.columns.reveal_moved) || !was_selected {
            self.columns.reveal_row = Some(key.clone());
        }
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
    /// is a submenu. False when the row does not match the text any more: the status line says so,
    /// the columns open and close all the same, and nothing is selected, so that no key or button
    /// acts on an entry that was left.
    pub(crate) fn select_row(&mut self, list: &[RowKey], row: &Row, open: bool) -> bool {
        let Some(key) = &row.key else { return false };
        self.columns.late = None;
        let selected = match key {
            RowKey::Own { source, .. } => self.click_shown(source),
            RowKey::Windows { .. } => {
                self.select_windows(key.clone());
                self.note_found(key);
                self.status_note = None;
                true
            }
        };
        if !selected {
            self.select_nothing();
        }
        self.columns.selected = selected.then(|| key.clone());
        self.columns.refused = (!selected).then(|| key.clone());
        self.columns.synced = Some(self.chosen());
        self.columns.reveal_row = Some(key.clone());
        let mut path = list.to_vec();
        if open && row.kind == NodeKind::Menu {
            path.push(key.clone());
        }
        self.open_columns(path);
        selected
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

    /// A click on something the build shows of `source`; whether it is the selection now.
    pub(crate) fn click_shown(&mut self, source: &SourceRef) -> bool {
        let sel = Selection {
            file: source.file.clone(),
            range: source.range,
        };
        self.click_row(sel, true)
    }

    /// Selects what the menu in the preview shows as `key`; the columns follow. False as in
    /// [`Self::select_row`].
    pub(crate) fn select_shown(&mut self, key: RowKey) -> bool {
        self.columns.late = None;
        match &key {
            RowKey::Own { source, .. } => {
                if !self.click_shown(source) {
                    self.select_nothing();
                    self.columns.selected = None;
                    self.columns.refused = Some(key);
                    self.columns.synced = Some(self.chosen());
                    return false;
                }
            }
            RowKey::Windows { .. } => {
                self.select_windows(key.clone());
                self.status_note = None;
            }
        }
        self.columns.refused = None;
        // Of an entry that is there twice, the one that was clicked.
        self.columns.reveal_row = Some(key.clone());
        self.columns.selected = Some(key);
        self.columns.synced = None;
        true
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
        match self.edit_files(add.files) {
            Ok(()) => {
                let (file, at) = add.entry;
                self.select_after_edit(&file, at);
                self.status_note = add.note.or(self.status_note.take());
                self.go_to_added(kind);
            }
            Err(e) => self.status_error = Some(format!("Could not add the entry: {e}")),
        }
    }

    /// An entry of `kind` was added and is selected: the keyboard goes where its title is to be typed,
    /// or to its row when it has none.
    pub(super) fn go_to_added(&mut self, kind: NewEntry) {
        let has_name = match kind {
            NewEntry::Separator => false,
            // There is only its title to give. A submenu's own column is what matters.
            NewEntry::Menu => !(self.columns.narrow && self.tab == Tab::Menu),
            _ => true,
        };
        let columns = &mut self.columns;
        (columns.details, columns.to_fields, columns.name_it) = (has_name, has_name, has_name);
        columns.to_row = !has_name;
        if self.tab == Tab::Files && has_name {
            crate::ui::files_tab::show_form(self);
        }
    }

    /// Gives the keyboard focus to the chosen row of the open tab, else to what adds one: a row that
    /// wasn't chosen could be deleted by the next key. False where the tab has neither.
    pub(super) fn focus_rows(&mut self, ctx: &egui::Context) -> bool {
        let is_list = self.list_kind().is_some();
        let is_form = self.columns.narrow && self.columns.details || self.here.new_rule.is_some();
        if self.over.is_some() || is_form || !(self.tab.shows_menu() || is_list) {
            return false;
        }
        ctx.request_repaint();
        let is_chosen = match is_list {
            true => self.list.selected.is_some(),
            false => self.selected_row().is_some(),
        };
        if !is_chosen {
            self.columns.to_add = match self.tab {
                Tab::Rules => !self.columns.narrow || self.list.in_list,
                tab => tab == Tab::Menu,
            };
            return self.columns.to_add;
        }
        let details = self.columns.details;
        self.back_to_row(ctx);
        self.columns.details = details;
        self.columns.to_details_button || ctx.memory(|m| m.focused().is_some())
    }

    /// Escape in the details goes back to the row they are of. Call after the tab was drawn;
    /// `details`: where they are.
    pub(super) fn escape_to_row(&mut self, ctx: &egui::Context, details: egui::Rect) {
        let focused = ctx.memory(|m| m.focused());
        let escape = ctx.input(|i| i.key_pressed(Key::Escape));
        if escape && self.columns.in_details && focused.is_none() {
            self.back_to_row(ctx);
        }
        let alone = self.columns.narrow && self.columns.details;
        // Escape closes these first.
        let popup = egui::Popup::is_any_open(ctx);
        self.columns.in_details =
            !popup && (alone || focused.is_some_and(|id| is_in(ctx, id, details)));
    }

    /// The list again, with the keyboard focus where the details were opened from: the selected row
    /// or, for the menu's own, the button in its heading. Without a row in the build, where Tab gets
    /// to in the last column. In the Preview tab it is the row of the menu there.
    pub(crate) fn back_to_row(&mut self, ctx: &egui::Context) {
        if self.list_kind().is_some() {
            self.back_to_list(ctx);
            return;
        }
        if self.tab == Tab::Preview {
            self.columns.details = false;
            if let Some(row) = self.preview.return_to_selected() {
                ctx.memory_mut(|m| m.request_focus(crate::ui::preview::row_id(&row)));
            }
            ctx.request_repaint();
            return;
        }
        let row = self
            .held_row()
            .filter(|key| self.preview.row(key).is_some());
        let row = row.cloned().or_else(|| self.first_row());
        let own = self.columns.narrow && row.is_some() && row.as_ref() == self.column_path.last();
        self.columns.details = false;
        self.columns.to_details_button = own;
        self.columns.reveal_row = row.filter(|_| !own);
        if let Some(key) = &self.columns.reveal_row {
            ctx.memory_mut(|m| m.request_focus(row_id(key)));
        }
        ctx.request_repaint();
    }
}
