use nss_model::edit::apply_edits;
use nss_model::edit_entries::insert_entry;
use nss_model::locate::{container_holding, entry_at, entry_starting_at};
use nss_model::*;
use rowan::TextSize;

const FIXTURES: &[(&str, &str)] = &[
    (
        "shell",
        include_str!("../../nss-syntax/tests/fixtures/user/shell.nss"),
    ),
    (
        "develop",
        include_str!("../../nss-syntax/tests/fixtures/user/imports/develop.nss"),
    ),
    (
        "file-manage",
        include_str!("../../nss-syntax/tests/fixtures/user/imports/file-manage.nss"),
    ),
    (
        "goto",
        include_str!("../../nss-syntax/tests/fixtures/user/imports/goto.nss"),
    ),
    (
        "images",
        include_str!("../../nss-syntax/tests/fixtures/user/imports/images.nss"),
    ),
    (
        "modify",
        include_str!("../../nss-syntax/tests/fixtures/user/imports/modify.nss"),
    ),
    (
        "taskbar",
        include_str!("../../nss-syntax/tests/fixtures/user/imports/taskbar.nss"),
    ),
    (
        "terminal",
        include_str!("../../nss-syntax/tests/fixtures/user/imports/terminal.nss"),
    ),
    (
        "theme",
        include_str!("../../nss-syntax/tests/fixtures/user/imports/theme.nss"),
    ),
];

const DEVELOP: &str = include_str!("../../nss-syntax/tests/fixtures/user/imports/develop.nss");

fn all_entries(root: &Root) -> Vec<Entry> {
    root.syntax()
        .descendants()
        .filter_map(Entry::cast)
        .collect()
}

#[test]
fn entry_at_innermost() {
    let (root, _) = Root::parse(DEVELOP);
    let offset = DEVELOP.find("commit").expect("commit in develop.nss");
    let entry = entry_at(&root, TextSize::new(offset as u32)).unwrap();
    assert!(matches!(entry, Entry::Item(_)), "{}", entry.kind_name());
    assert!(entry.syntax().text().to_string().contains("commit"));
}

#[test]
fn container_holding_matches_insert_entry() {
    let mut checked = 0;
    for (name, text) in FIXTURES {
        let (root, _) = Root::parse(text);
        for entry in all_entries(&root) {
            let start = entry.syntax().text_range().start();
            let found = entry_starting_at(&root, start).unwrap();
            let Some((c, i)) = container_holding(&found) else {
                continue;
            };
            let edits = insert_entry(&c, i, "item(title='zz_new')").unwrap();
            let out = apply_edits(text, &edits).unwrap();
            let at = out
                .find("zz_new")
                .unwrap_or_else(|| panic!("{name}: no insert"));
            // The new entry sits immediately before the old one: only the old entry's own
            // comment lines and blank lines come between them.
            let old = entry.syntax().text().to_string();
            let tail = &out[at..];
            let line_end = tail.find('\n').map_or(tail.len(), |n| n + 1);
            let after = &tail[line_end..];
            let gap = after
                .find(old.trim_start())
                .unwrap_or_else(|| panic!("{name}: entry at {start:?} lost"));
            assert!(
                after[..gap]
                    .lines()
                    .all(|l| l.trim().is_empty() || l.trim_start().starts_with("//")),
                "{name}: entry at {start:?} is not right after the insert"
            );
            checked += 1;
        }
    }
    assert!(checked > 50, "only {checked} entries checked");
}

#[test]
fn starting_at_exact() {
    let text = "item(a)\nitem(b)\n";
    let (root, _) = Root::parse(text);
    assert!(entry_starting_at(&root, TextSize::new(8)).is_some());
    assert!(entry_starting_at(&root, TextSize::new(9)).is_none());
    // `entry_at` finds the item from the middle; `entry_starting_at` does not.
    assert!(entry_at(&root, TextSize::new(9)).is_some());
}
