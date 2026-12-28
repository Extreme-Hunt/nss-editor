//! The icon picker: a page opened from an image field's "…" button, with the kind of the current
//! value chosen. It writes the chosen image as one edit on "Use this icon" and nothing on Cancel.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Node;
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::Selection;
use nss_model::locate::entry_at;
use nss_model::project::SourceFile;
use rowan::TextSize;

const KINDS: [&str; 5] = ["Icons", "Glyphs", "File", "SVG", "Swatch"];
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
    show_form(harness);
    harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label("pick image")
        .scroll_to_me();
    harness.run();
    harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label("pick image")
        .click();
    harness.run();
    assert!(icon_page(harness).is_some());
}

fn click_in_picker(harness: &mut H, label: &str) {
    icon_page(harness).unwrap().get_by_label(label).click();
    harness.run();
}

fn type_in_picker(harness: &mut H, label: &str, text: &str) {
    icon_page(harness).unwrap().get_by_label(label).focus();
    harness.run();
    icon_page(harness)
        .unwrap()
        .get_by_label(label)
        .type_text(text);
    harness.run();
}

/// The chosen kind's name.
fn selected_kind(harness: &H) -> &'static str {
    let kinds = harness.get_by_label("Kinds of icons");
    KINDS
        .into_iter()
        .find(|k| kinds.get_by_label(k).accesskit_node().is_selected() == Some(true))
        .expect("a chosen kind")
}

fn click_kind(harness: &mut H, kind: &str) {
    harness
        .get_by_label("Kinds of icons")
        .get_by_label(kind)
        .click();
    harness.run();
}

/// Whether the page says `line`.
fn says(harness: &H, line: &str) -> bool {
    let page = icon_page(harness).unwrap();
    let mut all = page.children_recursive();
    all.any(|n| n.accesskit_node().value().as_deref() == Some(line))
}

const USE: &str = "Use this icon";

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
    // `\uE115` is a glyph.
    assert_eq!(selected_kind(&harness), "Glyphs");
    for kind in KINDS {
        click_kind(&mut harness, kind);
        assert_eq!(selected_kind(&harness), kind);
    }
    click_in_picker(&mut harness, "Cancel");
    assert!(icon_page(&harness).is_none());
    assert_untouched(&harness);
}

#[test]
fn use_without_a_change_never_edits() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    select_at(&mut harness, &file(&td, "develop.nss"), COMMIT);
    open_picker(&mut harness, "image");
    click_in_picker(&mut harness, USE);
    assert!(icon_page(&harness).is_none());
    // An SVG declaration, as written over several lines.
    select_at(&mut harness, &file(&td, "images.nss"), "@cut=");
    open_picker(&mut harness, "value");
    click_in_picker(&mut harness, USE);
    assert_untouched(&harness);
}

#[test]
fn use_keeps_an_out_of_range_size() {
    for (image, kind) in [
        ("image.rect(#ff8800, 300)", "Swatch"),
        (r"[\uE115, #fff, 300]", "Glyphs"),
    ] {
        let (td, mut harness) = fixture_with_commit_image(image);
        select_at(&mut harness, &file(&td, "develop.nss"), COMMIT);
        open_picker(&mut harness, "image");
        assert_eq!(selected_kind(&harness), kind, "{image}");
        // A few frames with the picker open: drawing alone changes nothing.
        for _ in 0..3 {
            harness.run();
        }
        click_in_picker(&mut harness, USE);
        assert!(icon_page(&harness).is_none());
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
    assert_eq!(selected_kind(&harness), "Icons");
    click_kind(&mut harness, "Glyphs");
    click_in_picker(&mut harness, "glyph font");
    // The combo's entry (the last of that name: the button shows it too).
    harness
        .query_all_by_label("Segoe Fluent Icons")
        .last()
        .expect("Segoe Fluent Icons in the combo")
        .click_accesskit();
    harness.run();
    type_in_picker(&mut harness, "glyph code", "E115");
    click_in_picker(&mut harness, USE);
    assert!(icon_page(&harness).is_none());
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
    click_kind(&mut harness, "File");
    type_in_picker(&mut harness, "file path", r"C:\Windows\explorer.exe");
    icon_page(&harness)
        .unwrap()
        .get_by_label("file index")
        .set_value_accesskit(2.0);
    harness.run();
    click_in_picker(&mut harness, USE);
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
fn the_arrow_keys_step_the_file_index() {
    let (td, mut harness) = fixture_with_commit_image(r"'C:\Windows\explorer.exe,2'");
    select_at(&mut harness, &file(&td, "develop.nss"), COMMIT);
    open_picker(&mut harness, "image");
    let index = |h: &H| {
        let page = icon_page(h).unwrap();
        let field = page.get_by_label("file index");
        field.accesskit_node().numeric_value()
    };
    icon_page(&harness)
        .unwrap()
        .get_by_label("file index")
        .focus();
    harness.run();
    for (key, now) in [
        (Key::ArrowUp, 3.0),
        (Key::ArrowDown, 2.0),
        (Key::ArrowDown, 1.0),
    ] {
        harness.key_press(key);
        harness.run();
        assert_eq!(index(&harness), Some(now));
    }
}

#[test]
fn picker_writes_an_svg_file() {
    let (td, mut harness) = fixture();
    file_scenario(&mut harness);
    let path = file(&td, "develop.nss");
    select_at(&mut harness, &path, COMMIT);
    open_picker(&mut harness, "image");
    click_kind(&mut harness, "File");
    type_in_picker(&mut harness, "file path", r"C:\icons\git.svg");
    click_in_picker(&mut harness, USE);
    let text = text_of(&harness, &path);
    assert!(
        text.contains(r"item(title='commit'     image=image.svgf('C:\icons\git.svg')  cmd-line"),
        "{text}"
    );
    // It reads back as that file: the picker opens on files, with the path.
    open_picker(&mut harness, "image");
    assert_eq!(selected_kind(&harness), "File");
    assert_eq!(
        icon_page(&harness)
            .unwrap()
            .get_by_label("file path")
            .value()
            .as_deref(),
        Some(r"C:\icons\git.svg")
    );
}

#[test]
fn picker_opens_on_the_current_value() {
    for (image, kind) in [
        ("icon.copy", "Icons"),
        (r"[\uE115, #fff]", "Glyphs"),
        (r"'C:\Windows\explorer.exe,2'", "File"),
        ("'<svg/>'", "SVG"),
        ("image.rect(#ff8800, 16)", "Swatch"),
    ] {
        let (td, mut harness) = fixture_with_commit_image(image);
        select_at(&mut harness, &file(&td, "develop.nss"), COMMIT);
        open_picker(&mut harness, "image");
        assert_eq!(selected_kind(&harness), kind, "{image}");
    }
    // It shows the path and the index.
    let (td, mut harness) = fixture_with_commit_image(r"'C:\Windows\explorer.exe,2'");
    select_at(&mut harness, &file(&td, "develop.nss"), COMMIT);
    open_picker(&mut harness, "image");
    let picker = icon_page(&harness).unwrap();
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
    assert_eq!(selected_kind(&harness), "SVG");
    click_kind(&mut harness, "Swatch");
    click_in_picker(&mut harness, "swatch size");
    icon_page(&harness)
        .unwrap()
        .get_by_label("swatch size value")
        .set_value_accesskit(16.0);
    harness.run();
    click_in_picker(&mut harness, USE);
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
    click_kind(&mut harness, "Icons");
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
fn no_key_reaches_the_entry_or_text_behind_a_page() {
    let (_td, mut harness, path, text) = edited_behind_the_picker();
    let saved = std::fs::read(&path).unwrap();
    for (modifiers, key) in [
        (Modifiers::NONE, Key::Delete),
        (Modifiers::COMMAND, Key::Z),
        (Modifiers::COMMAND, Key::Y),
        (Modifiers::COMMAND, Key::V),
        (Modifiers::COMMAND, Key::D),
        (Modifiers::COMMAND, Key::Num2),
        (Modifiers::ALT, Key::ArrowDown),
        (Modifiers::SHIFT.plus(Modifiers::ALT), Key::F),
    ] {
        harness.key_press_modifiers(modifiers, key);
        harness.run();
        assert_eq!(text_of(&harness, &path), text, "{key:?}");
        assert_eq!(std::fs::read(&path).unwrap(), saved, "{key:?}");
        assert!(icon_page(&harness).is_some(), "{key:?}");
    }
    // Saving is not about what is behind it.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
    assert_ne!(std::fs::read(&path).unwrap(), saved);
    assert!(icon_page(&harness).is_some());
    // Once it is closed they act again.
    click_in_picker(&mut harness, "Cancel");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    assert_ne!(text_of(&harness, &path), text);
}

#[test]
fn undo_in_the_picker_undoes_its_own_text() {
    let (_td, mut harness, path, text) = edited_behind_the_picker();
    let filter = |h: &H| icon_page(h).unwrap().get_by_label("icon filter").value();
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
    assert!(icon_page(&harness).is_none());
    assert!(status_text(&harness).contains("\"Icon for 'commit'\" closed"));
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
    let picker = icon_page(&harness).unwrap();
    let cells: Vec<_> = picker.query_all_by_label("copy").collect();
    assert_eq!(cells.len(), 2);
    for cell in &cells {
        assert_eq!(cell.accesskit_node().role(), Role::Button);
    }
    let selected = |c: &&_| NodeT::accesskit_node(*c).toggled() == Some(Toggled::True);
    assert_eq!(cells.iter().filter(selected).count(), 1);
    // Its fill alone is too faint to see: the others have the line of any button, for they are.
    let button = harness.ctx.global_style().visuals.widgets.inactive;
    for cell in &cells {
        let lines = outlines(&harness, cell.rect());
        assert!(!lines.is_empty());
        assert_eq!(!lines.contains(&button.bg_stroke), selected(&cell));
    }
}

#[test]
fn focus_returns_after_the_picker() {
    let (td, mut harness) = fixture();
    select_at(&mut harness, &file(&td, "develop.nss"), COMMIT);
    harness
        .get_by_label("Details panel")
        .get_by_label("image")
        .get_by_label("pick image")
        .focus();
    harness.run();
    let button = harness.ctx.memory(|m| m.focused());
    harness.key_press(Key::Enter);
    harness.run();
    assert!(icon_page(&harness).is_some());
    harness.key_press(Key::Escape);
    harness.run();
    assert!(icon_page(&harness).is_none());
    assert_eq!(harness.ctx.memory(|m| m.focused()), button);
    // Back is the same.
    harness.key_press(Key::Enter);
    harness.run();
    click_in_picker(&mut harness, "Back");
    assert!(icon_page(&harness).is_none());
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

// ---- what the page shows ----

/// An item with a glyph, one without and a rule, in a menu for files.
const SMALL: &str = "menu(title='Tools')\n{\n\titem(title='One' image=\\uE115 cmd='a')\n\titem(title='Two' cmd='b')\n\titem(title='Hidden' where=0 image=\\uE115)\n}\nmodify(find='One' image=\\uE115)\n@pic = #ff0000\n";

fn small(needle: &str) -> (tempfile::TempDir, H, PathBuf) {
    let (td, mut harness) = project(&[("shell.nss", SMALL.as_bytes())]);
    file_scenario(&mut harness);
    let path = td.path().join("shell.nss");
    select_at(&mut harness, &path, needle);
    (td, harness, path)
}

#[test]
fn the_page_names_the_entry_and_the_choice() {
    let (_td, mut harness, path) = small("item(title='One'");
    open_picker(&mut harness, "image");
    assert!(harness.query_by_label("Details panel").is_none());
    for line in [
        "Icon for 'One'",
        "Glyph E115",
        "Written as",
        r"image=\uE115",
    ] {
        assert!(says(&harness, line), "{line}");
    }
    click_in_picker(&mut harness, "glyph size");
    assert!(says(&harness, r"image=[\uE115, null, 16]"));
    click_kind(&mut harness, "Swatch");
    assert!(says(&harness, "image=#808080"));
    click_kind(&mut harness, "File");
    // Nothing is chosen yet.
    let button = harness.get_by_label(USE);
    assert!(button.accesskit_node().is_disabled());
    type_in_picker(&mut harness, "file path", r"C:\icons\a.ico");
    assert!(says(&harness, "a.ico"));
    assert!(says(&harness, r"image='C:\icons\a.ico'"));
    assert_eq!(text_of(&harness, &path), SMALL);
    click_in_picker(&mut harness, USE);
    let written = SMALL.replacen(r"\uE115", r"'C:\icons\a.ico'", 1);
    assert_eq!(text_of(&harness, &path), written);

    for (needle, row, line) in [
        ("modify(", "image", "Icon for 'Change the icon of One'"),
        ("@pic", "value", "Icon for '@pic'"),
    ] {
        let (_td, mut harness, _) = small(needle);
        open_picker(&mut harness, row);
        assert!(says(&harness, line), "{line}");
    }
}

#[test]
fn the_picture_of_the_menu_is_made_once_per_choice() {
    const PICTURE: &str = "Picture of the menu";
    let (_td, mut harness, _) = small("item(title='One'");
    open_picker(&mut harness, "image");
    settle(&mut harness);
    assert!(harness.query_by_label(PICTURE).is_some());
    let made = harness.state().pictures_made();
    assert!(made > 0);
    for _ in 0..5 {
        harness.step();
    }
    assert_eq!(harness.state().pictures_made(), made);
    type_in_picker(&mut harness, "glyph code", "0");
    harness.run();
    assert!(harness.state().pictures_made() <= made + 1);
    click_kind(&mut harness, "Swatch");
    let now = harness.state().pictures_made();
    assert!(now > made);
    harness.run();
    assert_eq!(harness.state().pictures_made(), now);
    // Only of what is in the menu.
    for (needle, row) in [("modify(", "image"), ("@pic", "value")] {
        let (_td, mut harness, _) = small(needle);
        open_picker(&mut harness, row);
        assert!(harness.query_by_label(PICTURE).is_none(), "{needle}");
    }
    let (_td, mut harness, _) = small("item(title='Hidden'");
    open_picker(&mut harness, "image");
    assert!(harness.query_by_label(PICTURE).is_none());
    assert!(says(
        &harness,
        "There is no picture of the menu: the entry isn't in it now."
    ));
}

#[test]
fn arrows_go_through_the_grid_and_enter_uses_the_icon() {
    let (_td, mut harness, path) = small("item(title='Two'");
    click_in_form(&mut harness, "Change icon");
    let focused = |h: &H| {
        let nodes = h.root().children_recursive();
        let label = |n: Node| {
            let n = n.accesskit_node();
            n.is_focused().then(|| n.label().unwrap_or_default())
        };
        nodes.filter_map(label).last().unwrap_or_default()
    };
    let press = |h: &mut H, key: Key| {
        h.key_press(key);
        h.run();
    };
    assert_eq!(focused(&harness), "icon filter");
    press(&mut harness, Key::Tab);
    let first = focused(&harness);
    let cells = |h: &H| -> Vec<String> {
        let grid = h.get_by_label("Icons to choose from");
        let cells = grid.query_all_by_role(Role::Button);
        cells.filter_map(|n| n.accesskit_node().label()).collect()
    };
    assert_eq!(first, cells(&harness)[0]);
    press(&mut harness, Key::ArrowRight);
    assert_eq!(focused(&harness), cells(&harness)[1]);
    press(&mut harness, Key::ArrowDown);
    press(&mut harness, Key::ArrowUp);
    assert_eq!(focused(&harness), cells(&harness)[1]);
    // The end is out of sight at first.
    press(&mut harness, Key::End);
    settle(&mut harness);
    let last = focused(&harness);
    assert_eq!(cells(&harness).last(), Some(&last));
    press(&mut harness, Key::Home);
    settle(&mut harness);
    assert_eq!(focused(&harness), first);
    press(&mut harness, Key::ArrowRight);
    let name = focused(&harness);
    press(&mut harness, Key::Enter);
    assert!(icon_page(&harness).is_none());
    let written = SMALL.replace("cmd='b'", &format!("cmd='b' image=icon.{name}"));
    assert_eq!(text_of(&harness, &path), written);
}

#[test]
fn a_large_grid_draws_only_what_is_in_sight() {
    let (_td, mut harness, path) = small("item(title='Two'");
    click_in_form(&mut harness, "Change icon");
    harness.set_size(egui::vec2(1000.0, 460.0));
    harness.run();
    let grid = harness.get_by_label("Icons to choose from");
    let drawn = grid.query_all_by_role(Role::Button).count();
    let all = nss_eval::all_ids().filter(|i| i.glyph.is_some()).count();
    assert!(drawn > 5 && drawn < all / 2, "{drawn} of {all}");
    // The mouse uses an icon too.
    let (name, at) = {
        let cell = grid.query_all_by_role(Role::Button).next().unwrap();
        (cell.accesskit_node().label().unwrap(), cell.rect().center())
    };
    double_click(&mut harness, at);
    assert!(text_of(&harness, &path).contains(&format!("image=icon.{name}")));
}

#[test]
fn a_narrow_window_has_one_column_at_a_time() {
    let (_td, mut harness, _) = small("item(title='One'");
    open_picker(&mut harness, "image");
    harness.set_size(egui::vec2(640.0, 400.0));
    harness.run();
    let shown =
        |h: &H| ["Kinds of icons", "glyph code", USE].map(|l| h.query_by_label(l).is_some());
    assert_eq!(shown(&harness), [true, false, false]);
    harness.key_press(Key::Escape);
    harness.run();
    assert!(icon_page(&harness).is_none());
    open_picker(&mut harness, "image");
    click_kind(&mut harness, "Glyphs");
    assert_eq!(shown(&harness), [false, true, false]);
    click_in_picker(&mut harness, "Next");
    assert_eq!(shown(&harness), [false, false, true]);
    harness.key_press(Key::Escape);
    harness.run();
    assert_eq!(shown(&harness), [false, true, false]);
    click_in_picker(&mut harness, "Back");
    assert_eq!(shown(&harness), [true, false, false]);
}

/// In the smallest window there is a whole row of what to choose from, and the way on.
#[test]
fn the_smallest_window_has_room_for_a_row_of_icons() {
    let (_td, mut harness, _) = small("item(title='One'");
    open_picker(&mut harness, "image");
    harness.set_size(egui::vec2(480.0, 320.0));
    harness.run();
    click_kind(&mut harness, "Icons");
    settle(&mut harness);
    let next = harness.get_by_label("Next").rect();
    let bar = status_top(&harness);
    assert!(next.bottom() <= bar && next.right() <= 480.0, "{next}");
    let grid = harness.get_by_label("Icons to choose from");
    let mut cells = grid.query_all_by_role(Role::Button).map(|n| n.rect());
    let cell = cells.next().unwrap();
    assert!(cell.bottom() <= bar && !cell.intersects(next), "{cell}");
}

#[test]
fn saving_with_formatting_keeps_the_page_and_the_choice() {
    let text = "item( title='a'   cmd='b' )\n item(title='x'   cmd='y' )\n";
    let (td, mut harness) = project(&[("shell.nss", text.as_bytes())]);
    file_scenario(&mut harness);
    let path = td.path().join("shell.nss");
    harness.state_mut().set_format_on_save(true);
    select_at(&mut harness, &path, "item(title='x'");
    click_in_form(&mut harness, "Change icon");
    click_kind(&mut harness, "Glyphs");
    type_in_picker(&mut harness, "glyph code", "E115");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
    settle(&mut harness);
    let formatted = text_of(&harness, &path);
    assert_ne!(formatted, text);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), formatted);
    assert!(icon_page(&harness).is_some(), "{}", status_text(&harness));
    assert!(says(&harness, r"image=\uE115"));
    click_in_picker(&mut harness, "Cancel");
    // What opened it is of an entry that starts elsewhere now.
    assert!(harness.get_by_label("Change icon").is_focused());
    click_in_form(&mut harness, "Change icon");
    click_kind(&mut harness, "Glyphs");
    type_in_picker(&mut harness, "glyph code", "E115");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
    click_in_picker(&mut harness, USE);
    let written = formatted.replace("cmd='y'", r"cmd='y' image=\uE115");
    assert_eq!(text_of(&harness, &path), written);
}

#[test]
fn the_picture_waits_for_the_menu_to_be_built() {
    const PICTURE: &str = "Picture of the menu";
    let (_td, mut harness, _) = small("item(title='Two'");
    hold_refresh(&mut harness);
    add_property(&mut harness, "Tip, Basic", "t");
    click_in_form(&mut harness, "Change icon");
    assert!(harness.query_by_label(PICTURE).is_none());
    assert!(says(&harness, "…"));
    let ws = harness.state_mut().workspace_mut().unwrap();
    ws.set_refresh_delay(std::time::Duration::ZERO);
    settle(&mut harness);
    assert!(harness.query_by_label(PICTURE).is_some());
}

#[test]
fn a_low_window_has_room_for_the_buttons_and_two_rows_of_icons() {
    let (_td, mut harness, _) = small("item(title='Two'");
    click_in_form(&mut harness, "Change icon");
    harness.set_size(egui::vec2(640.0, 400.0));
    harness.run();
    click_kind(&mut harness, "Icons");
    let next = harness.get_by_label("Next").rect().top();
    let grid = harness.get_by_label("Icons to choose from");
    let cells = grid.query_all_by_role(Role::Button).map(|n| n.rect());
    let rows: std::collections::BTreeSet<i32> = cells
        .filter(|r| r.bottom() <= next)
        .map(|r| r.top() as i32)
        .collect();
    assert!(rows.len() >= 2, "{rows:?} above {next}");
    let bar = status_top(&harness);
    for kind in ["Glyphs", "Swatch"] {
        click_in_picker(&mut harness, "Back");
        click_kind(&mut harness, kind);
        click_in_picker(&mut harness, "Next");
        assert!(harness.query_by_label("Picture of the menu").is_some());
        for label in [USE, "Cancel"] {
            let button = harness.get_by_label(label).rect();
            assert!(button.bottom() <= bar, "{kind} {label}: {button} {bar}");
        }
        click_in_picker(&mut harness, "Back");
    }
}

#[test]
fn what_can_not_be_written_is_not_used_by_enter_either() {
    let text = "modify(find='x' image=[)\n";
    let (td, mut harness) = project(&[("shell.nss", text.as_bytes())]);
    let path = td.path().join("shell.nss");
    select_at(&mut harness, &path, "modify(");
    open_picker(&mut harness, "image");
    click_kind(&mut harness, "File");
    type_in_picker(&mut harness, "file path", r"C:\icons\a.ico");
    let button = harness.get_by_label(USE);
    assert!(button.accesskit_node().is_disabled());
    harness.key_press(Key::Enter);
    harness.run();
    assert!(icon_page(&harness).is_some());
    assert_eq!(text_of(&harness, &path), text);
}
