//! The text of a file together with its parse.

use crate::ast::{AstNode, Root};
use nss_syntax::{Parse, SyntaxError, parse};
use std::fmt;
use std::ops::Deref;
use std::sync::{Arc, OnceLock};

/// A text that is parsed at most once, however many hold it: a clone is the same text with the
/// same parse. It can't be changed, only replaced, so the parse is never of an older text.
#[derive(Clone, Default)]
pub struct SourceText(Arc<Inner>);

#[derive(Default)]
struct Inner {
    text: String,
    parse: OnceLock<Parse>,
    /// Where each line starts.
    lines: OnceLock<Vec<usize>>,
}

impl SourceText {
    fn parsed(&self) -> &Parse {
        self.0.parse.get_or_init(|| parse(&self.0.text))
    }

    /// The tree of the text.
    pub fn root(&self) -> Root {
        Root::cast(self.parsed().syntax()).expect("a parse gives a root")
    }

    pub fn errors(&self) -> &[SyntaxError] {
        self.parsed().errors()
    }

    /// The line that the byte `at` is in, counted from 1. Past the end it is the last one.
    pub fn line_number(&self, at: usize) -> usize {
        let lines = self.0.lines.get_or_init(|| {
            let after = self.match_indices('\n').map(|(i, _)| i + 1);
            std::iter::once(0).chain(after).collect()
        });
        lines.partition_point(|&start| start <= at)
    }

    pub fn as_str(&self) -> &str {
        &self.0.text
    }
}

impl Deref for SourceText {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl From<String> for SourceText {
    fn from(text: String) -> SourceText {
        SourceText(Arc::new(Inner {
            text,
            ..Inner::default()
        }))
    }
}

impl From<&str> for SourceText {
    fn from(text: &str) -> SourceText {
        text.to_string().into()
    }
}

impl PartialEq for SourceText {
    fn eq(&self, other: &SourceText) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.as_str() == other.as_str()
    }
}

impl Eq for SourceText {}

impl PartialEq<str> for SourceText {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<String> for SourceText {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for SourceText {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<SourceText> for &str {
    fn eq(&self, other: &SourceText) -> bool {
        *self == other.as_str()
    }
}

impl fmt::Debug for SourceText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_str().fmt(f)
    }
}
