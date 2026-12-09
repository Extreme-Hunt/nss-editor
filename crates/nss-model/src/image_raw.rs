//! What the image picker writes: the source text of each kind of image choice, and reading such
//! text back into a choice (to open the picker on the right tab).
//!
//! File paths and SVG markup are source text: they go inside the quotes verbatim, as users write
//! them (`'C:\Program Files\…'`, an SVG with `@image.color1` for Shell to fill in). A quote that
//! would need no escaping is chosen; only `"` strings escape, so they come last.

use crate::ast::{Entry, Root};
use crate::edit::{QuoteStyle, preferred_quote, string_literal_styled};
use crate::literal::{LiteralValue, literal_value, parse_color, string_value};
use nss_syntax::{SyntaxKind, SyntaxNode, is_unterminated};

/// One image the picker can write.
#[derive(Debug, Clone, PartialEq)]
pub enum ImageChoice {
    /// A built-in icon: `icon.name`.
    Builtin(String),
    /// A project image declaration (`@name = …`): `icon.name`.
    Decl(String),
    /// An icon-font glyph, with an optional colour token, size and font name.
    Glyph {
        ch: char,
        color: Option<String>,
        size: Option<f64>,
        font: Option<String>,
    },
    /// An image or icon file; `index` picks the icon inside an `.exe`/`.dll`.
    File { path: String, index: i32 },
    /// Inline SVG markup.
    Svg(String),
    /// A flat colour (`#rrggbb`), optionally of a size.
    Swatch { color: String, size: Option<f64> },
}

/// The source text of `choice` as a value of `image` in `root`'s file: strings use the file's
/// preferred quote for `image` where that needs no escaping.
///
/// - `icon.name` for a built-in or a declaration;
/// - `\uXXXX` for a bare glyph, else `[\uXXXX, color, size, 'font']` without trailing unset
///   parts and with `null` for an unset one before a set one;
/// - `'path'`, or `'path,index'` for an index other than 0; `image.svgf('path')` for an
///   `.svg` file (index 0);
/// - the SVG as a string;
/// - `#rrggbb`, or `image.rect(#rrggbb, size)`.
pub fn image_raw(root: &Root, choice: &ImageChoice) -> String {
    let preferred = preferred_quote(root, "image");
    match choice {
        ImageChoice::Builtin(name) | ImageChoice::Decl(name) => format!("icon.{name}"),
        ImageChoice::Glyph {
            ch,
            color,
            size,
            font,
        } => {
            let mut parts: Vec<Option<String>> = vec![
                Some(glyph_literal(*ch)),
                color.clone(),
                size.map(|n| format!("{n}")),
                font.as_ref().map(|f| string_literal_styled(f, preferred)),
            ];
            while parts.len() > 1 && parts.last().is_some_and(Option::is_none) {
                parts.pop();
            }
            if parts.len() == 1 {
                return glyph_literal(*ch);
            }
            let parts: Vec<String> = parts
                .into_iter()
                .map(|p| p.unwrap_or_else(|| "null".into()))
                .collect();
            format!("[{}]", parts.join(", "))
        }
        // Shell reads an SVG file through `image.svgf`; a plain path names a bitmap or icon.
        ImageChoice::File { path, index: 0 } if is_svg_file(path) => {
            format!("image.svgf({})", verbatim(path, preferred))
        }
        ImageChoice::File { path, index } => {
            let text = if *index == 0 {
                path.clone()
            } else {
                format!("{path},{index}")
            };
            verbatim(&text, preferred)
        }
        ImageChoice::Svg(svg) => verbatim(svg, preferred),
        ImageChoice::Swatch { color, size: None } => color.clone(),
        ImageChoice::Swatch {
            color,
            size: Some(n),
        } => format!("image.rect({color}, {n})"),
    }
}

/// `\uXXXX` (`\UXXXXXXXX` beyond the BMP).
fn glyph_literal(ch: char) -> String {
    let n = u32::from(ch);
    if n <= 0xFFFF {
        format!("\\u{n:04X}")
    } else {
        format!("\\U{n:08X}")
    }
}

/// `text` inside quotes as it is: in `preferred`, else the first of `'`, backtick, `"` that needs
/// no escaping. When none fits, `"` with `\` and `"` escaped.
fn verbatim(text: &str, preferred: QuoteStyle) -> String {
    let fits = |q: QuoteStyle| match q {
        QuoteStyle::Single => !text.contains('\''),
        QuoteStyle::Backtick => !text.contains('`'),
        QuoteStyle::Double => !text.contains('"') && !text.contains('\\'),
    };
    let style = [
        preferred,
        QuoteStyle::Single,
        QuoteStyle::Backtick,
        QuoteStyle::Double,
    ]
    .into_iter()
    .find(|q| fits(*q));
    match style {
        Some(QuoteStyle::Single) => format!("'{text}'"),
        Some(QuoteStyle::Backtick) => format!("`{text}`"),
        Some(QuoteStyle::Double) => format!("\"{text}\""),
        None => format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")),
    }
}

/// The choice `value_text` (an `image` value as written) is exactly one of the forms
/// [`image_raw`] writes; `None` for anything else. `icon.name` reads as a built-in: whether a
/// declaration of that name exists is the project's business.
pub fn image_choice(value_text: &str) -> Option<ImageChoice> {
    let text = value_text.trim();
    if text.is_empty() {
        return None;
    }
    let (root, errors) = Root::parse(&format!("$_={text}"));
    if !errors.is_empty() {
        return None;
    }
    let mut entries = root.entries();
    let (Some(Entry::VarDecl(decl)), None) = (entries.next(), entries.next()) else {
        return None;
    };
    let value = decl.value()?;
    // Nothing (a comment) after the value.
    if value.text() != text {
        return None;
    }
    match value.kind() {
        SyntaxKind::NAME_REF => match tokens(&value).as_slice() {
            [
                (SyntaxKind::IDENT, ns),
                (SyntaxKind::DOT, _),
                (SyntaxKind::IDENT, name),
            ] if ns.eq_ignore_ascii_case("icon") => Some(ImageChoice::Builtin(name.clone())),
            _ => None,
        },
        SyntaxKind::LITERAL => {
            if let Some(ch) = glyph_of(&value) {
                return Some(ImageChoice::Glyph {
                    ch,
                    color: None,
                    size: None,
                    font: None,
                });
            }
            if let Some(color) = color_of(&value) {
                return Some(ImageChoice::Swatch { color, size: None });
            }
            let body = verbatim_of(&value)?;
            if is_svg(&body) {
                return Some(ImageChoice::Svg(body));
            }
            Some(file_of(body))
        }
        SyntaxKind::ARRAY_EXPR => glyph_array(&value),
        SyntaxKind::CALL_EXPR => {
            let mut children = value.children();
            let callee = children.next()?;
            let args = children
                .next()
                .filter(|a| a.kind() == SyntaxKind::ARG_LIST)?;
            let callee: String = tokens(&callee).into_iter().map(|(_, t)| t).collect();
            match (
                callee.to_ascii_lowercase().as_str(),
                args.children().collect::<Vec<_>>().as_slice(),
            ) {
                ("image.rect", [color, size]) => Some(ImageChoice::Swatch {
                    color: color_of(color)?,
                    size: Some(size_of(size)?),
                }),
                ("image.svgf", [path]) => {
                    let path = verbatim_of(path)?;
                    is_svg_file(&path).then_some(ImageChoice::File { path, index: 0 })
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Inline SVG markup: `<svg`, possibly after an `<?xml …?>` prolog or a comment.
fn is_svg(body: &str) -> bool {
    let t = body.trim_start();
    t.starts_with('<') && t.to_ascii_lowercase().contains("<svg")
}

/// A path to an `.svg` file.
fn is_svg_file(path: &str) -> bool {
    path.trim_end().to_ascii_lowercase().ends_with(".svg")
}

/// `[\uXXXX, color?, size?, font?]` with `null` for a skipped part and no trailing `null`.
fn glyph_array(array: &SyntaxNode) -> Option<ImageChoice> {
    let els: Vec<SyntaxNode> = array.children().collect();
    let (first, rest) = els.split_first()?;
    let ch = glyph_of(first)?;
    if rest.is_empty() || rest.len() > 3 || is_null(rest.last()?) {
        return None;
    }
    let part = |i: usize| rest.get(i).filter(|n| !is_null(n));
    let color = match part(0) {
        Some(n) => Some(color_of(n)?),
        None => None,
    };
    let size = match part(1) {
        Some(n) => Some(size_of(n)?),
        None => None,
    };
    let font = match part(2) {
        Some(n) => Some(string_of(n)?),
        None => None,
    };
    Some(ImageChoice::Glyph {
        ch,
        color,
        size,
        font,
    })
}

/// `path` or `path,index` (an index other than 0, written as a plain integer).
fn file_of(body: String) -> ImageChoice {
    if let Some((path, index)) = body.rsplit_once(',')
        && let Ok(n) = index.parse::<i32>()
        && n != 0
        && n.to_string() == index
        && !path.is_empty()
    {
        return ImageChoice::File {
            path: path.to_string(),
            index: n,
        };
    }
    ImageChoice::File {
        path: body,
        index: 0,
    }
}

/// The non-trivia tokens below `node`.
fn tokens(node: &SyntaxNode) -> Vec<(SyntaxKind, String)> {
    node.descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| !t.kind().is_trivia())
        .map(|t| (t.kind(), t.text().to_string()))
        .collect()
}

fn is_null(node: &SyntaxNode) -> bool {
    node.kind() == SyntaxKind::NAME_REF
        && matches!(tokens(node).as_slice(), [(SyntaxKind::IDENT, w)] if w.eq_ignore_ascii_case("null"))
}

/// A `\u…`/`\U…` glyph literal.
fn glyph_of(node: &SyntaxNode) -> Option<char> {
    let tok = node.first_token()?;
    if node.kind() != SyntaxKind::LITERAL
        || tok.kind() != SyntaxKind::GLYPH
        || !(tok.text().starts_with("\\u") || tok.text().starts_with("\\U"))
    {
        return None;
    }
    match literal_value(node)? {
        LiteralValue::Glyph(c) => Some(c),
        _ => None,
    }
}

/// A colour token, as written.
fn color_of(node: &SyntaxNode) -> Option<String> {
    match literal_value(node)? {
        LiteralValue::Color(c) if parse_color(&c).is_some() => Some(c),
        _ => None,
    }
}

/// A positive number literal.
fn size_of(node: &SyntaxNode) -> Option<f64> {
    if node.kind() != SyntaxKind::LITERAL {
        return None;
    }
    match literal_value(node)? {
        LiteralValue::Number(n) if n.is_finite() && n > 0.0 => Some(n),
        _ => None,
    }
}

/// The text a plain string literal denotes (no interpolation).
fn string_of(node: &SyntaxNode) -> Option<String> {
    let tok = string_token(node)?;
    string_value(tok.text())
}

/// The text inside a string literal's quotes as written (`"` strings decoded).
fn verbatim_of(node: &SyntaxNode) -> Option<String> {
    let tok = string_token(node)?;
    let text = tok.text();
    let body = if tok.kind() == SyntaxKind::DQ_STRING {
        string_value(text)?
    } else {
        text.get(1..text.len() - 1)?.to_string()
    };
    (!body.is_empty()).then_some(body)
}

fn string_token(node: &SyntaxNode) -> Option<nss_syntax::SyntaxToken> {
    let tok = node.first_token()?;
    let string = matches!(
        tok.kind(),
        SyntaxKind::SQ_STRING | SyntaxKind::BT_STRING | SyntaxKind::DQ_STRING
    );
    (node.kind() == SyntaxKind::LITERAL && string && !is_unterminated(tok.kind(), tok.text()))
        .then_some(tok)
}
