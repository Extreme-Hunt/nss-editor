//! Drag and drop of entries in the outline and the preview: the payload, what a drop would do
//! (for the tooltip), and applying it as minimal text edits. Planning is `nss_preview`'s
//! `plan_drop`; this turns a plan into edits.

use std::path::{Path, PathBuf};

use eframe::egui;
use nss_model::ast::entry_at;
use nss_model::edit::{QuoteStyle, TextEdit, apply_edits, preferred_quote, string_literal_styled};
use nss_model::edit_entries::{Container, insert_entry, move_entry, move_entry_between};
use nss_model::form::{
    FieldSpec, FieldState, Literal, field_edits, field_state, fields_for, preferred_choice_style,
    render_literal,
};
use nss_model::project::key_of;
use nss_model::{AstNode, Entry, Root};
use nss_preview::{
    Dragged, DropPlan, DropTarget, MenuTree, Placement as DropPlace, describe, plan_drop,
};
use rowan::{TextRange, TextSize};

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
        Some(DropPlan::NewModify { file, .. }) => files.push(file.clone()),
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
    /// current generation (and preview build), and every file of the drop is current.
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
                let plan = plan_drop(ws.project(), tree, &payload.dragged, target);
                let text = describe(ws.project(), tree, &plan);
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
        match self.apply_drop_plan(plan) {
            Ok((file, at)) => self.select_after_edit(&file, at),
            Err(why) => self.status_note = Some(why),
        }
    }

    /// Applies `plan` (not a refusal); where the entry to select starts afterwards, or what to
    /// say in the status bar.
    fn apply_drop_plan(&mut self, plan: DropPlan) -> Result<(PathBuf, TextSize), String> {
        let failed = |e: nss_model::edit::EditError| format!("{NOT_DROPPED}: {e}");
        match plan {
            DropPlan::Move {
                from,
                file,
                menu_start,
                index,
                ..
            } if key_of(&from.file) == key_of(&file) => {
                let mut result = Err(FILE_CHANGED.to_string());
                self.edit_file(&file, EditKind::Other, |root| {
                    let Some((e, c)) = entry_starting(root, from.range.start())
                        .zip(container_in(root, menu_start))
                    else {
                        return Vec::new();
                    };
                    match move_entry(&e, &c, index) {
                        Ok(edits) => {
                            result = inserted_entry_start(&edits).ok_or(NOT_DROPPED.to_string());
                            edits
                        }
                        Err(e) => {
                            result = Err(failed(e));
                            Vec::new()
                        }
                    }
                })
                .map_err(failed)?;
                result.map(|at| (file, at))
            }
            DropPlan::Move {
                from,
                file,
                menu_start,
                index,
                ..
            } => {
                let ws = self.ws.as_mut().ok_or(NOT_DROPPED)?;
                let mut root_of = |f: &Path| {
                    ws.doc_mut(f)
                        .map(|d| d.parsed().root.clone())
                        .ok_or(FILE_CHANGED)
                };
                let (source, target) = (root_of(&from.file)?, root_of(&file)?);
                let (Some(e), Some(c)) = (
                    entry_starting(&source, from.range.start()),
                    container_in(&target, menu_start),
                ) else {
                    return Err(FILE_CHANGED.into());
                };
                let mv = move_entry_between(&e, &c, index).map_err(failed)?;
                let at = inserted_entry_start(&mv.target).ok_or(NOT_DROPPED)?;
                self.edit_two_files(mv, &from.file, &file).map_err(failed)?;
                Ok((file, at))
            }
            DropPlan::SetPlacement {
                entry: src,
                menu,
                pos,
            }
            | DropPlan::EditRule {
                rule: src,
                menu,
                pos,
            } => {
                let start = src.range.start();
                let mut edited = false;
                self.edit_file(&src.file, EditKind::Other, |root| {
                    let edits = placement_edits(root, start, &menu, &pos);
                    edited = !edits.is_empty();
                    edits
                })
                .map_err(failed)?;
                if !edited {
                    return Err(NOT_DROPPED.into());
                }
                // The edits are inside the entry: it still starts there.
                Ok((src.file, start))
            }
            DropPlan::NewModify {
                file,
                find,
                menu,
                pos,
            } => {
                let mut result = Err(NOT_DROPPED.to_string());
                self.edit_file(&file, EditKind::Other, |root| {
                    let rule = new_modify_text(root, &find, &menu, &pos);
                    let end = root.entries().count();
                    match insert_entry(&Container::Root(root.clone()), end, &rule) {
                        Ok(edits) => {
                            result = inserted_entry_start(&edits).ok_or(NOT_DROPPED.to_string());
                            edits
                        }
                        Err(e) => {
                            result = Err(failed(e));
                            Vec::new()
                        }
                    }
                })
                .map_err(failed)?;
                result.map(|at| (file, at))
            }
            DropPlan::Refused(why) => Err(why),
        }
    }
}

/// The entry starting exactly at `start`.
fn entry_starting(root: &Root, start: TextSize) -> Option<Entry> {
    entry_at(root, start).filter(|e| e.syntax().text_range().start() == start)
}

/// The root (`menu_start` `None`) or the menu starting at `menu_start`.
fn container_in(root: &Root, menu_start: Option<TextSize>) -> Option<Container> {
    match menu_start {
        None => Some(Container::Root(root.clone())),
        Some(s) => match entry_starting(root, s)? {
            Entry::Menu(m) => Some(Container::Menu(m)),
            _ => None,
        },
    }
}

/// Where the entry that `edits` insert (the edit with text) starts once they are applied: the
/// first entry of the inserted text, shifted by the edits before it.
fn inserted_entry_start(edits: &[TextEdit]) -> Option<TextSize> {
    let ins = edits.iter().find(|e| !e.insert.is_empty())?;
    let lead = Root::parse(&ins.insert)
        .0
        .entries()
        .next()?
        .syntax()
        .text_range()
        .start();
    let len = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
    let shift: i64 = edits
        .iter()
        .filter(|e| !std::ptr::eq(*e, ins) && e.range.end() <= ins.range.start())
        .map(|e| len(e.insert.len()) - i64::from(u32::from(e.range.len())))
        .sum();
    let at = i64::from(u32::from(ins.range.start())) + shift + i64::from(u32::from(lead));
    u32::try_from(at).ok().map(TextSize::new)
}

/// The form field `name` of an entry kind.
fn field(entry_kind: &str, name: &str) -> Option<&'static FieldSpec> {
    fields_for(entry_kind).into_iter().find(|f| f.name == name)
}

/// `pos=` text as a literal: a decimal integer is a number; anything else a choice, written as
/// `entry`'s current choice is, else as the file mostly writes `pos`.
fn pos_literal(root: &Root, entry: Option<&Entry>, spec: &FieldSpec, text: &str) -> Literal {
    if !text.is_empty()
        && text.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = text.parse::<u32>()
    {
        return Literal::Number(f64::from(n));
    }
    let style = match entry.map(|e| field_state(e, spec)) {
        Some(FieldState::Literal(Literal::Choice(_, style))) => style,
        _ => preferred_choice_style(root, "pos"),
    };
    Literal::Choice(text.to_string(), style)
}

/// The edits that make `entry`'s `name` (`menu` or `pos`) follow `place`.
fn placement_field(root: &Root, entry: &Entry, name: &str, place: &DropPlace) -> Vec<TextEdit> {
    let Some(spec) = field(entry.kind_name(), name) else {
        return Vec::new();
    };
    let new = match place {
        DropPlace::Keep => return Vec::new(),
        DropPlace::Remove => FieldState::Unset,
        DropPlace::Set(s) if name == "pos" => {
            FieldState::Literal(pos_literal(root, Some(entry), spec, s))
        }
        DropPlace::Set(s) => FieldState::Literal(Literal::Text(s.clone())),
    };
    field_edits(root, entry, spec, &new)
}

/// `menu=` and `pos=` of the entry starting at `start`, as one list of edits (one undo step).
/// When both change, `pos=` is planned on the text with `menu=` already changed and the two
/// become one edit spanning both: planned on one root they can collide (two `( … )` added to a
/// bare `separator`, two properties glued into an empty `item()`, a removed `( … )` that
/// `pos=` would be added into).
fn placement_edits(
    root: &Root,
    start: TextSize,
    menu: &DropPlace,
    pos: &DropPlace,
) -> Vec<TextEdit> {
    let Some(entry) = entry_starting(root, start) else {
        return Vec::new();
    };
    let menu_edits = placement_field(root, &entry, "menu", menu);
    if menu_edits.is_empty() {
        return placement_field(root, &entry, "pos", pos);
    }
    let text = root.syntax().text().to_string();
    let Ok(step) = apply_edits(&text, &menu_edits) else {
        return Vec::new();
    };
    let next = Root::parse(&step).0;
    let Some(entry) = entry_starting(&next, start) else {
        return Vec::new();
    };
    let pos_edits = placement_field(&next, &entry, "pos", pos);
    if pos_edits.is_empty() {
        return menu_edits;
    }
    apply_edits(&step, &pos_edits)
        .ok()
        .and_then(|done| diff_edit(&text, &done))
        .into_iter()
        .collect()
}

/// One edit turning `old` into `new`: the span between their common prefix and suffix.
fn diff_edit(old: &str, new: &str) -> Option<TextEdit> {
    if old == new {
        return None;
    }
    let mut prefix = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(prefix) || !new.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let room = old.len().min(new.len()) - prefix;
    let mut suffix = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    let size = |n: usize| TextSize::new(u32::try_from(n).unwrap_or(u32::MAX));
    Some(TextEdit {
        range: TextRange::new(size(prefix), size(old.len() - suffix)),
        insert: new[prefix..new.len() - suffix].to_string(),
    })
}

/// `modify(find=… menu=… pos=…)` for a new rule, without the parts it keeps or removes. Strings
/// take the file's usual quote for the property, unless that needs escapes to hold the text.
fn new_modify_text(root: &Root, find: &str, menu: &DropPlace, pos: &DropPlace) -> String {
    let quoted = |text: &str, prop: &str| {
        let quote = match preferred_quote(root, prop) {
            QuoteStyle::Double if text.contains(['"', '\\']) => QuoteStyle::Single,
            q => q,
        };
        string_literal_styled(text, quote)
    };
    let mut parts = vec![format!("find={}", quoted(find, "find"))];
    if let DropPlace::Set(m) = menu {
        parts.push(format!("menu={}", quoted(m, "menu")));
    }
    if let (DropPlace::Set(p), Some(spec)) = (pos, field("modify", "pos")) {
        let lit = pos_literal(root, None, spec, p);
        parts.push(format!("pos={}", render_literal(root, spec, &lit, None)));
    }
    format!("modify({})", parts.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(s: &str) -> DropPlace {
        DropPlace::Set(s.into())
    }

    /// `placement_edits` on the first entry of `text`, applied.
    fn placed(text: &str, menu: &DropPlace, pos: &DropPlace) -> String {
        let root = Root::parse(text).0;
        let start = root.entries().next().unwrap().syntax().text_range().start();
        let edits = placement_edits(&root, start, menu, pos);
        assert!(edits.len() <= 1, "one edit at most: {edits:?}");
        apply_edits(text, &edits).unwrap()
    }

    #[test]
    fn placement_sets_both_in_one_edit() {
        assert_eq!(
            placed("item(title='a')", &set("Develop/git"), &set("2")),
            "item(title='a' menu='Develop/git' pos=2)"
        );
        // An existing choice keeps its style.
        assert_eq!(
            placed(
                "item(pos=\"top\" menu=\"x\")",
                &DropPlace::Keep,
                &set("bottom")
            ),
            "item(pos=\"bottom\" menu=\"x\")"
        );
        assert_eq!(
            placed("item(pos=pos.top)", &DropPlace::Keep, &set("bottom")),
            "item(pos=pos.bottom)"
        );
    }

    #[test]
    fn placement_without_a_property_list() {
        assert_eq!(
            placed("separator", &set("M"), &set("top")),
            "separator(menu='M' pos=top)"
        );
        assert_eq!(
            placed("item()", &set("x"), &set("top")),
            "item(menu='x' pos=top)"
        );
    }

    #[test]
    fn removing_the_only_property_while_adding_pos() {
        // Removing the only property drops its `( … )`, where `pos=` would be added.
        assert_eq!(
            placed("item(menu='x')\n", &DropPlace::Remove, &set("top")),
            "item(pos=top)\n"
        );
    }

    #[test]
    fn new_rule_text() {
        let root = Root::parse("modify(find=\"a\" menu=\"b\" pos=\"top\")\n").0;
        assert_eq!(
            new_modify_text(&root, "\"send to\"", &set("More"), &set("1")),
            "modify(find='\"send to\"' menu=\"More\" pos=1)"
        );
        assert_eq!(
            new_modify_text(&root, "\"x\"", &DropPlace::Remove, &set("bottom")),
            "modify(find='\"x\"' pos=\"bottom\")"
        );
        let root = Root::parse("").0;
        assert_eq!(
            new_modify_text(&root, "\"x\"", &set("M"), &DropPlace::Keep),
            "modify(find='\"x\"' menu='M')"
        );
    }

    #[test]
    fn diff_edit_is_minimal() {
        let e = diff_edit("abcXdef", "abcYYdef").unwrap();
        assert_eq!(u32::from(e.range.start()), 3);
        assert_eq!(u32::from(e.range.end()), 4);
        assert_eq!(e.insert, "YY");
        assert_eq!(diff_edit("same", "same"), None);
        // Never splits a character.
        let e = diff_edit("aé", "aè").unwrap();
        assert_eq!(apply_edits("aé", &[e]).unwrap(), "aè");
    }
}
