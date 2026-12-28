//! The room each part of a tab gets, and that the sizes and the zoom are saved.

mod common;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{self, Rect, Vec2, vec2};
use egui_kittest::kittest::Queryable;
use nss_editor::app::{App, Tab};
use nss_editor::config::load_settings;

const BIG: Vec2 = vec2(1400.0, 900.0);

fn preview_rect(h: &H) -> Rect {
    h.state().preview_rect().expect("the preview is shown")
}

/// The width of the form with the margin before its heading.
fn form_width(h: &H) -> f32 {
    h.ctx.content_rect().max.x - form_edge(h)
}

/// Where the form starts, with its margin.
fn form_edge(h: &H) -> f32 {
    h.get_by_label("Details").rect().min.x - 16.0
}

/// The user fixture with settings in `cfg`, in a window of `size`.
fn start(root: &tempfile::TempDir, cfg: &tempfile::TempDir, tab: Tab, size: Vec2) -> H {
    let app = App::new(
        Some(root.path().to_path_buf()),
        Some(cfg.path().to_path_buf()),
    );
    let mut h = harness_on(app, tab);
    h.set_size(size);
    h.run();
    h
}

/// Drags from `from` by `by`, a few points per frame.
fn drag(h: &mut H, from: egui::Pos2, by: Vec2) {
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

/// The edge between the form and what is beside it, dragged `by` points.
fn drag_form(h: &mut H, by: f32) {
    let middle = h.ctx.content_rect().center().y;
    drag(h, egui::pos2(form_edge(h), middle), vec2(by, 0.0));
}

/// Where the list of problems starts, by its heading.
fn problems_top(h: &H) -> f32 {
    h.get_by_label_contains("Problems (").rect().min.y
}

/// The upper edge of the list of problems.
fn problems_edge(h: &H) -> f32 {
    // The heading is in the middle of 44 points.
    h.get_by_label_contains("Problems (").rect().center().y - 22.0
}

#[test]
fn switching_keeps_file_text_and_caret() {
    let (_td, mut h) = fixture();
    open_develop(&mut h);
    type_in_editor(&mut h, "x");
    let active = h.state().active().map(|p| p.to_path_buf());
    let text = active_text(&h);
    for tab in Tab::ALL {
        open_tab(&mut h, tab);
        assert_eq!(h.state().active().map(|p| p.to_path_buf()), active);
        assert_eq!(active_text(&h), text);
    }
    // The caret is still where it was: typing goes on right after the first character.
    type_in_editor(&mut h, "y");
    assert!(active_text(&h).contains("xy"));
}

#[test]
fn both_sides_keep_a_minimum_in_a_narrow_window() {
    let (_td, mut h) = fixture();
    for width in [900.0, 700.0, 640.0] {
        h.set_size(vec2(width, 500.0));
        open_tab(&mut h, Tab::Preview);
        let r = preview_rect(&h);
        assert!(r.width() >= 239.0, "{r:?}");
        if width < 900.0 {
            // The form takes its place instead of being beside it.
            assert!(h.query_by_label("Details").is_none());
            // The harness leaves 8 on each side.
            assert!(r.width() >= width - 16.0, "{r:?}");
        } else {
            assert!((r.max.x - form_edge(&h)).abs() <= 1.0, "{r:?}");
            assert!(form_width(&h) >= 239.0, "{r:?}");
        }
        // Theme and Settings have fixed columns, or one of them.
        for (tab, key) in [(Tab::Theme, "font.name"), (Tab::Settings, "showdelay")] {
            h.set_size(vec2(900.0, 500.0));
            open_tab(&mut h, tab);
            show_key(&mut h, key);
            h.set_size(vec2(width, 500.0));
            h.run();
            let field = h.get_by_role_and_label(Role::ComboBox, "New keys go to");
            let field = field.rect();
            assert!(field.width() >= 220.0, "{tab:?}: {field}");
            let menu = h.query_by_label("Menu preview").is_some();
            assert_eq!(menu, tab == Tab::Theme && width >= 900.0);
        }
    }
    // The preview keeps 120 px of height in a short window.
    h.set_size(vec2(900.0, 300.0));
    open_tab(&mut h, Tab::Preview);
    let r = preview_rect(&h);
    assert!(r.height() >= 119.0, "{r:?}");
}

/// Nothing the form shows widens it, and in a small window the preview keeps its share.
#[test]
fn selecting_entries_never_squeezes_what_is_beside_the_form() {
    let (_td, mut h) = fixture();
    open_develop(&mut h);
    let text = active_text(&h);
    open_tab(&mut h, Tab::Preview);
    let before = preview_rect(&h).width();
    for needle in ["item(", "menu(", "title='Notepad'"] {
        let at = text.find(needle).expect(needle);
        open_tab(&mut h, Tab::Text);
        h.state_mut().set_cursor_byte(at + 1);
        h.run();
        open_tab(&mut h, Tab::Preview);
        assert!(h.state().selection().is_some(), "{needle}");
        let now = preview_rect(&h).width();
        assert!(now >= before - 1.0, "{needle}: {before} -> {now}");
    }
    let value_left = |h: &H| {
        let combo = h.get_by_role_and_label(Role::ComboBox, "New keys go to");
        combo.rect().min.x
    };
    for (tab, key) in [(Tab::Theme, "font.name"), (Tab::Settings, "showdelay")] {
        open_tab(&mut h, tab);
        let before = value_left(&h);
        show_key(&mut h, key);
        assert!(h.state().selection().is_some(), "{key}");
        let now = value_left(&h);
        assert!(now >= before - 1.0, "{key}: {before} -> {now}");
    }
    let add_right = |h: &H, kind: &str| h.get_by_label(&format!("Add to {kind}")).rect().max.x;
    open_kind(&mut h, "Rules");
    let before = add_right(&h, "Rules");
    for kind in ["Variables", "Images"] {
        open_kind(&mut h, kind);
        h.get_by_role_and_label(Role::ListBox, kind)
            .get_all_by_role(Role::ListBoxOption)
            .next()
            .unwrap()
            .click();
        h.run();
        let now = add_right(&h, kind);
        assert!(now >= before - 1.0, "{kind}: {before} -> {now}");
    }
    h.set_size(vec2(760.0, 560.0));
    open_tab(&mut h, Tab::Preview);
    let r = preview_rect(&h);
    assert!(r.width() >= 190.0 && r.height() >= 200.0, "{r:?}");
}

/// The main journey in the smallest window, at 100 % and at the size 200 % zoom leaves of
/// 1280x800: the menu shows, its item is selected by a click, its title can be edited and some
/// code read, all without scrolling to them.
#[test]
fn small_windows_keep_room_for_every_step() {
    for size in [vec2(760.0, 560.0), vec2(640.0, 400.0), vec2(480.0, 320.0)] {
        let (_td, mut h) = project(&[(
            "shell.nss",
            b"item(title='first' pos=top cmd='a')\nitem(title='second' cmd='b')\n",
        )]);
        h.set_size(size);
        open_tab(&mut h, Tab::Preview);
        let row = h.get_by_label("Menu preview").get_by_label("first").rect();
        let preview = preview_rect(&h);
        assert!(preview.contains_rect(row), "{size:?}: {row:?} {preview:?}");
        assert!(preview.width() >= 320.0, "{size:?}: {preview:?}");
        h.get_by_label("Menu preview").get_by_label("first").click();
        h.run();
        assert!(h.state().selection().is_some(), "{size:?}");
        let title_in_sight = |h: &H| {
            let title = h.get_by_label("title value").rect();
            assert!(
                title.width() >= 150.0 && title.max.y < size.y - 60.0,
                "{size:?} {:?}: {title:?}",
                h.state().tab()
            );
        };
        title_in_sight(&h);
        // The text has the width of the window; the form is behind a button.
        open_tab(&mut h, Tab::Text);
        let left_top = h.get_by_label("Tabs").get_by_label("shell.nss").rect();
        let code = Rect::from_min_max(left_top.left_bottom(), egui::pos2(size.x, problems_top(&h)));
        assert!(
            code.width() >= size.x - 40.0 && code.height() >= 70.0,
            "{size:?}: {code:?}"
        );
        show_form(&mut h);
        title_in_sight(&h);
    }
}

/// Problems leave some lines of the text in sight in the smallest window.
#[test]
fn problems_leave_room_for_the_text() {
    let (_td, mut h) = project(&[(
        "shell.nss",
        b"item(titel='a' cmd='a')\nitem(titel='b' cmd='b')\nitem(titel='c' cmd='c')\n",
    )]);
    h.set_size(vec2(480.0, 320.0));
    open_tab(&mut h, Tab::Text);
    h.run();
    let tab = h.get_by_label("Tabs").get_by_label("shell.nss").rect();
    let code = problems_edge(&h) - tab.max.y;
    assert!(code >= 60.0, "{code}");
    // Their heading and a whole one.
    let list = h.get_by_role_and_label(Role::ListBox, "List of problems");
    let mut rows = list.query_all_by_role(Role::ListBoxOption);
    let first = rows.next().unwrap().rect();
    let status = h.ctx.content_rect().max.y - 32.0;
    assert!(first.max.y <= status, "{first} {status}");
}

/// A passing small window (or zoom) does not leave a panel small.
#[test]
fn sizes_come_back_after_a_small_window() {
    let (_td, mut h) = fixture();
    h.set_size(vec2(1280.0, 800.0));
    // The Preview tab has no form in a small window.
    open_tab(&mut h, Tab::Text);
    let before = form_width(&h);
    h.set_size(vec2(640.0, 400.0));
    h.run();
    assert!(h.query_by_label("Details").is_none());
    h.set_size(vec2(900.0, 600.0));
    h.run();
    assert!(form_width(&h) < before);
    h.set_size(vec2(1280.0, 800.0));
    h.run();
    assert_eq!(form_width(&h), before);
}

#[test]
fn zoom_is_in_more_and_saved() {
    let td = tempfile::tempdir().unwrap();
    let cfg = td.path().join("cfg");
    let zoom = |h: &mut H, item: &str| {
        open_more(h, &["Zoom", item]);
        h.run();
        close_menus(h);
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

#[test]
fn panel_sizes_survive_a_restart() {
    let (td, _) = fixture();
    let cfg = tempfile::tempdir().unwrap();
    let mut h = start(&td, &cfg, Tab::Preview, BIG);
    let before = form_width(&h);
    drag_form(&mut h, -100.0);
    let wide = form_width(&h);
    assert!((wide - before - 100.0).abs() < 4.0, "{before} -> {wide}");

    let mut h = start(&td, &cfg, Tab::Text, BIG);
    assert!((form_width(&h) - wide).abs() < 1.0);
    // The problems are under the text.
    let top = problems_top(&h);
    let x = h.ctx.content_rect().center().x;
    let edge = egui::pos2(x, problems_edge(&h));
    drag(&mut h, edge, vec2(0.0, -60.0));
    let higher = problems_top(&h);
    assert!((top - higher - 60.0).abs() < 4.0, "{top} -> {higher}");

    let h = start(&td, &cfg, Tab::Text, BIG);
    assert!((problems_top(&h) - higher).abs() < 1.0);

    // A window too small for it caps the size, and does not forget it.
    let mut h = start(&td, &cfg, Tab::Preview, vec2(1000.0, 700.0));
    assert!(form_width(&h) <= 466.0);
    h.set_size(BIG);
    h.run();
    assert!((form_width(&h) - wide).abs() < 1.0);
    let h = start(&td, &cfg, Tab::Preview, BIG);
    assert!((form_width(&h) - wide).abs() < 1.0);
}

/// The window has no room for the size the form had, so it is capped; a drag then still counts.
#[test]
fn a_drag_in_a_narrow_window_stays() {
    let (_td, mut h) = fixture();
    // Below this the form isn't beside anything.
    h.set_size(vec2(900.0, 560.0));
    open_tab(&mut h, Tab::Text);
    let before = form_width(&h);
    drag_form(&mut h, 80.0);
    let after = form_width(&h);
    assert!((before - after - 80.0).abs() < 4.0, "{before} -> {after}");
}

#[test]
fn unusable_saved_sizes_are_ignored() {
    let (td, _) = fixture();
    let cfg = tempfile::tempdir().unwrap();
    let default = form_width(&start(&td, &cfg, Tab::Preview, BIG));
    for json in [
        r#"{"panel_sizes":{"details":-5,"gone":3}}"#,
        r#"{"panel_sizes":"wide","format_on_save":true}"#,
    ] {
        std::fs::write(cfg.path().join("settings.json"), json).unwrap();
        let h = start(&td, &cfg, Tab::Preview, BIG);
        assert_eq!(form_width(&h), default, "{json}");
    }
    assert!(load_settings(cfg.path()).format_on_save);
}

/// What 200 % zoom leaves of the smallest window has no room for much, but nothing fails.
#[test]
fn the_smallest_window_can_be_zoomed() {
    let (_td, mut h) = fixture();
    h.set_size(vec2(240.0, 160.0));
    for tab in Tab::ALL {
        open_tab(&mut h, tab);
        h.run();
    }
}

/// In the smallest window More and its submenus scroll to each entry.
#[test]
fn more_is_reached_in_the_smallest_window() {
    let (_td, mut h) = fixture();
    h.set_size(vec2(480.0, 320.0));
    h.run();
    h.get_by_label("Top bar").get_by_label("More").click();
    h.run();
    for name in ["File", "Export to zip…"] {
        let entry = |h: &H, act: &dyn Fn(&egui_kittest::Node)| {
            act(&h.get_by_role_and_label(Role::Button, name));
        };
        entry(&h, &|n| n.scroll_to_me());
        h.run();
        entry(&h, &|n| {
            let r = n.rect();
            assert!(h.ctx.content_rect().contains_rect(r), "{name}: {r}");
        });
        if name == "File" {
            entry(&h, &|n| n.click());
            h.run();
        }
    }
}
