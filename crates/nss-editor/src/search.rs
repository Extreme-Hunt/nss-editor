//! Finding text: every match of a query in a text, as byte and char ranges of that text.
//!
//! Case is folded one character at a time, so a match always covers whole characters of the
//! text as it is written, whatever length their other case has (`İ`, `ẞ`).

use std::ops::Range;

/// One match. The char range is for egui, which counts in chars.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub bytes: Range<usize>,
    pub chars: Range<usize>,
}

/// `c` without its case. A lowercase form of several characters (`İ` is `i` and a dot above)
/// counts as its first.
fn fold(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    match c.to_lowercase().next() {
        // Sigma at the end of a word.
        Some('ς') => 'σ',
        Some(lower) => lower,
        None => c,
    }
}

/// The matches of `query` in `text` in order, none overlapping, `limit` at most. An empty query
/// has none.
pub fn find_all(text: &str, query: &str, match_case: bool, limit: usize) -> Vec<Match> {
    let same = |c: char| if match_case { c } else { fold(c) };
    let wanted: Vec<char> = query.chars().map(same).collect();
    let mut found = Vec::new();
    let Some((&first, rest)) = wanted.split_first() else {
        return found;
    };
    let mut chars = text.char_indices();
    let mut at = 0;
    while found.len() < limit
        && let Some((start, c)) = chars.next()
    {
        if same(c) == first {
            let mut ahead = chars.clone();
            if rest
                .iter()
                .all(|&w| ahead.next().is_some_and(|(_, c)| same(c) == w))
            {
                let end = ahead.offset();
                found.push(Match {
                    bytes: start..end,
                    chars: at..at + wanted.len(),
                });
                at += wanted.len();
                chars = ahead;
                continue;
            }
        }
        at += 1;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::find_all;

    fn found<'a>(text: &'a str, query: &str, match_case: bool) -> Vec<&'a str> {
        let matches = find_all(text, query, match_case, usize::MAX);
        for m in &matches {
            let chars = |byte| text[..byte].chars().count();
            assert_eq!(chars(m.bytes.start), m.chars.start);
            assert_eq!(chars(m.bytes.end), m.chars.end);
        }
        matches.into_iter().map(|m| &text[m.bytes]).collect()
    }

    #[test]
    fn case_is_ignored_unless_asked_for() {
        assert_eq!(found("Item item ITEM", "item", false).len(), 3);
        assert_eq!(found("Item item ITEM", "item", true), ["item"]);
        assert_eq!(found("item", "", false), [""; 0]);
    }

    #[test]
    fn matches_cover_whole_characters_as_written() {
        // `İ` is 2 bytes and its lowercase 3; `ẞ` is 3 and its lowercase 2.
        assert_eq!(found("aİb İx", "İ", false), ["İ", "İ"]);
        assert_eq!(found("İstanbul x", "istanbul", false), ["İstanbul"]);
        assert_eq!(
            found("STRAẞE straße", "straße", false),
            ["STRAẞE", "straße"]
        );
        assert_eq!(found("STRAẞE straße", "straße", true), ["straße"]);
        assert_eq!(found("CAFÉ café", "é", false), ["É", "é"]);
        assert_eq!(found("ΣΑΣ σας", "σας", false), ["ΣΑΣ", "σας"]);
        assert_eq!(found("😀é😀É", "é😀", false), ["é😀"]);
    }

    #[test]
    fn matches_do_not_overlap_and_stop_at_the_limit() {
        assert_eq!(found("aaaaa", "aa", false).len(), 2);
        assert_eq!(found("aab", "ab", false), ["ab"]);
        assert_eq!(find_all("aaaa", "a", false, 3).len(), 3);
        assert_eq!(found("ab", "abc", false), [""; 0]);
    }
}
