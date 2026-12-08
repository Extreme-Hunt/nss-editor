//! Matchers for `type`, `mode`, `find` and `in`. None of them panics on user text.

use nss_eval::{Scenario, Target};

/// Canonical form of a type name: `directory` is `dir`, `root` is `drive`, `x.back` is `back.x`.
fn norm_type(name: &str) -> String {
    let n = name.trim().to_lowercase();
    if let Some(x) = n.strip_suffix(".back") {
        return format!("back.{}", norm_type(x));
    }
    if let Some(x) = n.strip_prefix("back.") {
        return format!("back.{}", norm_type(x));
    }
    match n.as_str() {
        "directory" => "dir".into(),
        "root" => "drive".into(),
        _ => n,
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

fn file_ext(path: &str) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or("");
    match name.rfind('.') {
        Some(i) => name[i..].to_lowercase(),
        None => String::new(),
    }
}

/// Whether an item with this `mode` shows for the scenario's selection. `None` means `single`.
/// An unrecognised mode matches, so a typo never hides an item.
pub fn mode_matches(mode: Option<&str>, scenario: &Scenario) -> bool {
    let count = scenario.sel_count();
    let taskbar = scenario.target == Target::Taskbar;
    let uniform = |paths: &[String]| match scenario.target {
        Target::File => {
            let mut exts = paths.iter().map(|p| file_ext(p));
            let first = exts.next();
            exts.all(|e| Some(&e) == first.as_ref())
        }
        Target::Dir => true,
        _ => false,
    };
    let one_kind = matches!(scenario.target, Target::File | Target::Dir);
    let check = |m: &str| match m {
        "none" => count == 0,
        "single" => count <= 1,
        "multi_unique" => count >= 2 && uniform(&scenario.paths),
        "multi_single" => count >= 2 && one_kind,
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
    /// Whole-word match.
    Word(String),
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
            .map(|raw| {
                let raw = raw.trim();
                let (negated, rest) = match raw.strip_prefix('!') {
                    Some(r) => (true, r.trim()),
                    None => (false, raw),
                };
                let quoted = rest
                    .strip_prefix('"')
                    .and_then(|r| r.strip_suffix('"'))
                    .filter(|_| rest.len() >= 2);
                let piece = if let Some(word) = quoted {
                    Piece::Word(clean(word))
                } else if rest.contains('*') {
                    Piece::Glob(clean(rest).chars().collect())
                } else {
                    Piece::Contains(clean(rest))
                };
                Alt { negated, piece }
            })
            .collect();
        FindPattern { alts }
    }

    pub fn matches(&self, title: &str) -> bool {
        let title = clean(title);
        let chars: Vec<char> = title.chars().collect();
        self.alts.iter().any(|alt| {
            let hit = match &alt.piece {
                Piece::Contains(s) => title.contains(s.as_str()),
                Piece::Glob(g) => glob_match(g, &chars),
                Piece::Word(w) => title
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|word| word == w),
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
