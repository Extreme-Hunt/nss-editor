//! Schema-driven diagnostics. They are advisory: nothing here blocks saving.

use crate::aliases::alias_names;
use crate::ast::{AstNode, Entry, PropValue, Property, Root};
use crate::flatten::{FlatAssign, flatten, flatten_project};
use crate::links::Known;
use crate::literal::{LiteralValue, literal_value};
use crate::project::{Project, is_unchecked_target, key_of};
use crate::schema::{
    KeyLookup, TYPE_NAMES, ValueKind, prop_spec, prop_specs, section_key, suggest,
};
use nss_syntax::{SyntaxError, SyntaxKind};
use rowan::TextRange;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagCode {
    Parse,
    UnknownProperty,
    UnknownKey,
    NotAllowedOnEntry,
    OutOfRange,
    MissingRequired,
    BadTypeList,
    DuplicateImage,
    Legacy,
    MissingImport,
    /// The import's target is on disk but not among the project's files.
    NotLoadedImport,
    UnresolvedImport,
}

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub file: PathBuf,
    pub range: TextRange,
    pub severity: Severity,
    pub code: DiagCode,
    pub message: String,
    pub suggestion: Option<String>,
}

/// Top-level sections of Shell 1.x that Shell 1.9.18 ignores.
const LEGACY_SECTIONS: &[&str] = &["shell", "static", "dynamic", "images", "variables"];

struct Sink<'a> {
    file: &'a Path,
    out: Vec<Diagnostic>,
    /// What each unknown property was probably meant to be: it takes a comparison with every name,
    /// and what one entry has wrong many often have.
    meant: HashMap<String, Option<String>>,
}

impl<'a> Sink<'a> {
    fn new(file: &'a Path) -> Sink<'a> {
        Sink {
            file,
            out: Vec::new(),
            meant: HashMap::new(),
        }
    }
}

impl Sink<'_> {
    fn push(
        &mut self,
        range: TextRange,
        severity: Severity,
        code: DiagCode,
        message: String,
        suggestion: Option<String>,
    ) {
        self.out.push(Diagnostic {
            file: self.file.to_path_buf(),
            range,
            severity,
            code,
            message,
            suggestion,
        });
    }

    fn warn(&mut self, range: TextRange, code: DiagCode, message: String) {
        self.push(range, Severity::Warning, code, message, None);
    }
}

/// Diagnostics of one parsed file: parse errors, per-entry property checks and legacy constructs.
pub fn check_file(path: &Path, root: &Root, errors: &[SyntaxError]) -> Vec<Diagnostic> {
    let mut sink = Sink::new(path);
    for e in errors {
        sink.push(
            e.range,
            Severity::Error,
            DiagCode::Parse,
            e.message.clone(),
            None,
        );
    }
    for entry in root.syntax().descendants().filter_map(Entry::cast) {
        match &entry {
            Entry::Section(s) => {
                if let Some(first) = s.key().first()
                    && LEGACY_SECTIONS.contains(&first.as_str())
                {
                    sink.warn(
                        s.syntax().text_range(),
                        DiagCode::Legacy,
                        format!("legacy '{first}' block is ignored by Shell 1.9.18"),
                    );
                }
            }
            Entry::Import(imp) => {
                // `import theme 'x.nss'`: an identifier other than lang/loc after `import`.
                let named = imp
                    .syntax()
                    .children()
                    .find(|c| c.kind() == SyntaxKind::NAME_REF);
                if let Some(n) = named {
                    sink.warn(
                        imp.syntax().text_range(),
                        DiagCode::Legacy,
                        format!("legacy 'import {}' form is not supported", n.text()),
                    );
                }
            }
            _ => check_props(&entry, &mut sink),
        }
    }
    sink.out
}

fn keyword_range(entry: &Entry) -> TextRange {
    entry
        .syntax()
        .first_token()
        .map_or_else(|| entry.syntax().text_range(), |t| t.text_range())
}

fn check_props(entry: &Entry, sink: &mut Sink) {
    let kind = entry.kind_name();
    if !matches!(kind, "item" | "menu" | "separator" | "modify" | "remove") {
        return;
    }
    let props = entry.props();
    let mut seen_image = false;
    for prop in &props {
        if !check_prop(prop, kind, sink) {
            continue;
        }
        if prop.canonical() == "image" {
            if seen_image {
                sink.push(
                    prop.syntax().text_range(),
                    Severity::Error,
                    DiagCode::DuplicateImage,
                    "duplicate 'image' property".into(),
                    None,
                );
            }
            seen_image = true;
        }
    }
    // Command-group properties in an item body are properties of the item.
    if let Entry::Item(item) = entry {
        for prop in item.command_groups().iter().flatten() {
            check_prop(prop, kind, sink);
        }
    }
    check_required(entry, kind, &props, sink);
}

/// Name, kind and value checks of one property of an entry of `kind`. False when the property
/// is unknown or not allowed there (nothing further is checked).
fn check_prop(prop: &Property, kind: &str, sink: &mut Sink) -> bool {
    let name = prop.name_text();
    let canonical = prop.canonical();
    let range = prop.syntax().text_range();
    let Some(spec) = prop_spec(&canonical) else {
        let known = || prop_specs().iter().map(|s| s.name).chain(alias_names());
        let meant = sink.meant.entry(name.clone());
        let meant = meant.or_insert_with(|| suggest(&name, known())).clone();
        sink.push(
            range,
            Severity::Warning,
            DiagCode::UnknownProperty,
            format!("unknown property '{name}'"),
            meant,
        );
        return false;
    };
    if !spec.on.contains(kind) {
        sink.warn(
            range,
            DiagCode::NotAllowedOnEntry,
            format!("'{name}' is not allowed on {kind}"),
        );
        return false;
    }
    check_value(prop, spec.value, &canonical, sink);
    true
}

fn check_required(entry: &Entry, kind: &str, props: &[Property], sink: &mut Sink) {
    let has = |names: &[&str]| props.iter().any(|p| names.contains(&&*p.canonical()));
    let range = keyword_range(entry);
    match kind {
        // An `expanded` menu is a pure container whose items join the parent menu.
        "menu" if has(&["expanded"]) => {}
        "item" | "menu" if !has(&["title", "image"]) => sink.warn(
            range,
            DiagCode::MissingRequired,
            format!("{kind} needs title or image"),
        ),
        "modify" | "remove" if !has(&["find", "where"]) => sink.warn(
            range,
            DiagCode::MissingRequired,
            format!("{kind} needs find or where"),
        ),
        "modify"
            if !props
                .iter()
                .any(|p| !matches!(&*p.canonical(), "find" | "where")) =>
        {
            sink.warn(
                range,
                DiagCode::MissingRequired,
                "modify needs a change besides find/where".into(),
            )
        }
        _ => {}
    }
}

fn check_value(prop: &Property, kind: ValueKind, canonical: &str, sink: &mut Sink) {
    let PropValue::Expr(expr) = prop.value() else {
        return;
    };
    match kind {
        ValueKind::TypeList => match literal_value(&expr) {
            Some(LiteralValue::Str(list)) => check_type_list(&list, expr.text_range(), sink),
            _ => sink.warn(
                expr.text_range(),
                DiagCode::BadTypeList,
                "type must be a literal list such as 'file|dir'".into(),
            ),
        },
        ValueKind::Number { min, max } => {
            if let Some(LiteralValue::Number(n)) = literal_value(&expr) {
                check_range(canonical, n, min, max, expr.text_range(), sink);
            }
        }
        _ => {}
    }
}

fn check_range(
    name: &str,
    n: f64,
    min: Option<f64>,
    max: Option<f64>,
    range: TextRange,
    sink: &mut Sink,
) {
    let wanted = match (min, max) {
        (Some(lo), Some(hi)) if n < lo || n > hi => format!("{lo}–{hi}"),
        (Some(lo), None) if n < lo => format!("at least {lo}"),
        (None, Some(hi)) if n > hi => format!("at most {hi}"),
        _ => return,
    };
    sink.warn(
        range,
        DiagCode::OutOfRange,
        format!("{name} must be {wanted}"),
    );
}

/// A type name, or `back.<x>` / `<x>.back` (reference section 5).
pub(crate) fn is_type_name(name: &str) -> bool {
    let known = |n: &str| TYPE_NAMES.iter().any(|t| t.eq_ignore_ascii_case(n));
    known(name)
        || name.split_once('.').is_some_and(|(a, b)| {
            (a.eq_ignore_ascii_case("back") && known(b))
                || (b.eq_ignore_ascii_case("back") && known(a))
        })
}

/// `|`-separated names, each with an optional `~` / `-` exclusion prefix.
fn check_type_list(list: &str, range: TextRange, sink: &mut Sink) {
    for part in list.split('|') {
        let name = part.trim();
        let name = name.strip_prefix(['~', '-']).unwrap_or(name).trim();
        if name.is_empty() || is_type_name(name) {
            continue;
        }
        sink.push(
            range,
            Severity::Warning,
            DiagCode::BadTypeList,
            format!("unknown type '{name}'"),
            suggest(name, TYPE_NAMES.iter().copied()),
        );
    }
}

/// Diagnostics of every file in the project, plus import and section-key checks, sorted by
/// `(file, range.start)`.
pub fn check_project(project: &Project) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for (path, sf) in &project.files {
        out.extend(check_file(path, &sf.text.root(), sf.text.errors()));
    }
    let mut known = Known::default();
    for e in project.imports.iter().filter(|e| !e.exists) {
        let to = e.to.display();
        let is_unchecked = known.during(|| is_unchecked_target(&project.root, &e.to));
        let (severity, message) = if is_unchecked {
            let why = format!("import target '{to}' is on the network, so it is not checked");
            (Severity::Info, why)
        } else {
            let why = format!("import target '{to}' does not exist");
            (Severity::Warning, why)
        };
        out.push(Diagnostic {
            file: e.from.clone(),
            range: e.range,
            severity,
            code: DiagCode::MissingImport,
            message,
            suggestion: None,
        });
    }
    let loaded: HashSet<_> = project.files.keys().map(|p| key_of(p)).collect();
    for e in project.imports.iter().filter(|e| e.exists) {
        if !loaded.contains(&key_of(&e.to)) {
            out.push(Diagnostic {
                file: e.from.clone(),
                range: e.range,
                severity: Severity::Warning,
                code: DiagCode::NotLoadedImport,
                message: format!(
                    "'{}' is left out of the columns and the preview, though Shell loads it: {}",
                    e.to.display(),
                    why_not_loaded(project, &e.to)
                ),
                suggestion: None,
            });
        }
    }
    for (file, range) in &project.unresolved {
        out.push(Diagnostic {
            file: file.clone(),
            range: *range,
            severity: Severity::Info,
            code: DiagCode::UnresolvedImport,
            message: "import path is not a plain string, so it can't be followed".into(),
            suggestion: None,
        });
    }
    out.extend(check_sections(project));
    out.sort_by(|a, b| (&a.file, a.range.start()).cmp(&(&b.file, b.range.start())));
    out
}

/// Why the file `to`, which is on disk, is not among the project's files.
fn why_not_loaded(project: &Project, to: &Path) -> String {
    let key = key_of(to);
    if let Some((_, e)) = project.errors.iter().find(|(p, _)| key_of(p) == key) {
        return format!("it can't be read ({e})");
    }
    let root = key_of(&project.root);
    if !to.ancestors().any(|a| key_of(a) == root) {
        "it is outside the project folder".into()
    } else if !to
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("nss"))
    {
        "its name does not end in .nss".into()
    } else {
        "its folder is a link to one already loaded under another name; import it by that name"
            .into()
    }
}

/// `settings` / `theme` key checks. Reachable files are flattened through the import graph (so
/// partials land under their section); the rest are flattened alone.
fn check_sections(project: &Project) -> Vec<Diagnostic> {
    let reachable = project.reachable();
    let reachable_keys: HashSet<_> = reachable.iter().map(|p| key_of(p)).collect();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for section in ["settings", "theme"] {
        let mut assigns: Vec<(PathBuf, FlatAssign)> = flatten_project(project, section)
            .into_iter()
            .map(|a| (a.file, a.assign))
            .collect();
        for (path, sf) in &project.files {
            if !reachable_keys.contains(&key_of(path)) {
                assigns.extend(
                    flatten(&sf.text.root(), section)
                        .into_iter()
                        .map(|a| (path.clone(), a)),
                );
            }
        }
        for (file, a) in assigns {
            if !seen.insert((key_of(&file), a.range, section)) {
                continue;
            }
            let mut sink = Sink::new(&file);
            check_key(section, &a, &mut sink);
            out.extend(sink.out);
        }
    }
    out
}

fn check_key(section: &str, a: &FlatAssign, sink: &mut Sink) {
    let joined = a.path.join(".");
    match section_key(section, &a.path) {
        KeyLookup::Unknown { suggestion } => sink.push(
            a.range,
            Severity::Warning,
            DiagCode::UnknownKey,
            format!("unknown key '{joined}' in {section}"),
            suggestion,
        ),
        KeyLookup::Known(spec) => {
            if let ValueKind::Number { min, max } = spec.value
                && let Some(LiteralValue::Number(n)) = literal_value(&a.value)
            {
                check_range(&format!("{section}.{joined}"), n, min, max, a.range, sink);
            }
        }
        KeyLookup::Group => {}
    }
}
