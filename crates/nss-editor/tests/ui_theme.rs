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

/// Waits out the workspace refresh (and the preview rebuild after it).
fn settle(harness: &mut H) {
    std::thread::sleep(Duration::from_millis(200));
    harness.run();
}

/// Opens the form of `entry` ("Theme" or "Settings"), which its tab shows.
fn open_form(harness: &mut H, entry: &str) {
    harness.get_by_role_and_label(Role::Tab, entry).click();
    harness.run();
}

/// Scrolls the control `label` of the key row `row` into view, then clicks it.
fn click_in_row(harness: &mut H, row: &str, label: &str) {
    harness
        .get_by_label("Inspector")
        .get_by_label(row)
        .get_by_label(label)
        .scroll_to_me();
    harness.run();
    harness
        .get_by_label("Inspector")
        .get_by_label(row)
        .get_by_label(label)
        .click();
    harness.run();
}

fn type_in_row(harness: &mut H, row: &str, field: &str, text: &str) {
    harness
        .get_by_label("Inspector")
        .get_by_label(row)
        .get_by_label(field)
        .scroll_to_me();
    harness.run();
    harness
        .get_by_label("Inspector")
        .get_by_label(row)
        .get_by_label(field)
        .focus();
    harness.run();
    harness
        .get_by_label("Inspector")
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
    harness
        .get_by_label("Image picker")
        .get_by_label("Cancel")
        .click();
    harness.run();
    assert!(harness.query_by_label("Image picker").is_none());
    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label("Inspector").is_some());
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
        // The section's form, not the read-only grid.
        assert!(
            harness
                .get_by_label("Inspector")
                .query_by_label("New keys go to:")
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
    harness
        .get_by_label("Image picker")
        .get_by_label("Swatch")
        .click();
    harness.run();
    harness
        .get_by_label("Image picker")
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
    let inspector = harness.get_by_label("Inspector");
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
    assert!(row.query_by_label("overrides").is_some());
    assert!(
        row.query_by_label("themes/catppuccin-macchiato-blue.nss:6")
            .is_some()
    );

    // `normal-disabled` and `normal.disabled` are one row, sourced from the theme file.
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
    let row = harness
        .get_by_label("Inspector")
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
        .get_by_label("Inspector")
        .get_by_label("new keys target")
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
    let path = theme_file(&td);
    let before = text_of(&harness, &path);
    harness
        .get_by_label("Inspector")
        .get_by_label("font.size")
        .get_by_label("font.size value")
        .scroll_to_me();
    harness.run();
    let rect = harness
        .get_by_label("Inspector")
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
            .get_by_label("Inspector")
            .query_by_label("background.opacity")
            .is_some()
    );
}

#[test]
fn settings_showdelay_drives_preview() {
    let (_td, mut harness) = fixture();
    file_scenario(&mut harness);
    open_form(&mut harness, "Settings");
    harness
        .get_by_label("Inspector")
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

/// Focuses the field `field` of row `row` and types `text`, stepping single frames only (no
/// refresh comes in between).
fn type_quickly(harness: &mut H, row: &str, field: &str, text: &str) {
    harness
        .get_by_label("Inspector")
        .get_by_label(row)
        .get_by_label(field)
        .focus();
    harness.step();
    harness
        .get_by_label("Inspector")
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
fn editing_above_the_selected_key_keeps_the_form() {
    // `font.size` sits above the selected `font.name`: typing into it moves `font.name`.
    let text = "theme{\n\tfont.size = 12\n\tfont.name = \"Arial\"\n}\n";
    let (td, mut harness) = project(&[("shell.nss", text.as_bytes())]);
    let path = td.path().join("shell.nss");
    file_scenario(&mut harness);
    select_at(&mut harness, &path, "font.name");
    click_in_row(&mut harness, "font.size", "Size as expression");
    for ch in ["3", "4", "5"] {
        type_in_row(&mut harness, "font.size", "font.size value", ch);
        settle(&mut harness);
        // Still ƒx: the switch was not forgotten when `font.name` moved.
        let fx = harness
            .get_by_label("Inspector")
            .get_by_label("font.size")
            .get_by_label("Size as expression")
            .accesskit_node()
            .toggled();
        assert_eq!(fx, Some(Toggled::True), "{}", text_of(&harness, &path));
    }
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
        .get_by_label("Inspector")
        .get_by_label("new keys target")
        .click();
    harness.run();
    // The combo's entry, not the file tree's row of the same name.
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
        .get_by_label("Inspector")
        .get_by_label("new keys target")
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
        .get_by_label("Inspector")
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
                .get_by_label("Inspector")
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
        .get_by_label("Inspector")
        .get_by_label(row)
        .get_by_label("gradient stop 1")
        .scroll_to_me();
    harness.run();
    let start = harness
        .get_by_label("Inspector")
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
        h.get_by_label("Inspector")
            .get_by_label(row)
            .get_by_label("gradient stop 2")
            .rect()
            .center()
    };
    harness
        .get_by_label("Inspector")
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

#[test]
fn gradient_stop_moves_with_the_arrow_keys() {
    let (td, mut harness) = gradient_project(GRADIENT);
    let path = td.path().join("shell.nss");
    let stop = |h: &H| {
        h.get_by_label("Inspector")
            .get_by_label("gradient stop 1")
            .accesskit_node()
            .numeric_value()
    };
    harness
        .get_by_label("Inspector")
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
            let row = h.get_by_label("Inspector");
            let row = row.get_by_label("background.gradient.stop");
            outlines(h, row.get_by_label(name).rect())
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

#[test]
fn the_selected_key_has_a_line() {
    let (td, mut harness) = project(&[(
        "shell.nss",
        b"theme{\n\tfont.size = 12\n\tfont.name = \"Arial\"\n}\n",
    )]);
    file_scenario(&mut harness);
    select_at(&mut harness, &td.path().join("shell.nss"), "font.size");
    let line = harness
        .ctx
        .global_style()
        .visuals
        .widgets
        .inactive
        .bg_stroke;
    let marked = |key: &str| {
        let row = harness.get_by_label("Inspector").get_by_label(key);
        let value = row.get_by_label(&format!("{key} value")).rect().expand(1.0);
        harness.output().shapes.iter().any(|s| {
            matches!(&s.shape, egui::Shape::Rect(r)
                if r.stroke == line && r.rect.contains_rect(value))
        })
    };
    assert!(marked("font.size"));
    assert!(!marked("font.name"));
}
