use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers, ViewportCommand, ViewportEvent, ViewportId};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use egui_system_font_provider::SystemFontProvider;
use nss_editor::app::App;

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

fn fixture() -> (tempfile::TempDir, Harness<'static, App>) {
    let td = tempfile::tempdir().unwrap();
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user"),
        td.path(),
    );
    let app = App::new(Some(td.path().to_path_buf()), None);
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        // eframe's default font fallback; egui's bundled font has no `●`.
        .with_context_setup(|ctx| {
            ctx.add_font_provider(Arc::new(SystemFontProvider::new()));
        })
        .build_ui_state(|ui, app: &mut App| app.show(ui), app);
    harness.run();
    (td, harness)
}

fn develop(td: &tempfile::TempDir) -> PathBuf {
    td.path().join("imports").join("develop.nss")
}

/// develop.nss as the editor sees it: the file has a BOM, the text doesn't.
fn disk(td: &tempfile::TempDir) -> String {
    let bytes = std::fs::read(develop(td)).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    text.strip_prefix('\u{feff}').unwrap().to_string()
}

/// Clicks `develop.nss` in the file tree.
fn open_develop(harness: &mut Harness<'static, App>) {
    harness
        .get_by_label("Files")
        .get_by_label("develop.nss")
        .click();
    harness.run();
}

fn type_in_editor(harness: &mut Harness<'static, App>, text: &str) {
    harness.get_by_role(Role::MultilineTextInput).focus();
    harness.run();
    harness
        .get_by_role(Role::MultilineTextInput)
        .type_text(text);
    harness.run();
}

fn active_text(harness: &Harness<'static, App>) -> String {
    let app = harness.state();
    let path = app.active().unwrap();
    app.workspace()
        .unwrap()
        .doc(path)
        .unwrap()
        .text()
        .to_string()
}

fn has_tab(harness: &Harness<'static, App>, label: &str) -> bool {
    harness.get_by_label("Tabs").query_by_label(label).is_some()
}

fn request_close(harness: &mut Harness<'static, App>) {
    harness
        .input_mut()
        .viewports
        .entry(ViewportId::ROOT)
        .or_default()
        .events
        .push(ViewportEvent::Close);
    harness.step();
}

fn sent_commands(harness: &Harness<'static, App>) -> Vec<ViewportCommand> {
    harness.output().viewport_output[&ViewportId::ROOT]
        .commands
        .clone()
}

#[test]
fn file_tree_opens_tab() {
    let (td, mut harness) = fixture();
    assert!(!has_tab(&harness, "develop.nss"));
    open_develop(&mut harness);
    let active = harness.state().active().unwrap().to_path_buf();
    assert!(active.ends_with("develop.nss"), "{active:?}");
    assert_eq!(active, develop(&td));
    assert!(has_tab(&harness, "develop.nss"));
}

#[test]
fn tree_lists_every_project_file() {
    let (td, harness) = fixture();
    let ws = harness.state().workspace().unwrap();
    let files: Vec<PathBuf> = ws.files().map(Path::to_path_buf).collect();
    assert_eq!(files.len(), 12);
    let tree = harness.get_by_label("Files");
    for f in &files {
        let name = f.file_name().unwrap().to_str().unwrap();
        assert!(tree.query_by_label(name).is_some(), "{name} missing");
    }
    // The themes are only imported from comments, so they are drawn greyed.
    let theme = td.path().join("themes").join("catppuccin-mocha-blue.nss");
    assert!(!ws.is_reachable(&theme));
    assert!(ws.is_reachable(&develop(&td)));
}

#[test]
fn typing_marks_dirty_and_ctrl_s_saves() {
    let (td, mut harness) = fixture();
    let original = disk(&td);
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    assert!(has_tab(&harness, "develop.nss ●"));
    assert!(!has_tab(&harness, "develop.nss"));
    let edited = active_text(&harness);
    assert_ne!(edited, original);

    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
    assert_eq!(disk(&td), edited);
    assert!(has_tab(&harness, "develop.nss"));
    assert!(!has_tab(&harness, "develop.nss ●"));
}

#[test]
fn ctrl_z_uses_document_history() {
    let (td, mut harness) = fixture();
    let original = disk(&td);
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    assert_ne!(active_text(&harness), original);

    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    assert_eq!(active_text(&harness), original);
    assert!(has_tab(&harness, "develop.nss"));

    // Only `Document::undo` leaves a redo step; an egui-internal undo would
    // have reached the document as a new edit, which clears redo.
    let path = develop(&td);
    let doc = harness
        .state_mut()
        .workspace_mut()
        .unwrap()
        .doc_mut(&path)
        .unwrap();
    assert!(doc.redo());
    assert_ne!(doc.text(), original);
}

#[test]
fn ctrl_y_redoes() {
    let (td, mut harness) = fixture();
    let original = disk(&td);
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    let edited = active_text(&harness);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    assert_eq!(active_text(&harness), original);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    harness.run();
    assert_eq!(active_text(&harness), edited);
}

#[test]
fn close_with_dirty_asks() {
    let (td, mut harness) = fixture();
    let original = disk(&td);
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");

    request_close(&mut harness);
    assert!(sent_commands(&harness).contains(&ViewportCommand::CancelClose));
    harness.run();
    harness.get_by_label("Save all");
    harness.get_by_label("Discard");
    harness.get_by_label("Cancel").click();
    harness.step();
    assert!(!sent_commands(&harness).contains(&ViewportCommand::Close));
    harness.run();
    assert!(harness.query_by_label("Discard").is_none());
    assert!(has_tab(&harness, "develop.nss ●"));
    assert_eq!(disk(&td), original);
}

#[test]
fn close_discard_closes_without_saving() {
    let (td, mut harness) = fixture();
    let original = disk(&td);
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    request_close(&mut harness);
    harness.run();
    harness.get_by_label("Discard").click();
    harness.step();
    assert!(sent_commands(&harness).contains(&ViewportCommand::Close));
    // The close that follows is let through.
    request_close(&mut harness);
    assert!(!sent_commands(&harness).contains(&ViewportCommand::CancelClose));
    assert_eq!(disk(&td), original);
}

#[test]
fn close_save_all_saves_and_closes() {
    let (td, mut harness) = fixture();
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    let edited = active_text(&harness);
    request_close(&mut harness);
    harness.run();
    harness.get_by_label("Save all").click();
    harness.step();
    assert!(sent_commands(&harness).contains(&ViewportCommand::Close));
    assert_eq!(disk(&td), edited);
}

#[test]
fn close_when_clean_is_not_cancelled() {
    let (_td, mut harness) = fixture();
    request_close(&mut harness);
    assert!(!sent_commands(&harness).contains(&ViewportCommand::CancelClose));
}

#[test]
fn unknown_folder_shows_error() {
    let (_td, mut harness) = fixture();
    let empty = tempfile::tempdir().unwrap();
    let err = harness.state_mut().open_project(empty.path()).unwrap_err();
    harness.run();
    harness
        .get_by_label("Status bar")
        .get_by_label_contains(&err.to_string());
}
