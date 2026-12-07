use nss_syntax::SyntaxKind::{self, *};
use nss_syntax::lexer::lex;

fn kinds(s: &str) -> Vec<(SyntaxKind, String)> {
    let mut pos = 0usize;
    let mut out = Vec::new();
    for t in lex(s) {
        let end = pos + usize::from(t.len);
        if t.kind != WHITESPACE {
            out.push((t.kind, s[pos..end].to_string()));
        }
        pos = end;
    }
    out
}

#[test]
fn lexes_item_line() {
    assert_eq!(
        kinds("item(title='x' image=\\uE115 cmd-line='/C \"a\"')"),
        vec![
            (IDENT, "item".into()),
            (L_PAREN, "(".into()),
            (IDENT, "title".into()),
            (EQ, "=".into()),
            (SQ_STRING, "'x'".into()),
            (IDENT, "image".into()),
            (EQ, "=".into()),
            (GLYPH, "\\uE115".into()),
            (IDENT, "cmd".into()),
            (MINUS, "-".into()),
            (IDENT, "line".into()),
            (EQ, "=".into()),
            (SQ_STRING, "'/C \"a\"'".into()),
            (R_PAREN, ")".into())
        ]
    );
}
#[test]
fn multiline_single_quoted_string_is_one_token() {
    assert_eq!(kinds("'<svg>\n</svg>'").len(), 1);
}
#[test]
fn dq_string_stops_before_newline() {
    assert_eq!(kinds("\"abc\nx")[0], (DQ_STRING, "\"abc".into()));
}
#[test]
fn dq_escape_quote() {
    assert_eq!(kinds(r#""a\"b""#), vec![(DQ_STRING, r#""a\"b""#.into())]);
}
#[test]
fn colors_numbers_ops() {
    assert_eq!(
        kinds("#24273a 0x1F 2.5 >= && || << += !="),
        vec![
            (COLOR, "#24273a".into()),
            (NUMBER, "0x1F".into()),
            (NUMBER, "2.5".into()),
            (GE, ">=".into()),
            (AMP2, "&&".into()),
            (PIPE2, "||".into()),
            (SHL, "<<".into()),
            (PLUS_EQ, "+=".into()),
            (NEQ, "!=".into())
        ]
    );
}
#[test]
fn comments_and_unterminated_block() {
    assert_eq!(
        kinds("// a\n/* b"),
        vec![
            (LINE_COMMENT, "// a".into()),
            (BLOCK_COMMENT, "/* b".into())
        ]
    );
}
#[test]
fn bom_is_whitespace() {
    assert_eq!(lex("\u{FEFF}x")[0].kind, WHITESPACE);
}
#[test]
fn interpolation_call_may_contain_quotes() {
    let s = "'<path fill=\"@if(theme.islight,'#fff','#000')\"/>' x";
    let k = kinds(s);
    assert_eq!(k[0].0, SQ_STRING);
    assert_eq!(k[0].1, &s[..s.len() - 2]);
    assert_eq!(k[1], (IDENT, "x".into()));
}
#[test]
fn unbalanced_interpolation_is_plain_text() {
    assert_eq!(kinds("'@if(a' x")[0], (SQ_STRING, "'@if(a'".into()));
}
#[test]
fn token_lengths_cover_input() {
    let s = "menu(title='é' ∆) { $x = [1,#f00] }";
    let total: u32 = lex(s).iter().map(|t| u32::from(t.len)).sum();
    assert_eq!(total as usize, s.len());
}
