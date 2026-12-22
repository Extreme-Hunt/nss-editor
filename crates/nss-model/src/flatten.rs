//! Section flattening: merges `s{a{b=1}}`, `s.a.b=1` and `s{a.b=1}`, within
//! one file (`flatten`) or across a project's import graph (`flatten_project`).

use crate::ast::{AstNode, Entry, Import, Root};
use crate::project::{Project, key_of, resolve_import};
use nss_syntax::SyntaxNode;
use rowan::TextRange;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// One assignment under a section, with its path relative to the section.
#[derive(Debug, Clone)]
pub struct FlatAssign {
    /// Lowercased path pieces, excluding the section name. Key paths are split
    /// on `.` only; a `-` stays inside its piece (`normal-disabled`).
    pub path: Vec<String>,
    pub value: SyntaxNode,
    pub range: TextRange,
}

/// A [`FlatAssign`] together with the file it was written in.
#[derive(Debug, Clone)]
pub struct ProjectAssign {
    pub file: PathBuf,
    pub assign: FlatAssign,
}

/// Maximum number of imports one walk follows. The depth cap alone leaves the work exponential:
/// files that each import the next one twice double it per level. Far above any real project.
pub(crate) const MAX_IMPORTS: usize = 4096;

/// Maximum number of files on the import walk stack (cycle-independent cap).
pub(crate) const MAX_IMPORT_DEPTH: usize = 32;

/// Resolves an import written in file `from` to its target path and parsed
/// root, or `None` when the target is missing or not followable.
pub(crate) type Resolver<'a> = dyn FnMut(&Path, &Import) -> Option<(PathBuf, Root)> + 'a;

/// Called for every entry the walk meets: the file it is written in, the
/// entry, and the key path of its enclosing sections (excluding the entry's own
/// key). Sections and imports are reported before the walk descends into them.
pub(crate) type Visitor<'a> = dyn FnMut(&Path, &Entry, &[String]) + 'a;

/// Marks where the walk goes into (`Enter`) and comes back out of (`Leave`) the
/// children of an entry: a section block, a menu body, or a followed import's
/// top-level entries. Both carry the entry whose children they bracket.
pub(crate) enum Scope<'e> {
    Enter(&'e Entry),
    Leave(&'e Entry),
}

/// Receives [`Scope`] events; only [`walk_tree`] reports them.
pub(crate) type ScopeHook<'a> = dyn FnMut(Scope) + 'a;

/// The one import walk shared by `flatten_project` and the outline.
///
/// Visits `root` (written in `file`) in source order. An import is followed
/// through `resolve`, and the target's top-level entries are walked with the
/// importing position's section prefix, so a partial inside `theme{ }` lands
/// under `theme`. A file already on the current walk stack is skipped (cycle
/// guard), the stack never exceeds [`MAX_IMPORT_DEPTH`] files, and at most
/// [`MAX_IMPORTS`] imports are followed. Language
/// imports are reported but never followed.
pub(crate) fn walk_imports(file: &Path, root: &Root, resolve: &mut Resolver, visit: &mut Visitor) {
    ImportWalk {
        stack: vec![key_of(file)],
        followed: 0,
        prefix: Vec::new(),
        resolve,
        visit,
        scope: None,
    }
    .entries(file, root.entries());
}

/// [`walk_imports`] that also descends into menu bodies and reports [`Scope`]
/// events, so a caller can rebuild the tree: the entries of a followed import
/// are bracketed by the import entry's `Enter`/`Leave`.
pub(crate) fn walk_tree(
    file: &Path,
    root: &Root,
    resolve: &mut Resolver,
    visit: &mut Visitor,
    scope: &mut ScopeHook,
) {
    ImportWalk {
        stack: vec![key_of(file)],
        followed: 0,
        prefix: Vec::new(),
        resolve,
        visit,
        scope: Some(scope),
    }
    .entries(file, root.entries());
}

struct ImportWalk<'a, 'r, 'v, 's> {
    stack: Vec<std::ffi::OsString>,
    /// How many imports the walk has followed so far.
    followed: usize,
    prefix: Vec<String>,
    resolve: &'a mut Resolver<'r>,
    visit: &'a mut Visitor<'v>,
    /// `Some` only for [`walk_tree`], which also enters menu bodies.
    scope: Option<&'a mut ScopeHook<'s>>,
}

impl ImportWalk<'_, '_, '_, '_> {
    fn scoped(&mut self, entry: &Entry, file: &Path, children: Vec<Entry>) {
        if let Some(s) = self.scope.as_mut() {
            s(Scope::Enter(entry));
        }
        self.entries(file, children.into_iter());
        if let Some(s) = self.scope.as_mut() {
            s(Scope::Leave(entry));
        }
    }

    fn entries(&mut self, file: &Path, entries: impl Iterator<Item = Entry>) {
        for entry in entries {
            (self.visit)(file, &entry, &self.prefix);
            match &entry {
                Entry::Section(s) => {
                    let n = self.prefix.len();
                    self.prefix.extend(s.key());
                    self.scoped(&entry, file, s.children());
                    self.prefix.truncate(n);
                }
                Entry::Menu(m) if self.scope.is_some() => {
                    self.scoped(&entry, file, m.body());
                }
                Entry::Import(imp) if !imp.is_lang() => self.follow(file, imp, &entry),
                _ => {}
            }
        }
    }

    fn follow(&mut self, file: &Path, imp: &Import, entry: &Entry) {
        if self.stack.len() >= MAX_IMPORT_DEPTH || self.followed >= MAX_IMPORTS {
            return;
        }
        let Some((target, root)) = (self.resolve)(file, imp) else {
            return;
        };
        let key = key_of(&target);
        if self.stack.contains(&key) {
            return;
        }
        self.followed += 1;
        self.stack.push(key);
        self.scoped(entry, &target, root.entries().collect());
        self.stack.pop();
    }
}

/// Visits every entry of the project in import order, with the file it is written in and its menu
/// depth (0 at the top level, 1 inside a menu body, and so on). Imports are followed from
/// `root/shell.nss` using the project's in-memory text, so a followed file's entries appear right
/// after the import entry, at the importing position's depth. Section children are visited too;
/// language imports are reported but not followed.
pub fn walk_entries(project: &Project, visit: &mut dyn FnMut(&Path, &Entry, usize)) {
    let start = project.root.join("shell.nss");
    let Some(shell) = project.file(&start) else {
        return;
    };
    let depth = std::cell::Cell::new(0usize);
    walk_tree(
        &shell.path,
        &Root::parse(&shell.text).0,
        &mut project_resolver(project),
        &mut |file, entry, _| visit(file, entry, depth.get()),
        &mut |scope| match scope {
            Scope::Enter(Entry::Menu(_)) => depth.set(depth.get() + 1),
            Scope::Leave(Entry::Menu(_)) => depth.set(depth.get().saturating_sub(1)),
            _ => {}
        },
    );
}

/// All assignments under top-level section `section`, in source order. A bare
/// `theme = "modern"` is reported with the path `name`.
/// Imports are not followed (see [`flatten_project`]).
pub fn flatten(root: &Root, section: &str) -> Vec<FlatAssign> {
    let mut out = Vec::new();
    walk_imports(
        Path::new(""),
        root,
        &mut |_, _| None,
        &mut |_, entry, prefix| collect(entry, prefix, section, &mut out),
    );
    out
}

/// Assignments under `section` across the whole project, following imports
/// from `root/shell.nss` in import order, using the project's in-memory text.
/// Imports inside a section (partials) are walked under that section's path.
pub fn flatten_project(project: &Project, section: &str) -> Vec<ProjectAssign> {
    let start = project.root.join("shell.nss");
    let Some(shell) = project.file(&start) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    walk_imports(
        &shell.path,
        &Root::parse(&shell.text).0,
        &mut project_resolver(project),
        &mut |file, entry, prefix| {
            let mut flat = Vec::new();
            collect(entry, prefix, section, &mut flat);
            out.extend(flat.into_iter().map(|assign| ProjectAssign {
                file: file.to_path_buf(),
                assign,
            }));
        },
    );
    out
}

/// Resolves imports against the project's in-memory files; a file is parsed once.
pub(crate) fn project_resolver(
    project: &Project,
) -> impl FnMut(&Path, &Import) -> Option<(PathBuf, Root)> + '_ {
    let mut parsed: HashMap<PathBuf, Root> = HashMap::new();
    move |from, imp| {
        let literal = imp.path_literal()?;
        let to = resolve_import(from.parent()?, &literal)?;
        let sf = project.file(&to)?;
        let root = parsed
            .entry(sf.path.clone())
            .or_insert_with(|| Root::parse(&sf.text).0);
        Some((sf.path.clone(), root.clone()))
    }
}

fn collect(entry: &Entry, prefix: &[String], section: &str, out: &mut Vec<FlatAssign>) {
    let Entry::Assign(a) = entry else { return };
    let Some(value) = a.value() else { return };
    let mut full = prefix.to_vec();
    full.extend(a.key());
    if full
        .first()
        .is_some_and(|s| s.eq_ignore_ascii_case(section))
    {
        full.remove(0);
        if full.is_empty() {
            // `theme = "modern"` names the theme.
            full.push("name".into());
        }
        out.push(FlatAssign {
            path: full,
            value,
            range: a.syntax().text_range(),
        });
    }
}
