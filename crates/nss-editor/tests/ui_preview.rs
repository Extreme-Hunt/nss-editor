//! The live menu preview: scenario switching, hover submenus, click-to-select, the last-good
//! preview while a file has parse errors, and rebuilding only on change.

mod common;

use std::time::Duration;

use common::*;
use eframe::egui;
use egui_kittest::kittest::Queryable;
use nss_editor::app::{Selection, Tab};
use nss_model::locate::entry_at;
use nss_model::outline::OutlineNode;
use rowan::TextSize;

fn find<'a>(nodes: &'a [OutlineNode], label: &str) -> Option<&'a OutlineNode> {
    nodes.iter().find_map(|n| {
        if n.label == label {
            Some(n)
        } else {
            find(&n.children, label)
        }
    })
}

fn in_preview(harness: &mut H, label: &str) -> bool {
    region(harness, "Menu preview")
        .query_by_label(label)
        .is_some()
}

/// Scrolls a preview row into view.
fn reveal(harness: &mut H, label: &str) {
    region(harness, "Menu preview")
        .get_by_label(label)
        .scroll_to_me();
    harness.run();
}

#[test]
fn preview_shows_user_menu() {
    let (_td, mut harness) = fixture();
    harness.state_mut().set_scenario("File");
    harness.run();
    for label in ["Develop", "Terminal", "More options"] {
        assert!(in_preview(&mut harness, label), "missing {label}");
    }
}

#[test]
fn hover_opens_submenu() {
    let (_td, mut harness) = fixture();
    harness.state_mut().set_show_delay(Duration::ZERO);
    harness.state_mut().set_scenario("File");
    harness.run();
    assert!(!in_preview(&mut harness, "git"));
    reveal(&mut harness, "Develop");
    region(&mut harness, "Menu preview")
        .get_by_label("Develop")
        .hover();
    harness.step();
    assert!(in_preview(&mut harness, "git"));
}

#[test]
fn click_selects_source() {
    let (td, mut harness) = fixture();
    harness.state_mut().set_scenario("File");
    harness.run();
    reveal(&mut harness, "Develop");
    region(&mut harness, "Menu preview")
        .get_by_label("Develop")
        .click();
    harness.run();

    let sel = harness.state().selection().unwrap().clone();
    assert!(sel.file.ends_with("develop.nss"), "{}", sel.file.display());
    let text = active_text(&harness);
    let start = text
        .find("menu(mode=\"multiple\" title='&Develop'")
        .unwrap();
    // The caret moves there; the editor does not take keyboard focus (Del deletes the entry).
    let cursor = harness.state().caret_byte().unwrap();
    assert_eq!(cursor, start);
    assert!(!harness.ctx.egui_wants_keyboard_input());
    let root = harness
        .state_mut()
        .workspace_mut()
        .unwrap()
        .parsed(&develop(&td))
        .unwrap();
    let entry = entry_at(&root, TextSize::new(cursor as u32)).unwrap();
    assert_eq!(entry.syntax().text_range(), sel.range);
}

#[test]
fn selection_opens_preview_chain() {
    let (_td, mut harness) = fixture();
    harness.state_mut().set_scenario("File");
    harness.run();
    assert!(!in_preview(&mut harness, "tig"));
    let git = find(&harness.state().workspace().unwrap().outline().menus, "git")
        .unwrap()
        .clone();
    harness.state_mut().select(Selection {
        file: git.file.clone(),
        range: git.range,
    });
    harness.run();

    let app = harness.state();
    let preview = app.preview();
    let tree = preview.tree.as_ref().unwrap();
    let last = preview.open.last().expect("a submenu is open");
    let mut nodes = &tree.root;
    let mut node = None;
    for &i in &last.0 {
        node = nodes.get(i);
        nodes = &node.unwrap().children;
    }
    assert_eq!(node.unwrap().title, "git");
    assert!(in_preview(&mut harness, "tig"));
}

#[test]
fn scenario_switch_rebuilds() {
    let (_td, mut harness) = fixture();
    harness.state_mut().set_scenario("File");
    harness.run();
    assert!(in_preview(&mut harness, "Develop"));
    harness.state_mut().set_scenario("Taskbar");
    harness.run();
    assert!(!in_preview(&mut harness, "Develop"));
}

#[test]
fn parse_error_keeps_last_good_preview() {
    let (td, mut harness) = fixture();
    harness.state_mut().set_scenario("File");
    harness.run();
    open_develop(&mut harness);
    let len = active_text(&harness).len();
    harness.state_mut().set_cursor_byte(len);
    harness.run();
    type_in_editor(&mut harness, "item(");
    assert!(active_text(&harness).ends_with("item("));
    std::thread::sleep(Duration::from_millis(200));
    harness.run();

    let ws = harness.state().workspace().unwrap();
    assert_eq!(ws.stale_files(), vec![develop(&td)]);
    // The preview evaluates the last error-free text, not the broken one.
    let preview = ws.preview_project();
    assert_eq!(preview.file(&develop(&td)).unwrap().text, disk(&td));
    assert!(ws.refreshed_text(&develop(&td)).unwrap().ends_with("item("));
    assert!(in_preview(&mut harness, "Develop"));
    let notes = &harness.state().preview().notes;
    assert!(
        notes.iter().any(|n| n.contains("last good version")),
        "{notes:?}"
    );
}

#[test]
fn preview_rebuilds_only_on_change() {
    let (_td, mut harness) = fixture();
    harness.state_mut().set_scenario("File");
    harness.run();
    let built_for = harness.state().preview().built_for;
    let rebuilds = harness.state().preview().rebuild_count();
    for _ in 0..10 {
        harness.step();
    }
    assert_eq!(harness.state().preview().built_for, built_for);
    assert_eq!(harness.state().preview().rebuild_count(), rebuilds);
}

#[test]
fn typing_does_not_read_the_icons_again() {
    let (_td, mut harness) = fixture();
    harness.state_mut().set_scenario("File");
    harness.run();
    // The preview reads the icons as it is drawn.
    open_tab(&mut harness, Tab::Preview);
    open_develop(&mut harness);
    type_in_editor(&mut harness, " ");
    settle(&mut harness);
    open_tab(&mut harness, Tab::Preview);
    let tries = harness.state().icon_raster_attempts();
    let builds = harness.state().preview().rebuild_count();
    assert!(tries > 0);
    type_in_editor(&mut harness, " ");
    settle(&mut harness);
    open_tab(&mut harness, Tab::Preview);
    assert!(harness.state().preview().rebuild_count() > builds);
    assert_eq!(harness.state().icon_raster_attempts(), tries);
}

fn select_entry(harness: &mut H, label: &str) -> OutlineNode {
    let node = find(&harness.state().workspace().unwrap().outline().menus, label)
        .unwrap_or_else(|| panic!("no outline node {label}"))
        .clone();
    harness.state_mut().select(Selection {
        file: node.file.clone(),
        range: node.range,
    });
    harness.run();
    node
}

#[test]
fn hidden_items_are_marked_in_columns_with_reason() {
    let (_td, mut harness) = fixture();
    // `open file location` is `type='file'`, so a folder scenario leaves it out.
    harness.state_mut().set_scenario("Folder");
    harness.run();
    open_in_tree(&mut harness, "file-manage.nss");
    let node = select_entry(&mut harness, "open file location");

    let reason = harness
        .state()
        .preview()
        .hidden_reason(&node.file, node.range)
        .expect("the entry is hidden")
        .to_string();
    assert!(reason.contains("type"), "{reason}");
    // A shown entry is not greyed.
    let shown = find(
        &harness.state().workspace().unwrap().outline().menus,
        "Attributes",
    )
    .unwrap()
    .clone();
    assert_eq!(
        harness
            .state()
            .preview()
            .hidden_reason(&shown.file, shown.range),
        None
    );

    // The row's tooltip shows the reason (the inspector shows it too, hence the count).
    let count = |h: &H| h.query_all_by_label_contains(&reason).count();
    let before = count(&harness);
    region(&mut harness, "Columns")
        .get_by_label("open file location, only sometimes, not shown here")
        .hover();
    harness.run();
    assert!(count(&harness) > before, "no tooltip with {reason}");
}

#[test]
fn inspector_explains_where() {
    let (_td, mut harness) = fixture();
    harness.state_mut().set_scenario("File");
    harness.run();
    open_in_tree(&mut harness, "file-manage.nss");
    select_entry(&mut harness, "File manage");
    let inspector = harness.get_by_label("Inspector");
    assert!(inspector.query_by_label_contains("Shown").is_some());
    assert!(inspector.query_by_label_contains("where: ✓").is_some());
}

#[test]
fn inspector_explains_only_from_the_live_text() {
    // Two entries of the same length: once the first line is gone, `b` has `aa`'s old range.
    let (td, mut harness) = project(&[(
        "shell.nss",
        b"item(title='aa' where=true)\nitem(title='b' where=false)\n",
    )]);
    let f = td.path().join("shell.nss");
    region(&mut harness, "Columns")
        .get_by_label("b, only sometimes, not shown here")
        .click();
    harness.run();
    let explains = |h: &H, what: &str| {
        h.get_by_label("Inspector")
            .query_by_label_contains(what)
            .is_some()
    };
    assert!(explains(&harness, "Hidden"));
    harness
        .state_mut()
        .edit_file(&f, nss_editor::document::EditKind::Other, |_| {
            vec![nss_model::edit::TextEdit {
                range: rowan::TextRange::new(TextSize::new(0), TextSize::new(28)),
                insert: String::new(),
            }]
        })
        .unwrap();
    harness.step();
    // No refresh yet: the preview's offsets are the old text's, so nothing is explained (not
    // `aa`, whose old range `b` now has).
    assert!(harness.state().workspace().unwrap().refresh_pending());
    assert!(!explains(&harness, "Shown"));
    assert!(!explains(&harness, "Hidden"));
    std::thread::sleep(Duration::from_millis(200));
    harness.run();
    assert!(explains(&harness, "Hidden"));
}

#[test]
fn explain_unknown_fn() {
    let (_td, mut harness) = project(&[(
        "shell.nss",
        b"menu(title='m'){\n item(title='Odd' where=nope.fn())\n}\n",
    )]);
    harness.state_mut().set_scenario("File");
    harness.run();
    open_in_tree(&mut harness, "shell.nss");
    select_entry(&mut harness, "Odd");
    let inspector = harness.get_by_label("Inspector");
    assert!(
        inspector
            .query_by_label_contains("where: can't evaluate")
            .is_some()
    );
}

fn rule_project(shell: &str) -> (tempfile::TempDir, H) {
    let (td, mut harness) = project(&[("shell.nss", shell.as_bytes())]);
    harness.state_mut().set_scenario("File");
    harness.run();
    open_in_tree(&mut harness, "shell.nss");
    (td, harness)
}

fn rule_node(harness: &H) -> OutlineNode {
    harness.state().workspace().unwrap().outline().rules[0].clone()
}

fn select_node(harness: &mut H, node: &OutlineNode) {
    harness.state_mut().select(Selection {
        file: node.file.clone(),
        range: node.range,
    });
    harness.run();
}

fn inspector_has(harness: &H, text: &str) -> bool {
    harness
        .get_by_label("Inspector")
        .query_by_label_contains(text)
        .is_some()
}

#[test]
fn inspector_explains_applied_rule() {
    let (_td, mut harness) = rule_project(
        "remove(find='cut')
",
    );
    let rule = rule_node(&harness);
    select_node(&mut harness, &rule);
    assert!(inspector_has(&harness, "Applied to"));
    assert!(inspector_has(&harness, "find: matched"));
}

#[test]
fn inspector_explains_skipped_rule() {
    let (_td, mut harness) = rule_project(
        "remove(type='dir' find='cut')
",
    );
    let rule = rule_node(&harness);
    select_node(&mut harness, &rule);
    assert!(inspector_has(&harness, "Does not apply"));
    assert!(inspector_has(&harness, "type doesn't match"));
}

#[test]
fn inspector_explains_rule_where() {
    let (_td, mut harness) = rule_project(
        "modify(where=this.title=='copy' title='Kopie')
",
    );
    let rule = rule_node(&harness);
    select_node(&mut harness, &rule);
    assert!(inspector_has(&harness, "Applied to"));
    assert!(inspector_has(&harness, "where: ✓ for 1"));
}

#[test]
fn inspector_says_when_it_has_nothing() {
    let (_td, mut harness) = fixture();
    harness.state_mut().set_scenario("File");
    harness.run();
    // A variable: the theme section that used to be checked here now shows its form.
    let var = harness.state().workspace().unwrap().outline().variables[0].clone();
    select_node(&mut harness, &var);
    assert!(inspector_has(&harness, "No preview information"));
}

#[test]
fn inspector_explains_entry_inside_hidden_menu() {
    let (_td, mut harness) = rule_project(
        "menu(type='dir' title='Hid'){ item(title='Kid') }
",
    );
    let kid = find(&harness.state().workspace().unwrap().outline().menus, "Kid")
        .unwrap()
        .clone();
    select_node(&mut harness, &kid);
    assert!(inspector_has(&harness, "inside hidden menu 'Hid'"));
}

/// A scenarios file that failed to load is moved to `scenarios.toml.bad` before a save.
#[test]
fn save_scenario_never_overwrites_a_broken_file() {
    let td = tempfile::tempdir().unwrap();
    copy_dir(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user"),
        td.path(),
    );
    let dir = td.path().join(".nss-editor");
    std::fs::create_dir_all(&dir).unwrap();
    let broken = "[[scenario]\nname = ";
    std::fs::write(dir.join("scenarios.toml"), broken).unwrap();
    let mut harness = harness(td.path());
    let notes = &harness.state().preview().notes;
    assert!(
        notes.iter().any(|n| n.starts_with("scenarios:")),
        "{notes:?}"
    );

    edit_scenario(&mut harness);
    harness
        .get_by_label("Scenario bar")
        .get_by_label("Save scenario as…")
        .scroll_to_me();
    harness.run();
    harness
        .get_by_label("Scenario bar")
        .get_by_label("Save scenario as…")
        .click();
    harness.run();
    harness
        .get_by_label("Scenario bar")
        .get_by_label("Save")
        .click();
    harness.run();

    assert_eq!(
        std::fs::read_to_string(dir.join("scenarios.toml.bad")).unwrap(),
        broken
    );
    let (list, error) = nss_eval::load_scenarios(td.path());
    assert_eq!(error, None);
    assert!(list.iter().any(|s| s.name == "File"));
}

#[test]
fn harness_builds_have_no_wall_clock_budget() {
    // Each `where` runs to its own cap; 60 of them outlast the real 250 ms build budget, so a
    // build with that budget would mark the late items "preview time budget".
    let shell: String = (0..60)
        .map(|i| format!("item(title='i{i}' where=for(n=0, 1, n+=1))\n"))
        .collect();
    let (_td, harness) = project(&[("shell.nss", shell.as_bytes())]);
    let tree = harness.state().preview().tree.as_ref().expect("a tree");
    let reasons: Vec<&String> = tree
        .root
        .iter()
        .flat_map(|n| &n.undetermined)
        .filter(|r| r.contains("preview time budget"))
        .collect();
    assert!(reasons.is_empty(), "{reasons:?}");
    assert_eq!(tree.root.iter().filter(|n| n.source.is_some()).count(), 60);
}

#[test]
fn rebuild_keeps_hover_opened_chain() {
    let (_td, mut harness) = fixture();
    harness.state_mut().set_show_delay(Duration::ZERO);
    harness.state_mut().set_scenario("File");
    harness.run();
    let git = find(&harness.state().workspace().unwrap().outline().menus, "git")
        .unwrap()
        .clone();
    harness.state_mut().select(Selection {
        file: git.file.clone(),
        range: git.range,
    });
    harness.run();
    assert!(in_preview(&mut harness, "tig"));
    // Hover a sibling submenu of the selection's: it opens in place of the selection's.
    reveal(&mut harness, "npm");
    region(&mut harness, "Menu preview")
        .get_by_label("npm")
        .hover();
    harness.step();
    assert!(!in_preview(&mut harness, "tig"), "git's panel was replaced");
    // The pointer leaves the preview, so a rebuild cannot re-open the chain by hovering.
    harness.hover_at(egui::pos2(2.0, 2.0));
    harness.step();
    let open = harness.state().preview().open.clone();
    let rebuilds = harness.state().preview().rebuild_count();
    harness
        .state_mut()
        .set_system(Box::new(nss_eval::FakeSystem::new()));
    harness.run();
    assert!(harness.state().preview().rebuild_count() > rebuilds);
    assert_eq!(harness.state().preview().open, open);
}

/// Unfolds the scenario bar's settings.
fn edit_scenario(harness: &mut H) {
    open_tab(harness, Tab::Preview);
    harness.get_by_label("Edit scenario").click();
    harness.run();
}

/// Folding the settings right after typing a path keeps what was typed.
#[test]
fn folding_the_scenario_keeps_a_typed_path() {
    let (_td, mut harness) = fixture();
    harness.state_mut().set_scenario("File");
    harness.run();
    edit_scenario(&mut harness);
    harness.get_by_label("Path").click();
    harness.run();
    harness.get_by_label("Path").type_text("abcde");
    harness.step();
    edit_scenario(&mut harness);
    assert!(harness.query_by_label("Path").is_none());
    assert!(harness.state().preview().scenario().paths[0].contains("abcde"));
}

/// Several notes of one build fold into a line; clicking it lists them.
#[test]
fn build_notes_fold_into_one_line() {
    let (_td, mut harness) = fixture();
    harness.state_mut().set_scenario("Taskbar");
    harness.run();
    let notes = harness.state().preview().notes.clone();
    assert!(notes.len() > 1, "{notes:?}");
    open_tab(&mut harness, Tab::Preview);
    assert!(harness.query_by_label(&notes[0]).is_none());
    harness
        .get_by_label(&format!("{} notes about this menu", notes.len()))
        .click();
    harness.run();
    // They sit under the menu, not over it.
    let menu = region(&mut harness, "Menu preview")
        .get_by_label("Terminal")
        .rect();
    let first = harness.get_by_label(&notes[0]).rect();
    assert!(first.min.y > menu.max.y + 100.0, "{first:?} {menu:?}");
}

#[test]
fn path_field_rebuilds_once_after_typing() {
    let (_td, mut harness) = fixture();
    harness.state_mut().set_scenario("File");
    harness.run();
    let rebuilds = harness.state().preview().rebuild_count();
    edit_scenario(&mut harness);
    harness.get_by_label("Path").click();
    harness.run();
    harness.get_by_label("Path").type_text("abcde");
    harness.step();
    std::thread::sleep(Duration::from_millis(200));
    harness.run();
    assert_eq!(harness.state().preview().rebuild_count(), rebuilds + 1);
    assert!(harness.state().preview().scenario().paths[0].contains("abcde"));
}

#[test]
fn stale_file_rows_do_not_select() {
    let (td, mut harness) = fixture();
    harness.state_mut().set_scenario("File");
    harness.run();
    open_develop(&mut harness);
    let len = active_text(&harness).len();
    harness.state_mut().set_cursor_byte(len);
    harness.run();
    type_in_editor(&mut harness, "item(");
    std::thread::sleep(Duration::from_millis(200));
    harness.run();
    assert_eq!(
        harness.state().workspace().unwrap().stale_files(),
        vec![develop(&td)]
    );
    let before = harness.state().selection().cloned();
    reveal(&mut harness, "Develop");
    region(&mut harness, "Menu preview")
        .get_by_label("Develop")
        .click();
    harness.run();
    assert_eq!(harness.state().selection().cloned(), before);
    let status = status_text(&harness);
    assert!(
        status.contains("develop.nss has errors; the menu shows its last good version"),
        "{status}"
    );
}

/// Ticking Shift on the taskbar shows the config's Shift-only entries.
#[test]
fn shift_shows_shift_only_entries() {
    let (_td, mut harness) = fixture();
    harness.state_mut().set_scenario("Taskbar");
    harness.run();
    assert!(!in_preview(&mut harness, "Exit Explorer"));
    harness.get_by_label("Shift").click();
    harness.run();
    assert!(in_preview(&mut harness, "Exit Explorer"));
}

/// "Copy as path" sits in the config's "File manage" menu; open it and look.
fn copy_as_path_shown(harness: &mut H) -> bool {
    reveal(harness, "File manage");
    region(harness, "Menu preview")
        .get_by_label("File manage")
        .hover();
    harness.run();
    in_preview(harness, "Copy as path")
}

/// The Windows selector picks the build; Windows 10 hides "Copy as path" until Shift.
#[test]
fn windows_selector_decides_copy_as_path() {
    let (_td, mut harness) = fixture();
    harness.state_mut().set_show_delay(Duration::ZERO);
    harness.state_mut().set_scenario("File");
    harness.run();
    assert!(copy_as_path_shown(&mut harness), "Windows 11");

    edit_scenario(&mut harness);
    harness.get_by_label("Windows").click();
    harness.run();
    harness.get_by_label("Windows 10").click();
    harness.run();
    assert!(!copy_as_path_shown(&mut harness), "Windows 10, no Shift");

    harness.get_by_label("Shift").click();
    harness.run();
    assert!(copy_as_path_shown(&mut harness), "Windows 10, Shift");
}
