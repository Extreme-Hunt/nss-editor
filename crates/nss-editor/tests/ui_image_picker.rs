//! The image picker: opened from an image field's "…" button on the tab of the current value,
//! it writes the chosen image as one edit on OK and nothing on Cancel.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::Selection;
use nss_model::locate::entry_at;
use nss_model::project::SourceFile;
use rowan::TextSize;

const TABS: [&str; 5] = ["Icons", "Glyphs", "File", "SVG", "Swatch"];
const COMMIT: &str = "item(title='commit'";

fn file(td: &tempfile::TempDir, name: &str) -> PathBuf {
    td.path().join("imports").join(name)
}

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

fn file_scenario(harness: &mut H) {
    harness.state_mut().set_scenario("File");
    harness.run();
}

/// Selects the entry starting at the first occurrence of `needle` in `path`.
fn select_at(harness: &mut H, path: &Path, needle: &str) {
    let app = harness.state_mut();
    let doc = app.workspace_mut().unwrap().doc_mut(path).unwrap();
    let at = doc.text().find(needle).expect(needle);
    let offset = TextSize::new(u32::try_from(at).unwrap());
    let entry = entry_at(&doc.parsed().root, offset).unwrap();
    assert_eq!(entry.syntax().text_range().start(), offset, "{needle}");
    let range = entry.syntax().text_range();
    app.select(Selection {
        file: path.to_path_buf(),
        range,
    });
    harness.run();
}

/// Clicks the "…" of the inspector row `row`.
fn open_picker(harness: &mut H, row: &str) {
    harness
        .get_by_label("Inspector")
        .get_by_label(row)
        .get_by_label("pick image")
        .scroll_to_me();
    harness.run();
    harness
        .get_by_label("Inspector")
        .get_by_label(row)
        .get_by_label("pick image")
        .click();
    harness.run();
    assert!(harness.query_by_label("Image picker").is_some());
}

fn click_in_picker(harness: &mut H, label: &str) {
    harness
        .get_by_label("Image picker")
        .get_by_label(label)
        .click();
    harness.run();
}

fn type_in_picker(harness: &mut H, label: &str, text: &str) {
    harness
        .get_by_label("Image picker")
        .get_by_label(label)
        .focus();
    harness.run();
    harness
        .get_by_label("Image picker")
        .get_by_label(label)
        .type_text(text);
    harness.run();
}

/// The selected tab's name.
fn selected_tab(harness: &H) -> &'static str {
    let picker = harness.get_by_label("Image picker");
    TABS.into_iter()
        .find(|t| picker.get_by_label(t).accesskit_node().toggled() == Some(Toggled::True))
        .expect("a selected tab")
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

fn undo(harness: &mut H, path: &Path) -> bool {
    let ws = harness.state_mut().workspace_mut().unwrap();
    ws.doc_mut(path).unwrap().undo()
}

/// The user fixture with the commit item's image written as `image`.
fn fixture_with_commit_image(image: &str) -> (tempfile::TempDir, H) {
    let td = tempfile::tempdir().unwrap();
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user"),
        td.path(),
    );
    let path = file(&td, "develop.nss");
    let text = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
    let from = r"item(title='commit'     image=\uE115 ";
    assert!(text.contains(from));
    let text = text.replace(from, &format!("item(title='commit'     image={image} "));
    std::fs::write(&path, text).unwrap();
    let mut harness = harness(td.path());
    file_scenario(&mut harness);
    (td, harness)
}

#[test]
fn picker_cancel_never_edits() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    select_at(&mut harness, &file(&td, "develop.nss"), COMMIT);
    open_picker(&mut harness, "image");
    // `\uE115` opens on the Glyphs tab.
    assert_eq!(selected_tab(&harness), "Glyphs");
    for tab in TABS {
        click_in_picker(&mut harness, tab);
        assert_eq!(selected_tab(&harness), tab);
    }
    click_in_picker(&mut harness, "Cancel");
    assert!(harness.query_by_label("Image picker").is_none());
    assert_untouched(&harness);
}

#[test]
fn picker_ok_without_a_change_never_edits() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    select_at(&mut harness, &file(&td, "develop.nss"), COMMIT);
    open_picker(&mut harness, "image");
    click_in_picker(&mut harness, "OK");
    assert!(harness.query_by_label("Image picker").is_none());
    // An SVG declaration, as written over several lines.
    select_at(&mut harness, &file(&td, "images.nss"), "@cut=");
    open_picker(&mut harness, "value");
    click_in_picker(&mut harness, "OK");
    assert_untouched(&harness);
}

#[test]
fn picker_ok_keeps_an_out_of_range_size() {
    for (image, tab) in [
        ("image.rect(#ff8800, 300)", "Swatch"),
        (r"[\uE115, #fff, 300]", "Glyphs"),
    ] {
        let (td, mut harness) = fixture_with_commit_image(image);
        select_at(&mut harness, &file(&td, "develop.nss"), COMMIT);
        open_picker(&mut harness, "image");
        assert_eq!(selected_tab(&harness), tab, "{image}");
        // A few frames with the picker open: drawing alone changes nothing.
        for _ in 0..3 {
            harness.run();
        }
        click_in_picker(&mut harness, "OK");
        assert!(harness.query_by_label("Image picker").is_none());
        assert_untouched(&harness);
    }
}

#[test]
fn picker_writes_glyph() {
    let (td, mut harness) = fixture_with_commit_image("icon.copy");
    let path = file(&td, "develop.nss");
    let before = text_of(&harness, &path);
    select_at(&mut harness, &path, COMMIT);
    open_picker(&mut harness, "image");
    assert_eq!(selected_tab(&harness), "Icons");
    click_in_picker(&mut harness, "Glyphs");
    click_in_picker(&mut harness, "glyph font");
    // The combo's entry (the last of that name: the button shows it too).
    harness
        .query_all_by_label("Segoe Fluent Icons")
        .last()
        .expect("Segoe Fluent Icons in the combo")
        .click_accesskit();
    harness.run();
    type_in_picker(&mut harness, "glyph code", "E115");
    click_in_picker(&mut harness, "OK");
    assert!(harness.query_by_label("Image picker").is_none());
    let text = text_of(&harness, &path);
    assert!(
        text.contains(r"item(title='commit'     image=\uE115  cmd-line"),
        "{text}"
    );
    // One undo step.
    assert!(undo(&mut harness, &path));
    assert_eq!(text_of(&harness, &path), before);
    assert!(!undo(&mut harness, &path));
}

#[test]
fn picker_file_index() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    let path = file(&td, "develop.nss");
    let before = text_of(&harness, &path);
    select_at(&mut harness, &path, COMMIT);
    open_picker(&mut harness, "image");
    click_in_picker(&mut harness, "File");
    type_in_picker(&mut harness, "file path", r"C:\Windows\explorer.exe");
    harness
        .get_by_label("Image picker")
        .get_by_label("file index")
        .set_value_accesskit(2.0);
    harness.run();
    click_in_picker(&mut harness, "OK");
    let text = text_of(&harness, &path);
    assert!(
        text.contains(r"item(title='commit'     image='C:\Windows\explorer.exe,2'  cmd-line"),
        "{text}"
    );
    // One undo step.
    assert!(undo(&mut harness, &path));
    assert_eq!(text_of(&harness, &path), before);
    assert!(!undo(&mut harness, &path));
}

#[test]
fn picker_writes_an_svg_file() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    let path = file(&td, "develop.nss");
    select_at(&mut harness, &path, COMMIT);
    open_picker(&mut harness, "image");
    click_in_picker(&mut harness, "File");
    type_in_picker(&mut harness, "file path", r"C:\icons\git.svg");
    click_in_picker(&mut harness, "OK");
    let text = text_of(&harness, &path);
    assert!(
        text.contains(r"item(title='commit'     image=image.svgf('C:\icons\git.svg')  cmd-line"),
        "{text}"
    );
    // It reads back as that file: the picker opens on the File tab with the path.
    open_picker(&mut harness, "image");
    assert_eq!(selected_tab(&harness), "File");
    assert_eq!(
        harness
            .get_by_label("Image picker")
            .get_by_label("file path")
            .value()
            .as_deref(),
        Some(r"C:\icons\git.svg")
    );
}

#[test]
fn picker_opens_on_the_current_value() {
    for (image, tab) in [
        ("icon.copy", "Icons"),
        (r"[\uE115, #fff]", "Glyphs"),
        (r"'C:\Windows\explorer.exe,2'", "File"),
        ("'<svg/>'", "SVG"),
        ("image.rect(#ff8800, 16)", "Swatch"),
    ] {
        let (td, mut harness) = fixture_with_commit_image(image);
        select_at(&mut harness, &file(&td, "develop.nss"), COMMIT);
        open_picker(&mut harness, "image");
        assert_eq!(selected_tab(&harness), tab, "{image}");
    }
    // The file tab shows the path and the index.
    let (td, mut harness) = fixture_with_commit_image(r"'C:\Windows\explorer.exe,2'");
    select_at(&mut harness, &file(&td, "develop.nss"), COMMIT);
    open_picker(&mut harness, "image");
    let picker = harness.get_by_label("Image picker");
    assert_eq!(
        picker.get_by_label("file path").value().as_deref(),
        Some(r"C:\Windows\explorer.exe")
    );
    assert_eq!(
        picker
            .get_by_label("file index")
            .accesskit_node()
            .numeric_value(),
        Some(2.0)
    );
}

#[test]
fn picker_writes_an_image_declaration() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    let path = file(&td, "images.nss");
    select_at(&mut harness, &path, "@cut=");
    open_picker(&mut harness, "value");
    assert_eq!(selected_tab(&harness), "SVG");
    click_in_picker(&mut harness, "Swatch");
    click_in_picker(&mut harness, "swatch size");
    harness
        .get_by_label("Image picker")
        .get_by_label("swatch size value")
        .set_value_accesskit(16.0);
    harness.run();
    click_in_picker(&mut harness, "OK");
    let text = text_of(&harness, &path);
    assert!(text.contains("\n@cut=image.rect(#"), "{text}");
    assert!(text.contains(", 16)\n\n@paste="), "{text}");
    assert!(undo(&mut harness, &path));
    assert!(!undo(&mut harness, &path));
}

#[test]
fn picker_icons_are_bounded() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    select_at(&mut harness, &file(&td, "develop.nss"), COMMIT);
    open_picker(&mut harness, "image");
    click_in_picker(&mut harness, "Icons");
    let mut last = harness.state().icon_raster_attempts();
    let mut quiet = 0;
    for _ in 0..200 {
        harness.step();
        let now = harness.state().icon_raster_attempts();
        assert!(now - last <= 16, "{} new images in one frame", now - last);
        quiet = if now == last { quiet + 1 } else { 0 };
        last = now;
        if quiet > 3 {
            break;
        }
    }
    assert!(quiet > 3, "the icons never finished");
    // The fixture's SVG declarations were drawn.
    assert!(last > 16, "{last}");
}

/// The document behind the picker, with an unsaved edit, and the picker open on `COMMIT`'s image.
fn edited_behind_the_picker() -> (tempfile::TempDir, H, PathBuf, String) {
    let (td, mut harness) = fixture_with_commit_image("icon.copy");
    let path = file(&td, "develop.nss");
    harness.state_mut().open_file(&path);
    harness.run();
    type_in_editor(&mut harness, " ");
    select_at(&mut harness, &path, COMMIT);
    settle(&mut harness);
    let text = text_of(&harness, &path);
    open_picker(&mut harness, "image");
    (td, harness, path, text)
}

#[test]
fn shortcuts_do_nothing_behind_the_picker() {
    let (_td, mut harness, path, text) = edited_behind_the_picker();
    let saved = std::fs::read(&path).unwrap();
    for (modifiers, key) in [
        (Modifiers::NONE, Key::Delete),
        (Modifiers::COMMAND, Key::Z),
        (Modifiers::COMMAND, Key::S),
        (Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S),
        (Modifiers::SHIFT.plus(Modifiers::ALT), Key::F),
    ] {
        harness.key_press_modifiers(modifiers, key);
        harness.run();
        assert_eq!(text_of(&harness, &path), text, "{key:?}");
        assert_eq!(std::fs::read(&path).unwrap(), saved, "{key:?}");
        assert!(harness.query_by_label("Image picker").is_some(), "{key:?}");
    }
    // Once it is closed they act again.
    click_in_picker(&mut harness, "Cancel");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
    assert_ne!(std::fs::read(&path).unwrap(), saved);
}

#[test]
fn undo_in_the_picker_undoes_its_own_text() {
    let (_td, mut harness, path, text) = edited_behind_the_picker();
    let filter = |h: &H| {
        h.get_by_label("Image picker")
            .get_by_label("icon filter")
            .value()
    };
    // The filter has the focus from the start.
    harness.event(egui::Event::Text("cop".into()));
    harness.run();
    assert_eq!(filter(&harness).as_deref(), Some("cop"));
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    assert_eq!(filter(&harness).as_deref().unwrap_or(""), "");
    assert_eq!(text_of(&harness, &path), text);
}

/// Another program removes the entry the picker was opened for: the next entry now starts where
/// it did, and must not get the image.
#[test]
fn picker_closes_when_its_file_changes() {
    let (td, mut harness) = fixture_with_commit_image("icon.copy");
    let path = file(&td, "develop.nss");
    select_at(&mut harness, &path, COMMIT);
    open_picker(&mut harness, "image");
    let text = text_of(&harness, &path);
    let at = text.find(COMMIT).unwrap();
    let next = at + text[at..].find("item(title='amend'").unwrap();
    let without = format!("{}{}", &text[..at], &text[next..]);
    change_on_disk(&mut harness, &path, &without);
    settle(&mut harness);
    assert!(harness.query_by_label("Image picker").is_none());
    assert!(status_text(&harness).contains("the image picker closed"));
    assert_eq!(text_of(&harness, &path), without);
    // The shortcuts are not stuck behind a picker nobody sees.
    harness.state_mut().open_file(&path);
    harness.run();
    type_in_editor(&mut harness, "x");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
    assert!(
        !harness
            .state()
            .workspace()
            .unwrap()
            .doc(&path)
            .unwrap()
            .is_dirty()
    );
}

#[test]
fn picker_cells_tell_their_state() {
    let (td, mut harness) = fixture_with_commit_image("icon.copy");
    select_at(&mut harness, &file(&td, "develop.nss"), COMMIT);
    open_picker(&mut harness, "image");
    // The built-in icon and the project's own `@copy`: one of them is the value.
    type_in_picker(&mut harness, "icon filter", "copy");
    let picker = harness.get_by_label("Image picker");
    let cells: Vec<_> = picker.query_all_by_label("copy").collect();
    assert_eq!(cells.len(), 2);
    for cell in &cells {
        assert_eq!(cell.accesskit_node().role(), Role::Button);
    }
    let selected = |c: &&_| NodeT::accesskit_node(*c).toggled() == Some(Toggled::True);
    assert_eq!(cells.iter().filter(selected).count(), 1);
    // Its fill alone is too faint to see.
    let line = harness
        .ctx
        .global_style()
        .visuals
        .widgets
        .inactive
        .bg_stroke;
    for cell in &cells {
        let lines = outlines(&harness, cell.rect());
        assert_eq!(lines.contains(&line), selected(&cell));
    }
}

#[test]
fn focus_returns_after_the_picker() {
    let (td, mut harness) = fixture();
    select_at(&mut harness, &file(&td, "develop.nss"), COMMIT);
    harness
        .get_by_label("Inspector")
        .get_by_label("image")
        .get_by_label("pick image")
        .focus();
    harness.run();
    let button = harness.ctx.memory(|m| m.focused());
    harness.key_press(Key::Enter);
    harness.run();
    assert!(harness.query_by_label("Image picker").is_some());
    harness.key_press(Key::Escape);
    harness.run();
    assert!(harness.query_by_label("Image picker").is_none());
    assert_eq!(harness.ctx.memory(|m| m.focused()), button);
}

/// Behind the picker, the keys that duplicate, move, cut and paste entries do nothing to them.
#[test]
fn entry_keys_do_nothing_behind_the_picker() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    select_at(&mut harness, &file(&td, "develop.nss"), COMMIT);
    let before = active_text(&harness);
    open_picker(&mut harness, "image");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::D);
    harness.key_press_modifiers(Modifiers::ALT, Key::ArrowDown);
    harness.event(eframe::egui::Event::Cut);
    harness.event(eframe::egui::Event::Paste("separator".into()));
    harness.run();
    assert_eq!(active_text(&harness), before);
}
