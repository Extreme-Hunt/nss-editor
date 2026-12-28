//! Drag and drop of entries in the columns, the lists and the preview: the payload, what a drop
//! would do (for the tooltip), and applying it as minimal text edits. Planning is `nss_preview`'s
//! `plan_drop` and what a plan changes its `drop_edits`; this applies them to the documents. A new
//! entry gets its place the same way.

use std::path::PathBuf;
use std::time::Duration;

use eframe::egui;
use nss_model::edit::{EditError, TextEdit, apply_edits, diff_edit, map_range};
use nss_model::edit_entries::{FileMove, insert_entry};
use nss_model::locate::{container_holding, entry_starting_at};
use nss_model::project::Project;
use nss_model::templates::{NewEntry, entry_template};
use nss_model::{Entry, Root};
use nss_preview::columns::{Columns, Row, RowKey};
use nss_preview::{
    Dragged, DropPlan, DropTarget, MenuNode, MenuTree, NodePath, PreviewEnv, SourceRef,
    build_menu_with_budget, describe, drop_edits, plan_drop,
};
use rowan::TextSize;

pub(crate) use nss_preview::inserted_entry_start;

use crate::app::{App, Placement, Selection, placement_point};
use crate::document::EditKind;
use crate::preview_cache::node_at;
use crate::preview_state::same_file;
use crate::ui::inspector::finish_title;

/// Where a drag starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DragFrom {
    /// A row that stands for a place in the text: in the lists, or in the columns one that the menu
    /// doesn't show.
    Text,
    /// What the menu shows, in the preview or the columns.
    Preview,
}

/// What the lists and the preview carry while an entry is dragged.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DragPayload {
    pub dragged: Dragged,
    pub from: DragFrom,
    /// The workspace generation its offsets belong to.
    pub generation: u64,
    /// The preview build they were taken from.
    pub build: u64,
}

/// What dropping here would do, for the drag tooltip.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DropHint {
    pub text: String,
    pub refused: bool,
}

pub(crate) const FILE_CHANGED: &str = "The file changed; try again";
const NOT_DROPPED: &str = "Could not drop the entry";

/// A plan and its description, for one hover target, workspace generation and preview build.
pub(crate) struct DropCache {
    key: (DragPayload, DropTarget, u64, u64),
    plan: DropPlan,
    text: String,
}

/// The system item `node` at `path`, to be dragged.
pub(crate) fn system_item(node: &MenuNode, path: NodePath) -> Dragged {
    Dragged::System {
        title: node.title.clone(),
        sys_id: node.sys_id.clone(),
        modified_by: node.modified_by.clone(),
        path,
    }
}

/// The files whose offsets `dragged` carries: the entry's, or a system item's last rule's.
fn dragged_files(dragged: &Dragged) -> Vec<PathBuf> {
    match dragged {
        Dragged::Entry(src) => vec![src.file.clone()],
        Dragged::System { modified_by, .. } => modified_by
            .last()
            .map(|r| r.file.clone())
            .into_iter()
            .collect(),
    }
}

/// The files a drop reads or edits: the dragged ones, that of a target in the text, and every file the
/// plan touches.
fn drop_files(payload: &DragPayload, target: &DropTarget, plan: Option<&DropPlan>) -> Vec<PathBuf> {
    let mut files = dragged_files(&payload.dragged);
    if let DropTarget::Source { file, .. } = target {
        files.push(file.clone());
    }
    match plan {
        Some(DropPlan::Move { from, file, .. }) => {
            files.push(from.file.clone());
            files.push(file.clone());
        }
        Some(DropPlan::SetPlacement { entry: src, .. } | DropPlan::EditRule { rule: src, .. }) => {
            files.push(src.file.clone())
        }
        Some(DropPlan::NewModify { at, .. }) => files.push(at.file().to_path_buf()),
        Some(DropPlan::Refused(_)) | None => {}
    }
    files
}

/// Whether a drop of `payload` on `target` reads the preview's tree.
fn uses_preview(payload: &DragPayload, target: &DropTarget) -> bool {
    payload.from == DragFrom::Preview || matches!(target, DropTarget::Preview { .. })
}

/// Where a slot is, next to a row's entry or in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlotPlace {
    Before,
    After,
    /// Into a menu, at the end.
    Into,
}

/// The slot beside (or in) the node at `path` of `tree`.
pub(crate) fn preview_slot(
    tree: &MenuTree,
    path: &NodePath,
    place: SlotPlace,
) -> Option<DropTarget> {
    let (parent, index) = match place {
        SlotPlace::Into => (path.clone(), node_at(tree, path)?.children.len()),
        SlotPlace::Before | SlotPlace::After => {
            let (own, parent) = path.0.split_last()?;
            let index = own + usize::from(place == SlotPlace::After);
            (NodePath(parent.to_vec()), index)
        }
    };
    Some(DropTarget::Preview { parent, index })
}

/// What adding an entry changes.
pub(crate) struct Added {
    pub files: Vec<(PathBuf, Vec<TextEdit>)>,
    /// Where the new entry starts afterwards.
    pub entry: (PathBuf, TextSize),
    /// Why it is not where it was asked for.
    pub note: Option<String>,
}

/// A project with a new entry in its text, and the menu it gives.
struct Trial {
    project: Project,
    tree: MenuTree,
    columns: Columns,
    /// The new entry.
    new: SourceRef,
    /// The edit that put it into its file.
    edits: Vec<TextEdit>,
}

impl Trial {
    /// `key` in the text with the new entry.
    fn moved(&self, key: &RowKey) -> Option<RowKey> {
        let mut key = key.clone();
        if let RowKey::Own { source, .. } = &mut key
            && same_file(&source.file, &self.new.file)
        {
            source.range = map_range(source.range, &self.edits)?;
        }
        Some(key)
    }

    /// Whether the new entry is in the column of `menu`: right below `below`, or anywhere.
    fn is_there(&self, menu: &[RowKey], below: Option<&RowKey>) -> bool {
        let menu: Option<Vec<RowKey>> = menu.iter().map(|k| self.moved(k)).collect();
        let below = below.and_then(|k| self.moved(k));
        let Some(rows) = menu.and_then(|m| self.columns.rows(&m)) else {
            return false;
        };
        let is_new =
            |r: &&Row| matches!(&r.key, Some(RowKey::Own { source, .. }) if *source == self.new);
        let Some(below) = below else {
            return rows.iter().any(|r| is_new(&r));
        };
        // What doesn't show is between them by the text only, a line of Shell's by either.
        let from = rows.iter().skip_while(|r| r.key.as_ref() != Some(&below));
        let mut next = from
            .skip(1)
            .filter(|r| r.key.is_some() && (r.hidden.is_none() || is_new(r)));
        next.next().is_some_and(|r| is_new(&r))
    }
}

/// Puts a new entry of `kind` into the text: after the entry `below`, else at the end of `menu`
/// or, when that is none of the user's, of the main file.
fn try_add(
    project: &Project,
    (env, budget): (&PreviewEnv, Option<Duration>),
    menu: Option<&RowKey>,
    below: Option<&RowKey>,
    kind: NewEntry,
) -> Result<Trial, String> {
    let (file, at, placement) = match (below, menu) {
        (Some(RowKey::Own { source, .. }), _) => (&source.file, Some(source), Placement::After),
        (_, Some(RowKey::Own { source, .. })) => (&source.file, Some(source), Placement::Inside),
        _ => (&project.root.join("shell.nss"), None, Placement::Auto),
    };
    let file = project.file(file).ok_or("its file is gone")?;
    let root = Root::parse(&file.text).0;
    let at = at.map(|s| s.range.start());
    let (container, index) = placement_point(&root, at, kind, placement);
    let edits = insert_entry(&container, index, &entry_template(kind, &root));
    let edits = edits.map_err(|e| e.to_string())?;
    let start = inserted_entry_start(&edits).ok_or("there is nothing to add")?;
    let text = apply_edits(&file.text, &edits).map_err(|e| e.to_string())?;
    let entry = entry_starting_at(&Root::parse(&text).0, start).ok_or("there is nothing to add")?;
    let new = SourceRef {
        file: file.path.clone(),
        range: entry.syntax().text_range(),
    };
    let mut project = project.clone();
    project.set_text(&new.file, text);
    let tree = build_menu_with_budget(&project, env, budget);
    let columns = Columns::of(&project, &tree);
    Ok(Trial {
        project,
        tree,
        columns,
        new,
        edits,
    })
}

/// Plans adding an entry of `kind` to the column of `menu`, below the row `below` or at the end.
/// In the text it goes after its neighbour; when the menu then has it somewhere else, it is
/// dropped where it was asked for.
fn plan_new(
    project: &Project,
    (env, budget): (&PreviewEnv, Option<Duration>),
    menu: &[RowKey],
    below: Option<&RowKey>,
    kind: NewEntry,
) -> Result<Added, String> {
    let trial = try_add(project, (env, budget), menu.last(), below, kind)?;
    let as_written = |note| Added {
        files: vec![(trial.new.file.clone(), trial.edits.clone())],
        entry: (trial.new.file.clone(), trial.new.range.start()),
        note,
    };
    if trial.is_there(menu, below) {
        return Ok(as_written(None));
    }
    let node = |key: Option<&RowKey>| {
        let key = trial.moved(key?)?;
        trial.columns.row(&key)?.node.clone()
    };
    let slot = match below {
        Some(_) => node(below).and_then(|n| preview_slot(&trial.tree, &n, SlotPlace::After)),
        None => node(menu.last()).and_then(|n| preview_slot(&trial.tree, &n, SlotPlace::Into)),
    };
    let plan = slot.map(|slot| {
        let dragged = Dragged::Entry(trial.new.clone());
        plan_drop(&trial.project, &trial.tree, env, &dragged, &slot)
    });
    let why = match &plan {
        None => "this menu doesn't show now",
        Some(DropPlan::Refused(why)) => why.split_once(": ").map_or(why.as_str(), |(_, w)| w),
        Some(plan) => {
            let mut done = trial.project.clone();
            let drop = drop_edits(&trial.project, plan)?;
            for (file, edits) in &drop.files {
                let text = done.file(file).map(|f| f.text.clone()).unwrap_or_default();
                let text = apply_edits(&text, edits).map_err(|e| e.to_string())?;
                done.set_text(file, text);
            }
            // Both as one step: from the text there is to the last one.
            let files = done.files.values().filter_map(|new| {
                let old = project.file(&new.path)?;
                Some((new.path.clone(), vec![diff_edit(&old.text, &new.text)?]))
            });
            let mut files: Vec<_> = files.collect();
            files.sort_by_key(|(file, _)| same_file(file, &drop.entry.0));
            return Ok(Added {
                files,
                entry: drop.entry,
                note: None,
            });
        }
    };
    // Below one of the user's own it is at least in the text.
    match below.or(menu.last()) {
        Some(RowKey::Own { .. }) => Ok(as_written(Some(format!("Added in the text only: {why}")))),
        _ => Err(why.to_string()),
    }
}

impl App {
    /// Plans adding an entry of `kind` to a column (see [`plan_new`]). `None` while the preview is
    /// not of the live text.
    pub(crate) fn plan_add(
        &self,
        menu: &[RowKey],
        below: Option<&RowKey>,
        kind: NewEntry,
    ) -> Result<Option<Added>, String> {
        let Some(ws) = self.ws.as_ref() else {
            return Ok(None);
        };
        if self.preview.built_for != ws.generation() || self.preview.needs_rebuild(ws) {
            return Ok(None);
        }
        let budget = self.preview.build_budget();
        let planned = self.preview.with_env(self.system.as_ref(), |env| {
            plan_new(&ws.preview_project(), (env, budget), menu, below, kind)
        })?;
        let files: Vec<PathBuf> = planned.files.iter().map(|(f, _)| f.clone()).collect();
        if let Some(broken) = ws.stale_files().iter().find(|f| files.contains(f)) {
            let name = broken.strip_prefix(ws.root()).unwrap_or(broken);
            return Err(format!("{} has errors", name.display()));
        }
        Ok(self.files_current(&files).then_some(planned))
    }

    /// The slot in the text next to (or in) the entry of `row`, counted as `move_entry` does.
    pub(crate) fn text_slot(&mut self, row: &Selection, place: SlotPlace) -> Option<DropTarget> {
        let root = self.ws.as_mut()?.parsed(&row.file)?;
        let entry = entry_starting_at(&root, row.range.start())
            .filter(|e| e.syntax().text_range() == row.range)?;
        let (menu_start, index) = match (place, &entry) {
            (SlotPlace::Into, Entry::Menu(m)) => (Some(row.range.start()), m.body().len()),
            (SlotPlace::Into, _) => return None,
            (SlotPlace::Before | SlotPlace::After, _) => {
                let (container, own) = container_holding(&entry)?;
                let index = own + usize::from(place == SlotPlace::After);
                (container.menu_start(), index)
            }
        };
        Some(DropTarget::Source {
            file: row.file.clone(),
            menu_start,
            index,
        })
    }

    /// Whether `files` all still are what their rows describe (see `row_is_current`), and not
    /// shown from a last good version.
    pub(crate) fn files_current(&self, files: &[PathBuf]) -> bool {
        self.files_refusal(files).is_none()
    }

    /// Why one of `files` is not (see `row_refusal`).
    fn files_refusal(&self, files: &[PathBuf]) -> Option<String> {
        files.iter().find_map(|f| self.row_refusal(f, true))
    }

    /// Picks up `dragged` (a row's entry or system item): only from a row that describes the
    /// live text, stamped with the generation (and preview build) its offsets belong to.
    pub(crate) fn start_drag(&mut self, ctx: &egui::Context, dragged: Dragged, from: DragFrom) {
        let Some(dragged) = self.after_title(dragged) else {
            return;
        };
        let Some(ws) = self.ws.as_ref() else {
            return;
        };
        let built = self.preview.built_for == ws.generation();
        let why = (!built).then(|| FILE_CHANGED.to_string());
        if let Some(why) = why.or_else(|| self.files_refusal(&dragged_files(&dragged))) {
            self.status_note = Some(why);
            return;
        }
        let payload = DragPayload {
            dragged,
            from,
            generation: ws.generation(),
            build: self.preview.rebuild_count(),
        };
        egui::DragAndDrop::set_payload(ctx, payload);
    }

    /// Writes a title that is still being typed, so that it is a step before the drop, and finds
    /// `dragged` in the text and the menu it gives. `None` when the title is refused, which is said,
    /// or `dragged` is gone.
    fn after_title(&mut self, dragged: Dragged) -> Option<Dragged> {
        let versions = |app: &App| -> Vec<u64> {
            let ws = app.ws.as_ref();
            let docs = ws.into_iter().flat_map(|ws| ws.files().map(|f| ws.doc(f)));
            docs.flatten().map(|doc| doc.version()).collect()
        };
        let before = versions(self);
        if !finish_title(self) {
            return None;
        }
        if versions(self) == before {
            return Some(dragged);
        }
        let ws = self.ws.as_mut()?;
        // What the rows were made from.
        let old: Vec<_> = dragged_files(&dragged)
            .iter()
            .filter_map(|file| ws.refreshed_text(file).map(str::to_string))
            .collect();
        ws.refresh();
        self.build_preview();
        match dragged {
            Dragged::Entry(SourceRef { file, range }) => {
                let new = self.ws.as_ref()?.refreshed_text(&file)?;
                let edits: Vec<_> = diff_edit(old.first()?, new).into_iter().collect();
                let range = map_range(range, &edits)?;
                Some(Dragged::Entry(SourceRef { file, range }))
            }
            Dragged::System { sys_id, path, .. } => {
                let node = node_at(self.preview.tree.as_ref()?, &path)?;
                (node.source.is_none() && node.sys_id == sys_id).then(|| system_item(node, path))
            }
        }
    }

    /// Why the drop's offsets don't all describe the live text, if so. They do when the payload's
    /// stamp is the current generation (and preview build), and every file of the drop is current.
    /// Both are needed: the stamp alone does not see typing since the last refresh (the generation
    /// only moves on a refresh), which `files_current` catches by comparing each document's text
    /// with the refreshed one.
    fn drop_refusal(
        &self,
        payload: &DragPayload,
        target: &DropTarget,
        plan: Option<&DropPlan>,
    ) -> Option<String> {
        let generation = self.ws.as_ref().map(|ws| ws.generation());
        let stamped =
            Some(payload.generation) == generation && payload.build == self.preview.rebuild_count();
        if !stamped {
            return Some(FILE_CHANGED.into());
        }
        self.files_refusal(&drop_files(payload, target, plan))
    }

    /// The plan for dropping `payload` on `target` and its description, planned on the project
    /// (whose offsets equal the live text, as the drop is current) and the current tree; `Err`
    /// says why when a file changed or has errors. Cached per target, generation and preview build.
    fn current_drop_plan(
        &mut self,
        payload: &DragPayload,
        target: &DropTarget,
    ) -> Result<(DropPlan, String), String> {
        if let Some(why) = self.drop_refusal(payload, target, None) {
            return Err(why);
        }
        let ws = self.ws.as_ref().ok_or(FILE_CHANGED)?;
        let key = (
            payload.clone(),
            target.clone(),
            ws.generation(),
            self.preview.rebuild_count(),
        );
        let (plan, text) = match self.drop_cache.as_ref().filter(|c| c.key == key) {
            Some(c) => (c.plan.clone(), c.text.clone()),
            None => {
                let empty = MenuTree::default();
                // Away from the preview the tree only names entries: only when its offsets are
                // the project's.
                let tree = match &self.preview.tree {
                    Some(t)
                        if self.preview.built_for == ws.generation()
                            && (uses_preview(payload, target) || ws.stale_files().is_empty()) =>
                    {
                        t
                    }
                    _ => &empty,
                };
                // A preview drop is tried out in what the preview shows, with stale files as they
                // last were. The files it edits are the same in both (checked below).
                let project = if uses_preview(payload, target) {
                    ws.preview_project()
                } else {
                    std::borrow::Cow::Borrowed(ws.project())
                };
                let plan = self.preview.with_env(self.system.as_ref(), |env| {
                    plan_drop(&project, tree, env, &payload.dragged, target)
                });
                let text = describe(&project, tree, &plan);
                self.drop_cache = Some(DropCache {
                    key,
                    plan: plan.clone(),
                    text: text.clone(),
                });
                (plan, text)
            }
        };
        match self.drop_refusal(payload, target, Some(&plan)) {
            Some(why) => Err(why),
            None => Ok((plan, text)),
        }
    }

    /// What dropping `payload` on `target` would do, for the tooltip.
    pub(crate) fn drop_hint(&mut self, payload: &DragPayload, target: &DropTarget) -> DropHint {
        match self.current_drop_plan(payload, target) {
            Ok((plan, text)) => DropHint {
                refused: matches!(plan, DropPlan::Refused(_)),
                text,
            },
            Err(text) => DropHint {
                text,
                refused: true,
            },
        }
    }

    /// Drops `payload` on `target`: planned again on the current text (never a plan from an
    /// earlier frame), applied as minimal edits (one undo step per file), and the moved or
    /// edited entry selected. A refused drop edits nothing; one that can't be applied says so in
    /// the status bar.
    pub(crate) fn apply_drop(&mut self, payload: &DragPayload, target: &DropTarget) {
        self.drop_cache = None;
        let plan = match self.current_drop_plan(payload, target) {
            Ok((plan, _)) => plan,
            Err(why) => {
                self.status_note = Some(why);
                return;
            }
        };
        self.drop_cache = None;
        if matches!(plan, DropPlan::Refused(_)) {
            return;
        }
        match self.apply_drop_plan(&plan) {
            Ok((file, at)) => self.select_after_edit(&file, at),
            Err(why) => self.status_note = Some(why),
        }
    }

    /// Applies `plan` (not a refusal), planned on the current text; where the entry to select
    /// starts afterwards, or what to say in the status bar.
    fn apply_drop_plan(&mut self, plan: &DropPlan) -> Result<(PathBuf, TextSize), String> {
        let ws = self.ws.as_ref().ok_or(NOT_DROPPED)?;
        let drop = drop_edits(ws.project(), plan).map_err(|why| format!("{NOT_DROPPED}: {why}"))?;
        self.edit_files(drop.files)
            .map_err(|e| format!("{NOT_DROPPED}: {e}"))?;
        Ok(drop.entry)
    }

    /// Edits one file, or two as one step: both or neither. What moves goes from the first to the
    /// second.
    pub(crate) fn edit_files(
        &mut self,
        files: Vec<(PathBuf, Vec<TextEdit>)>,
    ) -> Result<(), EditError> {
        let mut files = files.into_iter();
        match (files.next(), files.next(), files.next()) {
            (Some((from, source)), Some((to, target)), None) => {
                self.edit_two_files(FileMove { source, target }, &from, &to)
            }
            (Some((file, edits)), None, _) => self.edit_file(&file, EditKind::Other, |_| edits),
            (None, ..) => Err(EditError::UnknownFile),
            // They could not be undone together.
            (.., Some(_)) => Err(EditError::TooManyFiles),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two files change together or not at all.
    #[test]
    fn a_failing_edit_of_two_files_changes_neither() {
        let td = tempfile::tempdir().unwrap();
        for name in ["shell.nss", "x.nss"] {
            std::fs::write(td.path().join(name), "item(title='a')\n").unwrap();
        }
        let mut app = App::new(Some(td.path().to_path_buf()), None);
        app.finish_work();
        let add = |at: u32| {
            vec![TextEdit {
                range: rowan::TextRange::empty(at.into()),
                insert: "// b\n".into(),
            }]
        };
        let file = |name: &str| td.path().join(name);
        let text = |app: &App, name: &str| {
            let ws = app.workspace().unwrap();
            ws.doc(&file(name)).unwrap().text().to_string()
        };
        let beyond = vec![(file("shell.nss"), add(0)), (file("x.nss"), add(999))];
        assert!(app.edit_files(beyond).is_err());
        assert_eq!(text(&app, "shell.nss"), "item(title='a')\n");
        let good = vec![(file("shell.nss"), add(0)), (file("x.nss"), add(0))];
        app.edit_files(good.clone()).unwrap();
        // A third would not be undone with them.
        let before = ["shell.nss", "x.nss"].map(|name| text(&app, name));
        let three = [good, vec![(file("shell.nss"), add(0))]].concat();
        assert!(app.edit_files(three).is_err());
        assert_eq!(["shell.nss", "x.nss"].map(|name| text(&app, name)), before);
        for name in ["shell.nss", "x.nss"] {
            assert!(text(&app, name).starts_with("// b\n"), "{name}");
        }
    }
}
