use nss_model::*;

#[test]
fn develop_menu_children() {
    let (root, _) = Root::parse(include_str!(
        "../../nss-syntax/tests/fixtures/user/imports/develop.nss"
    ));
    let menus: Vec<Menu> = root
        .entries()
        .filter_map(|e| match e {
            Entry::Menu(m) => Some(m),
            _ => None,
        })
        .collect();
    assert_eq!(menus.len(), 1);
    assert_eq!(
        menus[0].prop("title").unwrap().value_text().as_deref(),
        Some("'&Develop'")
    );
    let sub_titles: Vec<String> = menus[0]
        .body()
        .into_iter()
        .filter_map(|e| match e {
            Entry::Menu(m) => m.prop("title").and_then(|p| p.value_text()),
            _ => None,
        })
        .collect();
    assert_eq!(sub_titles, vec!["'editors'", "'git'", "'npm'", "'Uv'"]);
}

#[test]
fn alias_and_bare() {
    let (root, _) = Root::parse("item(text='a' separator admin cmd-prompt='/K x')");
    let Entry::Item(i) = root.entries().next().unwrap() else {
        panic!()
    };
    assert_eq!(i.prop("title").unwrap().name_text(), "text");
    assert!(matches!(i.prop("admin").unwrap().value(), PropValue::Bare));
    assert_eq!(i.prop("cmd-line").unwrap().canonical(), "cmd-line");
    assert_eq!(aliases::canonical_prop("Text"), "title");
    assert_eq!(aliases::canonical_prop("Admin"), "admin");
}

#[test]
fn last_duplicate_wins_and_groups() {
    let (root, _) = Root::parse("item(title='a' title='b'){ cmd='x' args='y', cmd='z' }");
    let Entry::Item(i) = root.entries().next().unwrap() else {
        panic!()
    };
    assert_eq!(i.prop("title").unwrap().value_text().unwrap(), "'b'");
    let groups = i.command_groups();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].len(), 2);
    assert_eq!(groups[1][0].canonical(), "cmd");
}

#[test]
fn flatten_theme_mixed_forms() {
    let (root, _) =
        Root::parse("theme{ background{ color=#111 } background.opacity=65 } theme.font.size=15");
    let paths: Vec<String> = flatten(&root, "theme")
        .iter()
        .map(|f| f.path.join("."))
        .collect();
    assert_eq!(
        paths,
        vec!["background.color", "background.opacity", "font.size"]
    );
}

#[test]
fn image_decl_names() {
    let (root, _) =
        Root::parse("@move_to, move_here='<svg/>' @\"Copy as path\"=icon.copy @'Выбрать все'=1");
    let names: Vec<Vec<String>> = root
        .entries()
        .filter_map(|e| match e {
            Entry::ImageDecl(d) => Some(d.names()),
            _ => None,
        })
        .collect();
    assert_eq!(
        names,
        vec![
            vec!["move_to".to_string(), "move_here".into()],
            vec!["copy_as_path".into()],
            vec!["выбрать_все".into()]
        ]
    );
}

#[test]
fn import_kinds() {
    let (root, _) =
        Root::parse("import 'imports/a.nss'\ntheme{ import 'b.nss' }\nimport lang 'en.nss'");
    let imports: Vec<Import> = root
        .syntax()
        .descendants()
        .filter_map(Import::cast)
        .collect();
    assert_eq!(
        imports
            .iter()
            .map(|i| (i.path_literal().unwrap(), i.is_partial(), i.is_lang()))
            .collect::<Vec<_>>(),
        vec![
            ("imports/a.nss".into(), false, false),
            ("b.nss".into(), true, false),
            ("en.nss".into(), false, true)
        ]
    );
}

#[test]
fn var_decl_and_import_non_literal() {
    let (root, _) = Root::parse("$x = 1\nimport path.x");
    let mut es = root.entries();
    let Some(Entry::VarDecl(v)) = es.next() else {
        panic!()
    };
    assert_eq!(v.name(), "x");
    assert!(v.value().is_some());
    let Some(Entry::Import(i)) = es.next() else {
        panic!()
    };
    assert_eq!(i.path_literal(), None);
}

#[test]
fn quoted_image_names_are_written_as_ids() {
    // As Shell makes an id of a title: `icon.cut_copy` is the icon of `Cut/Copy`.
    for (quoted, id) in [
        ("cut/copy", "cut_copy"),
        ("Copy as  path...", "copy_as_path"),
        ("&Send to\\tCtrl+S", "send_to"),
        ("a_b", "a_b"),
    ] {
        let (root, errors) = Root::parse(&format!("@\"{quoted}\" = 1"));
        assert_eq!(errors, []);
        let Some(Entry::ImageDecl(d)) = root.entries().next() else {
            panic!()
        };
        assert_eq!(d.names(), [id]);
    }
    // A name without quotes is looked up as it is.
    let (root, _) = Root::parse("@A__b_ = 1");
    let Some(Entry::ImageDecl(d)) = root.entries().next() else {
        panic!()
    };
    assert_eq!(d.names(), ["a__b_"]);
}

#[test]
fn entry_props_and_kind_name() {
    let src = "item(title='a')\nmenu(title='m'){}\nseparator\nmodify(find='x')\nremove(find='y')\nx=1\n$v=2\n@a='<svg/>'\nimport 'p.nss'\nsection{}\n";
    let (root, _) = Root::parse(src);
    let entries: Vec<Entry> = root.entries().collect();
    let names: Vec<&str> = entries.iter().map(Entry::kind_name).collect();
    assert_eq!(
        names,
        [
            "item",
            "menu",
            "separator",
            "modify",
            "remove",
            "assign",
            "variable",
            "image",
            "import",
            "section"
        ]
    );
    assert_eq!(entries[0].prop("text").unwrap().canonical(), "title");
    assert_eq!(entries[0].props().len(), 1);
    assert!(entries[5].props().is_empty());
    assert!(entries[5].prop("title").is_none());
    let (bad, _) = Root::parse(")");
    assert!(bad.entries().any(|e| e.kind_name() == "error"));
}

fn kind_at(root: &Root, text: &str, offset: usize) -> Option<&'static str> {
    assert!(offset <= text.len());
    entry_at(root, rowan::TextSize::from(offset as u32)).map(|e| e.kind_name())
}

#[test]
fn entry_at_finds_deepest() {
    let text = "menu(title='m'){\n  item(title='i')\n}\n";
    let (root, _) = Root::parse(text);
    let at_i = text.find("'i'").unwrap() + 1;
    assert_eq!(kind_at(&root, text, at_i), Some("item"));
    assert_eq!(kind_at(&root, text, 0), Some("menu"));
    let after_item = text.find(")\n}").unwrap() + 1;
    assert_eq!(kind_at(&root, text, after_item), Some("item"));
    let last_nl = text.len() - 1;
    assert_eq!(kind_at(&root, text, last_nl), Some("menu"));
    assert_eq!(kind_at(&root, text, text.len()), None);
}

#[test]
fn entry_at_prefers_sibling_starting_at_offset() {
    let text = "item(a)item(b)";
    let (root, _) = Root::parse(text);
    let entry = entry_at(&root, rowan::TextSize::from(7)).unwrap();
    assert_eq!(entry.syntax().text_range().start(), 7.into());
}
