//! Token classification, highlighted egui layout jobs, and the byte/char
//! offset conversion used at the UI boundary.

use std::hash::{Hash, Hasher};

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{Color32, FontId, Stroke};
use nss_model::diagnostics::Severity;
use nss_model::{AstNode, Root};
use nss_syntax::{SyntaxKind, SyntaxNode, SyntaxToken};
use rowan::TextRange;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenClass {
    Plain,
    Comment,
    String,
    Number,
    Color,
    Keyword,
    Property,
    Key,
    Variable,
    Operator,
    Punct,
    Error,
}

/// Identifiers that are language keywords or built-in constants (reference §1).
const KEYWORDS: &[&str] = &[
    "import",
    "if",
    "else",
    "for",
    "foreach",
    "and",
    "or",
    "not",
    "true",
    "yes",
    "ok",
    "false",
    "no",
    "null",
    "nil",
    "auto",
    "none",
    "default",
    "inherit",
    "parent",
    "top",
    "bottom",
    "before",
    "after",
    "both",
    "hidden",
    "remove",
    "disable",
    "disabled",
    "enable",
    "enabled",
    "normal",
    "show",
    "visible",
    "minimized",
    "maximized",
    "static",
    "label",
];

fn is_keyword(text: &str) -> bool {
    KEYWORDS.iter().any(|k| k.eq_ignore_ascii_case(text))
}

fn classify_token(token: &SyntaxToken) -> TokenClass {
    use SyntaxKind::*;
    let kind = token.kind();
    match kind {
        LINE_COMMENT | BLOCK_COMMENT => return TokenClass::Comment,
        SQ_STRING | BT_STRING | DQ_STRING | GLYPH => return TokenClass::String,
        NUMBER => return TokenClass::Number,
        COLOR => return TokenClass::Color,
        ERROR_TOKEN => return TokenClass::Error,
        WHITESPACE => return TokenClass::Plain,
        _ => {}
    }
    let parent = token.parent();
    let parent_kind = parent.as_ref().map(SyntaxNode::kind);
    match parent_kind {
        Some(PROP_NAME) => return TokenClass::Property,
        Some(KEY_PATH) => {
            // A top-level section's own name (`settings`, `theme`) reads as a keyword.
            let top_level_section = parent
                .as_ref()
                .and_then(SyntaxNode::parent)
                .filter(|s| s.kind() == SECTION)
                .and_then(|s| s.parent())
                .is_some_and(|r| r.kind() == ROOT);
            return if top_level_section && kind == IDENT {
                TokenClass::Keyword
            } else {
                TokenClass::Key
            };
        }
        Some(IMAGE_NAMES) => return TokenClass::Variable,
        _ => {}
    }
    match kind {
        IDENT => classify_ident(token, parent_kind),
        DOLLAR | AT => match parent_kind {
            Some(VAR_DECL | IMAGE_DECL | NAME_REF) => TokenClass::Variable,
            _ => TokenClass::Operator,
        },
        L_PAREN | R_PAREN | L_BRACE | R_BRACE | L_BRACK | R_BRACK | COMMA | DOT => {
            TokenClass::Punct
        }
        _ => TokenClass::Operator,
    }
}

fn classify_ident(token: &SyntaxToken, parent: Option<SyntaxKind>) -> TokenClass {
    use SyntaxKind::*;
    // The head word of an entry: `item`, `menu`, `import lang`, ...
    if matches!(
        parent,
        Some(ITEM | MENU | SEPARATOR | MODIFY | REMOVE | IMPORT)
    ) {
        return TokenClass::Keyword;
    }
    let prev = token.prev_sibling_or_token().map(|e| e.kind());
    // `$name` / `@name`: the name right after the sigil.
    if matches!(parent, Some(VAR_DECL | NAME_REF)) && matches!(prev, Some(DOLLAR | AT)) {
        return TokenClass::Variable;
    }
    // A member after a dot (`sel.default`) is never a keyword.
    if prev != Some(DOT) && is_keyword(token.text()) {
        return TokenClass::Keyword;
    }
    TokenClass::Plain
}

/// One entry per token, in order; the ranges tile the text from 0 to its length.
pub fn classify(root: &Root) -> Vec<(TextRange, TokenClass)> {
    root.syntax()
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .map(|t| (t.text_range(), classify_token(&t)))
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct HighlightTheme {
    pub plain: Color32,
    pub comment: Color32,
    pub string: Color32,
    pub number: Color32,
    pub color: Color32,
    pub keyword: Color32,
    pub property: Color32,
    pub key: Color32,
    pub variable: Color32,
    pub operator: Color32,
    pub punct: Color32,
    pub error: Color32,
    pub underline_error: Color32,
    pub underline_warning: Color32,
    pub underline_info: Color32,
    /// Gutter line numbers, and the current line's.
    pub line_number: Color32,
    pub line_number_current: Color32,
    pub gutter_divider: Color32,
    /// The band behind the caret's line.
    pub current_line: Color32,
    /// The box behind a bracket and its match at the caret.
    pub bracket_match: Color32,
    pub bracket_match_stroke: Color32,
    /// The box behind a find match, its outline and the current match's.
    pub find_match: Color32,
    pub find_outline: Color32,
    pub find_current: Color32,
}

impl HighlightTheme {
    /// The theme that goes with egui's.
    pub fn of(visuals: &eframe::egui::Visuals) -> Self {
        if visuals.dark_mode {
            Self::dark()
        } else {
            Self::light()
        }
    }

    pub fn dark() -> Self {
        Self {
            plain: Color32::from_rgb(212, 212, 212),
            comment: Color32::from_rgb(106, 153, 85),
            string: Color32::from_rgb(206, 145, 120),
            number: Color32::from_rgb(181, 206, 168),
            color: Color32::from_rgb(220, 220, 170),
            keyword: Color32::from_rgb(86, 156, 214),
            property: Color32::from_rgb(156, 220, 254),
            key: Color32::from_rgb(78, 201, 176),
            variable: Color32::from_rgb(197, 134, 192),
            operator: Color32::from_rgb(212, 212, 212),
            punct: Color32::from_rgb(150, 150, 150),
            error: Color32::from_rgb(244, 71, 71),
            underline_error: Color32::from_rgb(244, 71, 71),
            underline_warning: Color32::from_rgb(230, 170, 40),
            underline_info: Color32::from_rgb(80, 150, 240),
            line_number: Color32::from_rgb(128, 136, 147),
            line_number_current: Color32::from_rgb(204, 204, 204),
            gutter_divider: Color32::from_rgb(60, 60, 60),
            current_line: Color32::from_white_alpha(10),
            bracket_match: Color32::from_white_alpha(20),
            bracket_match_stroke: Color32::from_rgb(120, 120, 120),
            find_match: Color32::from_rgb(46, 29, 0),
            find_outline: Color32::from_rgb(150, 110, 40),
            find_current: Color32::from_rgb(255, 190, 60),
        }
    }

    pub fn light() -> Self {
        Self {
            plain: Color32::from_rgb(40, 40, 40),
            comment: Color32::from_rgb(0, 128, 0),
            string: Color32::from_rgb(163, 21, 21),
            number: Color32::from_rgb(8, 128, 84),
            color: Color32::from_rgb(121, 94, 38),
            keyword: Color32::from_rgb(0, 0, 255),
            property: Color32::from_rgb(0, 16, 128),
            key: Color32::from_rgb(35, 121, 146),
            variable: Color32::from_rgb(175, 0, 219),
            operator: Color32::from_rgb(40, 40, 40),
            punct: Color32::from_rgb(110, 110, 110),
            error: Color32::from_rgb(205, 49, 49),
            underline_error: Color32::from_rgb(205, 49, 49),
            underline_warning: Color32::from_rgb(190, 120, 0),
            underline_info: Color32::from_rgb(30, 110, 220),
            line_number: Color32::from_rgb(110, 110, 110),
            line_number_current: Color32::from_rgb(30, 30, 30),
            gutter_divider: Color32::from_rgb(220, 220, 220),
            current_line: Color32::from_black_alpha(10),
            bracket_match: Color32::from_black_alpha(18),
            bracket_match_stroke: Color32::from_rgb(170, 170, 170),
            find_match: Color32::from_rgb(255, 244, 205),
            find_outline: Color32::from_rgb(190, 145, 50),
            find_current: Color32::from_rgb(150, 80, 0),
        }
    }

    fn color_of(&self, class: TokenClass) -> Color32 {
        match class {
            TokenClass::Plain => self.plain,
            TokenClass::Comment => self.comment,
            TokenClass::String => self.string,
            TokenClass::Number => self.number,
            TokenClass::Color => self.color,
            TokenClass::Keyword => self.keyword,
            TokenClass::Property => self.property,
            TokenClass::Key => self.key,
            TokenClass::Variable => self.variable,
            TokenClass::Operator => self.operator,
            TokenClass::Punct => self.punct,
            TokenClass::Error => self.error,
        }
    }

    fn underline_of(&self, severity: Severity) -> Stroke {
        let color = match severity {
            Severity::Error => self.underline_error,
            Severity::Warning => self.underline_warning,
            Severity::Info => self.underline_info,
        };
        Stroke::new(1.5, color)
    }
}

/// Clamps to the text and floors to a char boundary, so slicing never panics.
fn floor_boundary(text: &str, byte: usize) -> usize {
    let mut b = byte.min(text.len());
    while !text.is_char_boundary(b) {
        b -= 1;
    }
    b
}

fn bounds(text: &str, range: TextRange) -> (usize, usize) {
    let start = floor_boundary(text, usize::from(range.start()));
    let end = floor_boundary(text, usize::from(range.end())).max(start);
    (start, end)
}

/// Builds the layout job. Sections split at class and diagnostic boundaries;
/// stale or mid-character ranges are clamped, never trusted.
pub fn layout_job(
    text: &str,
    classes: &[(TextRange, TokenClass)],
    diags: &[(TextRange, Severity)],
    theme: &HighlightTheme,
    font: FontId,
) -> LayoutJob {
    // Class segments tiling the text; gaps (stale classes) fall back to Plain.
    let mut segments: Vec<(usize, usize, TokenClass)> = Vec::new();
    let mut cursor = 0;
    for &(range, class) in classes {
        let (start, end) = bounds(text, range);
        let start = start.max(cursor);
        if start > cursor {
            segments.push((cursor, start, TokenClass::Plain));
            cursor = start;
        }
        if end > start {
            segments.push((start, end, class));
            cursor = end;
        }
    }
    if cursor < text.len() {
        segments.push((cursor, text.len(), TokenClass::Plain));
    }

    let diags: Vec<(usize, usize, Severity)> = diags
        .iter()
        .map(|&(r, s)| {
            let (a, b) = bounds(text, r);
            (a, b, s)
        })
        .filter(|(a, b, _)| a < b)
        .collect();
    let mut cuts: Vec<usize> = diags.iter().flat_map(|&(a, b, _)| [a, b]).collect();
    cuts.sort_unstable();
    cuts.dedup();

    let mut job = LayoutJob::default();
    for (start, end, class) in segments {
        let mut from = start;
        let inner = cuts.iter().copied().filter(|&c| c > start && c < end);
        for to in inner.chain([end]) {
            let severity = diags
                .iter()
                .filter(|&&(a, b, _)| a < to && b > from)
                .map(|&(_, _, s)| s)
                .min();
            job.append(
                &text[from..to],
                0.0,
                TextFormat {
                    font_id: font.clone(),
                    color: theme.color_of(class),
                    underline: severity.map_or(Stroke::NONE, |s| theme.underline_of(s)),
                    ..Default::default()
                },
            );
            from = to;
        }
    }
    job
}

/// Caches the last layout job, keyed by the text, diagnostics, theme and font.
/// Reparse + classify + layout run only when the key changes.
#[derive(Default)]
pub struct Highlighter {
    cache: Option<(CacheKey, LayoutJob)>,
    /// How many times the job was actually recomputed (for tests).
    pub computations: usize,
}

#[derive(PartialEq)]
struct CacheKey {
    text_hash: u64,
    diag_hash: u64,
    theme: HighlightTheme,
    font: FontId,
}

fn hash_of(f: impl FnOnce(&mut std::hash::DefaultHasher)) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    f(&mut h);
    h.finish()
}

impl Highlighter {
    pub fn job(
        &mut self,
        text: &str,
        diags: &[(TextRange, Severity)],
        theme: &HighlightTheme,
        font: FontId,
    ) -> LayoutJob {
        let key = CacheKey {
            text_hash: hash_of(|h| text.hash(h)),
            diag_hash: hash_of(|h| {
                for (r, s) in diags {
                    r.hash(h);
                    (*s as u8).hash(h);
                }
            }),
            theme: theme.clone(),
            font: font.clone(),
        };
        if let Some((cached, job)) = &self.cache
            && *cached == key
        {
            return job.clone();
        }
        let (root, _) = Root::parse(text);
        let job = layout_job(text, &classify(&root), diags, theme, font);
        self.computations += 1;
        self.cache = Some((key, job.clone()));
        job
    }
}

/// Byte offset → egui char index. Clamps to the text and floors to a boundary.
pub fn byte_to_char(text: &str, byte: usize) -> usize {
    text[..floor_boundary(text, byte)].chars().count()
}

/// egui char index → byte offset. Clamps to the text length.
pub fn char_to_byte(text: &str, ch: usize) -> usize {
    text.char_indices().nth(ch).map_or(text.len(), |(i, _)| i)
}
