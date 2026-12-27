//! What the details of one of Windows' own entries say: worked out once per build of the menu.

use std::path::PathBuf;

use nss_model::ast::PropValue;
use nss_model::locate::entry_starting_at;
use nss_model::project::Project;
use nss_model::{Entry, LiteralValue, Property, Root, literal_value};
use nss_preview::columns::RowKey;
use nss_preview::{
    DropPlan, FieldValue, MenuNode, MenuTree, NodeKind, NodePath, PreviewEnv, SourceRef, Wish,
    capitalised, line_of, plan_rule, rule_files, shown_title, why_it_stays_hidden,
};

use super::keys::relative;
use crate::app::App;
use crate::preview_cache::node_at;
use crate::ui::columns::ROOT_NAME;
use crate::ui::file_name;

#[derive(Clone)]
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
    /// Whether that can be taken back, and if not why; `None` when no rule hides it. Until rules
    /// were tried, only what the text of the rule says.
    pub show_again: Option<Result<(), String>>,
    /// The names of the files its rules go in, `modify.nss or shell.nss`: known once rules were
    /// tried.
    pub files: Option<String>,
    /// Nothing is left that only trying rules tells (see [`try_rules`]).
    pub tried: bool,
    pub rules: Vec<RuleLine>,
    pub menus: Vec<MenuChoice>,
}

/// A rule that changes it.
#[derive(Clone)]
pub(super) struct RuleLine {
    pub source: SourceRef,
    /// What it does: `Moves it to 'More options'`.
    pub does: String,
    /// `imports/modify.nss, line 3`
    pub place: String,
}

/// A menu it can go to.
#[derive(Clone)]
pub(super) struct MenuChoice {
    /// `None` is the right-click menu.
    pub key: Option<RowKey>,
    /// The titles on the way there.
    pub label: String,
    pub path: NodePath,
    /// It is in this one now.
    pub is_home: bool,
    /// Those of an `expanded` submenu too, which has no menu of its own.
    pub entries: Vec<EntryChoice>,
}

#[derive(Clone)]
pub(super) struct EntryChoice {
    pub key: RowKey,
    pub title: String,
    /// Its place in the built menu.
    pub parent: NodePath,
    pub index: usize,
}

/// The built menu, when it is of the text as it is.
fn current_tree(app: &App) -> Option<&MenuTree> {
    let generation = app.ws.as_ref()?.generation();
    let tree = app.preview.tree.as_ref()?;
    (app.preview.built_for == generation).then_some(tree)
}

/// Of the entry `key`, without trying a rule; `None` while the menu is not of the text as it is,
/// or without it.
pub(super) fn facts_of(app: &mut App, key: &RowKey) -> Option<Facts> {
    let tree = current_tree(app)?;
    let ws = app.ws.as_ref()?;
    let row = app.preview.row(key)?.clone();
    let RowKey::Windows { origin, .. } = key else {
        return None;
    };
    let project = ws.preview_project();
    let is_line = row.kind == NodeKind::Separator;
    let hider = tree.hidden.iter().find(|h| h.key().as_ref() == Some(key));
    let by_rule = hider.filter(|h| !is_line && h.modified_by.contains(&h.source));
    let show_again = by_rule.map(|_| {
        let env = |env: &PreviewEnv| why_it_stays_hidden(&project, tree, env, key);
        let why = app.preview.with_env(app.system.as_ref(), env);
        why.map_or(Ok(()), |why| Err(capitalised(&why)))
    });
    let files = by_rule.map(|h| names(&project, std::slice::from_ref(&h.source.file)));
    let changed_by = match &row.node {
        Some(path) => node_at(tree, path).map(|n| n.modified_by.clone()),
        None => hider.map(|h| h.modified_by.clone()),
    };
    let mut rules = Vec::new();
    for source in changed_by.unwrap_or_default() {
        let Some(file) = project.file(&source.file) else {
            continue;
        };
        let rule = entry_starting_at(&Root::parse(&file.text).0, source.range.start());
        if let Some((rule, line)) = rule.zip(line_of(&project, &source)) {
            let place = format!("{}, line {line}", relative(ws.root(), &source.file));
            rules.push((source, rule, place));
        }
    }
    let menus = menus(tree, key);
    let rules = rules.into_iter().map(|(source, rule, place)| RuleLine {
        does: does(app, &source, &rule),
        source,
        place,
    });
    let rules = rules.collect();
    let original = shown_title(&origin.title).trim().to_string();
    let title = row.title.trim().to_string();
    let is_open = match &row.hidden {
        None => !is_line,
        Some(_) => matches!(show_again, Some(Ok(()))),
    };
    Some(Facts {
        rules,
        key: key.clone(),
        build: app.preview.rebuild_count(),
        original: (!is_line && original != title).then_some(original),
        title,
        is_line,
        hidden: row.hidden,
        show_again,
        files,
        tried: !is_open,
        menus,
    })
}

/// Finds out what the text of the rules doesn't tell: which files new ones go in, and whether the
/// entry shows once the rule that hides it is gone. The menu is built several times for that, so
/// it is not for an entry that is only passed on the way to another.
pub(super) fn try_rules(app: &mut App, facts: &mut Facts) {
    let (Some(tree), Some(ws)) = (current_tree(app), app.ws.as_ref()) else {
        return;
    };
    let project = ws.preview_project();
    let key = &facts.key;
    app.preview.with_env(app.system.as_ref(), |env| {
        if facts.hidden.is_none() {
            facts.files = Some(names(&project, &rule_files(&project, tree, env, key)));
        } else if let DropPlan::Refused(why) = plan_rule(&project, tree, env, key, &Wish::Show) {
            let why = why.split_once(": ").map_or(&*why, |(_, why)| why);
            facts.show_again = Some(Err(capitalised(why)));
        }
    });
    facts.tried = true;
    app.columns.windows_lookups += 1;
}

/// `modify.nss or shell.nss`, with the folder where the project has two of a name.
fn names(project: &Project, files: &[PathBuf]) -> String {
    let name = |file: &PathBuf| {
        let short = file_name(file);
        let same = |f: &&PathBuf| file_name(f).eq_ignore_ascii_case(&short);
        match project.files.keys().filter(same).count() {
            0 | 1 => short,
            _ => relative(&project.root, file),
        }
    };
    files.iter().map(name).collect::<Vec<_>>().join(" or ")
}

/// The menus `key` can go to, of the text as it is now.
pub(super) fn current_menus(app: &mut App, key: &RowKey) -> Vec<MenuChoice> {
    app.build_now();
    current_tree(app).map_or_else(Vec::new, |tree| menus(tree, key))
}

/// The menus that show, but for `key` and what is in it.
fn menus(tree: &MenuTree, key: &RowKey) -> Vec<MenuChoice> {
    let mut out = Vec::new();
    add_menu(None, &tree.root, &[], NodePath::default(), key, &mut out);
    out
}

fn add_menu(
    menu: Option<RowKey>,
    nodes: &[MenuNode],
    titles: &[String],
    path: NodePath,
    key: &RowKey,
    out: &mut Vec<MenuChoice>,
) {
    let mut choice = MenuChoice {
        key: menu,
        label: match titles {
            [] => ROOT_NAME.to_string(),
            _ => titles.join(" / "),
        },
        path: path.clone(),
        is_home: false,
        entries: Vec::new(),
    };
    let mut submenus = Vec::new();
    add_rows(nodes, &path, key, &mut choice, &mut submenus);
    out.push(choice);
    for (n, path) in submenus {
        let titles = [titles, &[title_of(n)]].concat();
        add_menu(n.key(), &n.children, &titles, path, key, out);
    }
}

/// Adds `nodes`, which are at `path`, to the menu they are drawn in, and the submenus among them
/// to `submenus`.
fn add_rows<'t>(
    nodes: &'t [MenuNode],
    path: &NodePath,
    key: &RowKey,
    menu: &mut MenuChoice,
    submenus: &mut Vec<(&'t MenuNode, NodePath)>,
) {
    let shown = nodes.iter().enumerate();
    for (index, n) in shown.filter(|(_, n)| n.kind != NodeKind::Separator) {
        let inside = || NodePath([&path.0[..], &[index]].concat());
        if n.key().as_ref() == Some(key) {
            menu.is_home = true;
            continue;
        }
        if n.expanded {
            add_rows(&n.children, &inside(), key, menu, submenus);
            continue;
        }
        menu.entries.extend(n.key().map(|key| EntryChoice {
            key,
            title: title_of(n),
            parent: path.clone(),
            index,
        }));
        if n.kind == NodeKind::Menu {
            submenus.push((n, inside()));
        }
    }
}

fn title_of(n: &MenuNode) -> String {
    shown_title(&n.title).trim().to_string()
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
        false => capitalised(&does.join(", ")),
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
