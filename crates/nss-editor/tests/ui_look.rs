//! The light and the dark look: which one shows, that the choice is saved, and what it does not
//! touch.

mod common;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Color32, Key, Modifiers, Shape, Stroke, Theme, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Tab};
use nss_editor::config::{Look, Settings, load_settings, push_recent, save_settings};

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
    open_tab(&mut h, Tab::Menu);
    column_row(&h, "a").click();
    h.run();
    assert_eq!(h.get_by_label("title value").rect().height(), 36.0);
    for label in ["Menu", "Find", "Apply…", "More"] {
        let bar = h.get_by_label("Top bar");
        assert_eq!(bar.get_by_label(label).rect().height(), 36.0, "{label}");
    }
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
        open_more(&mut h, &[]);
        let same = "Same light or dark as Windows";
        assert!(has_mark(&h, Role::CheckBox, same, line));
        // Pointed at, too.
        h.get_by_role_and_label(Role::CheckBox, same).hover();
        h.run();
        assert!(has_mark(&h, Role::CheckBox, same, line), "hovered");
        // An entry that is no box has no line of its own.
        let entry = h.get_by_role_and_label(Role::Button, "Exit");
        assert_eq!(outlines(&h, entry.rect()), []);
        close_menus(&mut h);
        open_more(&mut h, &["Edit", "Indent"]);
        assert!(has_mark(&h, Role::RadioButton, "Tabs", line));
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
    // The top bar and its menus.
    check(&mut h, "More");
    open_more(&mut h, &["Zoom"]);
    check(&mut h, "Zoom in Ctrl++");
    close_menus(&mut h);
    // A row's menu.
    open_tab(&mut h, Tab::Menu);
    column_row(&h, "a").focus();
    h.run();
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run();
    check(&mut h, "Duplicate Ctrl+D");
}

/// A long path under a button of a menu, in a window narrower than egui lets a tooltip be.
#[test]
fn a_tooltip_stays_in_a_narrow_window() {
    let td = tempfile::tempdir().unwrap();
    let cfg = td.path().join("cfg");
    let long = ["A folder with a long name"; 5].join(" in ");
    let recent = td.path().join(long).join("My menu");
    push_recent(&cfg, &recent).unwrap();
    let mut h = harness_as_started(App::new(None, Some(cfg)));
    let whole = recent.display().to_string();
    for width in [1280.0, 480.0] {
        h.set_size(vec2(width, 480.0));
        h.run();
        for name in ["More", "File", "Recent"] {
            h.get_by_role_and_label(Role::Button, name).click();
            h.run();
        }
        let button = h
            .query_all_by_role(Role::Button)
            .find(|n| {
                let name = n.accesskit_node().label().unwrap_or_default();
                name.contains('…') && name.ends_with("My menu")
            })
            .unwrap()
            .rect();
        h.hover_at(button.center());
        h.run();
        // The page behind it has the path, too.
        let tip = h.query_all_by_label(&whole).last().unwrap().rect();
        let window = h.ctx.content_rect();
        assert!(window.contains_rect(tip.expand(6.0)), "{width}: {tip:?}");
        close_menus(&mut h);
    }
}

/// The largest size `text` is drawn in: a row can have it, too.
fn size_of(h: &H, text: &str) -> f32 {
    let shapes = h.output().shapes.iter();
    let sizes = shapes.filter_map(|s| match &s.shape {
        Shape::Text(t) if t.galley.text() == text => {
            Some(t.galley.job.sections[0].format.font_id.size)
        }
        _ => None,
    });
    sizes.fold(0.0, f32::max)
}

/// What is chosen has a heading of one size over its details, wherever it is chosen.
#[test]
fn details_have_headings_of_one_size() {
    let text = b"remove(find='print')\nitem(title='a' cmd='b')\n";
    let (td, mut h) = project(&[("shell.nss", text)]);
    menu_row(&mut h, "Open with, Windows").click();
    h.run();
    assert_eq!(size_of(&h, "Open with"), 18.0);
    open_tab(&mut h, Tab::Rules);
    list_row(&h, "print").click();
    h.run();
    assert_eq!(size_of(&h, "Hide print"), 18.0);
    let cfg = td.path().join("cfg");
    let root = td.path().join("Mine");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("shell.nss"), text).unwrap();
    nss_editor::config::push_recent(&cfg, &root).unwrap();
    let h = harness_as_started(App::new(None, Some(cfg)));
    assert_eq!(size_of(&h, "Mine"), 18.0);
}

/// Nothing over it either, as beside the other lists.
#[test]
fn an_empty_menu_details_has_no_heading() {
    let (_td, mut h) = project(&[("shell.nss", b"item(title='a' cmd='b')\n")]);
    open_tab(&mut h, Tab::Menu);
    h.get_by_label("Choose an entry to see and change it.");
    assert!(h.query_by_label("Details").is_none());
}
