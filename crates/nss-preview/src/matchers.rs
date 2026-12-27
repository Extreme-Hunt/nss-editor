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

/// One of the `|`-separated words of a `type`; the names are in canonical form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TypeWord {
    All,
    Include(String),
    Exclude(String),
}

impl TypeWord {
    pub(crate) fn parse(word: &str) -> TypeWord {
        if word == "*" {
            TypeWord::All
        } else if let Some(x) = word.strip_prefix('~').or_else(|| word.strip_prefix('-')) {
            TypeWord::Exclude(norm_type(x))
        } else {
            TypeWord::Include(norm_type(word))
        }
    }
}

/// The words of a `type`, as written.
pub(crate) fn type_words(text: &str) -> impl Iterator<Item = &str> {
    text.split('|').map(str::trim).filter(|t| !t.is_empty())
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
        for word in type_words(text) {
            match TypeWord::parse(word) {
                TypeWord::All => all = true,
                TypeWord::Include(name) => include.push(name),
                TypeWord::Exclude(name) => exclude.push(name),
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

    /// The filter of an entry whose `type` is `text`. Without one it follows the submenu it is
    /// in, and at the top level the default counts.
    pub(crate) fn written(text: Option<&str>, in_submenu: bool) -> TypeFilter {
        match text {
            Some(text) => TypeFilter::parse(text),
            None if in_submenu => TypeFilter::parse("*"),
            None => TypeFilter::default(),
        }
    }

    pub fn matches(&self, target: &Target) -> bool {
        // The canonical form of each name is among them.
        let names = target.type_names();
        let hit = |list: &[String]| list.iter().any(|t| names.contains(&t.as_str()));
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

/// What an alternative is compared with. Titles stand in for the other two where there is no file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Subject {
    Title,
    Extension,
    Path,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    Any,
    Equals,
    Starts,
    Ends,
    Contains,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Alt {
    negated: bool,
    subject: Subject,
    how: How,
    /// Lowercase.
    text: String,
}

/// A parsed `find` pattern, read as Shell's `FindPattern` reads it: `"x"` is the whole title,
/// `x*` starts with, `*x` ends with, `*x*` and plain `x` contain. `!` negates only together with
/// one of the marks (`!"x"`, `!*x`, `x*!`); a plain `!x` looks for the text `!x`. A leading or
/// trailing `.` looks at the extension and `:` at the path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindPattern {
    alts: Vec<Alt>,
}

/// A title as Shell compares it: without `&` markers (`&&` is one `&`), cut at the accelerator
/// column, without trailing dots. Case is kept.
pub(crate) fn plain_title(title: &str) -> String {
    let title = title.split(['\t', '\u{8}']).next().unwrap_or_default();
    let mut out = String::new();
    let mut chars = title.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '&' {
            out.push(c);
        } else if chars.next_if_eq(&'&').is_some() {
            out.push('&');
        }
    }
    out.trim_end_matches('.').trim().to_string()
}

/// A title as Shell hashes it into an id: every run of blanks and punctuation is one `_`, none
/// at the end. `Sort by` and `sort_by` are the same.
pub(crate) fn title_id(title: &str) -> String {
    let mut out = String::new();
    for c in plain_title(title).chars() {
        if !(c.is_whitespace() || c.is_control() || c.is_ascii_punctuation()) {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    if out.len() > 1 && out.ends_with('_') {
        out.pop();
    }
    out
}

impl Alt {
    fn parse(raw: &str) -> Alt {
        let mut s = raw;
        let (mut subject, mut negated, mut how) = (Subject::Title, false, None);
        let kind = |c: Option<char>| match c {
            Some('.') => Some(Subject::Extension),
            Some(':') => Some(Subject::Path),
            _ => None,
        };
        if s == "*" {
            return Alt {
                negated,
                subject,
                how: How::Any,
                text: String::new(),
            };
        }
        if let Some(k) = kind(s.chars().next()) {
            subject = k;
            s = &s[1..];
        }
        if s.starts_with(['!', '*', '"']) {
            if let Some(rest) = s.strip_prefix('!') {
                negated = true;
                s = rest;
            }
            if let Some(rest) = s.strip_prefix('*') {
                how = Some(match rest.strip_suffix('*') {
                    Some(mid) => {
                        s = mid;
                        How::Contains
                    }
                    None => {
                        s = rest;
                        How::Ends
                    }
                });
            } else if s.len() > 2
                && let Some(mid) = s.strip_prefix('"').and_then(|r| r.strip_suffix('"'))
            {
                s = mid;
                how = Some(How::Equals);
            }
        } else {
            if let Some(k) = kind(s.chars().last()) {
                subject = k;
                s = &s[..s.len() - 1];
            }
            if let Some(rest) = s.strip_suffix('!') {
                negated = true;
                s = rest;
            }
            if let Some(rest) = s.strip_suffix('*') {
                s = rest;
                how = Some(How::Starts);
            }
        }
        if s.is_empty() || (how.is_none() && subject == Subject::Title) {
            // No mark: the text as written, a `!` included.
            return Alt {
                negated: false,
                subject,
                how: How::Contains,
                text: raw.to_lowercase(),
            };
        }
        Alt {
            negated,
            subject,
            how: how.unwrap_or(How::Contains),
            text: s.to_lowercase(),
        }
    }

    fn matches(&self, title: &str, file: Option<(&str, &str)>) -> bool {
        let hay = match (self.subject, file) {
            (Subject::Extension, Some((ext, _))) => ext,
            (Subject::Path, Some((_, path))) => path,
            _ => title,
        };
        let hit = match self.how {
            How::Any => return true,
            How::Equals => hay == self.text,
            How::Starts => hay.starts_with(&self.text),
            How::Ends => hay.ends_with(&self.text),
            How::Contains => hay.contains(&self.text),
        };
        hit != self.negated
    }
}

impl FindPattern {
    pub fn parse(text: &str) -> FindPattern {
        let alts = text
            .split('|')
            .map(str::trim)
            .filter(|raw| !raw.is_empty())
            .map(Alt::parse)
            .collect();
        FindPattern { alts }
    }

    /// Whether any alternative matches the title.
    pub fn matches(&self, title: &str) -> bool {
        let title = plain_title(title).to_lowercase();
        self.alts.iter().any(|a| a.matches(&title, None))
    }

    /// Whether any alternative matches a selected file or folder: its name without extension, its
    /// extension (`.x`) or its whole path (`:x`).
    pub fn matches_path(&self, path: &str) -> bool {
        let path = path.to_lowercase();
        let name = path.trim_end_matches(['\\', '/']);
        let name = name.rsplit(['\\', '/']).next().unwrap_or_default();
        let (title, ext) = name.rsplit_once('.').unwrap_or((name, ""));
        self.alts
            .iter()
            .any(|a| a.matches(title, Some((ext, &path))))
    }

    /// The title a pattern of one plain `"title"` names, lowercase; `None` for any other.
    pub(crate) fn exact(&self) -> Option<&str> {
        match self.alts.as_slice() {
            [
                Alt {
                    negated: false,
                    subject: Subject::Title,
                    how: How::Equals,
                    text,
                },
            ] => Some(text),
            _ => None,
        }
    }
}

/// `text` without surrounding blanks and slashes, lowercase: how Shell compares menu paths.
pub(crate) fn menu_path(text: &str) -> String {
    text.trim().trim_matches('/').to_lowercase()
}

/// Whether an `in` value matches an item whose menus, joined by `/` from the root, are `parent`
/// (`None` at the top level). An empty value is the top level and `*` is anywhere; anything else
/// is a whole path.
pub fn in_matches(location: &str, parent: Option<&str>) -> bool {
    let location = menu_path(location);
    if location == "*" {
        return true;
    }
    match parent {
        None => location.is_empty(),
        Some(path) => !location.is_empty() && menu_path(path) == location,
    }
}
