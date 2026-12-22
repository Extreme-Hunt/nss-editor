//! What the image picker writes for each choice, and reading it back to preselect a tab.

use nss_eval::{Context, EvalError, Evaluator, Outcome, Value, call_builtin};
use nss_model::Root;
use nss_model::image_raw::{ImageChoice, image_choice, image_raw};

/// Answers only the pure built-ins (`image.rect`, ...).
struct Pure;

impl Context for Pure {
    fn call(
        &self,
        ev: &mut Evaluator,
        name: &[String],
        args: &[Value],
    ) -> Result<Value, EvalError> {
        call_builtin(ev, name, args).unwrap_or_else(|| Err(EvalError::Undetermined(name.join("."))))
    }
    fn member(&self, ev: &mut Evaluator, name: &[String]) -> Result<Value, EvalError> {
        call_builtin(ev, name, &[]).unwrap_or_else(|| Err(EvalError::Undetermined(name.join("."))))
    }
}

fn eval(text: &str) -> Value {
    let out: Outcome = Evaluator::new(&Pure).eval_text(text);
    assert_eq!(out.undetermined, None, "{text}");
    out.value
}

fn root(text: &str) -> Root {
    Root::parse(text).0
}

fn glyph(color: Option<&str>, size: Option<f64>, font: Option<&str>) -> ImageChoice {
    ImageChoice::Glyph {
        ch: '\u{E115}',
        color: color.map(str::to_string),
        size,
        font: font.map(str::to_string),
    }
}

const EXPLORER: &str = r"C:\Windows\explorer.exe";
const SVG: &str =
    r#"<svg viewBox="0 0 16 16"><path fill="@image.color1" d="M0 0h16v16H0z"/></svg>"#;

/// Every form, in a file with no quote preference (`'`).
fn forms() -> Vec<(ImageChoice, &'static str)> {
    vec![
        (ImageChoice::Builtin("copy".into()), "icon.copy"),
        (ImageChoice::Decl("my_icon".into()), "icon.my_icon"),
        (glyph(None, None, None), r"\uE115"),
        (glyph(Some("#fff"), None, None), r"[\uE115, #fff]"),
        (glyph(None, Some(16.0), None), r"[\uE115, null, 16]"),
        (
            glyph(None, None, Some("Segoe Fluent Icons")),
            r"[\uE115, null, null, 'Segoe Fluent Icons']",
        ),
        (
            glyph(Some("#ff000080"), Some(12.5), Some("Segoe MDL2 Assets")),
            r"[\uE115, #ff000080, 12.5, 'Segoe MDL2 Assets']",
        ),
        (
            ImageChoice::File {
                path: EXPLORER.into(),
                index: 0,
            },
            r"'C:\Windows\explorer.exe'",
        ),
        (
            ImageChoice::File {
                path: EXPLORER.into(),
                index: 2,
            },
            r"'C:\Windows\explorer.exe,2'",
        ),
        (
            ImageChoice::File {
                path: r"C:\Windows\System32\shell32.dll".into(),
                index: -16769,
            },
            r"'C:\Windows\System32\shell32.dll,-16769'",
        ),
        (
            ImageChoice::File {
                path: r"C:\Program Files\Nilesoft Shell\icons\git.SVG".into(),
                index: 0,
            },
            r"image.svgf('C:\Program Files\Nilesoft Shell\icons\git.SVG')",
        ),
        (
            ImageChoice::Svg(r#"<?xml version="1.0"?><!-- x --><svg/>"#.into()),
            r#"'<?xml version="1.0"?><!-- x --><svg/>'"#,
        ),
        (
            ImageChoice::File {
                path: "x".into(),
                index: 0,
            },
            "'x'",
        ),
        (
            ImageChoice::Svg(SVG.into()),
            r#"'<svg viewBox="0 0 16 16"><path fill="@image.color1" d="M0 0h16v16H0z"/></svg>'"#,
        ),
        (
            ImageChoice::Swatch {
                color: "#ff8800".into(),
                size: None,
            },
            "#ff8800",
        ),
        (
            ImageChoice::Swatch {
                color: "#ff8800".into(),
                size: Some(16.0),
            },
            "image.rect(#ff8800, 16)",
        ),
    ]
}

#[test]
fn image_raw_forms() {
    let r = root("");
    for (choice, want) in forms() {
        assert_eq!(image_raw(&r, &choice), want, "{choice:?}");
    }
}

#[test]
fn image_raw_quotes() {
    // The file's preferred quote, where the text fits in it unescaped.
    let backticks = root("item(title='x' image=`a.ico`)\nitem(image=`b.ico`)");
    let file = ImageChoice::File {
        path: EXPLORER.into(),
        index: 2,
    };
    assert_eq!(image_raw(&backticks, &file), r"`C:\Windows\explorer.exe,2`");
    assert_eq!(
        image_raw(&backticks, &glyph(None, None, Some("Segoe Fluent Icons"))),
        r"[\uE115, null, null, `Segoe Fluent Icons`]"
    );
    // Double-quoted strings escape `\`: a path goes in the next quote that needs no escaping.
    let doubles = root(r#"item(image="a.ico")"#);
    assert_eq!(image_raw(&doubles, &file), r"'C:\Windows\explorer.exe,2'");
    // An SVG holding `'` goes in backticks; holding both, in the preferred quote that fits.
    let svg = ImageChoice::Svg(r#"<svg><text font-family="x">it's</text></svg>"#.into());
    assert_eq!(
        image_raw(&root(""), &svg),
        r#"`<svg><text font-family="x">it's</text></svg>`"#
    );
    // Fitting nowhere unescaped: `"` with escapes.
    let svg = ImageChoice::Svg(r#"<svg><text a="1">it's `x` \n</text></svg>"#.into());
    let raw = image_raw(&root(""), &svg);
    assert_eq!(raw, r#""<svg><text a=\"1\">it's `x` \\n</text></svg>""#);
    assert_eq!(image_choice(&raw), Some(svg));
}

#[test]
fn image_raw_evaluates_to_the_choice() {
    let r = root("");
    // The path is written verbatim and reads back verbatim: `'` strings don't escape `\`.
    let file = ImageChoice::File {
        path: EXPLORER.into(),
        index: 2,
    };
    assert_eq!(
        eval(&image_raw(&r, &file)),
        Value::Str(format!("{EXPLORER},2"))
    );
    let backticks = root("item(image=`a.ico`)");
    assert_eq!(
        eval(&image_raw(&backticks, &file)),
        Value::Str(format!("{EXPLORER},2"))
    );
    assert_eq!(
        eval(&image_raw(&r, &glyph(None, Some(16.0), None))),
        Value::Array(vec![
            Value::Glyph('\u{E115}'),
            Value::Null,
            Value::Number(16.0)
        ])
    );
    assert_eq!(
        eval(&image_raw(
            &r,
            &glyph(None, None, Some("Segoe Fluent Icons"))
        )),
        Value::Array(vec![
            Value::Glyph('\u{E115}'),
            Value::Null,
            Value::Null,
            Value::Str("Segoe Fluent Icons".into())
        ])
    );
    // The SVG text is the string's text; `@image.color1` is left for Shell to fill in.
    let svg = ImageChoice::Svg(r#"<svg viewBox="0 0 16 16"/>"#.into());
    assert_eq!(
        eval(&image_raw(&r, &svg)),
        Value::Str(r#"<svg viewBox="0 0 16 16"/>"#.into())
    );
    let svg = ImageChoice::Svg(r#"<svg><text a="1">it's `x` \n</text></svg>"#.into());
    assert_eq!(
        eval(&image_raw(&r, &svg)),
        Value::Str(r#"<svg><text a="1">it's `x` \n</text></svg>"#.into())
    );
    // An SVG file goes through `image.svgf`, its path verbatim: what the preview reads as a file.
    let svg_file = ImageChoice::File {
        path: r"C:\Program Files\Nilesoft Shell\icons\git.svg".into(),
        index: 0,
    };
    for r in [root(""), backticks] {
        assert_eq!(
            eval(&image_raw(&r, &svg_file)),
            Value::Str(r"svgf:C:\Program Files\Nilesoft Shell\icons\git.svg".into())
        );
    }
}

#[test]
fn image_choice_roundtrip() {
    for r in [
        root(""),
        root("item(image=`a.ico`)"),
        root(r#"item(image="a.ico")"#),
    ] {
        for (choice, _) in forms() {
            let raw = image_raw(&r, &choice);
            // `icon.x` is a built-in or a declaration of that name alike: the Icons tab.
            let want = match &choice {
                ImageChoice::Decl(name) => ImageChoice::Builtin(name.clone()),
                c => c.clone(),
            };
            assert_eq!(image_choice(&raw), Some(want), "{raw}");
        }
    }
}

#[test]
fn image_choice_only_exact_forms() {
    for text in [
        "",
        "icon.copy(#fff)",
        "image.glyph(0xE115)",
        r"[\uE115]",
        r"[\uE115, null]",
        r"[\uE115, #fff, null]",
        r"[\uE115, 'x']",
        r"[\uE115, #fff, 16, 'font', 1]",
        "''",
        "'a' + 'b'",
        "\"\"",
        "image.rect(#fff)",
        "sys.is11 ? icon.copy : icon.cut",
        "16",
        "#ff8800 // trailing comment",
        "image.svgf('a.png')",
        "image.svgf('a.svg', 1)",
    ] {
        assert_eq!(image_choice(text), None, "{text}");
    }
    // Around the value, spaces don't matter.
    assert_eq!(
        image_choice("  icon.Copy "),
        Some(ImageChoice::Builtin("Copy".into()))
    );
    // An explicit `,0` is part of the path as written: OK without a change writes it back.
    assert_eq!(
        image_choice(r"'C:\Windows\explorer.exe,0'"),
        Some(ImageChoice::File {
            path: r"C:\Windows\explorer.exe,0".into(),
            index: 0
        })
    );
}

#[test]
fn multi_line_svg_is_one_string() {
    let doubles = root(r#"item(image="a.ico")"#);
    for (r, svg) in [
        (
            &doubles,
            "<svg viewBox='0 0 1 1'>\n<path d='M0'/>\r\n</svg>",
        ),
        (&root(""), "<svg a='1' b=\"2\">\n<t>`</t></svg>"),
        (&doubles, "<svg>\n\t<t>`'\"</t></svg>"),
    ] {
        let choice = ImageChoice::Svg(svg.into());
        let raw = image_raw(r, &choice);
        assert_eq!(nss_model::edit::check_value(&raw), Ok(raw.as_str()));
        assert_eq!(image_choice(&raw), Some(choice), "{raw}");
    }
}

#[test]
fn an_at_sign_in_a_path_is_not_an_interpolation() {
    for (path, want) in [
        (r"C:\src\@scope\x.ico", r"'C:\src\@@scope\x.ico'"),
        (r"C:\@a\x.svg", r"image.svgf('C:\@@a\x.svg')"),
    ] {
        let choice = ImageChoice::File {
            path: path.into(),
            index: 0,
        };
        let raw = image_raw(&root(""), &choice);
        assert_eq!(raw, want);
        assert_eq!(image_choice(&raw), Some(choice));
    }
    // `"` strings don't interpolate.
    let file = ImageChoice::File {
        path: "@x.ico".into(),
        index: 0,
    };
    let doubles = root(r#"item(image="a.ico")"#);
    assert_eq!(image_raw(&doubles, &file), r#""@x.ico""#);
    // A path that does interpolate is not a file the picker can show.
    assert_eq!(image_choice(r"'@app.dir\x.ico'"), None);
}
