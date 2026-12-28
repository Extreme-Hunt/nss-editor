//! The live menu preview: scenario switching, hover submenus, click-to-select, the last-good
//! preview while a file has parse errors, and rebuilding only on change.

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{self, Color32, Key, Rect, Stroke, vec2};
use egui_kittest::Node;
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Selection, Tab};
use nss_editor::document::EditKind;
use nss_eval::{BackOf, DriveKind, Scenario, Target};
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

/// Why the menu as it was built leaves the entry out; `None` when it is there.
fn hidden_reason(h: &H, file: &Path, range: rowan::TextRange) -> Option<String> {
    let source = nss_preview::SourceRef {
        file: file.to_path_buf(),
        range,
    };
    let tree = h.state().preview().tree.as_ref().unwrap();
    let said = nss_preview::explain(tree, &source).expect("it is in the project");
    (!said.shown).then(|| said.reasons.join("; "))
}

#[test]
fn hidden_items_are_marked_in_columns_with_reason() {
    let (_td, mut harness) = fixture();
    // `open file location` is `type='file'`, so a folder scenario leaves it out.
    harness.state_mut().set_scenario("Folder");
    harness.run();
    open_in_tree(&mut harness, "file-manage.nss");
    let node = select_entry(&mut harness, "open file location");

    let reason = hidden_reason(&harness, &node.file, node.range).expect("the entry is hidden");
    assert_eq!(reason, "it only shows on files");
    // A shown entry is not greyed.
    let shown = find(
        &harness.state().workspace().unwrap().outline().menus,
        "Attributes",
    )
    .unwrap()
    .clone();
    assert_eq!(hidden_reason(&harness, &shown.file, shown.range), None);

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
    let inspector = harness.get_by_label("Details panel");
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
        h.get_by_label("Details panel")
            .query_by_label_contains(what)
            .is_some()
    };
    assert!(explains(&harness, "Hidden"));
    hold_refresh(&mut harness);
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
    resume_refresh(&mut harness);
    settle(&mut harness);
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
    let inspector = harness.get_by_label("Details panel");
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
        .get_by_label("Details panel")
        .query_by_label_contains(text)
        .is_some()
}

/// What the line `text` says of how the rule found its entries.
fn found_by(harness: &H, text: &str) -> String {
    let line = harness
        .get_by_label("Details panel")
        .get_by_label_contains(text);
    line.accesskit_node().description().unwrap_or_default()
}

#[test]
fn inspector_explains_applied_rule() {
    let (_td, mut harness) = rule_project(
        "remove(find='cut')
",
    );
    let rule = rule_node(&harness);
    select_node(&mut harness, &rule);
    assert!(inspector_has(&harness, "Changes now: Cut"));
    assert!(found_by(&harness, "Changes now").contains("find: matched"));
}

#[test]
fn inspector_explains_skipped_rule() {
    let (_td, mut harness) = rule_project(
        "remove(type='dir' find='cut')
",
    );
    let rule = rule_node(&harness);
    select_node(&mut harness, &rule);
    assert!(inspector_has(&harness, "Only applies on folders"));
}

#[test]
fn inspector_explains_rule_where() {
    let (_td, mut harness) = rule_project(
        "modify(where=this.title=='copy' title='Kopie')
",
    );
    let rule = rule_node(&harness);
    select_node(&mut harness, &rule);
    assert!(inspector_has(&harness, "Changes now: Copy"));
    assert!(found_by(&harness, "Changes now").contains("where: ✓ for 1"));
}

/// Of an entry in a file that Shell doesn't read.
#[test]
fn inspector_says_when_it_has_nothing() {
    let (td, mut harness) = project(&[
        ("shell.nss", b"item(title='a')\n"),
        ("loose.nss", b"item(title='b')\n"),
    ]);
    open_tab(&mut harness, Tab::Text);
    harness.state_mut().select(nss_editor::app::Selection {
        file: td.path().join("loose.nss"),
        range: rowan::TextRange::new(0.into(), 15.into()),
    });
    settle(&mut harness);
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
    assert!(inspector_has(
        &harness,
        "the submenu 'Hid' only shows on folders"
    ));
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
        notes.iter().any(|n| n.starts_with("saved situations:")),
        "{notes:?}"
    );

    edit_scenario(&mut harness);
    for name in ["Save as…", "Save"] {
        harness.get_by_label(name).click();
        harness.run();
    }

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

/// Opens the page with every setting of the situation, or closes it again.
fn edit_scenario(harness: &mut H) {
    harness
        .get_by_label("Top bar")
        .get_by_label_contains("Right-click on")
        .click();
    harness.run();
}

/// Closing the page right after typing a path keeps what was typed.
#[test]
fn closing_the_situation_keeps_a_typed_path() {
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
    press(&mut harness, "Shift held");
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
    edit_scenario(&mut harness);
    assert!(!copy_as_path_shown(&mut harness), "Windows 10, no Shift");

    press(&mut harness, "Shift held");
    harness.run();
    assert!(copy_as_path_shown(&mut harness), "Windows 10, Shift");
}

const PLACES: [&str; 5] = ["File", "Folder", "Drive", "Desktop", "Taskbar"];

/// `text` as the project's `shell.nss`, in the Preview tab at the size the window opens in.
fn preview_of(text: &str) -> (tempfile::TempDir, H) {
    preview_with(&[("shell.nss", text)])
}

fn preview_with(files: &[(&str, &str)]) -> (tempfile::TempDir, H) {
    let td = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let path = td.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let app = App::new(Some(td.path().to_path_buf()), None);
    let mut h = harness_on(app, Tab::Preview);
    h.set_size(vec2(1280.0, 800.0));
    h.run();
    (td, h)
}

/// A button of the bar above the menu.
fn bar<'h>(h: &'h H, name: &'h str) -> Node<'h> {
    h.get_by_label("Situation bar")
        .get_by_role_and_label(Role::Button, name)
}

fn press(h: &mut H, name: &str) {
    region(h, "Menu preview");
    bar(h, name).click();
    h.run();
}

fn is_pressed(h: &H, name: &str) -> bool {
    bar(h, name).accesskit_node().toggled() == Some(Toggled::True)
}

fn pressed_places(h: &H) -> Vec<&'static str> {
    let places = PLACES.into_iter();
    places.filter(|p| is_pressed(h, p)).collect()
}

fn scenario(h: &H) -> Scenario {
    h.state().preview().scenario().clone()
}

/// What the top bar's button says.
fn situation(h: &H) -> String {
    let button = h
        .get_by_label("Top bar")
        .get_by_label_contains("Right-click on: ");
    let label = button.accesskit_node().label().unwrap();
    label.strip_prefix("Right-click on: ").unwrap().to_string()
}

fn choose_situation(h: &mut H, name: &str) {
    let builtin = nss_eval::builtin_scenarios();
    let list = match builtin.iter().any(|s| s.name == name) {
        true => "Right-click on",
        false => "Saved",
    };
    edit_scenario(h);
    click_in_list(h, list, name);
    edit_scenario(h);
}

fn select_title(h: &mut H, file: &std::path::Path, title: &str) {
    let ws = h.state_mut().workspace_mut().unwrap();
    let doc = ws.doc_mut(file).unwrap();
    let at = doc.text().find(&format!("title='{title}'")).unwrap();
    let entry = entry_at(&doc.parsed().root, TextSize::new(at as u32)).unwrap();
    let range = entry.syntax().text_range();
    let file = file.to_path_buf();
    h.state_mut().select(Selection { file, range });
    h.run();
}

#[test]
fn the_bar_changes_the_situation_of_the_top_bar() {
    let (_td, mut h) = preview_of("item(title='a')\n");
    assert_eq!(
        (pressed_places(&h), situation(&h).as_str()),
        (vec!["File"], "File")
    );
    for (place, target) in [
        ("Folder", Target::Dir),
        ("Desktop", Target::Back(BackOf::Desktop)),
        ("Taskbar", Target::Taskbar),
        ("File", Target::File),
    ] {
        press(&mut h, place);
        assert_eq!(pressed_places(&h), [place]);
        // Exactly one of the app's own, so that is selected.
        assert_eq!(situation(&h), place);
        let builtin = nss_eval::builtin_scenarios().into_iter();
        let builtin = builtin.clone().find(|s| s.target == target).unwrap();
        assert_eq!(scenario(&h), builtin);
    }
    press(&mut h, "Shift held");
    assert!(is_pressed(&h, "Shift held") && scenario(&h).keys.shift);
    assert_eq!(situation(&h), "File, not saved");
    press(&mut h, "Drive");
    assert_eq!(scenario(&h).target, Target::Drive(DriveKind::Fixed));
    assert_eq!(scenario(&h).sel_count(), 1);
    assert!(is_pressed(&h, "Shift held"), "it stays held");
    assert_eq!(situation(&h), "Drive, not saved");
    // The page has the way back to the one it was made from.
    edit_scenario(&mut h);
    h.get_by_label("Return to 'File'").click();
    h.run();
    edit_scenario(&mut h);
    assert_eq!(
        (pressed_places(&h), situation(&h).as_str()),
        (vec!["File"], "File")
    );
    assert!(!is_pressed(&h, "Shift held"));
}

#[test]
fn the_bar_is_for_the_menu_shown() {
    let (_td, mut h) = preview_of(
        "item(title='f' type='file')\nitem(title='d' type='dir')\nitem(title='s' where=key.shift())\n",
    );
    assert!(in_preview(&mut h, "f") && !in_preview(&mut h, "d"));
    press(&mut h, "Folder");
    assert!(!in_preview(&mut h, "f") && in_preview(&mut h, "d"));
    assert!(!in_preview(&mut h, "s"));
    press(&mut h, "Shift held");
    assert!(in_preview(&mut h, "s"));
}

#[test]
fn another_place_keeps_what_fits() {
    let (_td, mut h) = preview_of("item(title='a')\n");
    edit_scenario(&mut h);
    for name in ["Light theme", "Ctrl"] {
        h.get_by_label(name).click();
        h.run();
    }
    edit_scenario(&mut h);
    press(&mut h, "Shift held");
    let before = scenario(&h);
    assert!(before.dark && before.keys.ctrl && before.keys.shift);
    press(&mut h, "Several selected");
    press(&mut h, "Folder");
    let now = scenario(&h);
    assert_eq!((now.dark, now.keys), (true, before.keys));
    assert!(is_pressed(&h, "Several selected"));
    assert_eq!(now.sel_count(), 2);
    assert!(now.paths.iter().all(|p| !p.contains("report")), "{now:?}");
    press(&mut h, "Shift held");
    let keys = scenario(&h).keys;
    assert!(keys.ctrl && !keys.shift);
}

/// A project with a situation of its own.
fn with_saved(target: &str) -> (tempfile::TempDir, H) {
    let saved = format!(
        "# by hand\n[[scenario]]\nname = 'Mine'\ntarget = '{target}'\npaths = ['C:\\x\\y.txt']\n"
    );
    let (td, mut h) = preview_with(&[
        ("shell.nss", "item(title='a')\n"),
        (".nss-editor/scenarios.toml", &saved),
    ]);
    choose_situation(&mut h, "Mine");
    (td, h)
}

#[test]
fn the_bar_never_changes_a_saved_situation() {
    let (td, mut h) = with_saved("file");
    let file = td.path().join(".nss-editor/scenarios.toml");
    let on_disk = std::fs::read_to_string(&file).unwrap();
    let list = h.state().preview().scenarios.clone();
    let mine = scenario(&h);
    // Taken back, it is the saved one again.
    for name in ["Shift held", "Several selected"] {
        press(&mut h, name);
        assert_eq!(situation(&h), "Mine, not saved");
        press(&mut h, name);
        assert_eq!(
            (situation(&h).as_str(), scenario(&h)),
            ("Mine", mine.clone())
        );
    }
    for name in [
        "Several selected",
        "Shift held",
        "Drive",
        "Taskbar",
        "Folder",
    ] {
        press(&mut h, name);
    }
    assert_eq!(h.state().preview().scenarios, list);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), on_disk);
    choose_situation(&mut h, "Mine");
    assert_eq!(scenario(&h), mine);
}

#[test]
fn a_custom_situation_marks_no_place() {
    let (_td, mut h) = with_saved("recyclebin");
    assert_eq!(pressed_places(&h), [""; 0]);
    assert_eq!(situation(&h), "Mine");
    // A changed target gives the copy its name.
    press(&mut h, "File");
    edit_scenario(&mut h);
    click_in_list(&mut h, "Right-click on", "Drive (USB)");
    edit_scenario(&mut h);
    assert_eq!(pressed_places(&h), [""; 0]);
    assert_eq!(situation(&h), "Drive (USB), not saved");
}

#[test]
fn several_is_off_for_desktop_and_taskbar() {
    let (_td, mut h) = preview_of("item(title='a')\n");
    for place in ["Desktop", "Taskbar"] {
        press(&mut h, "File");
        press(&mut h, "Several selected");
        press(&mut h, place);
        let several = bar(&h, "Several selected");
        assert!(several.accesskit_node().is_disabled(), "{place}");
        assert!(!is_pressed(&h, "Several selected"));
        assert!(scenario(&h).sel_count() < 2);
        assert_eq!(situation(&h), place, "it goes off");
        let why = several.accesskit_node().description();
        assert!(why.unwrap().starts_with("Nothing is selected"), "{place}");
        several.hover();
        h.run();
        h.get_by_label_contains("Nothing is selected");
        press(&mut h, "File");
        assert!(!is_pressed(&h, "Several selected"));
        assert!(!bar(&h, "Several selected").accesskit_node().is_disabled());
    }
}

#[test]
fn several_selects_two_of_the_same_kind() {
    let (_td, mut h) = preview_of(
        "item(title='one' mode='single')\nitem(title='same' mode='multi_unique')\nitem(title='two' mode='multiple')\n",
    );
    for place in ["File", "Folder", "Drive"] {
        press(&mut h, place);
        let before = scenario(&h);
        assert!(in_preview(&mut h, "one"));
        press(&mut h, "Several selected");
        let now = scenario(&h);
        assert!(is_pressed(&h, "Several selected"));
        assert_eq!((now.target, now.sel_count()), (before.target, 2));
        assert_eq!(now.paths[0], before.paths[0]);
        assert_ne!(now.paths[0], now.paths[1]);
        assert!(!now.use_real_paths);
        assert!(
            !in_preview(&mut h, "one") && in_preview(&mut h, "two"),
            "{place}"
        );
        assert_eq!(in_preview(&mut h, "same"), place != "Drive", "{now:?}");
        press(&mut h, "Several selected");
        assert_eq!(scenario(&h), before);
    }
    press(&mut h, "Drive");
    press(&mut h, "Several selected");
    let is_drive = |p: &String| p.len() == 3 && p.ends_with(":\\");
    let paths = scenario(&h).paths;
    assert!(paths.iter().all(is_drive), "{paths:?}");
}

const HIDDEN: &str = "menu(title='m') {\n\titem(title='x')\n\titem(title='only there' type='taskbar')\n}\nitem(title='a')\n";

fn notice(h: &H) -> Option<String> {
    let node = h.query_by_label_contains("isn't shown here");
    let node = node.map(|n| n.accesskit_node());
    node.and_then(|n| n.value().or_else(|| n.label()))
}

#[test]
fn a_hidden_selection_says_why() {
    let (td, mut h) = preview_with(&[
        ("shell.nss", HIDDEN),
        ("other.nss", "item(title='elsewhere')\n"),
    ]);
    let shell = td.path().join("shell.nss");
    assert_eq!(notice(&h), None);
    select_title(&mut h, &shell, "only there");
    let sel = h.state().selection().unwrap().clone();
    let why = hidden_reason(&h, &sel.file, sel.range);
    let line = format!("'only there' isn't shown here: {}", why.unwrap());
    assert_eq!(notice(&h), Some(line));
    // The menu it would be in is open, and nothing else is marked in its place.
    assert!(in_preview(&mut h, "x"));
    for row in ["m", "x", "a"] {
        assert!(!has_ring(&h, row), "{row}");
    }
    select_title(&mut h, &shell, "a");
    assert_eq!(notice(&h), None);
    // Of a file that Shell doesn't read.
    select_title(&mut h, &td.path().join("other.nss"), "elsewhere");
    let line = "'elsewhere' isn't shown here: other.nss isn't imported by shell.nss";
    assert_eq!(notice(&h).as_deref(), Some(line));
}

#[test]
fn a_selection_that_shows_again_has_no_line() {
    let (td, mut h) = preview_of("item(title='t' type='taskbar')\n");
    select_title(&mut h, &td.path().join("shell.nss"), "t");
    assert!(notice(&h).is_some());
    press(&mut h, "Taskbar");
    assert_eq!(notice(&h), None);
    assert!(has_ring(&h, "t"));
}

/// The menus that are open are those of the selected entry, not what was opened for another one or
/// is at the same place in another right-click's menu.
#[test]
fn only_the_menus_of_the_selected_entry_are_open() {
    let (td, mut h) = preview_of(
        "menu(title='f' type='file' pos=top) {\n\titem(title='x')\n}\nmenu(title='d' type='dir' pos=top) {\n\titem(title='y')\n}\n\
         item(title='a')\nitem(title='t' type='taskbar')\n",
    );
    let shell = td.path().join("shell.nss");
    for other in ["a", "t"] {
        select_title(&mut h, &shell, "x");
        assert!(in_preview(&mut h, "x"));
        select_title(&mut h, &shell, other);
        assert!(!in_preview(&mut h, "x"), "{other}");
    }
    select_title(&mut h, &shell, "x");
    press(&mut h, "Folder");
    assert!(in_preview(&mut h, "d") && !in_preview(&mut h, "y"));
    press(&mut h, "File");
    assert!(in_preview(&mut h, "x"));
}

/// Whether the row has the ring with its two dark edges.
fn has_ring(h: &H, row: &str) -> bool {
    let rect = h.get_by_label("Menu preview").get_by_label(row).rect();
    let found = outlines(h, rect);
    let line = |width, rgb: [u8; 3]| Stroke::new(width, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
    found.contains(&line(2.0, [0xf2, 0xc1, 0x4e])) && found.contains(&line(4.0, [0x16, 0x19, 0x1d]))
}

#[test]
fn the_ring_marks_the_selected_entry() {
    let (td, mut h) = preview_of(NESTED);
    let shell = td.path().join("shell.nss");
    select_title(&mut h, &shell, "deep");
    // It is two submenus down.
    assert!(has_ring(&h, "deep"));
    for row in ["m", "n", "a", "Cut"] {
        assert!(!has_ring(&h, row), "{row}");
    }
    // One of Windows' own, also one a rule changes.
    for row in ["Cut", "Duplicate"] {
        let menu = h.get_by_label("Menu preview");
        menu.get_by_label(row).click();
        h.run();
        assert!(has_ring(&h, row), "{row}");
        assert!(!has_ring(&h, "a"));
    }
}

const NESTED: &str = "menu(title='m') {\n\tmenu(title='n') {\n\t\titem(title='deep')\n\t}\n}\nitem(title='a')\nmodify(where=this.id==id.copy title='Duplicate')\n";

#[test]
fn a_click_edits_in_the_same_details() {
    let (td, mut h) = preview_of(NESTED);
    let shell = td.path().join("shell.nss");
    h.get_by_label("Menu preview").get_by_label("a").click();
    h.run();
    let details = h.get_by_label("Details panel");
    for part in ["title value", "Only when value", "Move up", "Delete"] {
        details.get_by_label(part);
    }
    details.get_by_label("title value").focus();
    h.run();
    h.get_by_label("title value").type_text("b");
    h.run();
    settle(&mut h);
    let text = |h: &H| {
        let ws = h.state().workspace().unwrap();
        ws.doc(&shell).unwrap().text().to_string()
    };
    assert!(text(&h).contains("item(title='ab')") || text(&h).contains("item(title='ba')"));
    // Windows' entries have theirs, a changed one too: its rules are listed there.
    for row in ["Cut", "Duplicate"] {
        h.get_by_label("Menu preview").get_by_label(row).click();
        h.run();
        settle(&mut h);
        let details = h.get_by_label("Details panel");
        for button in ["Hide it", "Rename it", "Move it"] {
            details.get_by_role_and_label(Role::Button, button);
        }
        assert!(h.state().selection().is_none(), "{row}");
    }
    h.get_by_label("Hide it").click();
    h.run();
    settle(&mut h);
    assert!(text(&h).contains("vis=hidden"), "{}", text(&h));
    assert!(notice(&h).is_some_and(|n| n.contains("hidden by")));
}

/// As in Menu: the details take the menu's place, and Back and Escape return to it.
#[test]
fn in_a_narrow_window_the_details_take_the_menus_place() {
    let (_td, mut h) = preview_of(NESTED);
    h.set_size(vec2(640.0, 400.0));
    h.run();
    assert!(h.query_by_label("Details panel").is_none());
    for escape in [false, true] {
        h.get_by_label("Menu preview").get_by_label("m").click();
        h.run();
        assert!(h.query_by_label("Menu preview").is_none());
        h.get_by_label("Details panel").get_by_label("title value");
        if escape {
            h.key_press(Key::Escape);
        } else {
            h.get_by_label("Back to Preview").click();
        }
        h.run();
        let row = h.get_by_label("Menu preview").get_by_label("m");
        assert!(row.accesskit_node().is_focused(), "{escape}");
        // Its submenu is open.
        h.get_by_label("Menu preview").get_by_label("n");
    }
    // Another tab starts with its list, not with the details from here.
    h.get_by_label("Menu preview").get_by_label("m").click();
    h.run();
    open_tab(&mut h, Tab::Menu);
    h.get_by_label("Columns");
    open_tab(&mut h, Tab::Preview);
    h.get_by_label("Menu preview");
}

/// The rows of the menu that can be seen.
fn sees(h: &H, row: &str) -> bool {
    let area = h.state().preview_rect().unwrap();
    let below = bar(h, "File").rect().max.y;
    let area = Rect::from_min_max(egui::pos2(area.min.x, below), area.max);
    let row = h.get_by_label("Menu preview").get_by_label(row).rect();
    area.expand(0.5).contains_rect(row)
}

#[test]
fn the_mark_of_a_row_out_of_sight_is_there_for_a_screen_reader() {
    let many: String = (0..40).map(|i| format!("item(title='i{i}')\n")).collect();
    let (_td, mut h) = preview_of(&format!("{many}item(title='s' where=msg.beep())\n"));
    h.set_size(vec2(900.0, 560.0));
    h.run();
    assert!(!sees(&h, "s"));
    let menu = h.get_by_label("Menu preview");
    menu.get_by_role_and_label(Role::Image, "runs only in the real menu");
}

#[test]
fn a_new_selection_comes_into_view_once() {
    let many: String = (0..40).map(|i| format!("item(title='i{i}')\n")).collect();
    let deep = "menu(title='p') { menu(title='q') { menu(title='r') { item(title='z') } } }\n";
    let (td, mut h) = preview_of(&format!("{many}{deep}"));
    let shell = td.path().join("shell.nss");
    h.set_size(vec2(900.0, 560.0));
    // Chosen in another tab, it is in view here as well.
    open_tab(&mut h, Tab::Menu);
    select_title(&mut h, &shell, "z");
    open_tab(&mut h, Tab::Preview);
    h.run();
    assert!(sees(&h, "z"), "down and to the right");
    // At real size, every submenu is beside the one before it.
    let left = |h: &H, row: &str| {
        let menu = h.get_by_label("Menu preview");
        menu.get_by_label(row).rect().min.x
    };
    for pair in ["p", "q", "r", "z"].windows(2) {
        assert!(left(&h, pair[0]) + 60.0 < left(&h, pair[1]), "{pair:?}");
    }
    // Scrolled away, it stays so.
    let at = h.state().preview_rect().unwrap().center();
    h.hover_at(at);
    h.run();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Wheel,
        delta: vec2(0.0, 3000.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    });
    for _ in 0..30 {
        h.step();
    }
    assert!(!sees(&h, "z"));
    let top = |h: &H| {
        let menu = h.get_by_label("Menu preview");
        menu.get_by_label("i0").rect().min.y
    };
    let before = top(&h);
    press(&mut h, "Shift held");
    assert_eq!(top(&h), before);
}

/// Every button is in sight in every window, and the menu keeps its room in the lowest one.
#[test]
fn the_bar_leaves_the_menu_room() {
    for size in [vec2(1280.0, 800.0), vec2(900.0, 700.0), vec2(640.0, 400.0)] {
        let (_td, mut h) = preview_of("item(title='first' pos=top)\n");
        h.set_size(size);
        h.run();
        let area = h.state().preview_rect().unwrap();
        let mut bottom = 0.0_f32;
        for name in PLACES.into_iter().chain([
            "Several selected",
            "Shift held",
            "Wallpaper backdrop",
            "Dark backdrop",
            "Light backdrop",
        ]) {
            let button = bar(&h, name);
            let rect = button.rect();
            assert!(area.contains_rect(rect), "{size:?} {name}: {rect:?}");
            assert!(rect.height() >= 24.0 && rect.width() >= 24.0, "{name}");
            assert!(button.accesskit_node().toggled().is_some(), "{name}");
            bottom = bottom.max(rect.max.y);
        }
        assert!(sees(&h, "first"), "{size:?}");
        if size.y < 500.0 {
            assert!(area.max.y - bottom >= 217.0, "{area:?} {bottom}");
        }
    }
}

/// A project whose situation "Mine" is of `paths`, checked on disk.
fn with_mine(paths: &str) -> (tempfile::TempDir, H) {
    let saved = format!(
        "[[scenario]]\nname = 'Mine'\ntarget = 'file'\npaths = [{paths}]\nuse_real_paths = true\n"
    );
    let (td, mut h) = preview_with(&[
        ("shell.nss", "item(title='a')\n"),
        (".nss-editor/scenarios.toml", &saved),
    ]);
    choose_situation(&mut h, "Mine");
    assert!(scenario(&h).use_real_paths);
    (td, h)
}

#[test]
fn several_taken_back_is_as_before() {
    for paths in ["'C:\\x\\y.txt'", "'C:\\x\\y.txt', 'C:\\z.png', 'D:\\q'"] {
        let (_td, mut h) = with_mine(paths);
        let mine = scenario(&h);
        for _ in 0..2 {
            press(&mut h, "Several selected");
            assert_eq!(situation(&h), "Mine, not saved");
            assert_ne!(scenario(&h).paths, mine.paths);
            // Another key has nothing to do with it.
            press(&mut h, "Shift held");
            press(&mut h, "Shift held");
            press(&mut h, "Several selected");
            assert_eq!(
                (situation(&h).as_str(), scenario(&h)),
                ("Mine", mine.clone())
            );
        }
        // Another place in between: what was selected in the first one is over.
        press(&mut h, "Several selected");
        press(&mut h, "Folder");
        press(&mut h, "File");
        press(&mut h, "Several selected");
        let now = scenario(&h);
        assert!(!now.use_real_paths && now.paths != mine.paths, "{now:?}");
    }
}

#[test]
fn a_typed_path_counts_for_the_next_press() {
    for name in ["Shift held", "Several selected"] {
        let (_td, mut h) = preview_of("item(title='a')\n");
        edit_scenario(&mut h);
        hold_refresh(&mut h);
        h.get_by_label("Path").focus();
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
        h.step();
        h.get_by_label("Path").type_text("C:\\typed.png");
        h.step();
        assert_ne!(scenario(&h).paths[0], "C:\\typed.png", "still being typed");
        edit_scenario(&mut h);
        bar(&h, name).click();
        h.run();
        assert!(is_pressed(&h, name));
        assert_eq!(scenario(&h).paths[0], "C:\\typed.png", "{name}");
    }
}

/// Another right-click's menu may not have what is selected. It is selected again when it is back.
#[test]
fn a_windows_entry_that_is_not_in_the_menu_comes_back() {
    let (td, mut h) = preview_of("item(title='a')\n");
    let line = "'Cut' isn't in this menu";
    for tab in [Tab::Preview, Tab::Menu] {
        open_tab(&mut h, Tab::Preview);
        h.get_by_label("Menu preview").get_by_label("Cut").click();
        h.run();
        open_tab(&mut h, tab);
        for _ in 0..2 {
            choose_situation(&mut h, "Taskbar");
            let details = h.get_by_label("Details panel");
            details.get_by_label(line);
            for button in ["Hide it", "Rename it", "Move it"] {
                assert!(details.query_by_label(button).is_none());
            }
            assert_eq!(
                h.get_all_by_label(line).count(),
                if tab == Tab::Preview { 2 } else { 1 }
            );
            // No key acts on it.
            h.key_press(Key::Delete);
            h.run();
            h.get_by_label("Status bar").get_by_label_contains(line);
            choose_situation(&mut h, "File");
            assert_eq!(h.query_all_by_label(line).count(), 0);
            h.get_by_label("Details panel").get_by_label("Hide it");
        }
    }
    open_tab(&mut h, Tab::Preview);
    assert!(has_ring(&h, "Cut"));
    // Changed while another tab was open.
    open_tab(&mut h, Tab::Theme);
    choose_situation(&mut h, "Taskbar");
    choose_situation(&mut h, "File");
    open_tab(&mut h, Tab::Preview);
    assert!(has_ring(&h, "Cut"));
    // Another text may never have it again.
    press(&mut h, "Taskbar");
    let file = td.path().join("shell.nss");
    let ws = h.state_mut().workspace_mut().unwrap();
    let now = std::time::Instant::now();
    let doc = ws.doc_mut(&file).unwrap();
    doc.set_text("item(title='b')\n".into(), EditKind::Other, now);
    ws.edited(now);
    settle(&mut h);
    assert_eq!(h.query_all_by_label(line).count(), 0);
}

/// A title that is being typed is written before the menu it is for goes.
#[test]
fn the_bar_writes_an_open_title_first() {
    let (td, mut h) = preview_of("item(title='a')\n");
    h.get_by_label("Menu preview").get_by_label("Cut").click();
    h.run();
    h.get_by_label("Rename it").click();
    h.run();
    h.event(egui::Event::Text("Snip".into()));
    h.run();
    press(&mut h, "Taskbar");
    settle(&mut h);
    let ws = h.state().workspace().unwrap();
    let text = ws.doc(&td.path().join("shell.nss")).unwrap().text();
    assert!(text.contains("Snip"), "{text}");
    // That edit was for the entry, which is selected still.
    let line = "'Snip' isn't in this menu";
    assert_eq!(h.get_all_by_label(line).count(), 2);
    press(&mut h, "File");
    assert!(has_ring(&h, "Snip"));
    assert_eq!(h.query_all_by_label(line).count(), 0);
}

/// However it was selected in the columns.
#[test]
fn a_windows_entry_selected_in_the_columns_comes_back() {
    let line = "'Cut' isn't in this menu";
    for by_key in [false, true] {
        for tab in [Tab::Menu, Tab::Preview] {
            let (_td, mut h) = preview_of("item(title='a')\n");
            open_tab(&mut h, Tab::Menu);
            if by_key {
                column_row(&h, "Copy, Windows").click();
                h.run();
                h.key_press(Key::ArrowUp);
            } else {
                column_row(&h, "Cut, Windows").click();
            }
            h.run();
            open_tab(&mut h, tab);
            choose_situation(&mut h, "Taskbar");
            let said = if tab == Tab::Preview { 2 } else { 1 };
            let found = h.query_all_by_label(line).count();
            assert_eq!(found, said, "{by_key} {tab:?}");
            choose_situation(&mut h, "File");
            assert_eq!(h.query_all_by_label(line).count(), 0);
            open_tab(&mut h, Tab::Preview);
            assert!(has_ring(&h, "Cut"), "{by_key} {tab:?}");
        }
    }
}

/// As in the columns: a key is for the row that has the focus.
#[test]
fn a_key_acts_on_the_row_with_the_focus() {
    let shell = "menu(title='m' pos=top) {\n\titem(title='x')\n\titem(title='only there' type='taskbar')\n}\nitem(title='b' pos=top)\nitem(title='c')\n";
    let (td, mut h) = preview_of(shell);
    let file = td.path().join("shell.nss");
    let text = |h: &H| {
        let ws = h.state().workspace().unwrap();
        ws.doc(&file).unwrap().text().to_string()
    };
    h.set_size(vec2(640.0, 400.0));
    h.run();
    // Hidden: Back goes to the menu around it, and Delete isn't for what is out of sight.
    h.get_by_label("Menu preview").get_by_label("b").click();
    h.run();
    select_title(&mut h, &file, "only there");
    h.get_by_label("Back to Preview").click();
    h.run();
    let menu = h.get_by_label("Menu preview");
    assert!(menu.get_by_label("m").accesskit_node().is_focused());
    h.get_by_label("Menu preview").get_by_label("b").focus();
    h.run();
    h.key_press(Key::Delete);
    settle(&mut h);
    assert!(!text(&h).contains("title='b'"), "{}", text(&h));
    assert!(text(&h).contains("only there"));
    // One of Windows' says why not, and what was selected stays.
    let before = text(&h);
    h.set_size(vec2(1280.0, 800.0));
    h.run();
    h.get_by_label("Menu preview").get_by_label("Cut").focus();
    h.run();
    h.key_press(Key::Delete);
    settle(&mut h);
    assert_eq!(text(&h), before);
    h.get_by_label("Status bar")
        .get_by_label_contains("Cut is an item of Windows");
}

/// The row with the focus is gone: the one that is in its place now doesn't get the focus.
#[test]
fn the_focus_does_not_pass_to_the_row_that_came_in_its_place() {
    let (td, mut h) = preview_of(
        "item(title='a' pos=top)\nitem(title='b' pos=top)\nitem(title='another' pos=top)\n",
    );
    let file = td.path().join("shell.nss");
    let menu = h.get_by_label("Menu preview");
    menu.get_by_label("b").focus();
    h.run();
    let ws = h.state_mut().workspace_mut().unwrap();
    let now = std::time::Instant::now();
    let doc = ws.doc_mut(&file).unwrap();
    let text = doc.text().replace("item(title='b' pos=top)\n", "");
    doc.set_text(text, EditKind::Other, now);
    ws.edited(now);
    settle(&mut h);
    settle(&mut h);
    let menu = h.get_by_label("Menu preview");
    assert!(menu.query_by_label("b").is_none());
    for row in ["a", "another"] {
        assert!(
            !menu.get_by_label(row).accesskit_node().is_focused(),
            "{row}"
        );
    }
}

/// The focus stays with the entry when it gets another place in the menu.
#[test]
fn moving_twice_with_the_focus_in_the_preview_moves_the_same_entry() {
    let (td, mut h) =
        preview_of("item(title='a')\nitem(title='b')\nitem(title='c')\nitem(title='d')\n");
    let file = td.path().join("shell.nss");
    h.get_by_label("Menu preview").get_by_label("a").click();
    h.run();
    h.get_by_label("Menu preview").get_by_label("a").focus();
    h.run();
    for _ in 0..2 {
        h.key_press_modifiers(egui::Modifiers::ALT, Key::ArrowDown);
        settle(&mut h);
    }
    let ws = h.state().workspace().unwrap();
    let text = ws.doc(&file).unwrap().text();
    let order: Vec<usize> = ["b", "c", "a", "d"]
        .map(|t| text.find(&format!("title='{t}'")).unwrap())
        .to_vec();
    assert!(order.is_sorted(), "{text}");
}

/// Widths that are not whole numbers are not taken for a change of the details' width, for which the
/// frame is drawn a second time.
#[test]
fn a_resize_with_fractions_is_drawn_once() {
    let (td, cfg) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(td.path().join("shell.nss"), "item(title='a')").unwrap();
    let saved = r#"{"panel_sizes":{"details":417.77}}"#;
    std::fs::write(cfg.path().join("settings.json"), saved).unwrap();
    let app = App::new(Some(td.path().into()), Some(cfg.path().into()));
    let mut h = harness_on(app, Tab::Preview);
    for tab in [Tab::Preview, Tab::Menu] {
        open_tab(&mut h, tab);
        for zoom in [0.7, 1.0, 1.1, 1.5] {
            h.ctx.set_zoom_factor(zoom);
            h.set_size(vec2(942.66, 801.0));
            h.run();
            h.set_size(vec2(945.03, 801.0));
            h.step();
            let passes = h.output().platform_output.num_completed_passes;
            assert_eq!(passes, 1, "{tab:?} {zoom}");
        }
    }
}

/// The texts painted in the last frame.
fn painted(harness: &H) -> usize {
    fn texts(shape: &egui::Shape) -> usize {
        match shape {
            egui::Shape::Text(_) => 1,
            egui::Shape::Vec(all) => all.iter().map(texts).sum(),
            _ => 0,
        }
    }
    let shapes = &harness.output().shapes;
    shapes.iter().map(|s| texts(&s.shape)).sum()
}

#[test]
fn rows_out_of_sight_are_not_painted() {
    let entry = |i| format!("item(title='Entry {i}')\n");
    let all: String = (0..600).map(entry).collect();
    let (_td, mut harness) = project(&[("shell.nss", all.as_bytes())]);
    region(&mut harness, "Menu preview");
    harness.run();
    assert!(painted(&harness) < 200, "{}", painted(&harness));
    // They are there all the same: for a screen reader, and to be scrolled to.
    assert!(in_preview(&mut harness, "Entry 599"));
    reveal(&mut harness, "Entry 599");
    let before = painted(&harness);
    assert!(before > 5 && before < 200, "{before}");
    let click = region(&mut harness, "Menu preview").get_by_label("Entry 0");
    click.click_accesskit();
    harness.run();
    let sel = harness.state().selection().unwrap();
    assert_eq!(usize::from(sel.range.start()), 0);
}

#[test]
fn an_edit_parses_its_file_once() {
    let part = "item(title='Part')\n".repeat(50);
    let (_td, mut harness) = project(&[
        ("shell.nss", b"import 'part.nss'\nitem(title='One')\n"),
        ("part.nss", part.as_bytes()),
    ]);
    open_tab(&mut harness, Tab::Preview);
    let file = harness
        .state()
        .workspace()
        .unwrap()
        .root()
        .join("shell.nss");
    for text in [
        "import 'part.nss'\nitem(title='Two')\n",
        "item(title='Three')\n",
    ] {
        let before = nss_syntax::parsed_bytes();
        let ws = harness.state_mut().workspace_mut().unwrap();
        let now = std::time::Instant::now();
        ws.doc_mut(&file)
            .unwrap()
            .set_text(text.into(), EditKind::Other, now);
        ws.refresh();
        harness.run();
        let title = if text.contains("Two") { "Two" } else { "Three" };
        assert!(
            in_preview(&mut harness, title),
            "the preview is of the new text"
        );
        let parsed = nss_syntax::parsed_bytes() - before;
        assert_eq!(parsed, text.len(), "the other file is as it was");
    }
}
