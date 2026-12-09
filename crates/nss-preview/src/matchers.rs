//! Matchers for `type`, `mode`, `find` and `in`. None of them panics on user text.

use nss_eval::{Scenario, Target};

/// Canonical form of a type name: `directory` is `dir`, `root` is `drive`, `x.back` is `back.x`.
/// At most one back marker is moved, so the work is linear in the input.
fn norm_type(name: &str) -> String {
    let n = name.trim().to_lowercase();
    let stripped = n.strip_suffix(".back").or_else(|| n.strip_prefix("back."));
    let base = match stripped.unwrap_or(&n) {
        "directory" => "dir",
        "root" => "drive",
        other => other,
    };
    if stripped.is_some() {
        format!("back.{base}")
    } else {
        base.to_string()
    }
}

/// A parsed `type` value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeFilter {
    all: bool,
    include: Vec<String>,
    exclude: Vec<String>,
}

impl Default for TypeFilter {
    /// All targets except the taskbar.
    fn default() -> Self {
        TypeFilter {
            all: true,
            include: Vec::new(),
            exclude: vec!["taskbar".into()],
        }
    }
}

impl TypeFilter {
    pub fn parse(text: &str) -> TypeFilter {
        let mut all = false;
        let mut include = Vec::new();
        let mut exclude = Vec::new();
        for tok in text.split('|').map(str::trim).filter(|t| !t.is_empty()) {
            if tok == "*" {
                all = true;
            } else if let Some(x) = tok.strip_prefix('~').or_else(|| tok.strip_prefix('-')) {
                exclude.push(norm_type(x));
            } else {
                include.push(norm_type(tok));
            }
        }
        if !all && include.is_empty() {
            // Only exclusions (or nothing): start from the default set.
            let mut f = TypeFilter::default();
            f.exclude.extend(exclude);
            return f;
        }
        TypeFilter {
            all,
            include,
            exclude,
        }
    }

    pub fn matches(&self, target: &Target) -> bool {
        let names: Vec<String> = target.type_names().iter().map(|n| norm_type(n)).collect();
        let hit = |list: &[String]| list.iter().any(|t| names.contains(t));
        if hit(&self.exclude) {
            return false;
        }
        self.all || hit(&self.include)
    }
}

/// Whether an item with this `mode` shows for the scenario's selection. `None` means `single`.
/// An unrecognised mode matches, so a typo never hides an item.
pub fn mode_matches(mode: Option<&str>, scenario: &Scenario) -> bool {
    let count = scenario.sel_count();
    let taskbar = scenario.target == Target::Taskbar;
    let actual = scenario.sel_mode();
    let check = |m: &str| match m {
        "none" => actual == "none",
        "single" => matches!(actual, "none" | "single"),
        "multi_unique" => actual == "multi_unique",
        "multi_single" => actual.starts_with("multi"),
        "multiple" => count >= 1 || taskbar,
        _ => true,
    };
    match mode {
        None => check("single"),
        Some(text) => text
            .split('|')
            .map(|m| m.trim().to_lowercase())
            .any(|m| check(&m)),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    /// Substring match.
    Contains(String),
    /// Wildcard pattern matched against the whole title.
    Glob(Vec<char>),
    /// Whole consecutive words (a quoted pattern; one word for `"pin"`).
    Phrase(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Alt {
    negated: bool,
    piece: Piece,
}

/// A parsed `find` pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindPattern {
    alts: Vec<Alt>,
}

fn clean(s: &str) -> String {
    s.replace('&', "").to_lowercase()
}

/// The alphanumeric runs of `s`, in order.
fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

fn glob_match(pat: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        match pat.get(p) {
            Some('*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(c) if *c == text[t] => {
                p += 1;
                t += 1;
            }
            _ => match star {
                Some((sp, st)) => {
                    p = sp + 1;
                    t = st + 1;
                    star = Some((sp, st + 1));
                }
                None => return false,
            },
        }
    }
    pat[p.min(pat.len())..].iter().all(|c| *c == '*')
}

impl FindPattern {
    pub fn parse(text: &str) -> FindPattern {
        let alts = text
            .split('|')
            .filter_map(|raw| {
                let raw = raw.trim();
                let (negated, rest) = match raw.strip_prefix('!') {
                    Some(r) => (true, r.trim()),
                    None => (false, raw),
                };
                if clean(rest).is_empty() {
                    return None;
                }
                let quoted = rest
                    .strip_prefix('"')
                    .and_then(|r| r.strip_suffix('"'))
                    .filter(|_| rest.len() >= 2);
                let piece = if let Some(word) = quoted {
                    Piece::Phrase(words(&clean(word)))
                } else if rest.contains('*') {
                    Piece::Glob(clean(rest).chars().collect())
                } else {
                    Piece::Contains(clean(rest))
                };
                Some(Alt { negated, piece })
            })
            .collect();
        FindPattern { alts }
    }

    pub fn matches(&self, title: &str) -> bool {
        let title = clean(title);
        let chars: Vec<char> = title.chars().collect();
        let title_words = words(&title);
        self.alts.iter().any(|alt| {
            let hit = match &alt.piece {
                Piece::Contains(s) => title.contains(s.as_str()),
                Piece::Glob(g) => glob_match(g, &chars),
                Piece::Phrase(p) => {
                    !p.is_empty() && title_words.windows(p.len()).any(|w| w == p.as_slice())
                }
            };
            hit != alt.negated
        })
    }
}

/// Whether an `in` pattern matches the parent submenu's title. At the top level only an empty
/// pattern matches.
pub fn in_matches(pattern: &str, parent_title: Option<&str>) -> bool {
    match parent_title {
        Some(title) => FindPattern::parse(pattern).matches(title),
        None => pattern.trim().is_empty(),
    }
}
