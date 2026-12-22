//! Turns a [`DropPlan`] into minimal text edits, so the editor and the planner's own check apply
//! exactly the same thing.

use crate::drop::{DropPlan, Placement, RuleAt, RuleFilter, RuleItem};
use nss_model::edit::{
    QuoteStyle, TextEdit, apply_edits, diff_edit, preferred_quote, string_literal_styled,
};
use nss_model::edit_entries::{Container, insert_entry, move_entry, move_entry_between};
use nss_model::form::{
    FieldSpec, FieldState, Literal, field_edits, field_state, fields_for, preferred_choice_style,
    render_literal,
};
use nss_model::project::{Project, key_of};
use nss_model::{AstNode, Entry, Root, container_holding, entry_starting_at};
use rowan::TextSize;
use std::path::{Path, PathBuf};

const GONE: &str = "the entry is no longer in its file";
pub(crate) const NOTHING: &str = "nothing to change";

/// What a drop changes: the edits of each file (each one undo step), and where the moved or
/// edited entry starts afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropEdits {
    pub files: Vec<(PathBuf, Vec<TextEdit>)>,
    pub entry: (PathBuf, TextSize),
}

/// The edits `plan` makes to the texts in `project`, or why there are none.
pub fn drop_edits(project: &Project, plan: &DropPlan) -> Result<DropEdits, String> {
    let root = |file: &Path| {
        let f = project.file(file).ok_or(GONE)?;
        Ok::<_, String>(Root::parse(&f.text).0)
    };
    match plan {
        DropPlan::Move {
            from,
            file,
            menu_start,
            index,
            menu,
            pos,
            ..
        } => {
            let source = root(&from.file)?;
            let same = key_of(&from.file) == key_of(file);
            let target = if same { source.clone() } else { root(file)? };
            let (e, c) = entry_starting_at(&source, from.range.start())
                .zip(container_in(&target, *menu_start))
                .ok_or(GONE)?;
            let (removed, moved) = if same {
                let edits = move_entry(&e, &c, *index).map_err(|e| e.to_string())?;
                (Vec::new(), edits)
            } else {
                let mv = move_entry_between(&e, &c, *index).map_err(|e| e.to_string())?;
                (mv.source, mv.target)
            };
            let at = inserted_entry_start(&moved).ok_or(NOTHING)?;
            let moved = then_place(&target, moved, at, menu, pos)?;
            let mut files = Vec::new();
            if !same {
                files.push((from.file.clone(), removed));
            }
            files.push((file.clone(), moved));
            Ok(DropEdits {
                files,
                entry: (file.clone(), at),
            })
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
            // The edits are inside the entry: it still starts there.
            let start = src.range.start();
            let edits = placement_edits(&root(&src.file)?, start, menu, pos)?;
            if edits.is_empty() {
                return Err(NOTHING.into());
            }
            Ok(DropEdits {
                files: vec![(src.file.clone(), edits)],
                entry: (src.file.clone(), start),
            })
        }
        DropPlan::NewModify {
            at,
            filter,
            menu,
            pos,
        } => {
            let file = at.file();
            let root = root(file)?;
            let (container, index) = match at {
                RuleAt::End(_) => {
                    let end = root.entries().count();
                    (Container::Root(root.clone()), end)
                }
                RuleAt::Before(r) | RuleAt::After(r) => {
                    let (c, own) = entry_starting_at(&root, r.range.start())
                        .and_then(|e| container_holding(&e))
                        .ok_or(GONE)?;
                    (c, own + usize::from(matches!(at, RuleAt::After(_))))
                }
            };
            let rule = new_modify_text(&root, filter, menu, pos);
            let edits = insert_entry(&container, index, &rule).map_err(|e| e.to_string())?;
            let start = inserted_entry_start(&edits).ok_or(NOTHING)?;
            Ok(DropEdits {
                files: vec![(file.to_path_buf(), edits)],
                entry: (file.to_path_buf(), start),
            })
        }
        DropPlan::Refused(why) => Err(why.clone()),
    }
}

/// `edits` of `root`, and then `menu=`/`pos=` of the entry they put at `at`, as one step.
fn then_place(
    root: &Root,
    edits: Vec<TextEdit>,
    at: TextSize,
    menu: &Placement,
    pos: &Placement,
) -> Result<Vec<TextEdit>, String> {
    let text = root.syntax().text().to_string();
    let moved = apply_edits(&text, &edits).map_err(|e| e.to_string())?;
    let placed = placement_edits(&Root::parse(&moved).0, at, menu, pos)?;
    if placed.is_empty() {
        return Ok(edits);
    }
    let done = apply_edits(&moved, &placed).map_err(|e| e.to_string())?;
    Ok(diff_edit(&text, &done).into_iter().collect())
}

/// The root (`menu_start` `None`) or the menu starting at `menu_start`.
fn container_in(root: &Root, menu_start: Option<TextSize>) -> Option<Container> {
    match menu_start {
        None => Some(Container::Root(root.clone())),
        Some(s) => match entry_starting_at(root, s)? {
            Entry::Menu(m) => Some(Container::Menu(m)),
            _ => None,
        },
    }
}

/// Where the entry that `edits` insert (the edit with text) starts once they are applied: the
/// first entry of the inserted text, shifted by the edits before it.
pub fn inserted_entry_start(edits: &[TextEdit]) -> Option<TextSize> {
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

/// The edits that make `entry`'s `name` (`menu` or `pos`) follow `place`. Fails when the value
/// there is broken, which an edit could only make worse.
fn placement_field(
    root: &Root,
    entry: &Entry,
    name: &str,
    place: &Placement,
) -> Result<Vec<TextEdit>, String> {
    let Some(spec) = field(entry.kind_name(), name) else {
        return Ok(Vec::new());
    };
    let new = match place {
        Placement::Keep => return Ok(Vec::new()),
        Placement::Remove => FieldState::Unset,
        Placement::Set(s) if name == "pos" => {
            FieldState::Literal(pos_literal(root, Some(entry), spec, s))
        }
        Placement::Set(s) => FieldState::Literal(Literal::Text(s.clone())),
    };
    field_edits(root, entry, spec, &new).map_err(|e| format!("{name}=: {e}"))
}

/// `menu=` and `pos=` of the entry starting at `start`, as one list of edits (one undo step).
/// When both change, `pos=` is planned on the text with `menu=` already changed and the two
/// become one edit spanning both: planned on one root they can collide (two `( … )` added to a
/// bare `separator`, two properties glued into an empty `item()`, a removed `( … )` that
/// `pos=` would be added into). Both or neither: an error leaves the entry as it is.
fn placement_edits(
    root: &Root,
    start: TextSize,
    menu: &Placement,
    pos: &Placement,
) -> Result<Vec<TextEdit>, String> {
    let entry = entry_starting_at(root, start).ok_or(GONE)?;
    let menu_edits = placement_field(root, &entry, "menu", menu)?;
    if menu_edits.is_empty() {
        return placement_field(root, &entry, "pos", pos);
    }
    let text = root.syntax().text().to_string();
    let step = apply_edits(&text, &menu_edits).map_err(|e| e.to_string())?;
    let next = Root::parse(&step).0;
    let entry = entry_starting_at(&next, start).ok_or(GONE)?;
    let pos_edits = placement_field(&next, &entry, "pos", pos)?;
    if pos_edits.is_empty() {
        return Ok(menu_edits);
    }
    let done = apply_edits(&step, &pos_edits).map_err(|e| e.to_string())?;
    Ok(diff_edit(&text, &done).into_iter().collect())
}

/// `modify(…)` for a new rule, without the parts it keeps or removes. Strings take the file's
/// usual quote for the property, unless that needs escapes to hold the text.
pub(crate) fn new_modify_text(
    root: &Root,
    filter: &RuleFilter,
    menu: &Placement,
    pos: &Placement,
) -> String {
    let quoted = |text: &str, prop: &str| {
        let quote = match preferred_quote(root, prop) {
            QuoteStyle::Double if text.contains(['"', '\\']) => QuoteStyle::Single,
            q => q,
        };
        string_literal_styled(text, quote)
    };
    let mut parts = Vec::new();
    if filter.taskbar {
        parts.push(format!("type={}", quoted("taskbar", "type")));
    }
    if let Some(path) = &filter.within {
        parts.push(format!("in={}", quoted(path, "in")));
    }
    parts.push(match &filter.item {
        RuleItem::Id(id) => format!("where=this.id==id.{id}"),
        RuleItem::Title(t) => format!("find={}", quoted(&format!("\"{t}\""), "find")),
    });
    if let Placement::Set(m) = menu {
        parts.push(format!("menu={}", quoted(m, "menu")));
    }
    if let (Placement::Set(p), Some(spec)) = (pos, field("modify", "pos")) {
        let lit = pos_literal(root, None, spec, p);
        parts.push(format!(
            "pos={}",
            render_literal(root, spec.name, &lit, None)
        ));
    }
    format!("modify({})", parts.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(s: &str) -> Placement {
        Placement::Set(s.into())
    }

    /// `placement_edits` on the first entry of `text`, applied.
    fn placed(text: &str, menu: &Placement, pos: &Placement) -> String {
        let root = Root::parse(text).0;
        let start = root.entries().next().unwrap().syntax().text_range().start();
        let edits = placement_edits(&root, start, menu, pos).unwrap();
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
                &Placement::Keep,
                &set("bottom")
            ),
            "item(pos=\"bottom\" menu=\"x\")"
        );
        assert_eq!(
            placed("item(pos=pos.top)", &Placement::Keep, &set("bottom")),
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
            placed("item(menu='x')\n", &Placement::Remove, &set("top")),
            "item(pos=top)\n"
        );
    }

    #[test]
    fn a_broken_value_stops_the_whole_edit() {
        for text in [
            "item(title='a' menu='x' pos=[1)",
            "item(title='a' pos=1 menu=[2)",
        ] {
            let root = Root::parse(text).0;
            let edits = placement_edits(&root, 0.into(), &set("M"), &set("top"));
            let why = edits.expect_err(text);
            assert!(
                why.starts_with("pos=: ") || why.starts_with("menu=: "),
                "{why}"
            );
        }
    }

    #[test]
    fn new_rule_text() {
        let rule = |root: &str, filter: RuleFilter, menu: &Placement, pos: &Placement| {
            new_modify_text(&Root::parse(root).0, &filter, menu, pos)
        };
        let title = |t: &str| RuleFilter {
            taskbar: false,
            within: None,
            item: RuleItem::Title(t.into()),
        };
        let file = "modify(find=\"a\" menu=\"b\" pos=\"top\")\n";
        assert_eq!(
            rule(file, title("send to"), &set("More"), &set("1")),
            "modify(find='\"send to\"' menu=\"More\" pos=1)"
        );
        assert_eq!(
            rule(file, title("x"), &Placement::Remove, &set("bottom")),
            "modify(find='\"x\"' pos=\"bottom\")"
        );
        assert_eq!(
            rule("", title("it's"), &set("M"), &Placement::Keep),
            "modify(find=`\"it's\"` menu='M')"
        );
        let nested = RuleFilter {
            within: Some("view".into()),
            ..title("large icons")
        };
        assert_eq!(
            rule("", nested, &set("/"), &set("top")),
            "modify(in='view' find='\"large icons\"' menu='/' pos=top)"
        );
        let id = RuleFilter {
            taskbar: true,
            within: None,
            item: RuleItem::Id("copy".into()),
        };
        assert_eq!(
            rule("", id, &Placement::Keep, &set("2")),
            "modify(type='taskbar' where=this.id==id.copy pos=2)"
        );
    }
}
