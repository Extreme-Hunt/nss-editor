//! For each theme or settings key: every place that sets it, in evaluation order, and the value
//! the last one gives.

use crate::pipeline::PreviewEnv;
use crate::tree::{FieldValue, MenuTree, SourceRef, field_value, same_file};
use nss_model::flatten::ProjectAssign;
use nss_model::flatten_project;
use nss_model::keys::canonical_key;
use nss_model::project::Project;
use rowan::{TextRange, TextSize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// One assignment of a key. `site_start` is where its entry starts in `file`, so a caller can
/// find it again in the live text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeySource {
    pub file: PathBuf,
    pub site_start: TextSize,
    pub range: TextRange,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyValue {
    pub canonical: String,
    /// In evaluation order; the last one wins.
    pub sources: Vec<KeySource>,
    /// The winning source's value, evaluated in the global scope.
    pub value: FieldValue,
}

/// Every key of `section` (`theme` or `settings`) with its sources and effective value.
pub fn key_values(
    project: &Project,
    tree: &MenuTree,
    env: &PreviewEnv,
    section: &str,
) -> BTreeMap<String, KeyValue> {
    let mut by_key: BTreeMap<String, Vec<ProjectAssign>> = BTreeMap::new();
    for pa in flatten_project(project, section) {
        by_key
            .entry(canonical_key(&pa.assign.path))
            .or_default()
            .push(pa);
    }
    by_key
        .into_iter()
        .map(|(canonical, assigns)| {
            // Only the winning (last) assignment is evaluated.
            let winner = assigns.last().expect("a key has at least one assignment");
            let source = SourceRef {
                file: winner.file.clone(),
                range: winner.assign.range,
            };
            let value = field_value(tree, env, &source, &canonical, &winner.assign.value);
            let sources = assigns
                .into_iter()
                .map(|pa| KeySource {
                    file: pa.file,
                    site_start: pa.assign.range.start(),
                    range: pa.assign.range,
                })
                .collect();
            let kv = KeyValue {
                canonical: canonical.clone(),
                sources,
                value,
            };
            (canonical, kv)
        })
        .collect()
}

/// The file holding the last write of `section` in evaluation order, else `shell.nss`. A file
/// imported inside a section (`theme{ import 'a.nss' }`) is skipped: new keys can't go there.
pub fn target_file(project: &Project, section: &str) -> PathBuf {
    let partial = |file: &Path| {
        project
            .imports
            .iter()
            .any(|e| e.partial && same_file(&e.to, file))
    };
    flatten_project(project, section)
        .into_iter()
        .rev()
        .find(|pa| !partial(&pa.file))
        .map(|pa| pa.file)
        .unwrap_or_else(|| project.root.join("shell.nss"))
}
