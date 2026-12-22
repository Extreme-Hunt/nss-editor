use nss_model::edit::{NewValue, QuoteStyle, apply_edits, set_property};
use nss_model::form::{
    BoolStyle, ChoiceStyle, FieldSpec, FieldState, Literal, field_edits, field_state, fields_for,
    preferred_choice_style, render_literal,
};
use nss_model::*;
use std::path::{Path, PathBuf};

const KINDS: [&str; 5] = ["item", "menu", "separator", "modify", "remove"];

fn spec(kind: &str, name: &str) -> &'static FieldSpec {
    fields_for(kind)
        .into_iter()
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("no field {name} on {kind}"))
}

/// The `n`-th entry (in document order) that carries properties.
fn nth_entry(root: &Root, n: usize) -> Entry {
    root.syntax()
        .descendants()
        .filter_map(Entry::cast)
        .filter(|e| KINDS.contains(&e.kind_name()))
        .nth(n)
        .expect("entry")
}

fn state_of(text: &str, n: usize, name: &str) -> FieldState {
    let (root, _) = Root::parse(text);
    let e = nth_entry(&root, n);
    field_state(&e, spec(e.kind_name(), name))
}

/// Apply `field_edits` for the `n`-th entry and return the new text.
fn write(text: &str, n: usize, name: &str, new: &FieldState) -> String {
    let (root, _) = Root::parse(text);
    let e = nth_entry(&root, n);
    let edits = field_edits(&root, &e, spec(e.kind_name(), name), new).unwrap();
    apply_edits(text, &edits).unwrap()
}

fn choice(state: FieldState) -> (String, ChoiceStyle) {
    match state {
        FieldState::Literal(Literal::Choice(v, s)) => (v, s),
        other => panic!("not a choice: {other:?}"),
    }
}

#[test]
fn recognises_three_choice_styles() {
    let text = "item(mode=\"single\" vis=label)\nitem(vis=vis.remove)\n";
    let (v, quoted) = choice(state_of(text, 0, "mode"));
    assert_eq!(
        (v.as_str(), quoted),
        ("single", ChoiceStyle::Quoted(QuoteStyle::Double))
    );
    let (v, ident) = choice(state_of(text, 0, "vis"));
    assert_eq!((v.as_str(), ident), ("label", ChoiceStyle::Ident));
    let (v, ns) = choice(state_of(text, 1, "vis"));
    assert_eq!((v.as_str(), ns), ("remove", ChoiceStyle::Namespaced));

    let set = |s: ChoiceStyle, v: &str| FieldState::Literal(Literal::Choice(v.into(), s));
    let out = write(text, 0, "mode", &set(quoted, "multiple"));
    assert_eq!(
        out,
        "item(mode=\"multiple\" vis=label)\nitem(vis=vis.remove)\n"
    );
    let out = write(text, 0, "vis", &set(ident, "hidden"));
    assert_eq!(
        out,
        "item(mode=\"single\" vis=hidden)\nitem(vis=vis.remove)\n"
    );
    let out = write(text, 1, "vis", &set(ns, "disable"));
    assert_eq!(
        out,
        "item(mode=\"single\" vis=label)\nitem(vis=vis.disable)\n"
    );
}

#[test]
fn namespaced_choice_keeps_only_its_own_namespace() {
    let set = |v: &str| FieldState::Literal(Literal::Choice(v.into(), ChoiceStyle::Namespaced));
    // Another name's namespace is not the field's: the canonical one is written.
    let text = "item(vis=sys.foo)";
    assert_eq!(state_of(text, 0, "vis"), FieldState::Expr("sys.foo".into()));
    assert_eq!(write(text, 0, "vis", &set("label")), "item(vis=vis.label)");
    // The field's own namespace keeps its spelling.
    let text = "item(vis=Vis.remove)";
    assert_eq!(write(text, 0, "vis", &set("label")), "item(vis=Vis.label)");
}

#[test]
fn choice_words_match_case_insensitively_and_keep_their_spelling() {
    let text = "item(vis=Hidden sep=SEP.Top)";
    assert_eq!(
        choice(state_of(text, 0, "vis")),
        ("Hidden".into(), ChoiceStyle::Ident)
    );
    assert_eq!(
        choice(state_of(text, 0, "sep")),
        ("Top".into(), ChoiceStyle::Namespaced)
    );
    // An unknown member or namespace is an expression.
    assert_eq!(
        state_of("item(vis=sel.label)", 0, "vis"),
        FieldState::Expr("sel.label".into())
    );
    assert_eq!(
        state_of("item(vis=bogus)", 0, "vis"),
        FieldState::Expr("bogus".into())
    );
}

#[test]
fn unrepresentable_is_expr() {
    let text = "item(pos=indexof('Open',1) vis=key.shift() title='@sel.name' \
                checked=io.attribute.hidden(atrr) admin=has_admin)";
    for (name, src) in [
        ("pos", "indexof('Open',1)"),
        ("vis", "key.shift()"),
        ("title", "'@sel.name'"),
        ("checked", "io.attribute.hidden(atrr)"),
        ("admin", "has_admin"),
    ] {
        assert_eq!(
            state_of(text, 0, name),
            FieldState::Expr(src.into()),
            "{name}"
        );
        // Looking never edits.
        assert_eq!(write(text, 0, name, &state_of(text, 0, name)), text);
    }
}

#[test]
fn env_var_strings_are_expr() {
    // `'…'` and backtick strings expand `%NAME%`; rewriting them would change the meaning.
    let text = "item(cmd='%windir%\\x' image=`%x%.ico` type='file|%t%' tip=\"%a%\")";
    assert_eq!(
        state_of(text, 0, "cmd"),
        FieldState::Expr("'%windir%\\x'".into())
    );
    assert_eq!(
        state_of(text, 0, "image"),
        FieldState::Expr("`%x%.ico`".into())
    );
    assert_eq!(
        state_of(text, 0, "type"),
        FieldState::Expr("'file|%t%'".into())
    );
    // `"…"` strings do not expand it.
    assert_eq!(
        state_of(text, 0, "tip"),
        FieldState::Literal(Literal::Text("%a%".into()))
    );
}

#[test]
fn written_percent_reads_back_as_text() {
    let new = FieldState::Literal(Literal::Text("50%".into()));
    let out = write("item(title='a')", 0, "title", &new);
    assert_eq!(out, "item(title=\"50%\")");
    assert_eq!(state_of(&out, 0, "title"), new);
}

#[test]
fn strings_rewriting_would_change_are_expr() {
    // Editing rewrites the whole literal: an unterminated one would gain its closing quote, and
    // a `/* … */` in a `'…'` or backtick string (which the evaluator drops) would be lost.
    for (text, src) in [
        ("item(title='abc", "'abc"),
        ("item(title=`abc", "`abc"),
        ("item(title=\"abc\\\"", "\"abc\\\""),
        ("item(title='a/*c*/b')", "'a/*c*/b'"),
        ("item(title=`a/*c*/b`)", "`a/*c*/b`"),
    ] {
        assert_eq!(
            state_of(text, 0, "title"),
            FieldState::Expr(src.into()),
            "{text:?}"
        );
        assert_eq!(write(text, 0, "title", &state_of(text, 0, "title")), text);
    }
    // `"…"` keeps `/*` as text.
    assert_eq!(
        state_of("item(title=\"a/*c*/b\")", 0, "title"),
        FieldState::Literal(Literal::Text("a/*c*/b".into()))
    );
    // A choice reads the same way.
    assert_eq!(
        state_of("item(vis='hidden/*x*/')", 0, "vis"),
        FieldState::Expr("'hidden/*x*/'".into())
    );
}

#[test]
fn recognises_literal_kinds() {
    let text = "item(title='a' col=2 checked=3 admin=YES wait=0 pos=-1 image=\\uE0B4 \
                type='file | ~drive' default=1.5)";
    let lit = |name| state_of(text, 0, name);
    assert_eq!(lit("title"), FieldState::Literal(Literal::Text("a".into())));
    assert_eq!(lit("col"), FieldState::Literal(Literal::Number(2.0)));
    // Out of range for `checked` (0..2).
    assert_eq!(lit("checked"), FieldState::Expr("3".into()));
    assert_eq!(
        lit("admin"),
        FieldState::Literal(Literal::Bool(true, BoolStyle::Word))
    );
    assert_eq!(
        lit("wait"),
        FieldState::Literal(Literal::Bool(false, BoolStyle::Digit))
    );
    assert_eq!(lit("pos"), FieldState::Literal(Literal::Number(-1.0)));
    assert_eq!(
        lit("image"),
        FieldState::Literal(Literal::Glyph('\u{E0B4}'))
    );
    assert_eq!(
        lit("type"),
        FieldState::Literal(Literal::TypeList(vec![
            ("file".into(), false),
            ("drive".into(), true)
        ]))
    );
    assert_eq!(lit("default"), FieldState::Expr("1.5".into()));
    assert_eq!(lit("tip"), FieldState::Unset);
    assert_eq!(
        state_of("item(col=1.5)", 0, "col"),
        FieldState::Expr("1.5".into())
    );
    assert_eq!(
        state_of("item(title=)", 0, "title"),
        FieldState::Expr(String::new())
    );
    assert_eq!(state_of("item(admin)", 0, "admin"), FieldState::Bare);
    assert_eq!(
        state_of("item(args{ 'x' })", 0, "args"),
        FieldState::Block("{ 'x' }".into())
    );
    assert_eq!(
        state_of("item(where=sel.count>1)", 0, "where"),
        FieldState::Expr("sel.count>1".into())
    );
    assert_eq!(
        state_of("item(where='x')", 0, "where"),
        FieldState::Expr("'x'".into())
    );
}

#[test]
fn numbers_are_written_without_trailing_zero() {
    let out = write(
        "item(col=1)",
        0,
        "col",
        &FieldState::Literal(Literal::Number(3.0)),
    );
    assert_eq!(out, "item(col=3)");
    let out = write(
        "item(pos=top)",
        0,
        "pos",
        &FieldState::Literal(Literal::Number(-2.0)),
    );
    assert_eq!(out, "item(pos=-2)");
}

#[test]
fn text_keeps_its_quote_style() {
    let text = "item(title=\"a\")\nitem(tip=`b`)";
    let t = |s: &str| FieldState::Literal(Literal::Text(s.into()));
    assert_eq!(
        write(text, 0, "title", &t("c")),
        "item(title=\"c\")\nitem(tip=`b`)"
    );
    // A new text uses the file's preferred quote for that property.
    let text = "item(tip=`a`)\nitem(title='x')";
    assert_eq!(
        write(text, 1, "tip", &t("b")),
        "item(tip=`a`)\nitem(title='x' tip=`b`)"
    );
}

#[test]
fn preferred_choice_style_counts_the_file() {
    let (root, _) = Root::parse("item(vis=vis.hidden)\nitem(vis=vis.label)\nitem(vis=label)");
    assert_eq!(
        preferred_choice_style(&root, "vis"),
        ChoiceStyle::Namespaced
    );
    let (root, _) = Root::parse("item(mode=`single`)\nitem(sel=\"multiple\")\nitem(mode='none')");
    assert_eq!(
        preferred_choice_style(&root, "mode"),
        ChoiceStyle::Quoted(QuoteStyle::Single)
    );
    // Ties and none give Ident.
    let (root, _) = Root::parse("item(vis=vis.hidden)\nitem(vis=label)");
    assert_eq!(preferred_choice_style(&root, "vis"), ChoiceStyle::Ident);
    let (root, _) = Root::parse("item(title='x')");
    assert_eq!(preferred_choice_style(&root, "sep"), ChoiceStyle::Ident);
}

#[test]
fn alias_kept_on_write() {
    let text = "item(title='x' separator=before)";
    let new = FieldState::Literal(Literal::Choice("after".into(), ChoiceStyle::Ident));
    assert_eq!(
        write(text, 0, "sep", &new),
        "item(title='x' separator=after)"
    );
}

#[test]
fn type_list_edit() {
    let text = "item(type='file|dir')";
    let new = FieldState::Literal(Literal::TypeList(vec![
        ("file".into(), false),
        ("drive".into(), true),
    ]));
    assert_eq!(write(text, 0, "type", &new), "item(type='file|~drive')");
    // An excluded token keeps its `-`.
    let text = "item(type=\"-dir|file\")";
    let new = FieldState::Literal(Literal::TypeList(vec![
        ("dir".into(), true),
        ("drive".into(), true),
    ]));
    assert_eq!(write(text, 0, "type", &new), "item(type=\"-dir|~drive\")");
    // An empty list unsets the property.
    let new = FieldState::Literal(Literal::TypeList(Vec::new()));
    assert_eq!(
        write("item(title='x' type='file')", 0, "type", &new),
        "item(title='x')"
    );
}

#[test]
fn bare_round_trip() {
    let text = "item(admin)";
    let off = FieldState::Literal(Literal::Bool(false, BoolStyle::Word));
    let mid = write(text, 0, "admin", &off);
    assert_eq!(mid, "item(admin=false)");
    assert_eq!(state_of(&mid, 0, "admin"), off);
    assert_eq!(write(&mid, 0, "admin", &FieldState::Bare), "item(admin)");
    // A field that may not be bare is never written bare.
    assert_eq!(
        write("item(title='x')", 0, "title", &FieldState::Bare),
        "item(title='x')"
    );
}

#[test]
fn unset_removes_line() {
    let text = "item(\r\n\ttitle='a'\r\n\tadmin\r\n\tcmd='x')\r\n";
    assert_eq!(
        write(text, 0, "admin", &FieldState::Unset),
        "item(\r\n\ttitle='a'\r\n\tcmd='x')\r\n"
    );
}

#[test]
fn expr_is_written_verbatim() {
    let out = write(
        "item(title='a')",
        0,
        "title",
        &FieldState::Expr("str.upper('a')".into()),
    );
    assert_eq!(out, "item(title=str.upper('a'))");
    let out = write(
        "item(title='a')",
        0,
        "where",
        &FieldState::Expr("x>1".into()),
    );
    assert_eq!(out, "item(title='a' where=x>1)");
}

fn nss_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            nss_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "nss") {
            out.push(p);
        }
    }
}

/// Force-writes a literal (bypassing the equality short-circuit), the way
/// `field_edits` renders it.
fn force_write(root: &Root, e: &Entry, f: &FieldSpec, lit: &Literal) -> Vec<edit::TextEdit> {
    let current = e.prop(f.name).and_then(|p| match p.value() {
        PropValue::Expr(n) => Some(n),
        _ => None,
    });
    let v = NewValue::Raw(render_literal(root, f.name, lit, current.as_ref()));
    match e {
        Entry::Item(n) => set_property(n, f.name, v).unwrap(),
        Entry::Menu(n) => set_property(n, f.name, v).unwrap(),
        Entry::Separator(n) => set_property(n, f.name, v).unwrap(),
        Entry::Modify(n) => set_property(n, f.name, v).unwrap(),
        Entry::Remove(n) => set_property(n, f.name, v).unwrap(),
        _ => unreachable!(),
    }
}

#[test]
fn round_trip_every_fixture_property() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures");
    let mut files = Vec::new();
    nss_files(&base.join("user"), &mut files);
    nss_files(&base.join("upstream"), &mut files);
    assert!(!files.is_empty());
    let (mut fields, mut literals) = (0, 0);
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap();
        let (root, _) = Root::parse(&text);
        for e in root.syntax().descendants().filter_map(Entry::cast) {
            if !KINDS.contains(&e.kind_name()) {
                continue;
            }
            for f in fields_for(e.kind_name()) {
                let state = field_state(&e, f);
                let at = format!(
                    "{} @{:?} {}",
                    path.display(),
                    e.syntax().text_range(),
                    f.name
                );
                assert!(
                    field_edits(&root, &e, f, &state).unwrap().is_empty(),
                    "{at}: {state:?}"
                );
                if state != FieldState::Unset {
                    fields += 1;
                }
                let FieldState::Literal(lit) = &state else {
                    continue;
                };
                if matches!(lit, Literal::TypeList(t) if t.is_empty()) {
                    continue;
                }
                literals += 1;
                let edits = force_write(&root, &e, f, lit);
                let copy = apply_edits(&text, &edits).unwrap();
                let (root2, _) = Root::parse(&copy);
                let start = e.syntax().text_range().start();
                let e2 = root2
                    .syntax()
                    .descendants()
                    .filter_map(Entry::cast)
                    .find(|x| {
                        x.syntax().text_range().start() == start && x.kind_name() == e.kind_name()
                    })
                    .unwrap_or_else(|| panic!("{at}: entry gone"));
                assert_eq!(field_state(&e2, f), state, "{at}");
            }
        }
    }
    assert!(
        fields > 100 && literals > 50,
        "{fields} fields, {literals} literals"
    );
}
