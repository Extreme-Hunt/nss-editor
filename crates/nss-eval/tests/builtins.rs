use nss_eval::{Context, EvalError, Evaluator, Outcome, Rgba, Value, call_builtin};
use nss_syntax::SyntaxKind;
use nss_syntax::lexer::lex;
use std::path::{Path, PathBuf};

/// Answers `theme.islight`, optionally every other member with `"x"`, and the pure built-ins.
struct TestCtx {
    light: bool,
    everything: bool,
}

impl TestCtx {
    fn new() -> Self {
        TestCtx {
            light: true,
            everything: false,
        }
    }
}

impl Context for TestCtx {
    fn call(
        &self,
        ev: &mut Evaluator,
        name: &[String],
        args: &[Value],
    ) -> Result<Value, EvalError> {
        if let Some(r) = call_builtin(ev, name, args) {
            return r;
        }
        if self.everything {
            return Ok(Value::Str("x".into()));
        }
        Err(EvalError::Undetermined(format!(
            "unknown: {}",
            name.join(".")
        )))
    }
    fn member(&self, ev: &mut Evaluator, name: &[String]) -> Result<Value, EvalError> {
        if name.join(".") == "theme.islight" {
            return Ok(Value::Bool(self.light));
        }
        if let Some(r) = call_builtin(ev, name, &[]) {
            return r;
        }
        if self.everything {
            return Ok(Value::Str("x".into()));
        }
        Err(EvalError::Undetermined(format!(
            "unknown: {}",
            name.join(".")
        )))
    }
}

fn run(text: &str) -> Outcome {
    let ctx = TestCtx::new();
    Evaluator::new(&ctx).eval_text(text)
}

fn val(text: &str) -> Value {
    let o = run(text);
    assert_eq!(o.undetermined, None, "{text}");
    o.value
}

fn s(text: &str) -> Value {
    Value::Str(text.to_string())
}

fn rgba(r: u8, g: u8, b: u8, a: u8) -> Value {
    Value::Color(Rgba { r, g, b, a })
}

#[test]
fn interpolation_forms() {
    let ctx = TestCtx::new();
    let mut ev = Evaluator::new(&ctx);
    ev.set_var("a", Value::Number(1.0));
    ev.set_var("n", s("x"));
    let o = ev.eval_text(r#"'v=@a @@ @(a+1) @{b=2} @"s" %NOPE%'"#);
    assert_eq!(o.undetermined, None);
    assert_eq!(o.value, s("v=1 @ 2 2 s %NOPE%"));
}

#[test]
fn interpolation_strips_comments_and_keeps_lone_at() {
    assert_eq!(val("'a/* gone */b @ c'"), s("ab @ c"));
    assert_eq!(val("`a@(1+1)b`"), s("a2b"));
}

#[test]
fn env_vars_expand_through_the_context() {
    struct Env;
    impl Context for Env {
        fn call(&self, _: &mut Evaluator, _: &[String], _: &[Value]) -> Result<Value, EvalError> {
            Err(EvalError::Undetermined("none".into()))
        }
        fn member(&self, _: &mut Evaluator, name: &[String]) -> Result<Value, EvalError> {
            match name {
                [a, b, c] if a == "sys" && b == "var" && c == "tmp" => Ok(s("C:\\T")),
                _ => Err(EvalError::Undetermined("none".into())),
            }
        }
    }
    let ctx = Env;
    let o = Evaluator::new(&ctx).eval_text("'%TMP%\\x %OTHER% @(1)'");
    assert_eq!(o.undetermined, None);
    assert_eq!(o.value, s("C:\\T\\x %OTHER% 1"));
}

#[test]
fn images_nss_if_forms_pick_a_branch() {
    let svg = "`<path fill=\"@if(theme.islight,'#fff','#000')\" d=\"M1\"/>`";
    assert_eq!(val(svg), s("<path fill=\"#fff\" d=\"M1\"/>"));
    let ctx = TestCtx {
        light: false,
        everything: false,
    };
    let o = Evaluator::new(&ctx).eval_text(svg);
    assert_eq!(o.undetermined, None);
    assert_eq!(o.value, s("<path fill=\"#000\" d=\"M1\"/>"));
    assert_eq!(val("'@if(theme.islight,'#fff','#000')'"), s("#fff"));
}

#[test]
fn images_nss_fixture_declarations_evaluate() {
    let mut seen = 0;
    let text = fixture_text("imports/images.nss");
    for (tok, kind) in tokens(&text) {
        if matches!(kind, SyntaxKind::SQ_STRING | SyntaxKind::BT_STRING)
            && tok.contains("@if(theme.islight")
        {
            for light in [true, false] {
                let ctx = TestCtx {
                    light,
                    everything: true,
                };
                let o = Evaluator::new(&ctx).eval_text(tok);
                assert_eq!(o.undetermined, None, "{tok}");
                let Value::Str(out) = &o.value else {
                    panic!("not a string: {tok}")
                };
                assert!(!out.contains("@if"), "{out}");
            }
            seen += tok.matches("@if(theme.islight").count();
        }
    }
    // 6 forms sit inside SVG strings; the other 2 are the bare `$color` declarations at the top.
    assert_eq!(seen, 6);
    let ctx = TestCtx {
        light: false,
        everything: true,
    };
    let mut ev = Evaluator::new(&ctx);
    assert_eq!(
        ev.eval_text("@if(theme.islight,image.color3,'none')").value,
        s("none")
    );
    assert_eq!(
        ev.eval_text("@if(theme.islight,'#fff','#000')").value,
        s("#000")
    );
}

#[test]
fn str_functions() {
    assert_eq!(
        val(r#"str.equals('Open in Terminal', ["open in terminal", "x"])"#),
        Value::Bool(true)
    );
    assert_eq!(val("str.equals('a', 'A')"), Value::Bool(true));
    assert_eq!(val("str.equals('a', ['b'])"), Value::Bool(false));
    assert_eq!(val("str.len('héllo')"), Value::Number(5.0));
    assert_eq!(val("str.lower('AbC')"), s("abc"));
    assert_eq!(val("str.upper('AbC')"), s("ABC"));
    assert_eq!(val("str.trim('  a ')"), s("a"));
    assert_eq!(val("str.trimstart('  a ')"), s("a "));
    assert_eq!(val("str.trimend('  a ')"), s("  a"));
    assert_eq!(val("str.start('Hello', 'he')"), Value::Bool(true));
    assert_eq!(val("str.end('Hello', 'LO')"), Value::Bool(true));
    assert_eq!(val("str.contains('Hello', 'ell')"), Value::Bool(true));
    assert_eq!(val("str.find('hello', 'l')"), Value::Number(2.0));
    assert_eq!(val("str.findlast('hello', 'l')"), Value::Number(3.0));
    assert_eq!(val("str.find('hello', 'z')"), Value::Number(-1.0));
    assert_eq!(val("str.replace('a-b-c', '-', '+')"), s("a+b+c"));
    assert_eq!(val("str.remove('abcdef', 1, 2)"), s("adef"));
    assert_eq!(val("str.sub('abcdef', 1, 3)"), s("bcd"));
    assert_eq!(val("str.sub('abcdef', 4)"), s("ef"));
    assert_eq!(val("str.left('abcdef', 2)"), s("ab"));
    assert_eq!(val("str.right('abcdef', 2)"), s("ef"));
    assert_eq!(val("str.padleft('7', 3, '0')"), s("007"));
    assert_eq!(val("str.padright('7', 3, '.')"), s("7.."));
    assert_eq!(
        val("str.split('a,b', ',')"),
        Value::Array(vec![s("a"), s("b")])
    );
    assert_eq!(val("str.join(',', ['a', 'b'])"), s("a,b"));
    assert_eq!(val("str.format('{0}-{1}', 'a', 2)"), s("a-2"));
    assert_eq!(val("str.repeat('ab', 3)"), s("ababab"));
    assert_eq!(val("str.guid"), s("00000000-0000-0000-0000-000000000000"));
    assert_eq!(val("str.null"), Value::Null);
    assert_eq!(val("str.empty"), s(""));
    assert_eq!(
        run("str.res(1)").undetermined,
        Some("resource string".to_string())
    );
}

#[test]
fn str_builders_respect_the_size_cap() {
    let o = run("str.repeat('abcdefghij', 1000000)");
    assert_eq!(o.undetermined.as_deref(), Some("evaluation limit"));
    let o = run("str.padleft('a', 100000000, 'x')");
    assert_eq!(o.undetermined.as_deref(), Some("evaluation limit"));
}

#[test]
fn path_functions() {
    assert_eq!(val(r"path.ext('C:\a\b.txt')"), s(".txt"));
    assert_eq!(val(r"path.parent('C:\a\b.txt')"), s(r"C:\a"));
    assert_eq!(val(r"path.parent('C:\a')"), s(r"C:\"));
    assert_eq!(val(r"path.name('C:\a\b.txt')"), s("b.txt"));
    assert_eq!(val(r"path.title('C:\a\b.txt')"), s("b"));
    assert_eq!(val(r"path.root('C:\a\b.txt')"), s(r"C:\"));
    assert_eq!(
        val(r"path.combine('C:\a', 'b', 'c.txt')"),
        s(r"C:\a\b\c.txt")
    );
    assert_eq!(val(r"path.join('C:\a\', 'b')"), s(r"C:\a\b"));
    assert_eq!(val(r"path.quote('C:\a b')"), s(r#""C:\a b""#));
    assert_eq!(val(r"path.isabsolute('C:\a')"), Value::Bool(true));
    assert_eq!(val(r"path.isrelative('a\b')"), Value::Bool(true));
    assert_eq!(val(r"path.full('C:\a\.\b\..\c')"), s(r"C:\a\c"));
}

#[test]
fn regex_functions() {
    assert_eq!(val("regex.match('abc', 'B')"), Value::Bool(true));
    assert_eq!(val("regex.match('abc', '^x')"), Value::Bool(false));
    assert_eq!(
        val(r"regex.matches('a1b22', '\d+')"),
        Value::Array(vec![s("1"), s("22")])
    );
    assert_eq!(val(r"regex.replace('a1b22', '\d+', '#')"), s("a#b#"));
    assert_eq!(
        val(r"regex.split('a, b,c', ',\s*')"),
        Value::Array(vec![s("a"), s("b"), s("c")])
    );
    assert!(run("regex.match('abc', '(')").undetermined.is_some());
}

#[test]
fn color_functions() {
    assert_eq!(val("color.rgb(255,0,0)").to_text(), "#FF0000");
    assert_eq!(val("color.rgba(255,0,0,128)"), rgba(255, 0, 0, 128));
    assert_eq!(val("color.red"), rgba(255, 0, 0, 255));
    assert_eq!(val("color.CornflowerBlue"), rgba(100, 149, 237, 255));
    assert_eq!(val("color.lighten(color.black, 50)").to_text(), "#808080");
    assert_eq!(val("color.darken(color.white, 50)").to_text(), "#808080");
    assert_eq!(val("color.light(color.black, 100)").to_text(), "#FFFFFF");
    assert_eq!(val("color.dark(color.white, 100)").to_text(), "#000000");
    assert_eq!(val("color.opacity(color.red, 50)"), rgba(255, 0, 0, 128));
}

#[test]
fn image_functions() {
    assert_eq!(
        val("image.glyph(\\uE0F3, #f00, 12, 'Segoe UI')"),
        Value::Array(vec![
            Value::Glyph('\u{E0F3}'),
            rgba(255, 0, 0, 255),
            Value::Number(12.0),
            s("Segoe UI"),
        ])
    );
    assert_eq!(val("image.svg('<svg/>')"), s("<svg/>"));
    assert_eq!(val(r"image.svgf('C:\a.svg')"), s(r"svgf:C:\a.svg"));
    assert_eq!(
        val("image.rect(#fff, 8)"),
        Value::Array(vec![rgba(255, 255, 255, 255), Value::Number(8.0)])
    );
    assert_eq!(val(r"image.res('C:\a.dll', 3)"), s(r"C:\a.dll,3"));
    let Value::Array(items) = val("image.fluent(\\uE001, #fff, 10)") else {
        panic!("not an array")
    };
    assert_eq!(items.len(), 4);
    assert_eq!(items[3], s("Segoe Fluent Icons"));
    let Value::Array(items) = val("image.mdl(\\uE001)") else {
        panic!("not an array")
    };
    assert_eq!(items[3], s("Segoe MDL2 Assets"));
    let Value::Array(items) = val("image.segoe(\\uE001)") else {
        panic!("not an array")
    };
    assert_eq!(items[3], s("Segoe Fluent Icons"));
}

#[test]
fn globals() {
    // develop.nss:9 writes `pos=indexof('Open with VSCodium', 1)`.
    assert_eq!(
        val("indexof('Open with VSCodium', 1)"),
        s("indexof:1:Open with VSCodium")
    );
    assert_eq!(val("quote('a')"), s("\"a\""));
    assert_eq!(val("char(65)"), s("A"));
    assert_eq!(val("tohex(255)"), s("ff"));
    assert_eq!(val("toint('42.9')"), Value::Number(42.0));
    assert_eq!(val("equal('A', 'a')"), Value::Bool(true));
    assert_eq!(val("not(0)"), Value::Bool(true));
    assert_eq!(val("greater(2, 1)"), Value::Bool(true));
    assert_eq!(val("less(2, 1)"), Value::Bool(false));
    assert_eq!(val("shl(1, 4)"), Value::Number(16.0));
    assert_eq!(val("shr(16, 4)"), Value::Number(1.0));
}

#[test]
fn random_is_deterministic_and_bounded() {
    let a = val("[random(10), random(10), random(10)]");
    let b = val("[random(10), random(10), random(10)]");
    assert_eq!(a, b);
    let Value::Array(items) = a else { panic!() };
    for v in items {
        let n = v.as_number().unwrap();
        assert!((0.0..10.0).contains(&n), "{n}");
    }
}

#[test]
fn print_is_a_side_effect() {
    let o = run("print('hi')");
    assert_eq!(o.value, Value::Null);
    assert!(o.side_effect);
}

#[test]
fn unknown_names_are_not_builtins() {
    let ctx = TestCtx::new();
    let mut ev = Evaluator::new(&ctx);
    assert!(call_builtin(&mut ev, &["sel".into(), "path".into()], &[]).is_none());
    assert!(call_builtin(&mut ev, &["str".into(), "nope".into()], &[]).is_none());
}

#[test]
fn user_fixture_interpolations_never_hit_syntax_or_interpolation() {
    let mut files = Vec::new();
    collect(&fixture_root(), &mut files);
    assert!(!files.is_empty());
    let mut strings = 0;
    for file in files {
        let bytes = std::fs::read(&file).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
        for (tok, kind) in tokens(text) {
            if !matches!(kind, SyntaxKind::SQ_STRING | SyntaxKind::BT_STRING) || !tok.contains('@')
            {
                continue;
            }
            let ctx = TestCtx {
                light: true,
                everything: true,
            };
            let o = Evaluator::new(&ctx).eval_text(tok);
            assert!(
                !matches!(o.undetermined.as_deref(), Some("syntax" | "interpolation")),
                "{}: {tok}: {:?}",
                file.display(),
                o.undetermined
            );
            strings += 1;
        }
    }
    assert!(strings > 20, "only {strings} strings checked");
}

#[test]
fn at_string_segments_decode_dq_escapes() {
    assert_eq!(val(r#"'x@"a\nb"y'"#), s("xa\nby"));
    assert_eq!(val(r#"'@"say \"hi\""'"#), s("say \"hi\""));
}

#[test]
fn block_syntax_errors_are_undetermined() {
    assert_eq!(run("'a@{1+}b'").undetermined.as_deref(), Some("syntax"));
}

#[test]
fn glyph_always_has_four_elements() {
    assert_eq!(
        val("image.glyph(\\uE0F3)"),
        Value::Array(vec![
            Value::Glyph('\u{E0F3}'),
            Value::Null,
            Value::Null,
            Value::Null
        ])
    );
    let Value::Array(items) = val("image.segoe(\\uE001)") else {
        panic!()
    };
    assert_eq!(items.len(), 4);
}

#[test]
fn format_oversized_index_stays_literal() {
    assert_eq!(
        val("str.format('{99999999999999999999999}-{}', 'a')"),
        s("{99999999999999999999999}-a")
    );
}

#[test]
fn regex_replace_expansion_is_bounded_before_allocating() {
    let ctx = TestCtx::new();
    let mut ev = Evaluator::new(&ctx);
    ev.set_var("t", Value::Str("$0".repeat(500_000)));
    ev.set_var("b", Value::Str("a".repeat(8_000)));
    let o = ev.eval_text("regex.replace(b, 'a+', t)");
    assert_eq!(o.undetermined.as_deref(), Some("evaluation limit"));
    // Normal group references still work.
    assert_eq!(
        val(r"regex.replace('ab', '(a)(?<x>b)', '$2$x-$$-${1}')"),
        s("bb-$-a")
    );
}

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user")
}

fn fixture_text(rel: &str) -> String {
    let bytes = std::fs::read(fixture_root().join(rel)).unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_string()
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().is_some_and(|e| e == "nss") {
            out.push(path);
        }
    }
}

fn tokens(text: &str) -> Vec<(&str, SyntaxKind)> {
    let mut at = 0;
    lex(text)
        .into_iter()
        .map(|t| {
            let len = usize::from(t.len);
            let piece = &text[at..at + len];
            at += len;
            (piece, t.kind)
        })
        .collect()
}

#[test]
fn env_expansion_has_one_rule() {
    use nss_eval::expand_env;
    let env = |n: &str| (n == "TMP" || n == "ProgramFiles(x86)").then(|| "V".to_string());
    for (text, want) in [
        (r"%TMP%\a", r"V\a"),
        ("%ProgramFiles(x86)%", "V"),
        ("%NOPE%TMP%", "%NOPE%TMP%"),
        ("5% of 10%", "5% of 10%"),
        ("100%", "100%"),
        ("%%TMP%", "%V"),
    ] {
        assert_eq!(expand_env(text, env), want, "{text}");
    }
}

#[test]
fn shift_operators_and_functions_agree() {
    assert_eq!(val("shl(1, 4)"), val("1 << 4"));
    assert_eq!(val("shr(-16, 2)"), val("-16 >> 2"));
    for text in ["shl(1, 64)", "1 << 64", "shr(1, -1)", "1 >> -1"] {
        assert_eq!(
            run(text).undetermined.as_deref(),
            Some("shift out of range"),
            "{text}"
        );
    }
}

#[test]
fn path_combine_joins_text_as_shell_does() {
    for (text, want) in [
        (r"path.combine('C:\a', '\b')", r"C:\a\b"),
        (r"path.combine('C:\a\', '\b')", r"C:\a\b"),
        (r"path.combine('C:\a', 'D:\b')", r"C:\a\D:\b"),
        (r"path.combine('', 'b')", "b"),
        // An empty part empties what came before it.
        (r"path.combine('C:\a', '')", ""),
        (r"path.combine('C:\a', '', 'b')", "b"),
    ] {
        assert_eq!(val(text), s(want), "{text}");
    }
}

#[test]
fn lengths_and_indexes_count_utf16_units() {
    let n = |n: f64| Value::Number(n);
    assert_eq!(val("len('\u{1F600}')"), n(2.0));
    assert_eq!(val("str.len('a\u{1F600}b')"), n(4.0));
    assert_eq!(val("str.find('\u{1F600}b', 'B')"), n(2.0));
    assert_eq!(val("str.find('b\u{1F600}b', 'B', 1)"), n(3.0));
    assert_eq!(val("str.sub('\u{1F600}bc', 2, 1)"), s("b"));
    assert_eq!(val("str.left('\u{1F600}bc', 2)"), s("\u{1F600}"));
    assert_eq!(val("str.right('a\u{1F600}', 2)"), s("\u{1F600}"));
    assert_eq!(val("str.remove('a\u{1F600}b', 1, 2)"), s("ab"));
    assert_eq!(val("str.padleft('\u{1F600}', 3, '.')"), s(".\u{1F600}"));
    assert_eq!(val("'\u{1F600}b'[2]"), s("b"));
    // Half a surrogate pair is not text.
    assert_eq!(val("str.left('\u{1F600}', 1)"), s("\u{FFFD}"));
}

#[test]
fn indexof_is_a_place_not_a_text() {
    // Without an offset the entry goes right before the item it names.
    assert_eq!(val("indexof('Copy')"), s("indexof:0:Copy"));
    // Where to go when there is no such item.
    assert_eq!(val("indexof('Copy', 1, 'top')"), s("indexof:1,top:Copy"));
    assert_eq!(val("indexof('Copy', 1, -2)"), s("indexof:1,-2:Copy"));
    for text in [
        "indexof('Copy', 1) + 1",
        "1 + indexof('Copy')",
        "indexof('Copy') - 1",
    ] {
        assert_eq!(
            run(text).undetermined.as_deref(),
            Some("indexof() is a place, not a number"),
            "{text}"
        );
    }
}
