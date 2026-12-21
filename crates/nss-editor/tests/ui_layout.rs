//! Where the preview sits relative to the editor, and that the choice is saved.

mod common;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Rect, vec2};
use egui_kittest::kittest::Queryable;
use nss_editor::app::App;
use nss_editor::config::{PreviewPos, Settings, load_settings, save_settings};

fn preview_rect(h: &H) -> Rect {
    h.state().preview_rect().expect("the preview is shown")
}

fn editor_rect(h: &H) -> Rect {
    h.get_by_role(Role::MultilineTextInput).rect()
}

fn set_pos(h: &mut H, pos: PreviewPos) {
    h.state_mut().set_preview_pos(pos);
    h.run();
}

/// View -> Preview.
fn toggle_preview(h: &mut H) {
    h.get_by_label("View").click();
    h.run();
    h.get_by_role_and_label(Role::CheckBox, "Preview").click();
    h.run();
}

#[test]
fn preview_pos_roundtrips() {
    let td = tempfile::tempdir().unwrap();
    for pos in [
        PreviewPos::Top,
        PreviewPos::Bottom,
        PreviewPos::Left,
        PreviewPos::Right,
    ] {
        let settings = Settings {
            preview_pos: pos,
            ..Settings::default()
        };
        save_settings(td.path(), &settings).unwrap();
        assert_eq!(load_settings(td.path()).preview_pos, pos);
    }
    assert_eq!(Settings::default().preview_pos, PreviewPos::Top);
    // An unknown value falls back to the default instead of dropping the other settings.
    std::fs::write(
        td.path().join("settings.json"),
        r#"{"preview_pos":"Diagonal","install_dir":"C:\\x"}"#,
    )
    .unwrap();
    let loaded = load_settings(td.path());
    assert_eq!(loaded.preview_pos, PreviewPos::Top);
    assert!(loaded.install_dir.is_some());
}

#[test]
fn preview_sits_on_the_chosen_side_of_the_editor() {
    let (_td, mut h) = fixture();
    open_develop(&mut h);
    // The text box is larger than what shows (it scrolls both ways), so the far edge is judged
    // by the tab strip, which sits directly over the editor.
    let tab = |h: &H| h.get_by_label("Tabs").get_by_label("develop.nss").rect();
    set_pos(&mut h, PreviewPos::Top);
    assert!(preview_rect(&h).max.y <= tab(&h).min.y + 1.0);
    set_pos(&mut h, PreviewPos::Bottom);
    assert!(preview_rect(&h).min.y >= tab(&h).max.y);
    assert!(
        preview_rect(&h).max.y > 700.0,
        "below the editor, not beside it"
    );
    set_pos(&mut h, PreviewPos::Right);
    assert!(preview_rect(&h).min.x >= tab(&h).max.x);
    assert!(editor_rect(&h).min.x < preview_rect(&h).min.x);
    set_pos(&mut h, PreviewPos::Left);
    assert!(preview_rect(&h).max.x <= tab(&h).min.x);
    assert!(editor_rect(&h).min.x >= preview_rect(&h).max.x - 1.0);
}

#[test]
fn switching_keeps_tab_selection_and_cursor() {
    let (_td, mut h) = fixture();
    open_develop(&mut h);
    type_in_editor(&mut h, "x");
    let active = h.state().active().map(|p| p.to_path_buf());
    let text = active_text(&h);
    for pos in [PreviewPos::Right, PreviewPos::Bottom, PreviewPos::Top] {
        set_pos(&mut h, pos);
        assert_eq!(h.state().active().map(|p| p.to_path_buf()), active);
        assert_eq!(active_text(&h), text);
    }
    // The caret is still in the editor: typing goes on right after the first character.
    type_in_editor(&mut h, "y");
    assert!(active_text(&h).contains("xy"));
}

#[test]
fn both_panes_keep_a_minimum_in_a_narrow_window() {
    let (_td, mut h) = fixture();
    open_develop(&mut h);
    set_pos(&mut h, PreviewPos::Right);
    // Only the preview and the editor share the window.
    for panel in ["Project panel", "Inspector panel"] {
        h.get_by_label("View").click();
        h.run();
        h.get_by_role_and_label(Role::CheckBox, panel).click();
        h.run();
    }
    for width in [900.0, 700.0] {
        h.set_size(vec2(width, 500.0));
        h.run();
        assert!(preview_rect(&h).width() >= 239.0, "{:?}", preview_rect(&h));
        // The editor is what is left of the width (nothing else is docked at the left).
        assert!(preview_rect(&h).min.x >= 239.0, "{:?}", preview_rect(&h));
    }
    // Too narrow for both: the preview keeps its minimum and the editor what is left.
    h.set_size(vec2(400.0, 500.0));
    h.run();
    assert!(preview_rect(&h).width() >= 239.0, "{:?}", preview_rect(&h));
    assert!(preview_rect(&h).min.x >= 0.0);
    // Above and below: the preview keeps 120 px of height in a short window.
    set_pos(&mut h, PreviewPos::Bottom);
    h.set_size(vec2(900.0, 300.0));
    h.run();
    assert!(preview_rect(&h).height() >= 119.0, "{:?}", preview_rect(&h));
}

#[test]
fn the_choice_is_saved_and_kept_with_other_settings() {
    let td = tempfile::tempdir().unwrap();
    let cfg = td.path().join("cfg");
    save_settings(
        &cfg,
        &Settings {
            install_dir: Some("C:\\Shell".into()),
            ..Settings::default()
        },
    )
    .unwrap();
    let mut app = App::new(None, Some(cfg.clone()));
    app.set_preview_pos(PreviewPos::Right);
    let saved = load_settings(&cfg);
    assert_eq!(saved.preview_pos, PreviewPos::Right);
    assert!(saved.install_dir.is_some());
    assert_eq!(App::new(None, Some(cfg)).preview_pos(), PreviewPos::Right);
}

#[test]
fn hidden_preview_works_in_every_position() {
    let (_td, mut h) = fixture();
    open_develop(&mut h);
    for pos in [PreviewPos::Bottom, PreviewPos::Left, PreviewPos::Right] {
        set_pos(&mut h, pos);
        assert!(h.query_by_label("Preview").is_some());
        toggle_preview(&mut h);
        assert!(h.query_by_label("Preview").is_none());
        // The editor still works.
        type_in_editor(&mut h, "z");
        toggle_preview(&mut h);
        assert!(h.query_by_label("Preview").is_some());
    }
}

/// Nothing the inspector shows widens it, and in a small window the preview and editor keep
/// their share.
#[test]
fn selecting_entries_never_squeezes_the_editor() {
    let (_td, mut h) = fixture();
    open_develop(&mut h);
    // The preview spans what the side panels leave.
    let width = |h: &H| preview_rect(h).width();
    let text = active_text(&h);
    let before = width(&h);
    for needle in ["item(", "menu(", "title='Notepad'"] {
        let at = text.find(needle).expect(needle);
        h.state_mut().set_cursor_byte(at + 1);
        h.run();
        assert!(h.state().selection().is_some(), "{needle}");
        assert!(
            width(&h) >= before - 1.0,
            "{needle}: {before} -> {}",
            width(&h)
        );
    }
    for section in ["theme", "settings", "variables", "images"] {
        h.state_mut().show_key_form(section);
        h.run();
        assert!(
            width(&h) >= before - 1.0,
            "{section}: {before} -> {}",
            width(&h)
        );
    }
    h.set_size(vec2(760.0, 560.0));
    h.run();
    let r = preview_rect(&h);
    assert!(r.width() >= 190.0 && r.height() >= 200.0, "{r:?}");
}
