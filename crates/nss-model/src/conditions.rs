//! What a condition (`where`) says, for the few that are easily put in words.

use crate::ast::{Entry, Root};
use crate::edit::check_value;
use crate::literal::{LiteralValue, literal_value};
use nss_syntax::{SyntaxKind, SyntaxNode};

/// A condition the form offers as a button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickPick {
    Several,
    Shift,
    HasExtension,
}

impl QuickPick {
    pub const ALL: [QuickPick; 3] = [
        QuickPick::Several,
        QuickPick::Shift,
        QuickPick::HasExtension,
    ];

    pub fn expr(self) -> &'static str {
        match self {
            QuickPick::Several => "sel.count>1",
            QuickPick::Shift => "key.shift()",
            QuickPick::HasExtension => "sel.file.ext.len>0",
        }
    }

    /// The pick that `expr` is, whatever its blanks, letter case and brackets.
    pub fn of(expr: &str) -> Option<QuickPick> {
        match parse(expr)? {
            Condition::Is(Fact::Pick(pick), true) => Some(pick),
            _ => None,
        }
    }
}

/// `expr` as it follows "Shows only when", if it is one of the quick picks, a check that something
/// exists or of the extension, their opposite, or some of these with `and` and `or`.
pub fn in_words(expr: &str) -> Option<String> {
    parse(expr)?.words(None)
}

enum Fact {
    Pick(QuickPick),
    Extension(String),
    Package(String),
    Path(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Join {
    And,
    Or,
}

enum Condition {
    /// The fact is so, or isn't.
    Is(Fact, bool),
    /// At least two; none is joined the same way itself.
    Joined(Join, Vec<Condition>),
}

impl Fact {
    fn words(&self, so: bool) -> String {
        let pick = |yes: &str, no: &str| if so { yes } else { no }.to_string();
        match self {
            Fact::Pick(QuickPick::Several) => {
                pick("more than one is selected", "no more than one is selected")
            }
            Fact::Pick(QuickPick::Shift) => pick("Shift is held", "Shift isn't held"),
            Fact::Pick(QuickPick::HasExtension) => {
                pick("the file has an extension", "the file has no extension")
            }
            Fact::Extension(ext) => {
                format!("the file's extension {} {ext}", pick("is", "isn't"))
            }
            Fact::Package(name) => {
                format!("the app package {name} {} installed", pick("is", "isn't"))
            }
            Fact::Path(path) => format!("{path} {}", pick("exists", "doesn't exist")),
        }
    }
}

impl Condition {
    /// `inside`: how it is joined to others. Only one level is still clear as a sentence.
    fn words(&self, inside: Option<Join>) -> Option<String> {
        let (join, parts) = match self {
            Condition::Is(fact, so) => return Some(fact.words(*so)),
            Condition::Joined(join, parts) => (*join, parts),
        };
        let mixed = parts.iter().any(|p| matches!(p, Condition::Joined(..)));
        if mixed && inside.is_some() {
            return None;
        }
        let words: Option<Vec<String>> = parts.iter().map(|p| p.words(Some(join))).collect();
        let (last, first) = words?
            .split_last()
            .map(|(l, f)| (l.clone(), f.join(", ")))?;
        let (word, both) = match join {
            Join::And => ("and", "both "),
            Join::Or => ("or", "either "),
        };
        let comma = if mixed { "," } else { "" };
        let lead = match inside {
            // "Both" is for two.
            Some(_) if join == Join::Or || parts.len() == 2 => both,
            _ => "",
        };
        Some(format!("{lead}{first}{comma} {word} {last}"))
    }
}

fn parse(expr: &str) -> Option<Condition> {
    let text = check_value(expr).ok()?;
    let (root, _) = Root::parse(&format!("$_= {text}"));
    let Some(Entry::VarDecl(d)) = root.entries().next() else {
        return None;
    };
    condition(&d.value()?, true)
}

/// `node`, or with `so` false its opposite.
fn condition(node: &SyntaxNode, so: bool) -> Option<Condition> {
    match node.kind() {
        SyntaxKind::PAREN_EXPR | SyntaxKind::INTERP_EXPR => condition(&node.first_child()?, so),
        SyntaxKind::PREFIX_EXPR => {
            let not = is_word(node, &[SyntaxKind::BANG], "not");
            condition(&node.first_child()?, !so).filter(|_| not)
        }
        SyntaxKind::BIN_EXPR => {
            let and = is_word(node, &[SyntaxKind::AMP2], "and");
            if !and && !is_word(node, &[SyntaxKind::PIPE2], "or") {
                return Some(Condition::Is(comparison(node)?, so != is_unequal(node)));
            }
            // Not (a and b) is not a, or not b.
            let join = if and == so { Join::And } else { Join::Or };
            let mut parts = Vec::new();
            for side in node.children() {
                match condition(&side, so)? {
                    Condition::Joined(j, inner) if j == join => parts.extend(inner),
                    one => parts.push(one),
                }
            }
            (parts.len() > 1).then_some(Condition::Joined(join, parts))
        }
        _ => Some(Condition::Is(call(node)?, so)),
    }
}

/// Whether the operator of `node` is one of `kinds` or `word`.
fn is_word(node: &SyntaxNode, kinds: &[SyntaxKind], word: &str) -> bool {
    let mut own = node.children_with_tokens().filter_map(|e| e.into_token());
    own.any(|t| {
        kinds.contains(&t.kind())
            || (t.kind() == SyntaxKind::IDENT && t.text().eq_ignore_ascii_case(word))
    })
}

fn is_unequal(node: &SyntaxNode) -> bool {
    is_word(node, &[SyntaxKind::NEQ], "")
}

/// The dotted name `node` is, in lowercase.
fn name(node: &SyntaxNode) -> Option<String> {
    let text = node.text().to_string().to_lowercase();
    (node.kind() == SyntaxKind::NAME_REF).then(|| text.trim_start_matches('@').to_string())
}

fn string(node: &SyntaxNode) -> Option<String> {
    match literal_value(node)? {
        LiteralValue::Str(s) if !s.trim().is_empty() => Some(s),
        _ => None,
    }
}

fn comparison(node: &SyntaxNode) -> Option<Fact> {
    let mut sides = node.children();
    let (left, right) = (name(&sides.next()?)?, sides.next()?);
    if left == "sel.file.ext" && (is_unequal(node) || is_word(node, &[SyntaxKind::EQ2], "")) {
        return string(&right).map(Fact::Extension);
    }
    let than = match literal_value(&right)? {
        LiteralValue::Number(n) if is_word(node, &[SyntaxKind::GT], "") => n,
        _ => return None,
    };
    match left.as_str() {
        "sel.count" if than == 1.0 => Some(Fact::Pick(QuickPick::Several)),
        "sel.file.ext.len" if than == 0.0 => Some(Fact::Pick(QuickPick::HasExtension)),
        _ => None,
    }
}

fn call(node: &SyntaxNode) -> Option<Fact> {
    if node.kind() != SyntaxKind::CALL_EXPR {
        // Shell takes it without the brackets, too.
        return (name(node)? == "key.shift").then_some(Fact::Pick(QuickPick::Shift));
    }
    let mut parts = node.children();
    let function = name(&parts.next()?)?;
    let args: Vec<SyntaxNode> = parts.next()?.children().collect();
    match (function.as_str(), &args[..]) {
        ("key.shift", []) => Some(Fact::Pick(QuickPick::Shift)),
        ("package.exists", [package]) => string(package).map(Fact::Package),
        ("path.exists", [path]) => string(path).map(Fact::Path),
        _ => None,
    }
}
