//! Section flattening: merges `s{a{b=1}}`, `s.a.b=1` and `s{a.b=1}`.

use crate::ast::{AstNode, Entry, Root};
use nss_syntax::SyntaxNode;
use rowan::TextRange;

/// One assignment under a section, with its path relative to the section.
#[derive(Debug, Clone)]
pub struct FlatAssign {
    /// Lowercased path pieces, excluding the section name. Key paths are split
    /// on `.` only; a `-` stays inside its piece (`normal-disabled`).
    pub path: Vec<String>,
    pub value: SyntaxNode,
    pub range: TextRange,
}

/// All assignments under top-level section `section`, in source order.
/// Partial imports are ignored (resolved across files by the caller).
pub fn flatten(root: &Root, section: &str) -> Vec<FlatAssign> {
    let mut out = Vec::new();
    walk(root.entries(), &mut Vec::new(), section, &mut out);
    out
}

fn walk(
    entries: impl Iterator<Item = Entry>,
    prefix: &mut Vec<String>,
    section: &str,
    out: &mut Vec<FlatAssign>,
) {
    for entry in entries {
        match entry {
            Entry::Section(s) => {
                let n = prefix.len();
                prefix.extend(s.key());
                walk(s.children().into_iter(), prefix, section, out);
                prefix.truncate(n);
            }
            Entry::Assign(a) => {
                let Some(value) = a.value() else { continue };
                let mut full = prefix.clone();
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
            _ => {}
        }
    }
}
