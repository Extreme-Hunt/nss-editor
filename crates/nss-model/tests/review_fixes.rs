//! Regression tests for the final whole-branch review of plan 1.

use nss_model::edit::*;
use nss_model::edit_entries::*;
use nss_model::*;

fn first_item(src: &str) -> Item {
    let (root, _) = Root::parse(src);
    root.entries()
        .find_map(|e| match e {
            Entry::Item(i) => Some(i),
            _ => None,
        })
        .expect("an item")
}

fn menu_container(src: &str) -> Container {
    let (root, _) = Root::parse(src);
    root.entries()
        .find_map(|e| match e {
            Entry::Menu(m) => Some(Container::Menu(m)),
            _ => None,
        })
        .expect("a menu")
}

#[test]
fn set_block_valued_property_without_equals() {
    let src = "item(title='a' args{ x = 1 })";
    let edits = set_property(&first_item(src), "args", NewValue::Raw("'z'".into())).unwrap();
    let out = apply_edits(src, &edits).unwrap();
    assert_eq!(out, "item(title='a' args='z')");
    assert!(Root::parse(&out).1.is_empty());
}

#[test]
fn bare_removes_block_value_of_property() {
    let src = "item(title='a' args{ x = 1 })";
    let out = apply_edits(
        src,
        &set_property(&first_item(src), "args", NewValue::Bare).unwrap(),
    )
    .unwrap();
    assert_eq!(out, "item(title='a' args)");
}

#[test]
fn append_property_goes_after_trailing_comment() {
    let src = "item(\n\ttitle='a'\n\tcmd='b' // run\n)";
    let out = apply_edits(
        src,
        &set_property(&first_item(src), "vis", NewValue::Bare).unwrap(),
    )
    .unwrap();
    assert_eq!(out, "item(\n\ttitle='a'\n\tcmd='b' // run\n\tvis\n)");
}

#[test]
fn insert_trims_one_trailing_newline() {
    let src = "menu(title='m'){\n\titem(title='a')\n}\n";
    let want = "menu(title='m'){\n\titem(title='a')\n\titem(title='b')\n}\n";
    for tail in ["\n", "\r\n"] {
        let entry = format!("item(title='b'){tail}");
        let out =
            apply_edits(src, &insert_entry(&menu_container(src), 1, &entry).unwrap()).unwrap();
        assert_eq!(out, want, "tail {tail:?}");
    }
}

#[test]
fn move_across_files_is_an_error() {
    let a = "menu(title='m'){\n\titem(title='a')\n}\n";
    let b = "menu(title='n'){\n\titem(title='b')\n}\n";
    let (root_a, _) = Root::parse(a);
    let Some(Entry::Menu(menu_a)) = root_a.entries().next() else {
        panic!("a menu")
    };
    let item = menu_a.body().remove(0);
    // Applying either plan would mix one tree's offsets with the other file's text.
    assert_eq!(
        move_entry(&item, &menu_container(b), 0),
        Err(EditError::DifferentFiles)
    );
    assert_eq!(
        move_entry(&item, &menu_container(b), 1),
        Err(EditError::DifferentFiles)
    );
    assert_eq!(
        move_entry(&item, &Container::Root(Root::parse(b).0), 0),
        Err(EditError::DifferentFiles)
    );
}
