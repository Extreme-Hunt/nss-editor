use nss_model::Root;
use nss_model::edit::apply_edits;
use nss_model::imports::*;

const SHELL: &str = include_str!("../../nss-syntax/tests/fixtures/user/shell.nss");

fn lines(src: &str) -> Vec<ImportLine> {
    import_lines(&Root::parse(src).0)
}

fn toggle(src: &str, idx: usize, enabled: bool) -> String {
    let (root, _) = Root::parse(src);
    let ls = import_lines(&root);
    apply_edits(src, &set_import_enabled(&root, &ls[idx], enabled)).unwrap()
}

fn starts_at(text: &str, l: &ImportLine, prefix: &str) -> bool {
    text[usize::from(l.range.start())..].starts_with(prefix)
}

#[test]
fn user_theme_imports() {
    let ls = lines(SHELL);
    assert_eq!(ls.len(), 11);
    let themes: Vec<_> = ls[..3]
        .iter()
        .map(|l| (l.path.as_str(), l.enabled))
        .collect();
    assert_eq!(
        themes,
        [
            ("themes/catppuccin-mocha-blue.nss", false),
            ("themes/catppuccin-macchiato-blue.nss", true),
            ("themes/catppuccin-latte-blue.nss", false),
        ]
    );
    assert!(
        ls[3..]
            .iter()
            .all(|l| l.enabled && l.path.starts_with("imports/"))
    );
    assert!(ls.iter().all(|l| !l.partial));
    // The range is the entry when enabled and the `//` comment token when disabled.
    assert!(starts_at(
        SHELL,
        &ls[0],
        "// import 'themes/catppuccin-mocha"
    ));
    assert!(starts_at(
        SHELL,
        &ls[1],
        "import 'themes/catppuccin-macchiato"
    ));
}

#[test]
fn toggle_switches_theme() {
    let (root, _) = Root::parse(SHELL);
    let ls = import_lines(&root);
    let mut edits = set_import_enabled(&root, &ls[1], false);
    edits.extend(set_import_enabled(&root, &ls[0], true));
    let out = apply_edits(SHELL, &edits).unwrap();
    let before: Vec<_> = SHELL.lines().collect();
    let after: Vec<_> = out.lines().collect();
    assert_eq!(before.len(), after.len());
    let changed: Vec<_> = (0..before.len())
        .filter(|&i| before[i] != after[i])
        .collect();
    assert_eq!(changed, [17, 18]);
    assert_eq!(after[17], "import 'themes/catppuccin-mocha-blue.nss'");
    assert_eq!(
        after[18],
        "// import 'themes/catppuccin-macchiato-blue.nss'"
    );
    let states: Vec<_> = lines(&out)[..3].iter().map(|l| l.enabled).collect();
    assert_eq!(states, [true, false, false]);
}

#[test]
fn toggle_keeps_crlf_and_comment_text() {
    let crlf = SHELL.replace('\n', "\r\n");
    let ls = lines(&crlf);
    assert_eq!(ls.len(), 11);
    assert_eq!(ls[0].path, "themes/catppuccin-mocha-blue.nss");
    let out = toggle(&crlf, 3, false);
    assert_eq!(out.matches('\n').count(), out.matches("\r\n").count());
    assert!(out.contains(
        "// import 'imports/theme.nss'         // Theme detection and application logic\r\n"
    ));
    assert_eq!(toggle(&out, 3, true), crlf);
    let out = toggle(&crlf, 0, true);
    assert!(out.contains("\r\nimport 'themes/catppuccin-mocha-blue.nss'\r\n"));
}

#[test]
fn commented_prose_is_not_an_import() {
    let src = "// import the theme here\n// import 'a.nss' trailing words\nimport 'b.nss'\nitem(title='x') // import 'c.nss'\n";
    let ls = lines(src);
    assert_eq!(ls.len(), 1);
    assert_eq!(ls[0].path, "b.nss");
    // A `//` inside a string is not a comment.
    assert!(lines("x = '// import a.nss'\n").is_empty());
}

#[test]
fn no_edit_when_already_right_or_shared_line() {
    let (root, _) = Root::parse(SHELL);
    let ls = import_lines(&root);
    assert!(set_import_enabled(&root, &ls[1], true).is_empty());
    assert!(set_import_enabled(&root, &ls[0], false).is_empty());
    let src = "item(title='a') import 'x.nss'\nimport 'y.nss' item(title='b')\n";
    let (root, _) = Root::parse(src);
    let found = import_lines(&root);
    assert_eq!(found.len(), 2);
    for l in found {
        assert!(set_import_enabled(&root, &l, false).is_empty());
    }
}

#[test]
fn lang_and_partial_imports() {
    let src =
        "import lang 'l.nss'\nmenu(title='m') {\n    import 'p.nss'\n    // import 'q.nss'\n}\n";
    let ls = lines(src);
    let got: Vec<_> = ls
        .iter()
        .map(|l| (l.path.as_str(), l.enabled, l.partial))
        .collect();
    assert_eq!(
        got,
        [
            ("l.nss", true, false),
            ("p.nss", true, true),
            ("q.nss", false, true)
        ]
    );
    assert!(toggle(src, 1, false).contains("    // import 'p.nss'\n"));
    assert!(toggle(src, 2, true).contains("    import 'q.nss'\n"));
}

#[test]
fn an_import_line_knows_its_file_on_or_off() {
    let ls = lines("import 'sub/../a.nss'\n// import 'b.nss'\n// import x + '.nss'\nimport ''\n");
    let dir = std::env::temp_dir();
    let targets: Vec<_> = ls
        .iter()
        .map(|l| l.target(&dir.join("shell.nss")))
        .collect();
    let want = [Some(dir.join("a.nss")), Some(dir.join("b.nss")), None, None];
    assert_eq!(targets, want);
}

#[test]
fn an_import_is_removed_with_its_line() {
    let remove = |src: &str, idx: usize| {
        let (root, _) = Root::parse(src);
        let ls = import_lines(&root);
        apply_edits(src, &remove_import(&root, &ls[idx])).unwrap()
    };
    let src = "import 'a'\r\n  // import 'b'\r\n// kept\r\nimport 'c'\r\n";
    assert_eq!(remove(src, 1), "import 'a'\r\n// kept\r\nimport 'c'\r\n");
    assert_eq!(
        remove(src, 0),
        "  // import 'b'\r\n// kept\r\nimport 'c'\r\n"
    );
    assert_eq!(remove("import 'a'\n// import 'b'", 1), "import 'a'\n");
    assert_eq!(
        remove("menu(title='m')\n{\n\t// import 'b'\n}\n", 0),
        "menu(title='m')\n{\n}\n"
    );
}

#[test]
fn only_a_comment_that_may_be_an_import_is_parsed() {
    let comments = "// a note that is none\n".repeat(50);
    let text = format!("{comments}// IMPORT 'a.nss'\n// /* why */ import 'b.nss'\n");
    let root = Root::parse(&text).0;
    let before = nss_syntax::parsed_bytes();
    let paths: Vec<String> = import_lines(&root).into_iter().map(|l| l.path).collect();
    assert_eq!(paths, ["a.nss", "b.nss"]);
    assert!(nss_syntax::parsed_bytes() - before < 50);
}
