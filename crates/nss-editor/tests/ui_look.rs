//! The light and the dark look: which one shows, that the choice is saved, and what it does not
//! touch.

mod common;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Color32, Key, Modifiers, Shape, Stroke, Theme};
use egui_kittest::kittest::Queryable;
use nss_editor::app::App;
use nss_editor::config::{Look, Settings, load_settings, save_settings};

const LIGHT: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
const DARK: Color32 = Color32::from_rgb(0x1a, 0x1d, 0x21);

/// The background the window is drawn with now.
fn background(h: &H) -> Color32 {
    h.ctx.global_style().visuals.panel_fill
}

#[test]
fn the_look_is_saved() {
    let td = tempfile::tempdir().unwrap();
    let cfg = td.path().join("cfg");
    let other = Settings {
        install_dir: Some("C:\\Shell".into()),
        ..Settings::default()
    };
    assert_eq!(other.look, Look::System);
    save_settings(&cfg, &other).unwrap();

    let mut h = harness_for(App::new(None, Some(cfg.clone())));
    for (look, color) in [(Look::Light, LIGHT), (Look::Dark, DARK)] {
        h.state_mut().set_look(look);
        h.run();
        assert_eq!(background(&h), color);
        let saved = load_settings(&cfg);
        assert_eq!(saved.look, look);
        assert_eq!(saved.install_dir, other.install_dir);
        // The next start has it.
        let next = harness_for(App::new(None, Some(cfg.clone())));
        assert_eq!(background(&next), color);
    }
}

#[test]
fn system_follows_windows() {
    let mut h = harness_for(App::new(None, None));
    for (theme, color) in [(Theme::Light, LIGHT), (Theme::Dark, DARK)] {
        h.input_mut().system_theme = Some(theme);
        h.run();
        assert_eq!(background(&h), color);
    }
    // A chosen look stays, whatever Windows does.
    h.state_mut().set_look(Look::Light);
    h.run();
    assert_eq!(background(&h), LIGHT);
    // Back to Windows' own.
    h.state_mut().set_look(Look::System);
    h.run();
    assert_eq!(background(&h), DARK);
}

#[test]
fn an_unknown_saved_look_is_system() {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(
        td.path().join("settings.json"),
        r#"{"look":"Sepia","install_dir":"C:\\x"}"#,
    )
    .unwrap();
    let loaded = load_settings(td.path());
    assert_eq!(loaded.look, Look::System);
    assert!(loaded.install_dir.is_some());
}

#[test]
fn the_view_menu_has_the_look() {
    let mut h = harness_for(App::new(None, None));
    for (label, look) in [
        ("Light", Look::Light),
        ("Dark", Look::Dark),
        ("Same as Windows", Look::System),
    ] {
        h.get_by_label("View").click();
        h.run();
        h.get_by_label("Look").click();
        h.run();
        h.get_by_role_and_label(Role::RadioButton, label).click();
        h.run();
        assert_eq!(h.state().look(), look);
    }
}

/// The situation decides the menu's own theme.
#[test]
fn the_look_leaves_the_menus_theme() {
    let (_td, mut h) = project(&[("shell.nss", b"item(title='a' cmd='b')\n")]);
    let dark = h.state().preview().scenario().dark;
    let menu = |h: &H| h.state().preview().theme.as_ref().unwrap().background;
    let before = menu(&h);
    for look in [Look::Light, Look::Dark] {
        h.state_mut().set_look(look);
        h.run();
        assert_eq!(h.state().preview().scenario().dark, dark);
        assert_eq!(menu(&h), before);
    }
}

#[test]
fn buttons_and_fields_are_36_high() {
    let (_td, mut h) = project(&[("shell.nss", b"item(title='a' cmd='b')\n")]);
    h.get_by_label("Preview").get_by_label("a").click();
    h.run();
    assert_eq!(h.get_by_label("title value").rect().height(), 36.0);
    assert_eq!(h.get_by_label("Hide text").rect().height(), 36.0);
}

/// The line around controls, and the ring around what has the keyboard focus.
fn line_and_ring(h: &H) -> (Stroke, Stroke) {
    let v = &h.ctx.global_style().visuals;
    (v.widgets.inactive.bg_stroke, v.widgets.active.bg_stroke)
}

/// Whether a box or a circle with `line` around it is drawn within the widget `label`.
fn has_mark(h: &H, role: Role, label: &str, line: Stroke) -> bool {
    let at = h.get_by_role_and_label(role, label).rect().expand(1.0);
    h.output().shapes.iter().any(|s| match &s.shape {
        Shape::Rect(r) => r.stroke == line && r.rect.width() < 20.0 && at.contains_rect(r.rect),
        Shape::Circle(c) => c.stroke == line && at.contains(c.center),
        _ => false,
    })
}

#[test]
fn marks_in_menus_have_their_line() {
    for look in [Look::Light, Look::Dark] {
        let (_td, mut h) = project(&[("shell.nss", b"item(title='a' cmd='b')\n")]);
        h.state_mut().set_look(look);
        h.run();
        let (line, _) = line_and_ring(&h);
        h.get_by_label("View").click();
        h.run();
        for label in ["Project panel", "Preview"] {
            assert!(has_mark(&h, Role::CheckBox, label, line), "{label}");
        }
        // Pointed at, too.
        h.get_by_role_and_label(Role::CheckBox, "Preview").hover();
        h.run();
        assert!(has_mark(&h, Role::CheckBox, "Preview", line), "hovered");
        // An entry that is no box has no line of its own.
        let entry = h.get_by_role_and_label(Role::Button, "Zoom in Ctrl++");
        assert_eq!(outlines(&h, entry.rect()), []);
        h.get_by_label("Look").click();
        h.run();
        let other = Look::ALL.into_iter().find(|l| *l != look).unwrap();
        assert!(has_mark(&h, Role::RadioButton, other.label(), line));
    }
}

#[test]
fn menus_show_the_keyboard_focus() {
    let (_td, mut h) = project(&[("shell.nss", b"item(title='a' cmd='b')\n")]);
    let check = |h: &mut H, label: &str| {
        h.get_by_role_and_label(Role::Button, label).focus();
        h.run();
        let (_, ring) = line_and_ring(h);
        let rect = h.get_by_role_and_label(Role::Button, label).rect();
        assert!(outlines(h, rect).contains(&ring), "{label}");
    };
    // The menu bar and its menus.
    check(&mut h, "View");
    h.get_by_label("View").click();
    h.run();
    check(&mut h, "Zoom in Ctrl++");
    h.key_press(Key::Escape);
    h.run();
    // A row's menu.
    h.get_by_label("Outline").get_by_label("a").focus();
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run();
    check(&mut h, "Duplicate Ctrl+D");
}
