//! For each theme or settings key: every place that sets it, in evaluation order, and the value
//! the last one gives.

use crate::pipeline::PreviewEnv;
use crate::tree::{FieldValue, MenuTree, SourceRef, field_value};
use nss_model::flatten_project;
use nss_model::keys::canonical_key;
use nss_model::project::Project;
use rowan::{TextRange, TextSize};
use std::collections::BTreeMap;
use std::path::PathBuf;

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
    let mut out: BTreeMap<String, KeyValue> = BTreeMap::new();
    for pa in flatten_project(project, section) {
        let canonical = canonical_key(&pa.assign.path);
        let range = pa.assign.range;
        let source = SourceRef {
            file: pa.file.clone(),
            range,
        };
        let value = field_value(tree, env, &source, &canonical, &pa.assign.value);
        let entry = out.entry(canonical.clone()).or_insert_with(|| KeyValue {
            canonical,
            sources: Vec::new(),
            value: value.clone(),
        });
        entry.sources.push(KeySource {
            file: pa.file,
            site_start: range.start(),
            range,
        });
        entry.value = value;
    }
    out
}

/// The file holding the last write of `section` in evaluation order, else `shell.nss`.
pub fn target_file(project: &Project, section: &str) -> PathBuf {
    flatten_project(project, section)
        .pop()
        .map(|pa| pa.file)
        .unwrap_or_else(|| project.root.join("shell.nss"))
}
