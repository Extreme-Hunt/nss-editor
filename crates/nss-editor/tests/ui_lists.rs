//! The lists of variables and images in Rules: bounded rasterising (RF5), changing a value,
//! selecting a declaration from its row, and "Add".

mod common;

use std::path::{Path, PathBuf};

use common::*;
use eframe::egui::Key;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use nss_editor::app::Tab;
use nss_model::outline::OutlineNode;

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

fn images_file(td: &tempfile::TempDir) -> PathBuf {
    td.path().join("imports").join("images.nss")
}

fn outline(harness: &H) -> (Vec<OutlineNode>, Vec<OutlineNode>) {
    let o = harness.state().workspace().unwrap().outline();
    (o.variables.clone(), o.images.clone())
}

const SVG: &str = "'<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\"><rect width=\"16\" height=\"16\" fill=\"red\"/></svg>'";

#[test]
fn image_list_is_bounded() {
    let (td, mut harness) = fixture();
    harness.state_mut().set_scenario("File");
    harness.run();
    let count = outline(&harness).1.len();
    assert!(count >= 100, "{count}");
    open_tab(&mut harness, Tab::Rules);
    let mut last = harness.state().icon_raster_attempts();
    open_kind(&mut harness, "Images");
    // Those in sight get their turn, and the others once they are.
    let first = outline(&harness).1[0].label.clone();
    list_row(&harness, &first).click();
    let mut quiet = 0;
    for _ in 0..4000 {
        harness.step();
        let now = harness.state().icon_raster_attempts();
        assert!(now - last <= 16, "{} new images in one frame", now - last);
        quiet = if now == last { quiet + 1 } else { 0 };
        last = now;
        if quiet > 3 {
            let sel = harness.state().selection().cloned();
            harness.key_press(Key::ArrowDown);
            harness.step();
            harness.step();
            if harness.state().selection().cloned() == sel {
                break;
            }
            quiet = 0;
        }
    }
    let last_one = outline(&harness).1.last().unwrap().range;
    assert_eq!(harness.state().selection().unwrap().range, last_one);
    let svgs = text_of(&harness, &images_file(&td)).matches("<svg").count();
    assert!(last * 10 >= svgs * 8, "{last} rasterised of {svgs} SVGs");
}

#[test]
fn broken_svg_shows_a_placeholder() {
    let shell = format!("@good = {SVG}\n@bad = '<svg' broken\n");
    let (_td, mut harness) = project(&[("shell.nss", shell.as_bytes())]);
    open_kind(&mut harness, "Images");
    for _ in 0..5 {
        harness.step();
    }
    assert!(harness.query_by_label("@bad (no preview)").is_some());
    assert!(harness.query_by_label("@good").is_some());
    assert!(harness.query_by_label("@good (no preview)").is_none());
}

#[test]
fn variable_edit_beside_the_list() {
    let (td, mut harness) = fixture();
    let file = images_file(&td);
    let before = text_of(&harness, &file);
    let (vars, _) = outline(&harness);
    let node = vars.iter().find(|n| n.label == "$color3").unwrap();
    assert_eq!(node.file, file);
    let (start, end) = (
        usize::from(node.range.start()),
        usize::from(node.range.end()),
    );
    let old_value = before[start..end]
        .split_once('=')
        .unwrap()
        .1
        .trim()
        .to_string();
    let value_at = start + before[start..end].find(&old_value).unwrap();
    open_kind(&mut harness, "Variables");
    list_row(&harness, "$color3").click();
    harness.run();
    harness.get_by_label("value value").focus();
    harness.run();
    harness.get_by_label("value value").type_text(" + 1");
    harness.run();
    let after = text_of(&harness, &file);
    assert_eq!(after.len(), before.len() + " + 1".len());
    // Only the value's text changed.
    assert_eq!(after[..value_at], before[..value_at]);
    assert_eq!(
        after[value_at + old_value.len() + " + 1".len()..],
        before[end..]
    );
    assert!(after[value_at..].starts_with(&format!("{old_value} + 1")));
    assert!(
        harness
            .state()
            .workspace()
            .unwrap()
            .doc(&file)
            .unwrap()
            .is_dirty()
    );
}

/// Types `text` into the value of the row `name`, stepping single frames only (no refresh in
/// between).
fn type_quickly(harness: &mut H, name: &str, text: &str) {
    list_row(harness, name).click();
    harness.step();
    harness.step();
    harness.get_by_label("value value").focus();
    harness.step();
    harness.get_by_label("value value").type_text(text);
    harness.step();
}

#[test]
fn variable_edit_after_an_edit_above_it() {
    let text = "$a = 1\n$b = 2\n";
    let (td, mut harness) = project(&[("shell.nss", text.as_bytes())]);
    let path = td.path().join("shell.nss");
    open_kind(&mut harness, "Variables");
    hold_refresh(&mut harness);
    type_quickly(&mut harness, "$a", "0");
    // `$b` moved, and the list has not seen it yet.
    assert!(harness.state().workspace().unwrap().refresh_pending());
    // Its row is of the text before that, so it says so and nothing is written in the wrong place.
    list_row(&harness, "$b").click();
    harness.step();
    harness.step();
    assert_eq!(text_of(&harness, &path), "$a = 10\n$b = 2\n");
    assert!(status_text(&harness).contains("The file changed"));
    resume_refresh(&mut harness);
    settle(&mut harness);
    type_quickly(&mut harness, "$b", "9");
    assert_eq!(text_of(&harness, &path), "$a = 10\n$b = 29\n");
}

#[test]
fn list_link_selects() {
    let (_td, mut harness) = fixture();
    let (vars, images) = outline(&harness);
    open_kind(&mut harness, "Images");
    let node = &images[7];
    list_row(&harness, &node.label).click();
    harness.run();
    let sel = harness.state().selection().unwrap();
    assert_eq!((&sel.file, sel.range), (&node.file, node.range));
    // The form of a declaration has the picker.
    assert!(harness.query_by_label("pick image").is_some());

    open_kind(&mut harness, "Variables");
    let node = &vars[0];
    list_row(&harness, &node.label).click();
    harness.run();
    let form = harness.get_by_label("Details panel");
    let link = form.get_by_role(Role::Link);
    link.click();
    harness.run();
    assert_eq!(harness.state().tab(), Tab::Text);
    let sel = harness.state().selection().unwrap();
    assert_eq!((&sel.file, sel.range), (&node.file, node.range));
}

#[test]
fn add_goes_to_the_last_file_of_its_kind() {
    let (td, mut harness) = fixture();
    let file = images_file(&td);
    let before = text_of(&harness, &file);
    open_kind(&mut harness, "Images");
    harness.get_by_label("Add to Images").click();
    harness.run();
    let after = text_of(&harness, &file);
    assert!(after.starts_with(&before), "appended at the end");
    assert!(after.len() > before.len());
    assert_eq!(harness.state().selection().unwrap().file, file);
}

#[test]
fn looking_at_the_lists_never_edits() {
    let (td, mut harness) = fixture();
    let file = images_file(&td);
    let before = text_of(&harness, &file);
    open_kind(&mut harness, "Variables");
    open_kind(&mut harness, "Images");
    harness.run();
    assert_eq!(text_of(&harness, &file), before);
    assert!(
        !harness
            .state()
            .workspace()
            .unwrap()
            .doc(&file)
            .unwrap()
            .is_dirty()
    );
}
