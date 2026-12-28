//! The theme and settings forms: every key with its widget, the source that sets it and the
//! sources it overrides. Edits go to the winning source (or, for a new key, the target file) as
//! minimal text edits with one undo step; looking never edits.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::accesskit::Toggled;
use eframe::egui::{self, Key};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::Selection;
use nss_editor::config::Look;
use nss_model::outline::OutlineNode;
use nss_model::project::SourceFile;

fn text_of(harness: &H, path: &Path) -> String {
    harness
        .state()
        .workspace()
        .unwrap()
        .doc(path)
        .unwrap()
        .text()
        .to_string()
}

fn theme_file(td: &tempfile::TempDir) -> PathBuf {
    td.path().join("imports").join("theme.nss")
}

fn macchiato(td: &tempfile::TempDir) -> PathBuf {
    td.path()
        .join("themes")
        .join("catppuccin-macchiato-blue.nss")
}

fn file_scenario(harness: &mut H) {
    harness.state_mut().set_scenario("File");
    harness.run();
}

/// Opens the form of `entry` ("Theme" or "Settings"), which its tab shows.
fn open_form(harness: &mut H, entry: &str) {
    harness.get_by_role_and_label(Role::Tab, entry).click();
    harness.run();
}

/// Shows the key `row` and clicks its control `label`.
fn click_in_row(harness: &mut H, row: &str, label: &str) {
    show_key(harness, row);
    harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label(label)
        .scroll_to_me();
    harness.run();
    harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label(label)
        .click();
    harness.run();
}

fn type_in_row(harness: &mut H, row: &str, field: &str, text: &str) {
    show_key(harness, row);
    harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label(field)
        .scroll_to_me();
    harness.run();
    harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label(field)
        .focus();
    harness.run();
    harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label(field)
        .type_text(text);
    harness.run();
}

fn all_nodes(nodes: &[OutlineNode], out: &mut Vec<OutlineNode>) {
    for n in nodes {
        out.push(n.clone());
        all_nodes(&n.children, out);
    }
}

fn assert_untouched(harness: &H) {
    let ws = harness.state().workspace().unwrap();
    for path in ws.files() {
        let doc = ws.doc(path).unwrap();
        let disk = SourceFile::load(path).unwrap().text;
        assert_eq!(doc.text(), disk, "{}", path.display());
        assert!(!doc.is_dirty(), "{}", path.display());
        assert!(!doc.can_undo(), "{}", path.display());
    }
}

#[test]
fn inspecting_theme_never_edits() {
    let (_td, mut harness) = fixture();
    file_scenario(&mut harness);
    open_form(&mut harness, "Settings");
    open_form(&mut harness, "Theme");
    // The list of what can be added, looked at and closed.
    harness.get_by_label("Add property").scroll_to_me();
    harness.run();
    harness.get_by_label("Add property").click();
    harness.run();
    assert!(harness.query_by_label("Properties to add").is_some());
    harness.key_press(Key::Escape);
    harness.run();
    // The icon picker, for an image key that is not added, every kind looked at, then cancelled.
    choose_property(&mut harness, "Image, Background");
    harness.get_by_label("pick image").click();
    harness.run();
    for tab in ["Icons", "Glyphs", "File", "SVG", "Swatch"] {
        harness
            .get_by_label("Kinds of icons")
            .get_by_label(tab)
            .click();
        harness.run();
    }
    icon_page(&harness).unwrap().get_by_label("Cancel").click();
    harness.run();
    assert!(icon_page(&harness).is_none());
    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label("Details panel").is_some());
    let outline = harness.state().workspace().unwrap().outline().clone();
    let mut nodes = Vec::new();
    all_nodes(&outline.theme, &mut nodes);
    all_nodes(&outline.settings, &mut nodes);
    assert!(nodes.len() > 20, "{}", nodes.len());
    for n in nodes {
        harness.state_mut().select(Selection {
            file: n.file.clone(),
            range: n.range,
        });
        harness.run();
        // Its key, not the read-only grid.
        assert!(
            harness
                .get_by_label("Details panel")
                .query_by_role_and_label(Role::ComboBox, "New keys go to")
                .is_some(),
            "{}",
            n.label
        );
    }
    assert_untouched(&harness);
}

#[test]
fn picker_writes_background_image() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    open_form(&mut harness, "Theme");
    let before = text_of(&harness, &theme_file(&td));
    choose_property(&mut harness, "Image, Background");
    harness.get_by_label("pick image").click();
    harness.run();
    icon_page(&harness).unwrap().get_by_label("Swatch").click();
    harness.run();
    icon_page(&harness)
        .unwrap()
        .get_by_label("Use this icon")
        .click();
    harness.run();
    assert_eq!(text_of(&harness, &theme_file(&td)), before);
    harness.get_by_label("Add").click();
    harness.run();
    // A new key, in the target file, in one undo step.
    let after = text_of(&harness, &theme_file(&td));
    assert!(after.contains("#808080"), "{after}");
    let ws = harness.state_mut().workspace_mut().unwrap();
    let doc = ws.doc_mut(&theme_file(&td)).unwrap();
    assert!(doc.undo());
    assert_eq!(doc.text(), before);
    assert!(!doc.can_undo());
}

#[test]
fn edits_the_winning_source() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    open_form(&mut harness, "Theme");
    show_key(&mut harness, "background.opacity");
    let inspector = harness.get_by_label("Details panel");
    let row = inspector.get_by_label("background.opacity");
    assert_eq!(
        row.get_by_label("Opacity as expression")
            .accesskit_node()
            .toggled(),
        Some(Toggled::True)
    );
    assert_eq!(
        row.get_by_label("background.opacity value")
            .value()
            .as_deref(),
        Some("sys.is11 ? default : 65")
    );
    assert!(row.query_by_label("imports/theme.nss:6").is_some());
    assert!(row.query_by_label("instead of").is_some());
    assert!(
        row.query_by_label("themes/catppuccin-macchiato-blue.nss:6")
            .is_some()
    );

    // `normal-disabled` and `normal.disabled` are one row, sourced from the theme file.
    show_key(&mut harness, "item.text.normal.disabled");
    let inspector = harness.get_by_label("Details panel");
    assert_eq!(
        inspector
            .query_all_by_label("item.text.normal.disabled")
            .count(),
        1
    );
    let row = inspector.get_by_label("item.text.normal.disabled");
    assert!(
        row.query_by_label("themes/catppuccin-macchiato-blue.nss:16")
            .is_some()
    );
    let theme = text_of(&harness, &macchiato(&td));
    let other = text_of(&harness, &theme_file(&td));
    click_in_row(
        &mut harness,
        "item.text.normal.disabled",
        "Text, normal, disabled as expression",
    );
    type_in_row(
        &mut harness,
        "item.text.normal.disabled",
        "item.text.normal.disabled value",
        "80",
    );
    let after = text_of(&harness, &macchiato(&td));
    assert_eq!(
        after,
        theme.replacen(
            "normal-disabled = #a5adcb",
            "normal-disabled = #a5adcb80",
            1
        )
    );
    assert_eq!(text_of(&harness, &theme_file(&td)), other);

    // Editing the opacity rewrites the winner in imports/theme.nss, never the theme file's 65.
    type_in_row(
        &mut harness,
        "background.opacity",
        "background.opacity value",
        "0",
    );
    assert!(
        text_of(&harness, &theme_file(&td)).contains("opacity = sys.is11 ? default : 650\n"),
        "{}",
        text_of(&harness, &theme_file(&td))
    );
    assert_eq!(text_of(&harness, &macchiato(&td)), after);
}

#[test]
fn color_edit_changes_one_token() {
    let td = tempfile::tempdir().unwrap();
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user"),
        td.path(),
    );
    // Without the `color = default` override, the macchiato file's colour wins.
    let path = theme_file(&td);
    let text = std::fs::read_to_string(&path).unwrap();
    let text = text.replacen("\t\tcolor = default\n", "", 1);
    std::fs::write(&path, &text).unwrap();
    let mut harness = harness(td.path());
    file_scenario(&mut harness);
    open_form(&mut harness, "Theme");
    show_key(&mut harness, "background.color");
    let row = harness
        .get_by_label("Details panel")
        .get_by_label("background.color");
    assert!(
        row.query_by_label("themes/catppuccin-macchiato-blue.nss:5")
            .is_some()
    );
    let before = text_of(&harness, &macchiato(&td));
    let background = harness.state().preview().theme.as_ref().unwrap().background;
    click_in_row(&mut harness, "background.color", "background.color value");
    // The picker's red channel.
    harness.get_by_label("R").set_value_accesskit(200.0);
    harness.run();
    let after = text_of(&harness, &macchiato(&td));
    assert_eq!(
        after,
        before.replacen("color = #24273a", "color = #c8273a", 1)
    );
    assert_eq!(
        text_of(&harness, &theme_file(&td)),
        text.trim_start_matches('\u{feff}')
    );
    harness.key_press(egui::Key::Escape);
    settle(&mut harness);
    let now = harness.state().preview().theme.as_ref().unwrap().background;
    assert_ne!(now, background);
    assert_eq!((now.r, now.g, now.b), (200, 0x27, 0x3a));
}

#[test]
fn add_key_goes_to_target() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    open_form(&mut harness, "Theme");
    let path = theme_file(&td);
    let before = text_of(&harness, &path);
    // The target file defaults to the last file writing `theme`.
    let target = harness
        .get_by_label("Details panel")
        .get_by_role_and_label(Role::ComboBox, "New keys go to")
        .value();
    assert_eq!(target.as_deref(), Some("imports/theme.nss"));
    // `shadow.offset` is set nowhere.
    add_property(&mut harness, "Offset, Shadow", "");
    let after = text_of(&harness, &path);
    assert_eq!(
        after,
        before.replacen(
            "\t\t// italic = 0\n\t}\n}",
            "\t\t// italic = 0\n\t}\n\tshadow.offset = 0\n}",
            1
        )
    );
    let ws = harness.state_mut().workspace_mut().unwrap();
    let doc = ws.doc_mut(&path).unwrap();
    assert!(doc.undo());
    assert_eq!(doc.text(), before);
    assert!(!doc.can_undo());
}

#[test]
fn slider_drag_is_one_undo() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    open_form(&mut harness, "Theme");
    show_key(&mut harness, "font.size");
    let path = theme_file(&td);
    let before = text_of(&harness, &path);
    harness
        .get_by_label("Details panel")
        .get_by_label("font.size")
        .get_by_label("font.size value")
        .scroll_to_me();
    harness.run();
    let rect = harness
        .get_by_label("Details panel")
        .get_by_label("font.size")
        .get_by_label("font.size value")
        .rect();
    let start = rect.center();
    harness.hover_at(start);
    harness.step();
    harness.drag_at(start);
    harness.step();
    let mut seen = Vec::new();
    for i in 1..=5 {
        harness.hover_at(start + egui::vec2(10.0 * i as f32, 0.0));
        harness.step();
        let text = text_of(&harness, &path);
        let size = text
            .lines()
            .find(|l| l.trim_start().starts_with("size = "))
            .unwrap()
            .to_string();
        if !seen.contains(&size) {
            seen.push(size);
        }
    }
    harness.drop_at(start + egui::vec2(50.0, 0.0));
    harness.run();
    assert!(seen.len() >= 5, "{seen:?}");
    assert_ne!(text_of(&harness, &path), before);
    let ws = harness.state_mut().workspace_mut().unwrap();
    let doc = ws.doc_mut(&path).unwrap();
    assert!(doc.undo());
    assert_eq!(doc.text(), before);
    assert!(!doc.can_undo());
}

#[test]
fn source_link_selects() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    open_form(&mut harness, "Theme");
    click_in_row(
        &mut harness,
        "background.opacity",
        "themes/catppuccin-macchiato-blue.nss:6",
    );
    let sel = harness.state().selection().cloned().unwrap();
    assert_eq!(sel.file, macchiato(&td));
    let text = text_of(&harness, &macchiato(&td));
    assert_eq!(
        &text[sel.range.start().into()..sel.range.end().into()],
        "opacity = 65"
    );
    // Still the theme form, the row of the selected assignment highlighted.
    assert!(
        harness
            .get_by_label("Details panel")
            .query_by_label("background.opacity")
            .is_some()
    );
}

#[test]
fn settings_showdelay_drives_preview() {
    let (_td, mut harness) = fixture();
    file_scenario(&mut harness);
    open_form(&mut harness, "Settings");
    show_key(&mut harness, "showdelay");
    harness
        .get_by_label("Details panel")
        .get_by_label("showdelay")
        .get_by_label("showdelay value")
        .set_value_accesskit(0.0);
    harness.run();
    settle(&mut harness);
    assert_eq!(harness.state().preview().show_delay(), Duration::ZERO);
    region(&mut harness, "Menu preview")
        .get_by_label("Develop")
        .scroll_to_me();
    harness.run();
    assert!(
        region(&mut harness, "Menu preview")
            .query_by_label("git")
            .is_none()
    );
    region(&mut harness, "Menu preview")
        .get_by_label("Develop")
        .hover();
    harness.step();
    assert!(
        region(&mut harness, "Menu preview")
            .query_by_label("git")
            .is_some()
    );
}

#[test]
fn looking_never_rounds_numbers() {
    // In range, more decimals than a drag writes: drawn, never rewritten.
    let (_td, mut harness) = project(&[(
        "shell.nss",
        b"theme{\n\tbackground.opacity = 12.345\n\tshadow.size = 1.2345\n\tfont.size = 9.001\n}\n",
    )]);
    file_scenario(&mut harness);
    open_form(&mut harness, "Theme");
    for _ in 0..5 {
        harness.step();
    }
    assert_untouched(&harness);
}

/// Shows the key `row`, focuses its field `field` and types `text`, before a refresh comes.
fn type_quickly(harness: &mut H, row: &str, field: &str, text: &str) {
    show_key(harness, row);
    harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label(field)
        .focus();
    harness.step();
    harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label(field)
        .type_text(text);
    harness.step();
}

#[test]
fn two_quick_edits_in_one_file_both_land() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    open_form(&mut harness, "Theme");
    hold_refresh(&mut harness);
    let path = theme_file(&td);
    let before = text_of(&harness, &path);
    type_quickly(
        &mut harness,
        "background.opacity",
        "background.opacity value",
        "0",
    );
    // The first edit moved everything after it, and the build has not seen it yet.
    assert!(harness.state().workspace().unwrap().refresh_pending());
    type_quickly(&mut harness, "font.name", "font.name value", "X");
    let expected = before
        .replacen(
            "opacity = sys.is11 ? default : 65\n",
            "opacity = sys.is11 ? default : 650\n",
            1,
        )
        .replacen(
            "name = \"JetBrainsMono NF\"",
            "name = \"JetBrainsMono NFX\"",
            1,
        );
    assert_eq!(text_of(&harness, &path), expected);
    assert!(!status_text(&harness).contains("The file changed"));
}

/// Selects the entry where `needle` is in `file`.
fn select_at(harness: &mut H, file: &Path, needle: &str) {
    let app = harness.state_mut();
    let doc = app.workspace_mut().unwrap().doc_mut(file).unwrap();
    let at = doc.text().find(needle).unwrap();
    let offset = rowan::TextSize::new(u32::try_from(at).unwrap());
    let entry = nss_model::locate::entry_at(&doc.parsed().root, offset).unwrap();
    let range = entry.syntax().text_range();
    app.select(Selection {
        file: file.to_path_buf(),
        range,
    });
    harness.run();
    settle(harness);
}

#[test]
fn editing_above_a_key_keeps_how_it_is_shown() {
    // `font.size` sits above `font.name`: typing into it moves `font.name`.
    let text = "theme{\n\tfont.size = 12\n\tfont.name = \"Arial\"\n}\n";
    let (td, mut harness) = project(&[("shell.nss", text.as_bytes())]);
    let path = td.path().join("shell.nss");
    file_scenario(&mut harness);
    open_form(&mut harness, "Theme");
    click_in_row(&mut harness, "font.name", "Name as expression");
    click_in_row(&mut harness, "font.size", "Size as expression");
    // Still ƒx: the switch was not forgotten when `font.name` moved.
    let fx = |h: &H, name: &str| {
        let button = h.get_by_label("Details panel").get_by_label(name);
        button.accesskit_node().toggled()
    };
    for ch in ["3", "4", "5"] {
        type_in_row(&mut harness, "font.size", "font.size value", ch);
        settle(&mut harness);
        assert_eq!(fx(&harness, "Size as expression"), Some(Toggled::True));
    }
    show_key(&mut harness, "font.name");
    assert_eq!(fx(&harness, "Name as expression"), Some(Toggled::True));
    assert_eq!(
        text_of(&harness, &path),
        text.replacen("font.size = 12", "font.size = 12345", 1)
    );
}

#[test]
fn chosen_target_gets_new_keys() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    open_form(&mut harness, "Theme");
    let theme = text_of(&harness, &theme_file(&td));
    let shell = td.path().join("shell.nss");
    harness
        .get_by_label("Details panel")
        .get_by_role_and_label(Role::ComboBox, "New keys go to")
        .click();
    harness.run();
    // The combo's entry, not the file's own row.
    harness
        .query_all_by_label("shell.nss")
        .find(|n| n.accesskit_node().role() == Role::Button)
        .expect("shell.nss in the combo")
        .click_accesskit();
    harness.run();
    // Such a click leaves the list open, over the button below it.
    harness.key_press(Key::Escape);
    harness.run();
    let target = harness
        .get_by_label("Details panel")
        .get_by_role_and_label(Role::ComboBox, "New keys go to")
        .value();
    assert_eq!(target.as_deref(), Some("shell.nss"));
    add_property(&mut harness, "Offset, Shadow", "");
    // A new `theme{}` block, in shell.nss's own style (four spaces, `key=value`).
    assert!(
        text_of(&harness, &shell).ends_with("\ntheme{\n    shadow.offset=0\n}\n"),
        "{}",
        text_of(&harness, &shell)
    );
    assert_eq!(text_of(&harness, &theme_file(&td)), theme);
}

const GRADIENT: &str = "theme{\n\tbackground.gradient.stop = [[0, #ff0000], [1, #0000ff]]\n}\n";

fn gradient_project(text: &str) -> (tempfile::TempDir, H) {
    let (td, mut harness) = project(&[("shell.nss", text.as_bytes())]);
    file_scenario(&mut harness);
    open_form(&mut harness, "Theme");
    show_key(&mut harness, "background.gradient.stop");
    (td, harness)
}

#[test]
fn gradient_add_stop() {
    let (td, mut harness) = gradient_project(GRADIENT);
    let path = td.path().join("shell.nss");
    // Opening the editor edits nothing.
    assert_eq!(text_of(&harness, &path), GRADIENT);
    assert!(
        !harness
            .state()
            .workspace()
            .unwrap()
            .doc(&path)
            .unwrap()
            .can_undo()
    );
    click_in_row(&mut harness, "background.gradient.stop", "Add stop");
    assert_eq!(
        text_of(&harness, &path),
        GRADIENT.replacen(
            "[[0, #ff0000], [1, #0000ff]]",
            "[[0, #ff0000], [0.5, #800080], [1, #0000ff]]",
            1
        )
    );
    let doc = harness
        .state_mut()
        .workspace_mut()
        .unwrap()
        .doc_mut(&path)
        .unwrap();
    assert!(doc.undo());
    assert_eq!(doc.text(), GRADIENT);
    assert!(!doc.can_undo());
}

#[test]
fn gradient_remove_stop_and_set_opacity() {
    let (td, mut harness) = gradient_project(GRADIENT);
    let path = td.path().join("shell.nss");
    // The first stop is selected: give it an opacity, then remove it.
    click_in_row(
        &mut harness,
        "background.gradient.stop",
        "gradient stop opacity set",
    );
    assert_eq!(
        text_of(&harness, &path),
        GRADIENT.replacen("[0, #ff0000]", "[0, #ff0000, 100]", 1)
    );
    click_in_row(&mut harness, "background.gradient.stop", "Remove stop");
    assert_eq!(
        text_of(&harness, &path),
        GRADIENT.replacen("[[0, #ff0000], [1, #0000ff]]", "[1, #0000ff]", 1)
    );
}

#[test]
fn gradient_expr_stays() {
    let text = "theme{\n\tbackground.gradient.stop = $stops\n}\nvar{ stops = [[0, #ff0000], [1, #0000ff]] }\n";
    let (td, harness) = gradient_project(text);
    let path = td.path().join("shell.nss");
    let row = harness
        .get_by_label("Details panel")
        .get_by_label("background.gradient.stop");
    assert!(row.query_by_label("gradient stop 1").is_none());
    assert!(row.query_by_label("Add stop").is_none());
    assert!(
        row.query_by_label("background.gradient.stop value")
            .is_some()
    );
    assert_eq!(text_of(&harness, &path), text);
    assert!(
        !harness
            .state()
            .workspace()
            .unwrap()
            .doc(&path)
            .unwrap()
            .can_undo()
    );
}

#[test]
fn gradient_looking_never_edits() {
    // A fractional and an out-of-range stop opacity: drawing the editor neither rounds nor
    // clamps them.
    for stops in [
        "[[0, #000000, 50.5], [1, #ffffff]]",
        "[[0, #000000, 150], [1, #ffffff]]",
        "[[0, #ff0000], [1, #0000ff]]",
    ] {
        let text = format!(
            "theme{{\n\tbackground.gradient.enabled = true\n\tbackground.gradient.stop = {stops}\n}}\n"
        );
        let (_td, mut harness) = gradient_project(&text);
        settle(&mut harness);
        // The stop editor is drawn, so the check below is not vacuous.
        assert!(
            harness
                .get_by_label("Details panel")
                .get_by_label("background.gradient.stop")
                .query_by_label("gradient stop 1")
                .is_some(),
            "{stops}"
        );
        assert_untouched(&harness);
    }
}

#[test]
fn gradient_handle_drag_is_one_undo() {
    let (td, mut harness) = gradient_project(GRADIENT);
    let path = td.path().join("shell.nss");
    let row = "background.gradient.stop";
    harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label("gradient stop 1")
        .scroll_to_me();
    harness.run();
    let start = harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label("gradient stop 1")
        .rect()
        .center();
    harness.hover_at(start);
    harness.step();
    harness.drag_at(start);
    harness.step();
    let mut seen = Vec::new();
    for i in 1..=5 {
        harness.hover_at(start + egui::vec2(15.0 * i as f32, 0.0));
        harness.step();
        let text = text_of(&harness, &path);
        if !seen.contains(&text) {
            seen.push(text);
        }
    }
    harness.drop_at(start + egui::vec2(75.0, 0.0));
    harness.run();
    assert!(seen.len() >= 3, "{seen:?}");
    let after = text_of(&harness, &path);
    assert_ne!(after, GRADIENT);
    assert!(
        after.contains("#ff0000]") && !after.contains("[0, #ff0000]"),
        "{after}"
    );
    let doc = harness
        .state_mut()
        .workspace_mut()
        .unwrap()
        .doc_mut(&path)
        .unwrap();
    assert!(doc.undo());
    assert_eq!(doc.text(), GRADIENT);
    assert!(!doc.can_undo());
}

#[test]
fn gradient_last_handle_can_be_dragged() {
    let (td, mut harness) = gradient_project(GRADIENT);
    let path = td.path().join("shell.nss");
    let row = "background.gradient.stop";
    let handle = |h: &H| {
        h.get_by_label("Details panel")
            .get_by_label(row)
            .get_by_label("gradient stop 2")
            .rect()
            .center()
    };
    harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label("gradient stop 2")
        .scroll_to_me();
    harness.run();
    let start = handle(&harness);
    harness.hover_at(start);
    harness.step();
    harness.drag_at(start);
    harness.step();
    for i in 1..=5 {
        harness.hover_at(start - egui::vec2(15.0 * i as f32, 0.0));
        harness.step();
    }
    harness.drop_at(start - egui::vec2(75.0, 0.0));
    harness.run();
    let after = text_of(&harness, &path);
    assert!(
        after.contains("[0, #ff0000]") && !after.contains("[1, #0000ff]"),
        "{after}"
    );
    let doc = harness
        .state_mut()
        .workspace_mut()
        .unwrap()
        .doc_mut(&path)
        .unwrap();
    assert!(doc.undo());
    assert_eq!(doc.text(), GRADIENT);
    assert!(!doc.can_undo());
}

/// A handle is drawn small, but is as large to the pointer as any other target. Two that stand
/// close share what is between them.
#[test]
fn gradient_handles_are_easy_to_hit() {
    let close = "theme{\n\tbackground.gradient.stop = [[0.5, #ff0000], [0.56, #0000ff]]\n}\n";
    let handle = |h: &H, name: &str| h.get_by_label("Details panel").get_by_label(name).rect();
    let is_selected = |h: &H, name: &str| {
        let node = h.get_by_label("Details panel").get_by_label(name);
        node.accesskit_node().is_selected()
    };
    let (td, mut harness) = gradient_project(GRADIENT);
    let path = td.path().join("shell.nss");
    harness.get_by_label("gradient stop 2").scroll_to_me();
    harness.run();
    let target = handle(&harness, "gradient stop 2");
    assert!(
        target.width() >= 24.0 && target.height() >= 24.0,
        "{target}"
    );
    // Pressing beside the drawn handle takes it along; it does not jump to the pointer.
    let beside = target.center() + egui::vec2(-10.0, 0.0);
    harness.drag_at(beside);
    harness.step();
    harness.hover_at(beside + egui::vec2(-1.0, 0.0));
    harness.step();
    harness.hover_at(beside + egui::vec2(-20.0, 0.0));
    harness.step();
    harness.drop_at(beside + egui::vec2(-20.0, 0.0));
    harness.run();
    assert_eq!(is_selected(&harness, "gradient stop 2"), Some(true));
    let moved = target.center().x - handle(&harness, "gradient stop 2").center().x;
    assert!(
        (moved - 20.0).abs() < 2.0,
        "{moved}: {}",
        text_of(&harness, &path)
    );

    let (_td, mut harness) = gradient_project(close);
    harness.get_by_label("gradient stop 2").scroll_to_me();
    harness.run();
    let (one, two) = (
        handle(&harness, "gradient stop 1"),
        handle(&harness, "gradient stop 2"),
    );
    assert!(one.right() <= two.left(), "{one} {two}");
    for (name, at) in [
        ("gradient stop 2", two.right_center() - egui::vec2(1.0, 0.0)),
        ("gradient stop 1", one.left_center() + egui::vec2(1.0, 0.0)),
    ] {
        harness.drag_at(at);
        harness.drop_at(at);
        harness.run();
        assert_eq!(is_selected(&harness, name), Some(true), "{name}");
    }
}

#[test]
fn gradient_stop_moves_with_the_arrow_keys() {
    let (td, mut harness) = gradient_project(GRADIENT);
    let path = td.path().join("shell.nss");
    let stop = |h: &H| {
        h.get_by_label("Details panel")
            .get_by_label("gradient stop 1")
            .accesskit_node()
            .numeric_value()
    };
    harness
        .get_by_label("Details panel")
        .get_by_label("gradient stop 1")
        .focus();
    harness.run();
    assert_eq!(stop(&harness), Some(0.0));
    assert_eq!(text_of(&harness, &path), GRADIENT);
    for key in [
        Key::ArrowRight,
        Key::ArrowRight,
        Key::ArrowRight,
        Key::ArrowLeft,
    ] {
        harness.key_press(key);
        harness.run();
    }
    let after = text_of(&harness, &path);
    assert!(after.contains("[0.02, #ff0000]"), "{after}");
    assert_eq!(stop(&harness), Some(2.0));
}

#[test]
fn the_selected_gradient_stop_stands_out() {
    for look in [Look::Light, Look::Dark] {
        let (_td, mut harness) = gradient_project(GRADIENT);
        harness.state_mut().set_look(look);
        harness.run();
        let v = harness.ctx.global_style().visuals.clone();
        let of = |h: &H, name: &str| {
            let row = h.get_by_label("Details panel");
            let row = row.get_by_label("background.gradient.stop");
            // It is drawn at the bottom of what the pointer takes it by.
            let mut drawn = row.get_by_label(name).rect();
            drawn = drawn.shrink2(egui::vec2((drawn.width() - 12.0) / 2.0, 0.0));
            drawn.min.y = drawn.max.y - 14.0;
            outlines(h, drawn)
        };
        // The first is selected until another one is.
        // The gap shows the ring on a stop of its own colour.
        let ring = egui::Stroke::new(2.0, v.hyperlink_color);
        let gap = egui::Stroke::new(1.0, v.extreme_bg_color);
        let other = v.widgets.inactive.bg_stroke;
        assert_eq!(of(&harness, "gradient stop 1"), [ring, gap], "{look:?}");
        assert_eq!(of(&harness, "gradient stop 2"), [other], "{look:?}");
    }
}

/// The rows of the list `name`, each with what is said of it.
fn rows(h: &H, name: &str) -> Vec<(String, String)> {
    let list = h.get_by_role_and_label(Role::ListBox, name);
    list.query_all_by_role(Role::ListBoxOption)
        .map(|n| {
            let n = n.accesskit_node();
            let about = n.data().description().unwrap_or_default().to_string();
            (n.label().unwrap_or_default(), about)
        })
        .collect()
}

fn chosen_row(h: &H, name: &str) -> Option<String> {
    let list = h.get_by_role_and_label(Role::ListBox, name);
    list.query_all_by_role(Role::ListBoxOption)
        .find(|n| n.accesskit_node().is_selected() == Some(true))
        .and_then(|n| n.accesskit_node().label())
}

/// All the text of the value's column, in its order.
fn said(h: &H) -> String {
    let parts = h.get_by_label("Details panel");
    let text = parts.children_recursive().filter_map(|n| {
        let n = n.accesskit_node();
        n.value()
            .filter(|_| n.role() == Role::Label)
            .or_else(|| n.label())
    });
    text.collect::<Vec<_>>().join(" ")
}

fn focused(h: &H) -> String {
    let node = h.root().children_recursive().find(|n| n.is_focused());
    node.and_then(|n| n.accesskit_node().label())
        .unwrap_or_default()
}

const LOOK: &str = "theme\n{\n\tbackground.opacity = 80\n\tfont.size = 12\n}\n";

/// The menu's item, the theme's own file, and another that it overrides.
fn look() -> (tempfile::TempDir, H) {
    let (td, mut h) = project(&[
        (
            "shell.nss",
            b"import 'other.nss'\nimport 'look.nss'\nitem(title='one' cmd='a')\n",
        ),
        ("other.nss", b"theme.background.opacity = 40\n"),
        ("look.nss", LOOK.as_bytes()),
    ]);
    file_scenario(&mut h);
    open_form(&mut h, "Theme");
    (td, h)
}

/// A colour starts as the one the menu has: with "Set" and as "Value" after "auto", nothing jumps.
#[test]
fn a_colour_starts_as_the_menus_own() {
    // The menu's look is that of Windows' light mode here.
    for (key, label, first) in [
        // The opacity of 80 stays a key of its own.
        ("background.color", "Color", "#f9f9f9"),
        ("background.tintcolor", "Tint color", "#f9f9f9"),
        ("item.text", "Text", "#000000"),
        (
            "item.text.normal.disabled",
            "Text, normal, disabled",
            "#8a8a8a",
        ),
        // As it is with none.
        ("item.back.normal", "Background, normal", "#f9f9f9"),
        ("item.back.select", "Background, selected", "#00000017"),
        ("border.color", "Color", "#d9d9d9"),
        ("shadow.color", "Color", "#00000040"),
        ("separator.color", "Color", "#e5e5e5"),
        ("image.color", "Colors", "[#000000, #0067c0, #f9f9f9]"),
        ("image.color2", "Color 2", "#0067c0"),
        ("tip.primary", "Primary", "[#0067c0, #ffffff]"),
        (
            "background.gradient.stop",
            "Gradient stops",
            "[[0, #f9f9f9], [1, #f9f9f9]]",
        ),
    ] {
        let (td, mut h) = look();
        let file = td.path().join("look.nss");
        show_key(&mut h, key);
        h.get_by_label(&format!("Set {label}")).click();
        h.run();
        let text = text_of(&h, &file);
        let line = text.lines().find(|l| l.contains(&format!("{key} =")));
        let written = line.and_then(|l| l.split_once(" = ")).map(|(_, v)| v);
        assert_eq!(written, Some(first), "{key}: {text}");
    }
    // From the word, by the menu of the ways to write it.
    let text = "theme\n{\n\tbackground.color = auto\n\tseparator.color = default\n}\n";
    let (td, mut h) = project(&[("shell.nss", text.as_bytes())]);
    file_scenario(&mut h);
    open_form(&mut h, "Theme");
    for key in ["background.color", "separator.color"] {
        show_key(&mut h, key);
        h.get_by_label(&format!("{key} value")).click();
        h.run();
        // The last is the menu's.
        let value = h.query_all_by_label("Value").last();
        value.expect("a way to write it").click();
        h.run();
        settle(&mut h);
    }
    let text = text_of(&h, &td.path().join("shell.nss"));
    let as_now = "\tbackground.color = #f9f9f9\n\tseparator.color = #e5e5e5\n";
    assert!(text.contains(as_now), "{text}");
}

#[test]
fn groups_properties_and_value() {
    let (td, mut h) = look();
    // In the order of the reference, with how many keys are set in each.
    let groups = rows(&h, "Groups");
    let names: Vec<_> = groups.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names[..4], ["General", "Background", "Item", "Border"]);
    let about = |name: &str| &groups.iter().find(|(n, _)| n == name).unwrap().1;
    assert_eq!(about("Background"), "1 set");
    assert_eq!(about("Item"), "Nothing set");

    list_row(&h, "Background").click();
    h.run();
    assert_eq!(chosen_row(&h, "Groups").as_deref(), Some("Background"));
    // Also those that are not set, where the reference has them.
    let rows = rows(&h, "Properties");
    let of = |name: &str| rows.iter().position(|(n, _)| n == name).unwrap();
    assert_eq!(rows[of("Color")].1, "default");
    assert_eq!(rows[of("Opacity")].1, "80");
    assert!(of("Color") < of("Opacity"));
    // Nothing is chosen yet, and the value's column says what to do.
    assert!(said(&h).contains("Choose a property"), "{}", said(&h));

    list_row(&h, "Opacity").click();
    h.run();
    assert_eq!(chosen_row(&h, "Properties").as_deref(), Some("Opacity"));
    h.get_by_label("Details panel")
        .get_by_label("background.opacity value");
    assert!(said(&h).contains("0 is invisible, 100"), "{}", said(&h));
    let sel = h.state().selection().cloned().unwrap();
    assert_eq!(sel.file, td.path().join("look.nss"));
    assert_untouched(&h);
}

#[test]
fn a_value_says_where_it_is_set_and_what_it_overrides() {
    let (td, mut h) = fixture();
    file_scenario(&mut h);
    open_form(&mut h, "Theme");
    show_key(&mut h, "background.opacity");
    let text = said(&h);
    assert!(
        text.contains(
            "Set in imports/theme.nss:6 , instead of themes/catppuccin-macchiato-blue.nss:6"
        ),
        "{text}"
    );
    assert!(text.contains("Now: "), "{text}");
    // An assignment that is overridden, gone to from somewhere else.
    select_at(&mut h, &macchiato(&td), "opacity");
    let text = said(&h);
    assert!(
        text.contains(
            "themes/catppuccin-macchiato-blue.nss:6 sets nothing: imports/theme.nss:6 wins"
        ),
        "{text}"
    );
    assert_eq!(chosen_row(&h, "Properties").as_deref(), Some("Opacity"));
}

#[test]
fn clear_and_new_keys_go_to() {
    let (td, mut h) = look();
    let (look, other) = (td.path().join("look.nss"), td.path().join("other.nss"));
    show_key(&mut h, "background.opacity");
    h.get_by_label("Clear Opacity").click();
    h.run();
    settle(&mut h);
    let cleared = LOOK.replace("\tbackground.opacity = 80\n", "");
    assert_eq!(text_of(&h, &look), cleared);
    // The key is still shown, with what counts now.
    assert_eq!(chosen_row(&h, "Properties").as_deref(), Some("Opacity"));
    assert!(said(&h).contains("Set in other.nss:1"), "{}", said(&h));
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    settle(&mut h);
    assert_eq!(text_of(&h, &look), LOOK);
    assert!(said(&h).contains("Set in look.nss:3"), "{}", said(&h));

    // The Delete key does the same from the list, and nothing else is selected then.
    list_row(&h, "Opacity").focus();
    h.run();
    h.key_press(Key::Delete);
    h.run();
    settle(&mut h);
    assert_eq!(text_of(&h, &look), cleared);
    assert_eq!(chosen_row(&h, "Properties").as_deref(), Some("Opacity"));

    // Where a key goes that is not set anywhere.
    let combo = |h: &H| {
        h.get_by_role_and_label(Role::ComboBox, "New keys go to")
            .value()
    };
    assert_eq!(combo(&h).as_deref(), Some("look.nss"));
    h.get_by_role_and_label(Role::ComboBox, "New keys go to")
        .click();
    h.run();
    h.get_by_role_and_label(Role::Button, "other.nss").click();
    h.run();
    assert_eq!(combo(&h).as_deref(), Some("other.nss"));
    let before = text_of(&h, &look);
    type_in_row(&mut h, "font.name", "font.name value", "Arial");
    assert!(
        text_of(&h, &other).contains("Arial"),
        "{}",
        text_of(&h, &other)
    );
    assert_eq!(text_of(&h, &look), before);
}

#[test]
fn the_menu_beside_the_theme_follows_the_value() {
    let (_td, mut h) = look();
    h.get_by_label("Menu preview").get_by_label("one");
    show_key(&mut h, "font.size");
    let height = |h: &H| {
        let menu = h.get_by_label("Menu preview");
        menu.get_by_label("one").rect().height()
    };
    let before = height(&h);
    h.get_by_label("font.size value").set_value_accesskit(40.0);
    h.run();
    settle(&mut h);
    assert!(height(&h) > before + 10.0, "{before} {}", height(&h));
    // What is behind it can be chosen here.
    h.get_by_role_and_label(Role::ComboBox, "Behind the menu");
    // Settings have no menu.
    open_form(&mut h, "Settings");
    assert!(h.query_by_label("Menu preview").is_none());
    assert!(h.query_by_label("Behind the menu").is_none());
}

#[test]
fn a_click_in_the_themes_menu_selects_nothing() {
    let (_td, mut h) = project(&[(
        "shell.nss",
        b"settings.showdelay = 0\nmenu(title='more') { item(title='inner') }\n",
    )]);
    file_scenario(&mut h);
    open_form(&mut h, "Theme");
    show_key(&mut h, "font.size");
    let at = |h: &H, name: &str| {
        let menu = h.get_by_label("Menu preview");
        menu.query_by_label(name).map(|n| n.rect().center())
    };
    let more = at(&h, "more").unwrap();
    for button in [egui::PointerButton::Primary, egui::PointerButton::Secondary] {
        h.hover_at(more);
        h.step();
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: more,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.step();
        }
        h.run();
        assert!(h.state().selection().is_none(), "{button:?}");
        assert!(!egui::Popup::is_any_open(&h.ctx), "{button:?}");
    }
    assert_eq!(chosen_row(&h, "Properties").as_deref(), Some("Size"));
    assert_eq!(h.state().tab(), nss_editor::app::Tab::Theme);
    // Pointing at it does what it does in the preview.
    assert!(at(&h, "inner").is_some());
}

#[test]
fn search_finds_a_key_in_any_group() {
    let (_td, mut h) = look();
    list_row(&h, "Background").click();
    h.run();
    let find = |h: &mut H, text: &str| {
        h.get_by_label("Search properties").focus();
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
        h.get_by_label("Search properties").type_text(text);
        h.run();
    };
    let names = |h: &H| -> Vec<String> {
        let found = rows(h, "Properties").into_iter();
        found.map(|(name, _)| name).collect()
    };
    // By its name, by how it is written, and by what it does; with the group.
    find(&mut h, "size");
    assert!(names(&h).contains(&"Size, Font".to_string()));
    assert!(names(&h).contains(&"Size, Shadow".to_string()));
    find(&mut h, "font.size");
    assert_eq!(names(&h), ["Size, Font"]);
    find(&mut h, "symbol.chevron.select");
    assert_eq!(names(&h)[0], "Chevron, selected, Symbols");
    find(&mut h, "invisible solid");
    assert!(names(&h).contains(&"Opacity, Background".to_string()));
    find(&mut h, "nothing has this");
    assert!(h.query_by_label("Nothing found.").is_some());

    // Down goes to what was found, and choosing keeps the search.
    find(&mut h, "font.size");
    h.key_press(Key::ArrowDown);
    h.run();
    assert_eq!(focused(&h), "Size, Font");
    assert!(h.query_by_label("font.size value").is_some());
    // Esc goes back and empties the search first.
    h.get_by_label("Search properties").focus();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(chosen_row(&h, "Groups").as_deref(), Some("Font"));
    assert_eq!(chosen_row(&h, "Properties").as_deref(), Some("Size"));
}

#[test]
fn a_key_that_is_not_set_is_set_where_it_is() {
    let (td, mut h) = look();
    let look = td.path().join("look.nss");
    show_key(&mut h, "border.enabled");
    assert!(said(&h).contains("Not set"), "{}", said(&h));
    assert!(h.query_by_label("Clear Border").is_none());
    // Looking writes nothing, nor does looking at it as an expression.
    for _ in 0..2 {
        h.get_by_label("Border as expression").click();
        h.run();
    }
    assert_untouched(&h);
    h.get_by_label("border.enabled value").click();
    h.run();
    let on = LOOK.replace("}\n", "\tborder.enabled = true\n}\n");
    assert_eq!(text_of(&h, &look), on);
    settle(&mut h);
    assert!(h.query_by_label("Clear Border").is_some());
    // What a widget starts with can be written as it is.
    show_key(&mut h, "border.size");
    h.get_by_label("Set Size").click();
    h.run();
    assert!(text_of(&h, &look).contains("\tborder.size = 0\n"));
}

#[test]
fn keys_that_shell_does_not_know_are_in_their_group() {
    let text = "theme\n{\n\tbackground.colr = #112233\n\twhat = 1\n}\n";
    let (td, mut h) = project(&[("shell.nss", text.as_bytes())]);
    open_form(&mut h, "Theme");
    assert_eq!(chosen_row(&h, "Groups").as_deref(), Some("General"));
    assert!(rows(&h, "Properties").contains(&("what".into(), "1".into())));
    list_row(&h, "Background").click();
    h.run();
    reach_row(&mut h, "background.colr");
    list_row(&h, "background.colr").click();
    h.run();
    let said = said(&h);
    assert!(said.contains("Shell doesn't know this key"), "{said}");
    h.get_by_label("background.colr value").focus();
    h.run();
    h.get_by_label("background.colr value").type_text("4");
    h.run();
    let path = td.path().join("shell.nss");
    assert_eq!(text_of(&h, &path), text.replace("#112233", "#1122334"));
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    settle(&mut h);
    h.get_by_label("Clear background.colr").click();
    h.run();
    settle(&mut h);
    assert_eq!(text_of(&h, &path), "theme\n{\n\twhat = 1\n}\n");
}

#[test]
fn a_file_with_errors_keeps_its_keys_and_takes_no_edit() {
    let (td, mut h) = look();
    let look = td.path().join("look.nss");
    let broken = format!("{LOOK}theme {{\n");
    change_on_disk(&mut h, &look, &broken);
    settle(&mut h);
    show_key(&mut h, "font.size");
    let text = said(&h);
    assert!(text.contains("look.nss has errors"), "{text}");
    assert!(text.contains("12"), "{text}");
    assert!(h.query_by_label("font.size value").is_none());
    assert!(h.query_by_label("Clear Size").is_none());
    list_row(&h, "Size").focus();
    h.run();
    h.key_press(Key::Delete);
    h.run();
    assert!(
        status_text(&h).contains("has errors"),
        "{}",
        status_text(&h)
    );
    assert_eq!(text_of(&h, &look), broken);
    // Once it can be, it is selected.
    change_on_disk(&mut h, &look, LOOK);
    settle(&mut h);
    assert!(h.query_by_label("font.size value").is_some());
    assert!(h.state().selection().is_some());
}

#[test]
fn a_link_opens_the_group_and_the_key() {
    let (td, mut h) = look();
    // From another tab, to a key far down in its group.
    let text = "theme.symbol.bullet.select.disabled = #010203\n";
    let other = td.path().join("other.nss");
    change_on_disk(&mut h, &other, text);
    settle(&mut h);
    for size in [egui::vec2(1200.0, 400.0), egui::vec2(640.0, 400.0)] {
        h.set_size(size);
        open_tab(&mut h, nss_editor::app::Tab::Rules);
        select_at(&mut h, &other, "theme.symbol");
        assert_eq!(h.state().tab(), nss_editor::app::Tab::Theme);
        h.get_by_label("Details panel")
            .get_by_label("bullet.select.disabled value");
        if size.x < 900.0 {
            h.get_by_label("Back to Symbols").click();
            h.run();
        } else {
            assert_eq!(chosen_row(&h, "Groups").as_deref(), Some("Symbols"));
        }
        let row = list_row(&h, "Bullet, selected, disabled").rect();
        assert!(row.top() > 80.0 && row.bottom() <= status_top(&h), "{row}");
    }
}

#[test]
fn the_keyboard_goes_through_the_columns_and_back() {
    let (_td, mut h) = look();
    list_row(&h, "General").focus();
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    assert_eq!(chosen_row(&h, "Groups").as_deref(), Some("Background"));
    h.key_press(Key::Enter);
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    let chosen = chosen_row(&h, "Properties").unwrap();
    assert_eq!(focused(&h), chosen);
    while focused(&h) != "Opacity" {
        h.key_press(Key::ArrowDown);
        h.run();
    }
    h.key_press(Key::Enter);
    h.run();
    assert!(
        focused(&h).starts_with("background.opacity value"),
        "{}",
        focused(&h)
    );
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(focused(&h), "Opacity");
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(focused(&h), "Background");
}

#[test]
fn a_narrow_window_has_one_column_at_a_time() {
    let (_td, mut h) = look();
    h.set_size(egui::vec2(640.0, 400.0));
    h.run();
    let there = |h: &H| {
        let list = |name| h.query_by_role_and_label(Role::ListBox, name).is_some();
        [
            list("Groups"),
            list("Properties"),
            h.query_by_label("Details panel").is_some(),
            h.query_by_label("Menu preview").is_some(),
        ]
    };
    assert_eq!(there(&h), [true, false, false, false]);
    list_row(&h, "Background").click();
    h.run();
    assert_eq!(there(&h), [false, true, false, false]);
    list_row(&h, "Opacity").click();
    h.run();
    assert_eq!(there(&h), [false, false, true, false]);
    h.get_by_label("See the menu").click();
    h.run();
    assert_eq!(there(&h), [false, false, false, true]);
    h.get_by_label("Back to Opacity").click();
    h.run();
    assert_eq!(there(&h), [false, false, true, false]);
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(there(&h), [false, true, false, false]);
    assert_eq!(focused(&h), "Opacity");
    h.get_by_label("Back to Theme").click();
    h.run();
    assert_eq!(there(&h), [true, false, false, false]);
    assert_eq!(focused(&h), "Background");
    // What a search finds takes the place of the groups.
    h.get_by_label("Search properties").focus();
    h.run();
    h.get_by_label("Search properties").type_text("opacity");
    h.run();
    assert_eq!(there(&h), [false, true, false, false]);
    list_row(&h, "Opacity, Background").click();
    h.run();
    h.get_by_label("Back to Found").click();
    h.run();
    assert_eq!(focused(&h), "Opacity, Background");
}

/// In the text, the statement at the caret has the same rows.
#[test]
fn a_statement_in_the_text_shows_its_keys() {
    let (td, mut h) = look();
    let look = td.path().join("look.nss");
    open_tab(&mut h, nss_editor::app::Tab::Text);
    select_at(&mut h, &look, "font.size");
    let form = h.get_by_label("Details panel");
    form.get_by_label("Clear Size");
    assert!(form.query_by_label("Clear Opacity").is_none());
    // The section itself has all it sets.
    select_at(&mut h, &look, "theme");
    let form = h.get_by_label("Details panel");
    form.get_by_label("Clear Size");
    form.get_by_label("Clear Opacity").click();
    h.run();
    settle(&mut h);
    assert_eq!(
        text_of(&h, &look),
        LOOK.replace("\tbackground.opacity = 80\n", "")
    );
}

/// The text that is selected; empty when nothing is.
fn selected(h: &H) -> String {
    let Some(sel) = h.state().selection() else {
        return String::new();
    };
    text_of(h, &sel.file)[sel.range].to_string()
}

const OPACITY: &str = "background.opacity = 80";

/// Makes `text` the text of `file`, as an edit.
fn write(h: &mut H, file: &Path, text: &str) {
    let len = rowan::TextSize::of(text_of(h, file).as_str());
    let edit = nss_model::edit::TextEdit {
        range: rowan::TextRange::up_to(len),
        insert: text.into(),
    };
    let kind = nss_editor::document::EditKind::Other;
    let result = h.state_mut().edit_file(file, kind, |_| vec![edit]);
    result.unwrap();
}

/// A link, a search result or a problem can go to a whole section. Its first key is shown then, and
/// is what the shortcuts act on.
#[test]
fn a_section_that_is_gone_to_acts_on_the_key_it_shows() {
    let without = LOOK.replace(&format!("\t{OPACITY}\n"), "");
    let command = egui::Modifiers::COMMAND;
    type Act = fn(&mut H);
    let acts: [(&str, Act, usize); 3] = [
        ("Delete", |h| h.key_press(Key::Delete), 0),
        ("cut", |h| h.event(egui::Event::Cut), 0),
        (
            "duplicate",
            |h| h.key_press_modifiers(egui::Modifiers::COMMAND, Key::D),
            2,
        ),
    ];
    for (name, act, left) in acts {
        let (td, mut h) = look();
        let look = td.path().join("look.nss");
        select_at(&mut h, &look, "theme");
        assert_eq!(chosen_row(&h, "Properties").as_deref(), Some("Opacity"));
        assert_eq!(selected(&h), OPACITY, "{name}");
        act(&mut h);
        h.run();
        let text = text_of(&h, &look);
        assert_eq!(text.matches(OPACITY).count(), left, "{name}: {text}");
        assert!(text.contains("font.size = 12"), "{name}: {text}");
        if left == 0 {
            assert_eq!(text, without, "{name}");
        }
        h.key_press_modifiers(command, Key::Z);
        h.run();
        assert_eq!(text_of(&h, &look), LOOK, "{name}");
    }
}

/// Also before the tab was drawn with it.
#[test]
fn a_section_is_never_deleted_in_its_place() {
    let (td, mut h) = look();
    let look = td.path().join("look.nss");
    let all = |h: &H, file: &Path| Selection {
        file: file.to_path_buf(),
        range: rowan::TextRange::up_to(rowan::TextSize::of(text_of(h, file).trim_end())),
    };
    let sel = all(&h, &look);
    h.state_mut().select(sel);
    h.state_mut().delete_selected();
    let without = LOOK.replace(&format!("\t{OPACITY}\n"), "");
    assert_eq!(text_of(&h, &look), without);
    // One that sets nothing shows no key, and nothing is selected.
    let empty = "theme\n{\n}\n";
    change_on_disk(&mut h, &td.path().join("other.nss"), empty);
    settle(&mut h);
    let other = td.path().join("other.nss");
    let sel = all(&h, &other);
    h.state_mut().select(sel);
    h.run();
    assert!(said(&h).contains("Choose a property"), "{}", said(&h));
    h.key_press(Key::Delete);
    h.run();
    assert_eq!(text_of(&h, &other), empty);
}

/// The row of the chosen key selects what sets it when that isn't the selection.
#[test]
fn a_click_on_the_chosen_key_selects_what_sets_it() {
    let (td, mut h) = look();
    show_key(&mut h, "background.opacity");
    h.get_by_label("Clear Opacity").click();
    h.run();
    settle(&mut h);
    assert_eq!(selected(&h), "");
    list_row(&h, "Opacity").click();
    h.run();
    assert_eq!(selected(&h), "theme.background.opacity = 40");
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    settle(&mut h);
    // One that is overridden, gone to on purpose, stays.
    select_at(&mut h, &td.path().join("other.nss"), "theme");
    assert_eq!(selected(&h), "theme.background.opacity = 40");
    list_row(&h, "Opacity").click();
    h.run();
    assert_eq!(selected(&h), "theme.background.opacity = 40");
    // A shortcut on its row acts on what counts now, once the selected one went.
    show_key(&mut h, "font.size");
    show_key(&mut h, "background.opacity");
    h.get_by_label("Clear Opacity").click();
    h.run();
    settle(&mut h);
    assert_eq!(selected(&h), "");
    list_row(&h, "Opacity").focus();
    h.run();
    h.key_press(Key::Delete);
    h.run();
    assert_eq!(text_of(&h, &td.path().join("other.nss")), "");
}

const UNUSED: &str =
    "theme\n{\n\tborder.size = 3\n\tbackground.opacity = 7\n\tbackground.colr = 1\n}\n";
const NOT_READ: &str = "unused.nss isn't read through shell.nss, so this sets nothing.";

/// `look`'s files and one that nothing imports.
fn with_unused() -> (tempfile::TempDir, H) {
    let (td, mut h) = project(&[
        ("shell.nss", b"import 'look.nss'\n"),
        ("look.nss", LOOK.as_bytes()),
        ("unused.nss", UNUSED.as_bytes()),
    ]);
    file_scenario(&mut h);
    settle(&mut h);
    (td, h)
}

#[test]
fn a_key_in_a_file_that_is_not_read_is_edited_where_it_is() {
    use nss_editor::app::Tab;
    let (td, mut h) = with_unused();
    let (look, unused) = (td.path().join("look.nss"), td.path().join("unused.nss"));
    for tab in [Tab::Theme, Tab::Text] {
        open_tab(&mut h, tab);
        select_at(&mut h, &unused, "border.size");
        assert_eq!(h.state().tab(), tab);
        let text = said(&h);
        assert!(text.contains(NOT_READ), "{tab:?}: {text}");
        assert!(!text.contains("Not set"), "{tab:?}: {text}");
        assert!(h.query_by_label("Set Size").is_none(), "{tab:?}");
        let set = |h: &mut H, value: f64| {
            h.get_by_label("Details panel")
                .get_by_label("border.size value")
                .set_value_accesskit(value);
            h.run();
            settle(h);
        };
        set(&mut h, 5.0);
        let changed = UNUSED.replace("border.size = 3", "border.size = 5");
        assert_eq!(text_of(&h, &unused), changed, "{tab:?}");
        set(&mut h, 3.0);
        // One that a file which is read sets as well: its own value, and what counts.
        select_at(&mut h, &unused, "background.opacity");
        let text = said(&h);
        assert!(text.contains(NOT_READ), "{tab:?}: {text}");
        assert!(text.contains("Set in look.nss:3"), "{tab:?}: {text}");
        h.get_by_label("Clear Opacity").click();
        h.run();
        settle(&mut h);
        let cleared = UNUSED.replace("\tbackground.opacity = 7\n", "");
        assert_eq!(text_of(&h, &unused), cleared, "{tab:?}");
        assert_eq!(text_of(&h, &look), LOOK, "{tab:?}");
        write(&mut h, &unused, UNUSED);
        settle(&mut h);
        assert_eq!(text_of(&h, &unused), UNUSED);
    }
    // Two of the same key in it: the one that is selected.
    let twice = "theme.border.size = 1\ntheme.border.size = 2\n";
    write(&mut h, &unused, twice);
    settle(&mut h);
    select_at(&mut h, &unused, "theme.border.size = 1");
    h.get_by_label("Clear Size").click();
    h.run();
    assert_eq!(text_of(&h, &unused), "theme.border.size = 2\n");
    // One that Shell doesn't know.
    write(&mut h, &unused, "theme.background.colr = 1\n");
    settle(&mut h);
    open_tab(&mut h, Tab::Theme);
    select_at(&mut h, &unused, "theme");
    let text = said(&h);
    assert!(text.contains(NOT_READ), "{text}");
    assert!(text.contains("Shell doesn't know this key"), "{text}");
}

/// The section as a whole in the text. A name that Shell doesn't know, half typed perhaps, is only
/// said there.
#[test]
fn a_section_in_a_file_that_is_not_read_shows_its_own_values() {
    let (td, mut h) = with_unused();
    let unused = td.path().join("unused.nss");
    open_tab(&mut h, nss_editor::app::Tab::Text);
    select_at(&mut h, &unused, "theme");
    let text = said(&h);
    assert_eq!(text.matches(NOT_READ).count(), 3, "{text}");
    assert!(!text.contains("Not set"), "{text}");
    assert!(text.contains("background.colr"), "{text}");
    assert!(text.contains("Shell doesn't know this key"), "{text}");
    assert!(h.query_by_label("background.colr value").is_none());
    h.get_by_label("Clear Size").click();
    h.run();
    assert_eq!(
        text_of(&h, &unused),
        UNUSED.replace("\tborder.size = 3\n", "")
    );
}

/// Whether a key is set is only known once the preview has caught up.
#[test]
fn a_key_is_not_called_unset_while_a_build_is_pending() {
    let (td, mut h) = look();
    let other = td.path().join("other.nss");
    show_key(&mut h, "border.size");
    assert!(said(&h).contains("Not set"));
    hold_refresh(&mut h);
    let text = format!("{}theme.border.size = 4\n", text_of(&h, &other));
    write(&mut h, &other, &text);
    h.run();
    let text = said(&h);
    assert!(!text.contains("Not set") && text.contains('…'), "{text}");
    assert!(h.query_by_label("Set Size").is_none());
    h.state_mut().workspace_mut().unwrap().refresh();
    h.run();
    settle(&mut h);
    assert!(said(&h).contains("Set in other.nss:2"), "{}", said(&h));
}

#[test]
fn a_section_in_the_text_says_which_of_its_keys_are_overridden() {
    let (td, mut h) = look();
    let other = td.path().join("other.nss");
    let text = "theme\n{\n\tbackground.opacity = 40\n\tborder.size = 1\n}\n";
    change_on_disk(&mut h, &other, text);
    settle(&mut h);
    open_tab(&mut h, nss_editor::app::Tab::Text);
    select_at(&mut h, &other, "theme");
    let form = said(&h);
    let line = "other.nss:3 sets nothing: look.nss:3 wins";
    assert_eq!(form.matches("sets nothing").count(), 1, "{form}");
    assert!(form.contains(line), "{form}");
    // Clear is of the value that is shown, and says where that is.
    h.get_by_label("Clear Opacity").hover();
    h.run();
    h.get_by_label("Take it out of look.nss");
    h.get_by_label("Clear Opacity").click();
    h.run();
    let look = td.path().join("look.nss");
    assert_eq!(
        text_of(&h, &look),
        LOOK.replace(&format!("\t{OPACITY}\n"), "")
    );
    assert_eq!(text_of(&h, &other), text);
}

#[test]
fn where_a_key_is_set_is_underlined() {
    let (_td, mut h) = look();
    show_key(&mut h, "background.opacity");
    let shapes = &h.output().shapes;
    for link in ["look.nss:3", "other.nss:1"] {
        let is_underlined = shapes.iter().any(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == link => {
                let sections = &t.galley.job.sections;
                sections.iter().all(|s| s.format.underline.width >= 1.0)
            }
            _ => false,
        });
        assert!(is_underlined, "{link}");
    }
}

/// 3:1 is what marks need.
#[test]
fn the_track_of_a_slider_stands_out() {
    let light = |c: egui::Color32| {
        let [r, g, b, _] = egui::Rgba::from(c).to_array();
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    let stops = "theme.background.gradient.stop = [[0, #ff0000, 50], [1, #0000ff, 50]]\n";
    for look in [Look::Light, Look::Dark] {
        let text = format!("settings.showdelay = 200\n{stops}");
        let (_td, mut h) = project(&[("shell.nss", text.as_bytes())]);
        h.state_mut().set_look(look);
        for (tab, key, name) in [
            ("Settings", "showdelay", "showdelay value"),
            ("Theme", "background.gradient.stop", "gradient stop opacity"),
        ] {
            open_form(&mut h, tab);
            show_key(&mut h, key);
            let slider = h.get_by_role_and_label(Role::Slider, name).rect();
            let track = h.output().shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Rect(r)
                    if slider.expand(1.0).contains_rect(r.rect)
                        && r.rect.width() > r.rect.height() * 4.0 =>
                {
                    Some(r.fill)
                }
                _ => None,
            });
            let panel = match look {
                Look::Dark => egui::Color32::from_rgb(0x23, 0x27, 0x2c),
                _ => egui::Color32::WHITE,
            };
            let (track, back) = (light(track.expect("a track")), light(panel));
            let ratio = track.max(back) / track.min(back);
            assert!(ratio >= 3.0, "{look:?} {tab}: {ratio:.2}");
        }
    }
}

/// Ctrl+Z can leave the key that is typed into unset, which is only sure with the next build.
#[test]
fn undo_keeps_the_editor_that_has_the_focus() {
    for built in [false, true] {
        let (td, mut h) = look();
        let look = td.path().join("look.nss");
        show_key(&mut h, "font.name");
        let field = |h: &H| h.query_by_label("font.name value").map(|n| n.is_focused());
        h.get_by_label("font.name value").focus();
        h.run();
        if !built {
            hold_refresh(&mut h);
        }
        h.get_by_label("font.name value").type_text("A");
        h.run();
        assert!(text_of(&h, &look).contains("font.name"));
        if built {
            settle(&mut h);
            hold_refresh(&mut h);
        }
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
        h.run();
        assert_eq!(text_of(&h, &look), LOOK, "built: {built}");
        assert_eq!(field(&h), Some(true), "built: {built}");
        h.state_mut().workspace_mut().unwrap().refresh();
        h.run();
        settle(&mut h);
        assert_eq!(field(&h), Some(true), "built: {built}");
        h.get_by_label("font.name value").type_text("B");
        h.run();
        assert!(text_of(&h, &look).contains("'B'") || text_of(&h, &look).contains("\"B\""));
    }
}

/// What is typed into one of them doesn't show in the other.
#[test]
fn two_statements_of_a_key_that_is_not_read_have_their_own_drafts() {
    let (td, mut h) = with_unused();
    let unused = td.path().join("unused.nss");
    let twice = "theme.font.size = 1\ntheme.font.size = 2\n";
    write(&mut h, &unused, twice);
    settle(&mut h);
    open_tab(&mut h, nss_editor::app::Tab::Theme);
    select_at(&mut h, &unused, "theme.font.size = 1");
    h.get_by_label("Size as expression").click();
    h.run();
    h.get_by_label("font.size value").focus();
    h.run();
    h.get_by_label("font.size value").type_text("+(");
    h.run();
    assert_eq!(text_of(&h, &unused), twice);
    let typed = |h: &H| {
        let field = h.get_by_label("font.size value").accesskit_node();
        field.value().unwrap_or_default()
    };
    assert!(typed(&h).contains("+("), "{}", typed(&h));
    select_at(&mut h, &unused, "theme.font.size = 2");
    assert!(!typed(&h).contains("+("), "{}", typed(&h));
    assert_eq!(text_of(&h, &unused), twice);
}

#[test]
fn a_section_that_sets_nothing_says_so() {
    let (td, mut h) = look();
    let other = td.path().join("other.nss");
    change_on_disk(&mut h, &other, "theme\n{\n}\n");
    settle(&mut h);
    select_at(&mut h, &other, "theme");
    assert!(said(&h).contains("Choose a property"), "{}", said(&h));
    let status = status_text(&h);
    assert!(
        status.contains("This theme section in other.nss sets nothing"),
        "{status}"
    );
}
