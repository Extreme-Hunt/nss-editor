//! Which import line switches which project file, for the checkboxes in the Files tab. An import
//! that is off is only a comment, which the import graph leaves out, so every line is resolved
//! here the way the graph resolves the ones that are on. Worked out once per refresh.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use nss_model::imports::{ImportLine, import_lines};
use nss_model::links::Known;
use nss_model::project::{Project, is_unchecked_target};
use rowan::TextRange;

use crate::workspace::norm;

/// An import line and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportAt {
    /// The file the line is in.
    pub file: PathBuf,
    /// Its place among the file's import lines.
    pub index: usize,
    /// Its line in the file, counted from 1.
    pub line_number: usize,
    pub line: ImportLine,
}

/// Why an import has no file row of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoRow {
    /// It is on and its file does not exist.
    Missing,
    /// More than one line imports the file.
    Several,
    /// The path is an expression.
    Expression,
    /// Its file is `shell.nss` itself.
    Main,
    /// Its file is outside the project folder or not a `.nss` file.
    Elsewhere,
}

#[derive(Debug, Default)]
pub struct ImportPlaces {
    /// By the target's key: the only line that imports it.
    by_file: BTreeMap<String, ImportAt>,
    others: Vec<(ImportAt, NoRow)>,
}

impl ImportPlaces {
    /// `more` are the files that have a row though they are not in `project` (unreadable ones).
    ///
    /// Lines in files `shell.nss` doesn't reach count only for files no reached line imports: a
    /// stray copy of `shell.nss` must not take the checkboxes away, and what a switched-off file
    /// imports keeps its own.
    pub(crate) fn of(
        project: &Project,
        reachable: &BTreeSet<String>,
        more: impl Iterator<Item = PathBuf>,
    ) -> ImportPlaces {
        let main = norm(&project.root.join("shell.nss"));
        let rows: BTreeSet<String> = project
            .files
            .keys()
            .map(|p| norm(p))
            .chain(more.map(|p| norm(&p)))
            .collect();
        let missing: HashSet<(&Path, TextRange)> = project
            .imports
            .iter()
            .filter(|e| !e.exists)
            .map(|e| (e.from.as_path(), e.range))
            .collect();
        let mut places = ImportPlaces::default();
        let mut known = Known::default();
        for reached in [true, false] {
            let mut by_target: BTreeMap<String, Vec<ImportAt>> = BTreeMap::new();
            for (file, source) in &project.files {
                if reachable.contains(&norm(file)) != reached {
                    continue;
                }
                let lines = import_lines(&source.text.root());
                for (index, line) in lines.into_iter().enumerate() {
                    let at = ImportAt {
                        file: file.clone(),
                        index,
                        line_number: source.text.line_number(line.range.start().into()),
                        line,
                    };
                    let target = at.line.target(file);
                    let key = target.as_deref().map(norm);
                    match key.filter(|k| rows.contains(k) && *k != main) {
                        Some(key) => by_target.entry(key).or_default().push(at),
                        None if reached => {
                            let is_missing = missing.contains(&(file.as_path(), at.line.range));
                            let row = || no_row(project, &main, &at, target.as_deref(), is_missing);
                            let why = known.during(row);
                            places.others.push((at, why));
                        }
                        // It does nothing, and its own file shows it.
                        None => {}
                    }
                }
            }
            for (key, mut lines) in by_target {
                if places.by_file.contains_key(&key) {
                    continue;
                }
                match lines.len() {
                    1 => {
                        places.by_file.extend(lines.pop().map(|at| (key, at)));
                    }
                    _ if reached => {
                        let several = lines.into_iter().map(|at| (at, NoRow::Several));
                        places.others.extend(several);
                    }
                    _ => {}
                }
            }
        }
        places.others.sort_by_key(|(at, why)| {
            let start = at.line.range.start();
            (*why != NoRow::Missing, at.file.clone(), start)
        });
        places
    }

    /// The one import line for the project file `path`.
    pub fn of_file(&self, path: &Path) -> Option<&ImportAt> {
        self.by_file.get(&norm(path))
    }

    /// The imports without a file row of their own: missing ones first, then by file and place.
    pub fn others(&self) -> &[(ImportAt, NoRow)] {
        &self.others
    }
}

fn no_row(
    project: &Project,
    main: &str,
    at: &ImportAt,
    target: Option<&Path>,
    is_missing: bool,
) -> NoRow {
    let Some(target) = target else {
        return NoRow::Expression;
    };
    if norm(target) == *main {
        NoRow::Main
    } else if at.line.enabled && is_missing && !is_unchecked_target(&project.root, target) {
        NoRow::Missing
    } else {
        NoRow::Elsewhere
    }
}
