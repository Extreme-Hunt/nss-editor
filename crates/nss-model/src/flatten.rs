//! Section flattening: merges `s{a{b=1}}`, `s.a.b=1` and `s{a.b=1}`, within
//! one file (`flatten`) or across a project's import graph (`flatten_project`).

use crate::ast::{AstNode, Entry, Import, Root};
use crate::project::{Project, key_of, resolve_import};
use nss_syntax::SyntaxNode;
use rowan::TextRange;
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

/// Maximum number of files on the import walk stack (cycle-independent cap).
pub(crate) const MAX_IMPORT_DEPTH: usize = 32;

/// Resolves an import written in file `from` to its target path and parsed
/// root, or `None` when the target is missing or not followable.
pub(crate) type Resolver<'a> = dyn FnMut(&Path, &Import) -> Option<(PathBuf, Root)> + 'a;

/// Called for every entry the walk meets: the file it is written in, the
/// entry, and the key path of its enclosing sections (excluding the entry's own
/// key). Sections and imports are reported before the walk descends into them.
pub(crate) type Visitor<'a> = dyn FnMut(&Path, &Entry, &[String]) + 'a;

/// The one import walk shared by `flatten_project` and the outline.
///
/// Visits `root` (written in `file`) in source order. An import is followed
/// through `resolve`, and the target's top-level entries are walked with the
/// importing position's section prefix, so a partial inside `theme{ }` lands
/// under `theme`. A file already on the current walk stack is skipped (cycle
/// guard), and the stack never exceeds [`MAX_IMPORT_DEPTH`] files. Language
/// imports are reported but never followed.
pub(crate) fn walk_imports(file: &Path, root: &Root, resolve: &mut Resolver, visit: &mut Visitor) {
    let mut walk = ImportWalk {
        stack: vec![key_of(file)],
        prefix: Vec::new(),
        resolve,
        visit,
    };
    walk.entries(file, root.entries());
}

struct ImportWalk<'a, 'r, 'v> {
    stack: Vec<std::ffi::OsString>,
    prefix: Vec<String>,
    resolve: &'a mut Resolver<'r>,
    visit: &'a mut Visitor<'v>,
}

impl ImportWalk<'_, '_, '_> {
    fn entries(&mut self, file: &Path, entries: impl Iterator<Item = Entry>) {
        for entry in entries {
            (self.visit)(file, &entry, &self.prefix);
            match &entry {
                Entry::Section(s) => {
                    let n = self.prefix.len();
                    self.prefix.extend(s.key());
                    self.entries(file, s.children().into_iter());
                    self.prefix.truncate(n);
                }
                Entry::Import(imp) if !imp.is_lang() => self.follow(file, imp),
                _ => {}
            }
        }
    }

    fn follow(&mut self, file: &Path, imp: &Import) {
        if self.stack.len() >= MAX_IMPORT_DEPTH {
            return;
        }
        let Some((target, root)) = (self.resolve)(file, imp) else {
            return;
        };
        let key = key_of(&target);
        if self.stack.contains(&key) {
            return;
        }
        self.stack.push(key);
        self.entries(&target, root.entries());
        self.stack.pop();
    }
}

/// All assignments under top-level section `section`, in source order.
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
        &mut |from, imp| {
            let literal = imp.path_literal()?;
            let to = resolve_import(from.parent()?, &literal)?;
            let sf = project.file(&to)?;
            Some((sf.path.clone(), Root::parse(&sf.text).0))
        },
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

fn collect(entry: &Entry, prefix: &[String], section: &str, out: &mut Vec<FlatAssign>) {
    let Entry::Assign(a) = entry else { return };
    let Some(value) = a.value() else { return };
    let mut full = prefix.to_vec();
    full.extend(a.key());
    if full.len() > 1 && full[0].eq_ignore_ascii_case(section) {
        full.remove(0);
        out.push(FlatAssign {
            path: full,
            value,
            range: a.syntax().text_range(),
        });
    }
}
