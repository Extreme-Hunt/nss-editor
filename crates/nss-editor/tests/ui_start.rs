//! The start screen: what is offered while no project is open.

mod common;

use common::*;
use eframe::egui::{accesskit::Role, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::App;
use nss_editor::config::push_recent;

fn folder(td: &tempfile::TempDir, name: &str) -> std::path::PathBuf {
    let dir = td.path().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("shell.nss"), "item(title='a')\n").unwrap();
    dir
}

#[test]
fn recent_projects_open_with_a_click_or_the_keyboard() {
    let td = tempfile::tempdir().unwrap();
    let cfg = td.path().join("cfg");
    let (one, two) = (folder(&td, "one"), folder(&td, "two"));
    push_recent(&cfg, &one).unwrap();
    push_recent(&cfg, &two).unwrap();

    let mut h = harness_as_started(App::new(None, Some(cfg.clone())));
    // Nothing that needs a project is in the way.
    for panel in ["Columns", "Inspector"] {
        assert!(h.query_by_label(panel).is_none(), "{panel}");
    }
    h.get_by_label("Open one").click();
    h.run();
    assert_eq!(h.state().workspace().unwrap().root(), one);
    assert!(h.query_by_label("Columns").is_some());
    assert!(h.query_by_label("Open two").is_none());

    let mut h = harness_for(App::new(None, Some(cfg)));
    h.get_by_label("Open two").focus();
    h.run();
    h.key_press(eframe::egui::Key::Enter);
    h.run();
    assert_eq!(h.state().workspace().unwrap().root(), two);
}

#[test]
fn a_recent_project_that_is_gone_says_so() {
    let td = tempfile::tempdir().unwrap();
    let cfg = td.path().join("cfg");
    let (one, two) = (folder(&td, "one"), folder(&td, "two"));
    push_recent(&cfg, &one).unwrap();
    push_recent(&cfg, &two).unwrap();
    std::fs::remove_dir_all(&two).unwrap();
    let mut h = harness_for(App::new(None, Some(cfg)));
    h.get_by_label("Open two").click();
    h.run();
    assert!(
        status_text(&h).contains("Could not open"),
        "{}",
        status_text(&h)
    );
    // The screen is still there, and still works.
    h.get_by_label("Open one").click();
    h.run();
    assert_eq!(h.state().workspace().unwrap().root(), one);
}

#[test]
fn without_an_install_the_active_project_is_off_and_everything_fits() {
    let td = tempfile::tempdir().unwrap();
    let cfg = td.path().join("cfg");
    let long = "a-really-long-folder-name-for-the-context-menu-configuration/and-another-long-one";
    for i in 0..10 {
        push_recent(&cfg, &folder(&td, &format!("{long}/p{i}"))).unwrap();
    }
    let mut h = harness_for(App::new(None, Some(cfg)));
    h.set_size(vec2(760.0, 560.0));
    h.run();
    let window = h.ctx.content_rect();
    let active = h.get_by_role_and_label(Role::Button, "Open active project");
    assert!(active.accesskit_node().is_disabled());
    for name in ["Open folder…", "New project…", "Open active project"] {
        assert!(window.contains_rect(h.get_by_label(name).rect()), "{name}");
    }
    let row = h.get_by_label("Open p9").rect();
    assert!(window.x_range().contains(row.max.x), "{row:?}");
}
