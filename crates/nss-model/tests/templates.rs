use nss_model::Root;
use nss_model::edit::apply_edits;
use nss_model::edit_entries::{Container, insert_entry};
use nss_model::templates::*;
use rowan::TextSize;

const ALL: [NewEntry; 7] = [
    NewEntry::Item,
    NewEntry::Menu,
    NewEntry::Separator,
    NewEntry::Modify,
    NewEntry::Remove,
    NewEntry::Variable,
    NewEntry::Image,
];

fn fixture_files() -> Vec<(String, String)> {
    let base =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user");
    let mut out = vec![];
    let mut stack = vec![base];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "nss") {
                let text = std::fs::read_to_string(&p).unwrap();
                out.push((p.display().to_string(), text));
            }
        }
    }
    out
}

#[test]
fn templates_parse_alone() {
    let files = fixture_files();
    assert!(files.len() >= 10);
    for (name, src) in files {
        let (root, errs_before) = Root::parse(&src);
        for kind in ALL {
            let t = entry_template(kind, &root);
            let (parsed, errs) = Root::parse(&t);
            assert!(errs.is_empty(), "{t:?}: {errs:?}");
            let es: Vec<_> = parsed.entries().collect();
            assert_eq!(es.len(), 1, "{t:?}");
            assert_ne!(es[0].kind_name(), "error", "{t:?}");
            // At the end of the root and after every top-level entry.
            let ats = std::iter::once(None).chain(
                root.entries()
                    .map(|e| Some(e.syntax().text_range().start())),
            );
            for at in ats {
                let (c, i) = insertion_point(&root, at, kind);
                let edits = insert_entry(&c, i, &t)
                    .unwrap_or_else(|e| panic!("{name} {kind:?} {at:?}: {e:?}"));
                let out = apply_edits(&src, &edits).unwrap();
                assert_eq!(
                    Root::parse(&out).1.len(),
                    errs_before.len(),
                    "{name} {kind:?}"
                );
            }
        }
    }
}

#[test]
fn template_text() {
    let (root, _) = Root::parse("");
    let t = |k| entry_template(k, &root);
    assert_eq!(t(NewEntry::Item), "item(title='New entry')");
    assert_eq!(t(NewEntry::Menu), "menu(title='New menu') {}");
    assert_eq!(t(NewEntry::Separator), "separator");
    assert_eq!(t(NewEntry::Modify), "modify(find='' vis=normal)");
    assert_eq!(t(NewEntry::Remove), "remove(find='')");
    assert_eq!(t(NewEntry::Variable), "$new_var = ''");
    assert_eq!(t(NewEntry::Image), "@new_image = \\uE115");
    let (root, _) = Root::parse("item(title=\"a\")\nitem(title=\"b\")\n");
    assert_eq!(
        entry_template(NewEntry::Item, &root),
        "item(title=\"New entry\")"
    );
    assert_eq!(entry_template(NewEntry::Variable, &root), "$new_var = \"\"");
}

#[test]
fn unique_names() {
    let (root, _) = Root::parse("$New_Var = 1\n$new_var2 = 2\n@NEW_IMAGE = \\uE115\n");
    assert_eq!(entry_template(NewEntry::Variable, &root), "$new_var3 = ''");
    assert_eq!(
        entry_template(NewEntry::Image, &root),
        "@new_image2 = \\uE115"
    );
}

const SRC: &str = "menu(title='a') {\n    item(title='i')\n    menu(title='n') {\n        item(title='deep')\n    }\n}\nitem(title='z')\n";

fn at(needle: &str) -> Option<TextSize> {
    Some(TextSize::from(SRC.find(needle).unwrap() as u32))
}

fn describe(c: &Container, i: usize) -> (&'static str, usize) {
    match c {
        Container::Root(_) => ("root", i),
        Container::Menu(_) => ("menu", i),
        Container::Section(_) => ("section", i),
    }
}

#[test]
fn insertion_rules() {
    let (root, _) = Root::parse(SRC);
    let point = |needle, kind| {
        let (c, i) = insertion_point(&root, at(needle), kind);
        describe(&c, i)
    };
    // A selected menu takes the new entry at the end of its body.
    assert_eq!(point("menu(title='a')", NewEntry::Item), ("menu", 2));
    assert_eq!(point("menu(title='n')", NewEntry::Item), ("menu", 1));
    // After an item inside a menu: right after it in that menu.
    let (c, i) = insertion_point(&root, at("item(title='i')"), NewEntry::Separator);
    assert_eq!(describe(&c, i), ("menu", 1));
    let Container::Menu(m) = &c else { panic!() };
    assert_eq!(m.body().len(), 2);
    // An image goes to the root, after the top-level ancestor.
    assert_eq!(point("item(title='deep')", NewEntry::Image), ("root", 1));
    assert_eq!(point("menu(title='a')", NewEntry::Image), ("root", 1));
    // A root-level item: right after it.
    assert_eq!(point("item(title='z')", NewEntry::Menu), ("root", 2));
    // No selection: end of the root.
    for kind in [NewEntry::Item, NewEntry::Image] {
        let (c, i) = insertion_point(&root, None, kind);
        assert_eq!(describe(&c, i), ("root", 2));
    }
    // The slot works with insert_entry.
    let (c, i) = insertion_point(&root, at("item(title='deep')"), NewEntry::Image);
    let edits = insert_entry(&c, i, &entry_template(NewEntry::Image, &root)).unwrap();
    let out = apply_edits(SRC, &edits).unwrap();
    assert!(
        out.contains("}\n@new_image = \\uE115\nitem(title='z')"),
        "{out}"
    );
}
