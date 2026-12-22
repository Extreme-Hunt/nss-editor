//! Drag and drop of entries in the outline and the preview: the payload, what a drop would do
//! (for the tooltip), and applying it as minimal text edits. Planning is `nss_preview`'s
//! `plan_drop` and what a plan changes its `drop_edits`; this applies them to the documents.

use std::path::PathBuf;

use eframe::egui;
use nss_model::edit::EditError;
use nss_model::edit_entries::FileMove;
use nss_model::project::key_of;
use nss_preview::{Dragged, DropPlan, DropTarget, MenuTree, describe, drop_edits, plan_drop};
use rowan::TextSize;

pub(crate) use nss_preview::inserted_entry_start;

use crate::app::App;
use crate::document::EditKind;

/// What the outline and the preview carry while an entry is dragged.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DragPayload {
    pub dragged: Dragged,
    /// Picked up in the preview: its offsets come from the preview's tree.
    pub from_preview: bool,
    /// The workspace generation its offsets belong to.
    pub generation: u64,
    /// For a preview drag, the preview build it was taken from.
    pub build: Option<u64>,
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

/// The files a drop reads or edits: the dragged ones, an outline target's, and every file the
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
    payload.from_preview || matches!(target, DropTarget::Preview { .. })
}

impl App {
    /// Whether `files` all still are what their rows describe (see `row_is_current`); with
    /// `preview`, also not shown from a last good version.
    fn files_current(&self, files: &[PathBuf], preview: bool) -> bool {
        let Some(ws) = self.ws.as_ref() else {
            return false;
        };
        let stale: Vec<_> = ws.stale_files().iter().map(|f| key_of(f)).collect();
        files
            .iter()
            .all(|f| self.row_is_current(f, preview) && !(preview && stale.contains(&key_of(f))))
    }

    /// Picks up `dragged` (a row's entry or system item): only from a row that describes the
    /// live text, stamped with the generation (and preview build) its offsets belong to.
    pub(crate) fn start_drag(&mut self, ctx: &egui::Context, dragged: Dragged, from_preview: bool) {
        let Some(ws) = self.ws.as_ref() else {
            return;
        };
        let built = !from_preview || self.preview.built_for == ws.generation();
        if !built || !self.files_current(&dragged_files(&dragged), from_preview) {
            self.status_note = Some(FILE_CHANGED.into());
            return;
        }
        let payload = DragPayload {
            dragged,
            from_preview,
            generation: ws.generation(),
            build: from_preview.then(|| self.preview.rebuild_count()),
        };
        egui::DragAndDrop::set_payload(ctx, payload);
    }

    /// Whether the drop's offsets all describe the live text: the payload's stamp is the
    /// current generation (and preview build), and every file of the drop is current. Both are
    /// needed: the stamp alone does not see typing since the last refresh (the generation only
    /// moves on a refresh), which `files_current` catches by comparing each document's text
    /// with the refreshed one.
    fn drop_is_current(
        &self,
        payload: &DragPayload,
        target: &DropTarget,
        plan: Option<&DropPlan>,
    ) -> bool {
        let Some(ws) = self.ws.as_ref() else {
            return false;
        };
        let stamped = payload.generation == ws.generation()
            && payload
                .build
                .is_none_or(|b| b == self.preview.rebuild_count());
        stamped
            && self.files_current(
                &drop_files(payload, target, plan),
                uses_preview(payload, target),
            )
    }

    /// The plan for dropping `payload` on `target` and its description, planned on the project
    /// (whose offsets equal the live text, as the drop is current) and the current tree; `None`
    /// when a file changed. Cached per target, generation and preview build.
    fn current_drop_plan(
        &mut self,
        payload: &DragPayload,
        target: &DropTarget,
    ) -> Option<(DropPlan, String)> {
        if !self.drop_is_current(payload, target, None) {
            return None;
        }
        let ws = self.ws.as_ref()?;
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
        self.drop_is_current(payload, target, Some(&plan))
            .then_some((plan, text))
    }

    /// What dropping `payload` on `target` would do, for the tooltip.
    pub(crate) fn drop_hint(&mut self, payload: &DragPayload, target: &DropTarget) -> DropHint {
        match self.current_drop_plan(payload, target) {
            Some((plan, text)) => DropHint {
                refused: matches!(plan, DropPlan::Refused(_)),
                text,
            },
            None => DropHint {
                text: FILE_CHANGED.into(),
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
        let Some((plan, _)) = self.current_drop_plan(payload, target) else {
            self.status_note = Some(FILE_CHANGED.into());
            return;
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
        let failed = |e: EditError| format!("{NOT_DROPPED}: {e}");
        let mut files = drop.files.into_iter();
        match (files.next(), files.next()) {
            (Some((from, source)), Some((to, target))) => self
                .edit_two_files(FileMove { source, target }, &from, &to)
                .map_err(failed)?,
            (Some((file, edits)), None) => self
                .edit_file(&file, EditKind::Other, |_| edits)
                .map_err(failed)?,
            _ => return Err(NOT_DROPPED.into()),
        }
        Ok(drop.entry)
    }
}
