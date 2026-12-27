//! The light and the dark look: which one shows, that the choice is saved, and what it does not
//! touch.

mod common;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Color32, Theme};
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
