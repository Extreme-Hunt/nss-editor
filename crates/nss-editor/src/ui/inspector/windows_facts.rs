//! What the details of one of Windows' own entries say: worked out once per build of the menu.

use eframe::egui::Context;
use nss_model::ast::PropValue;
use nss_model::locate::entry_starting_at;
use nss_model::{Entry, LiteralValue, Property, Root, literal_value};
use nss_preview::columns::RowKey;
use nss_preview::{
    DropPlan, FieldValue, MenuNode, MenuTree, NodeKind, NodePath, SourceRef, Wish, plan_rule,
    rule_files, shown_title,
};

use super::keys::relative;
use crate::app::App;
use crate::ui::columns::ROOT_NAME;
use crate::ui::file_name;

pub(super) struct Facts {
    pub key: RowKey,
    pub build: u64,
    /// As the menu shows it.
    pub title: String,
    /// What Windows calls it, when that is something else.
    pub original: Option<String>,
    pub is_line: bool,
    /// Why it doesn't show.
    pub hidden: Option<String>,
    /// Whether that can be taken back, and if not why; `None` when no rule hides it.
    pub show_again: Option<Result<(), String>>,
    /// The names of the files its rules go in: `modify.nss or shell.nss`.
    pub files: String,
    pub rules: Vec<RuleLine>,
    /// The menu it is in, `None` for the right-click menu.
    pub parent: Option<RowKey>,
    pub menus: Vec<MenuChoice>,
}

/// A rule that changes it.
pub(super) struct RuleLine {
    pub source: SourceRef,
    /// What it does: `Moves it to 'More options'`.
    pub does: String,
    /// `imports/modify.nss, line 3`
    pub place: String,
}

/// A menu it can go to.
pub(super) struct MenuChoice {
    /// `None` is the right-click menu.
    pub key: Option<RowKey>,
    /// The titles on the way there.
    pub label: String,
    pub path: NodePath,
    pub entries: Vec<EntryChoice>,
}

pub(super) struct EntryChoice {
    pub key: RowKey,
    pub title: String,
    pub index: usize,
}

/// Of the entry `key`; `None` while the menu is not of the text as it is, or without it.
pub(super) fn facts_of(app: &mut App, key: &RowKey) -> Option<Facts> {
    let ws = app.ws.as_ref()?;
    if app.preview.built_for != ws.generation() {
        return None;
    }
    let row = app.preview.row(key)?.clone();
    let RowKey::Windows { origin, .. } = key else {
        return None;
    };
    app.columns.windows_lookups += 1;
    let tree = app.preview.tree.as_ref()?;
    let project = ws.preview_project();
    let is_line = row.kind == NodeKind::Separator;
    let hider = tree.hidden.iter().find(|h| h.key().as_ref() == Some(key));
    let (files, show_again) = app.preview.with_env(app.system.as_ref(), |env| {
        if is_line {
            return (Vec::new(), None);
        }
        let files = rule_files(&project, tree, env, key);
        let by_rule = hider.filter(|h| h.modified_by.contains(&h.source));
        let show = by_rule.map(|_| match plan_rule(&project, tree, env, key, &Wish::Show) {
            DropPlan::Refused(why) => Err(why
                .split_once(": ")
                .map_or(why.clone(), |(_, w)| sentence(w))),
            _ => Ok(()),
        });
        (files, show)
    });
    let names: Vec<String> = files.iter().map(|f| file_name(f)).collect();
    let changed_by = match &row.node {
        Some(path) => node_at(tree, path).map(|n| n.modified_by.clone()),
        None => hider.map(|h| h.modified_by.clone()),
    };
    let mut rules = Vec::new();
    for source in changed_by.unwrap_or_default() {
        let Some(text) = project.file(&source.file).map(|f| &f.text) else {
            continue;
        };
        let start = source.range.start();
        let Some(rule) = entry_starting_at(&Root::parse(text).0, start) else {
            continue;
        };
        let line = text[..usize::from(start)].matches('\n').count() + 1;
        let place = format!("{}, line {line}", relative(ws.root(), &source.file));
        rules.push((source, rule, place));
    }
    let menus = menus(tree, key);
    let path = app.preview.path_of(key).unwrap_or_default();
    let rules = rules.into_iter().map(|(source, rule, place)| RuleLine {
        does: does(app, &source, &rule),
        source,
        place,
    });
    let rules = rules.collect();
    let original = shown_title(&origin.title).trim().to_string();
    let title = row.title.trim().to_string();
    Some(Facts {
        rules,
        key: key.clone(),
        build: app.preview.rebuild_count(),
        original: (!is_line && original != title).then_some(original),
        title,
        is_line,
        hidden: row.hidden,
        show_again,
        parent: path.iter().rev().nth(1).cloned(),
        files: names.join(" or "),
        menus,
    })
}

/// Builds the menu of the text as it is now first.
pub(super) fn current_facts(app: &mut App, ctx: &Context, key: &RowKey) -> Option<Facts> {
    app.build_now(ctx);
    facts_of(app, key)
}

fn node_at<'t>(tree: &'t MenuTree, path: &NodePath) -> Option<&'t MenuNode> {
    crate::preview_cache::node_at(tree, path)
}

/// The menus that show, but for `key` and what is in it.
fn menus(tree: &MenuTree, key: &RowKey) -> Vec<MenuChoice> {
    fn walk(
        (menu, nodes): (Option<RowKey>, &[MenuNode]),
        titles: &[String],
        path: &[usize],
        key: &RowKey,
        out: &mut Vec<MenuChoice>,
    ) {
        let shown = || nodes.iter().enumerate();
        let title = |n: &MenuNode| shown_title(&n.title).trim().to_string();
        let entries = shown().filter(|(_, n)| n.kind != NodeKind::Separator && !n.expanded);
        out.push(MenuChoice {
            key: menu,
            label: match titles {
                [] => ROOT_NAME.to_string(),
                _ => titles.join(" / "),
            },
            path: NodePath(path.to_vec()),
            entries: entries
                .filter_map(|(index, n)| {
                    let entry = n.key().filter(|k| k != key)?;
                    Some(EntryChoice {
                        key: entry,
                        title: title(n),
                        index,
                    })
                })
                .collect(),
        });
        for (i, n) in shown().filter(|(_, n)| n.kind == NodeKind::Menu && !n.expanded) {
            if n.key().as_ref() != Some(key) {
                let titles = [titles, &[title(n)]].concat();
                let path = [path, &[i]].concat();
                walk((n.key(), &n.children), &titles, &path, key, out);
            }
        }
    }
    let mut out = Vec::new();
    walk((None, &tree.root), &[], &[], key, &mut out);
    out
}

/// `text` with a capital letter.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + chars.as_str()
}

/// What `rule` does, in words.
fn does(app: &mut App, source: &SourceRef, rule: &Entry) -> String {
    if matches!(rule, Entry::Remove(_)) {
        return "Hides it".into();
    }
    let mut does: Vec<String> = Vec::new();
    let mut other: Vec<String> = Vec::new();
    for p in rule.props() {
        let name = p.canonical();
        let mut value = || value(app, source, &p, &name);
        let what = match &*name {
            "type" | "mode" | "where" | "find" | "in" | "clsid" => continue,
            "menu" => match value().map(|m| m.trim_matches('/').to_string()) {
                Some(menu) if menu.is_empty() => "moves it to the right-click menu".into(),
                Some(menu) => format!("moves it to '{menu}'"),
                None => "moves it to another menu".into(),
            },
            "title" => match value() {
                Some(title) => format!("renames it to '{}'", shown_title(&title)),
                None => "gives it another title".into(),
            },
            "vis" => match value().map(|v| v.to_lowercase()).as_deref() {
                Some("hidden" | "remove" | "false" | "0") => "hides it".into(),
                Some("disable" | "disabled") => "greys it out".into(),
                Some("static" | "label") => "makes it plain text".into(),
                Some("normal" | "true" | "1") => continue,
                _ => "sets whether it shows".into(),
            },
            "pos" => match value().map(|v| v.to_lowercase()).as_deref() {
                Some("top" | "0") => "puts it first".into(),
                Some("bottom") => "puts it last".into(),
                Some("middle") => "puts it in the middle".into(),
                _ => "gives it a place".into(),
            },
            "sep" => "puts a line beside it".into(),
            "image" => "changes its icon".into(),
            "tip" => "changes its tooltip".into(),
            "keys" => "changes its shortcut text".into(),
            name => {
                other.push(format!("{name}="));
                continue;
            }
        };
        does.push(what);
    }
    if !other.is_empty() {
        does.push(format!("sets {}", other.join(" ")));
    }
    // Where it goes before its place there.
    does.sort_by_key(|d| !d.starts_with("moves"));
    match does.is_empty() {
        true => "Finds it, and changes nothing".into(),
        false => sentence(&does.join(", ")),
    }
}

/// What the property `p` of the rule at `source` is, if that can be said.
fn value(app: &mut App, source: &SourceRef, p: &Property, name: &str) -> Option<String> {
    let PropValue::Expr(expr) = p.value() else {
        return None;
    };
    match literal_value(&expr) {
        Some(LiteralValue::Str(text)) => return Some(text),
        Some(LiteralValue::Number(n)) => return Some(n.to_string()),
        _ => {}
    }
    let App {
        preview, system, ..
    } = app;
    match preview.field_value(system.as_ref(), &source.file, source.range, name, &expr)? {
        FieldValue::Yes => Some("true".into()),
        FieldValue::No => Some("false".into()),
        FieldValue::Text(text) => Some(text),
        FieldValue::CantEvaluate(_) | FieldValue::SideEffect => None,
    }
}
