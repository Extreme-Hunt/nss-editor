//! Where the preview sits relative to the editor, and that the choice is saved.

mod common;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{self, Rect, vec2};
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

/// The main journey in the smallest window, at 100 % and at the size 200 % zoom leaves of
/// 1280x800: the menu shows, its item is selected by a click, its title can be edited and some
/// code read, all without scrolling to them.
#[test]
fn small_windows_keep_room_for_every_step() {
    for size in [vec2(760.0, 560.0), vec2(640.0, 400.0)] {
        for pos in PreviewPos::ALL {
            let (_td, mut h) = project(&[(
                "shell.nss",
                b"item(title='first' pos=top cmd='a')\nitem(title='second' cmd='b')\n",
            )]);
            h.set_size(size);
            set_pos(&mut h, pos);
            h.run();
            let what = format!("{size:?} {pos:?}");
            let row = h.get_by_label("Preview").get_by_label("first").rect();
            let preview = preview_rect(&h);
            assert!(preview.contains_rect(row), "{what}: {row:?} {preview:?}");
            assert!(preview.width() >= 320.0, "{what}: {preview:?}");
            h.get_by_label("Preview").get_by_label("first").click();
            h.run();
            assert!(h.state().selection().is_some(), "{what}");
            let title = h.get_by_label("title value").rect();
            assert!(
                title.width() >= 150.0 && title.max.y < size.y - 60.0,
                "{what}: {title:?}"
            );
            // The code: right of the side column, wide enough for a line, and some lines high.
            let tab = h.get_by_label("Tabs").get_by_label("shell.nss").rect();
            let bottom = match h.state().preview_pos() {
                PreviewPos::Bottom => preview_rect(&h).min.y,
                _ => h.get_by_label_contains("Problems (").rect().min.y,
            };
            let code = Rect::from_min_max(tab.left_bottom(), egui::pos2(size.x, bottom));
            assert!(
                code.width() >= 320.0 && code.height() >= 70.0,
                "{what}: {code:?}"
            );
            assert!(code.min.x >= title.max.x, "{what}");
        }
    }
}

/// A half-snapped window has no room for the preview beside the editor: it goes above, and back
/// to the chosen side when there is.
#[test]
fn side_docking_falls_back_to_above_while_narrow() {
    let (_td, mut h) = fixture();
    open_develop(&mut h);
    set_pos(&mut h, PreviewPos::Right);
    let tab = |h: &H| h.get_by_label("Tabs").get_by_label("develop.nss").rect();
    for width in [760.0, 1000.0] {
        h.set_size(vec2(width, 700.0));
        h.run();
        assert!(preview_rect(&h).max.y <= tab(&h).min.y + 1.0, "{width}");
        assert_eq!(h.state().preview_pos(), PreviewPos::Right);
    }
    h.set_size(vec2(1280.0, 800.0));
    h.run();
    assert!(preview_rect(&h).min.x >= tab(&h).max.x);
}

/// A passing small window (or zoom) does not leave the preview small.
#[test]
fn preview_height_comes_back_after_a_small_window() {
    let (_td, mut h) = fixture();
    h.set_size(vec2(1280.0, 800.0));
    h.run();
    let before = preview_rect(&h).height();
    h.set_size(vec2(640.0, 400.0));
    h.run();
    assert!(preview_rect(&h).height() < before);
    h.set_size(vec2(1280.0, 800.0));
    h.run();
    assert_eq!(preview_rect(&h).height(), before);
}

#[test]
fn zoom_is_in_the_view_menu_and_saved() {
    let td = tempfile::tempdir().unwrap();
    let cfg = td.path().join("cfg");
    let zoom = |h: &mut H, item: &str| {
        h.get_by_label("View").click();
        h.run();
        h.get_by_label_contains(item).click();
        h.run();
        h.run();
        h.ctx.zoom_factor()
    };
    let mut h = harness_for(App::new(None, Some(cfg.clone())));
    assert_eq!(zoom(&mut h, "Zoom in"), 1.1);
    assert_eq!(load_settings(&cfg).zoom, Some(1.1));
    // The next start has it.
    let mut h = harness_for(App::new(None, Some(cfg.clone())));
    h.run();
    assert_eq!(h.ctx.zoom_factor(), 1.1);
    assert_eq!(zoom(&mut h, "Zoom out"), 1.0);
    assert_eq!(zoom(&mut h, "Zoom in"), 1.1);
    assert_eq!(zoom(&mut h, "Reset zoom"), 1.0);
    assert_eq!(load_settings(&cfg).zoom, Some(1.0));
}

/// The inspector's width with the gap before it: from the preview to the window's edge.
fn inspector_width(h: &H) -> f32 {
    h.ctx.content_rect().max.x - preview_rect(h).max.x
}

/// Drags from `from` by `by`, a few points per frame.
fn drag(h: &mut H, from: egui::Pos2, by: egui::Vec2) {
    h.hover_at(from);
    h.run();
    h.drag_at(from);
    h.step();
    for i in 1..=5 {
        h.hover_at(from + by * (i as f32 / 5.0));
        h.step();
    }
    h.drop_at(from + by);
    h.run();
}

/// The edge between the inspector and the middle, dragged `by` points.
fn drag_inspector(h: &mut H, by: f32) {
    let r = preview_rect(h);
    // The middle's margin is between the preview and the edge.
    drag(h, egui::pos2(r.max.x + 8.0, r.center().y), vec2(by, 0.0));
}

#[test]
fn panel_sizes_survive_a_restart() {
    let (td, _) = fixture();
    let cfg = tempfile::tempdir().unwrap();
    let start = |size: egui::Vec2| {
        let app = App::new(
            Some(td.path().to_path_buf()),
            Some(cfg.path().to_path_buf()),
        );
        let mut h = harness_for(app);
        h.set_size(size);
        h.run();
        h
    };
    let big = vec2(1400.0, 900.0);
    let mut h = start(big);
    let before = inspector_width(&h);
    drag_inspector(&mut h, -100.0);
    let wide = inspector_width(&h);
    assert!((wide - before - 100.0).abs() < 4.0, "{before} -> {wide}");
    let preview = preview_rect(&h);
    drag(
        &mut h,
        egui::pos2(preview.center().x, preview.max.y),
        vec2(0.0, -60.0),
    );
    let height = preview_rect(&h).height();
    assert!((preview.height() - height - 60.0).abs() < 4.0, "{height}");

    let h = start(big);
    assert!((inspector_width(&h) - wide).abs() < 1.0);
    assert!((preview_rect(&h).height() - height).abs() < 1.0);

    // A window too small for it caps the size, and does not forget it.
    let mut h = start(vec2(1000.0, 700.0));
    assert!(inspector_width(&h) <= 416.0);
    h.set_size(big);
    h.run();
    assert!((inspector_width(&h) - wide).abs() < 1.0);
    let h = start(big);
    assert!((inspector_width(&h) - wide).abs() < 1.0);
}

#[test]
fn unusable_saved_sizes_are_ignored() {
    let (td, _) = fixture();
    let cfg = tempfile::tempdir().unwrap();
    let app = || {
        App::new(
            Some(td.path().to_path_buf()),
            Some(cfg.path().to_path_buf()),
        )
    };
    let default = inspector_width(&harness_for(app()));
    for json in [
        r#"{"panel_sizes":{"inspector":-5,"gone":3}}"#,
        r#"{"panel_sizes":"wide","format_on_save":true}"#,
    ] {
        std::fs::write(cfg.path().join("settings.json"), json).unwrap();
        let h = harness_for(app());
        assert_eq!(inspector_width(&h), default, "{json}");
    }
    assert!(load_settings(cfg.path()).format_on_save);
}
