//! What a `modify` or `remove` rule says, in words: which entries it finds and what it does to
//! them.

use nss_syntax::{SyntaxKind, SyntaxNode};

use crate::ast::{Entry, PropValue, Property};
use crate::conditions::{is_word, name, string};
use crate::literal::{LiteralValue, literal_value};
use crate::outline::collapse;

/// How many entries are named, when there are more than one over this.
const NAMED: usize = 3;

/// What the text of a rule alone doesn't tell.
pub trait Words {
    /// What Windows calls the entry `id.<id>`.
    fn id_title(&self, id: &str) -> Option<String>;
    /// What the value of `p`, which is no literal, comes to.
    fn value(&mut self, p: &Property) -> Option<String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Says {
    /// `Send to, Share, Create shortcut and 10 more`
    pub which: String,
    /// `Move to Pin/Unpin, first`
    pub what: String,
    /// Both in short: `Move pin*`
    pub title: String,
}

/// What `rule` does, and to which entries.
pub fn says(rule: &Entry, words: &mut dyn Words) -> Says {
    let which = Which::of(rule, words);
    let actions = actions(rule, words);
    let verb = actions.first().map_or("Change", |a| a.verb);
    let title = match &which {
        Which::Nothing => "Rule for no entries yet".into(),
        Which::All => format!("{verb} all entries"),
        Which::Fitting(expr) => format!("{verb} entries where {expr}"),
        Which::Named(names) => format!("{verb} {names}"),
    };
    Says {
        which: match which {
            Which::Nothing => "No entries yet".into(),
            Which::All => "All entries".into(),
            Which::Fitting(text) | Which::Named(text) => text,
        },
        what: match actions.is_empty() {
            true => "Change nothing".into(),
            false => sentence(actions),
        },
        title,
    }
}

enum Which {
    /// Its `find` has no words.
    Nothing,
    All,
    /// Those a condition holds for.
    Fitting(String),
    Named(String),
}

impl Which {
    fn of(rule: &Entry, words: &mut dyn Words) -> Which {
        let expr = |name: &str| match rule.prop(name)?.value() {
            PropValue::Expr(expr) => Some(expr),
            _ => None,
        };
        let written = |expr: &SyntaxNode| collapse(&expr.text().to_string());
        let condition = expr("where");
        let Some(find) = expr("find") else {
            let Some(condition) = condition else {
                return Which::All;
            };
            let (names, rest) = named(&condition, words);
            return match names.is_empty() {
                true => Which::Fitting(written(&condition)),
                false => Which::Named(listed(&names) + &also(rest.as_ref().map(written))),
            };
        };
        let mut found = match literal_value(&find) {
            Some(LiteralValue::Str(text)) => {
                let all: Vec<_> = text
                    .split('|')
                    .map(plain)
                    .filter(|w| !w.is_empty())
                    .collect();
                match &all[..] {
                    [] => return Which::Nothing,
                    [only] if only == "*" && condition.is_none() => return Which::All,
                    all => listed(all),
                }
            }
            _ => written(&find),
        };
        let place = rule.prop("in").and_then(|p| value(&p, words));
        if let Some(place) = place.filter(|p| !matches!(p.trim(), "" | "*")) {
            found.push_str(&format!(" in {place}"));
        }
        Which::Named(found + &also(condition.as_ref().map(written)))
    }
}

/// The word of a `find` without the quotes that ask for the whole title.
fn plain(word: &str) -> String {
    word.trim().replace('"', "")
}

fn also(condition: Option<String>) -> String {
    condition.map_or_else(String::new, |c| format!(", where {c}"))
}

fn listed(names: &[String]) -> String {
    match names.len() {
        n if n > NAMED + 1 => format!("{} and {} more", names[..NAMED].join(", "), n - NAMED),
        _ => names.join(", "),
    }
}

/// The entries that `condition` names, by title or id, and what else has to hold. No names: it is
/// about something else.
fn named(condition: &SyntaxNode, words: &dyn Words) -> (Vec<String>, Option<SyntaxNode>) {
    let whole = || (names_in(condition, words).unwrap_or_default(), None);
    let is_and =
        condition.kind() == SyntaxKind::BIN_EXPR && is_word(condition, &[SyntaxKind::AMP2], "and");
    let mut sides = condition.children();
    let (true, Some(left), Some(right)) = (is_and, sides.next(), sides.next()) else {
        return whole();
    };
    match (names_in(&left, words), names_in(&right, words)) {
        (Some(names), None) => (names, Some(right)),
        (None, Some(names)) => (names, Some(left)),
        _ => whole(),
    }
}

/// The entries, when `node` holds for exactly those.
fn names_in(node: &SyntaxNode, words: &dyn Words) -> Option<Vec<String>> {
    let is_title = |n: &SyntaxNode| matches!(name(n).as_deref(), Some("this.name" | "this.title"));
    match node.kind() {
        SyntaxKind::PAREN_EXPR => names_in(&node.first_child()?, words),
        SyntaxKind::BIN_EXPR => {
            let mut sides = node.children();
            let (left, right) = (sides.next()?, sides.next()?);
            if is_word(node, &[SyntaxKind::PIPE2], "or") {
                let (left, right) = (names_in(&left, words)?, names_in(&right, words)?);
                return Some([left, right].concat());
            }
            if !is_word(node, &[SyntaxKind::EQ2], "") {
                return None;
            }
            if is_title(&left) {
                return Some(vec![string(&right)?]);
            }
            (name(&left)? == "this.id").then_some(())?;
            Some(vec![id_title(&right, words)?])
        }
        SyntaxKind::CALL_EXPR => {
            let mut parts = node.children();
            let function = name(&parts.next()?)?;
            let args: Vec<SyntaxNode> = parts.next()?.children().collect();
            match (function.as_str(), &args[..]) {
                ("this.id", [_, ..]) => args.iter().map(|a| id_title(a, words)).collect(),
                ("str.equals", [title, rest @ ..]) if is_title(title) && !rest.is_empty() => {
                    let texts = rest.iter().flat_map(|a| match a.kind() {
                        SyntaxKind::ARRAY_EXPR => a.children().collect(),
                        _ => vec![a.clone()],
                    });
                    texts.map(|a| string(&a)).collect()
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// `id.send_to` as `Send to`.
fn id_title(node: &SyntaxNode, words: &dyn Words) -> Option<String> {
    let name = name(node)?;
    let id = name.strip_prefix("id.")?;
    words
        .id_title(id)
        .or_else(|| Some(capitalised(&id.replace('_', " "))))
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + chars.as_str()
}

struct Action {
    text: String,
    /// What it is in a title, before the entries.
    verb: &'static str,
}

/// What `rule` does, one after the other: where it goes comes first.
fn actions(rule: &Entry, words: &mut dyn Words) -> Vec<Action> {
    let act = |text: &str, verb| Action {
        text: text.into(),
        verb,
    };
    if matches!(rule, Entry::Remove(_)) {
        return vec![act("Hide", "Hide")];
    }
    let mut out = Vec::new();
    let menu = rule.prop("menu").map(|p| value(&p, words));
    let place = rule.prop("pos").and_then(|p| place(&p, words));
    let to = menu.map(|menu| match menu.as_deref().map(|m| m.trim_matches('/')) {
        Some("") => "Move to the right-click menu".into(),
        Some(menu) => format!("Move to {menu}"),
        None => "Move to another menu".into(),
    });
    match (to, place) {
        (Some(to), Some(place)) => out.push(act(&format!("{to}, {place}"), "Move")),
        (Some(to), None) => out.push(act(&to, "Move")),
        (None, Some(place)) => out.push(act(&format!("Put {place}"), "Move")),
        (None, None) => {}
    }
    let mut others = Vec::new();
    for p in rule.props() {
        let name = p.canonical();
        out.push(match &*name {
            "type" | "mode" | "where" | "find" | "in" | "clsid" | "menu" | "pos" => continue,
            "title" => match value(&p, words) {
                Some(title) => act(&format!("Rename to '{}'", unmarked(&title)), "Rename"),
                None => act("Give another title", "Rename"),
            },
            "vis" => match value(&p, words).map(|v| v.to_lowercase()).as_deref() {
                Some("hidden" | "remove" | "false" | "0") => act("Hide", "Hide"),
                Some("disable" | "disabled") => act("Grey out", "Grey out"),
                Some("static" | "label") => act("Make plain text", "Change"),
                Some("normal" | "true" | "1") => continue,
                _ => act("Set whether it shows", "Change"),
            },
            "sep" => act("Put a line beside it", "Change"),
            "image" => act("Change the icon", "Change the icon of"),
            "tip" => act("Change the tooltip", "Change"),
            "keys" => act("Change the shortcut text", "Change"),
            name => {
                others.push(format!("{name}="));
                continue;
            }
        });
    }
    if !others.is_empty() {
        out.push(act(&format!("Set {}", others.join(" ")), "Change"));
    }
    out
}

fn sentence(actions: Vec<Action>) -> String {
    let mut out = String::new();
    for a in actions {
        if out.is_empty() {
            out = a.text;
            continue;
        }
        let mut chars = a.text.chars();
        let first = chars.next().map(|c| c.to_ascii_lowercase());
        out.push_str(", ");
        out.extend(first);
        out.push_str(chars.as_str());
    }
    out
}

/// The place `pos` gives, as it follows "Put"; `None` for the one it has anyway.
fn place(pos: &Property, words: &mut dyn Words) -> Option<String> {
    let text = value(pos, words).map(|v| v.to_lowercase());
    Some(match text.as_deref() {
        Some("top" | "0") => "first".into(),
        Some("bottom") => "last".into(),
        Some("middle") => "in the middle".into(),
        Some("auto" | "") => return None,
        Some(n) if n.parse::<u32>().is_ok() => format!("at position {n}"),
        _ => "at a set place".into(),
    })
}

/// A title without the marks of its access key.
fn unmarked(title: &str) -> String {
    let title = title.replace("&&", "\0").replace('&', "");
    title.replace('\0', "&")
}

/// What `p` is, if that can be said.
fn value(p: &Property, words: &mut dyn Words) -> Option<String> {
    let PropValue::Expr(expr) = p.value() else {
        return None;
    };
    match literal_value(&expr) {
        Some(LiteralValue::Str(text)) => Some(text),
        Some(LiteralValue::Number(n)) => Some(n.to_string()),
        _ => words.value(p).or_else(|| member(p, &expr)),
    }
}

/// The word of `vis=vis.remove`, `vis=remove` or `pos=top`.
fn member(p: &Property, expr: &SyntaxNode) -> Option<String> {
    matches!(&*p.canonical(), "vis" | "pos").then_some(())?;
    let name = name(expr)?;
    let own = format!("{}.", p.canonical());
    let word = name.strip_prefix(&own).unwrap_or(&name);
    (!word.contains('.')).then(|| word.to_string())
}
