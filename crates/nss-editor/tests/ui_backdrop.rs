//! The preview's backdrop: the setting, the fallbacks and what is painted under the menu.

mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use eframe::egui::accesskit::Toggled;
use eframe::egui::{Color32, Rect, Shape, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Tab};
use nss_editor::config::{Backdrop, load_settings, save_settings};

const DARK: Color32 = Color32::from_rgb(0x20, 0x20, 0x20);
const LIGHT: Color32 = Color32::from_rgb(0xf3, 0xf3, 0xf3);

const MENU: &str = "item(title='Alpha' cmd='notepad.exe')\nitem(title='Beta' cmd='notepad.exe')\n";

/// A one-item project whose menu is translucent acrylic.
fn acrylic_project() -> (tempfile::TempDir, H) {
    let text = format!("theme{{ background.effect = 3 background.opacity = 50 }}\n{MENU}");
    project(&[("shell.nss", text.as_bytes())])
}

/// Every filled rectangle painted last frame, with whether it has a texture.
fn rects(harness: &H) -> Vec<(Rect, Color32, bool)> {
    fn walk(shape: &Shape, out: &mut Vec<(Rect, Color32, bool)>) {
        match shape {
            Shape::Rect(r) => out.push((r.rect, r.fill, r.brush.is_some())),
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in &harness.output().shapes {
        walk(&s.shape, &mut out);
    }
    out
}

fn row_rect(harness: &mut H, label: &str) -> Rect {
    region(harness, "Menu preview").get_by_label(label).rect()
}

/// A rectangle of exactly `fill` (untextured) covers the row.
fn painted_under(harness: &mut H, label: &str, fill: Color32) -> bool {
    let row = row_rect(harness, label);
    rects(harness)
        .iter()
        .any(|(r, c, tex)| !tex && *c == fill && r.contains_rect(row))
}

/// The checkerboard (a repeated texture) covers the row, and no flat colour does.
fn checkered_under(harness: &mut H, label: &str) -> bool {
    let row = row_rect(harness, label);
    let all = rects(harness);
    all.iter().any(|(r, _, tex)| *tex && r.contains_rect(row))
        && !all
            .iter()
            .any(|(r, c, tex)| !tex && *c == DARK && r.contains_rect(row))
}

/// Steps until the backdrop's image work is done (it runs off the UI thread).
fn settle(harness: &mut H) {
    open_tab(harness, Tab::Preview);
    for _ in 0..500 {
        harness.step();
        if !harness.state().backdrop_loading() {
            harness.run();
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the backdrop never finished loading");
}

fn write_png(path: &Path, w: u32, h: u32) {
    image::RgbaImage::from_fn(w, h, |x, y| {
        image::Rgba([(x * 255 / w) as u8, (y * 255 / h) as u8, 128, 255])
    })
    .save(path)
    .unwrap();
}

#[test]
fn backdrop_setting_roundtrips() {
    let td = tempfile::tempdir().unwrap();
    let dir = td.path();
    // A settings file from before backdrops loads with the default and keeps its other keys.
    std::fs::write(
        dir.join("settings.json"),
        r#"{ "install_dir": "C:\\Shell" }"#,
    )
    .unwrap();
    let old = load_settings(dir);
    assert_eq!(old.preview_backdrop, Backdrop::Dark);
    assert_eq!(old.install_dir.as_deref(), Some(Path::new(r"C:\Shell")));

    for b in [
        Backdrop::Dark,
        Backdrop::Light,
        Backdrop::Checkered,
        Backdrop::Image(r"C:\pics\sea.jpg".into()),
        Backdrop::Wallpaper,
    ] {
        let mut s = old.clone();
        s.preview_backdrop = b.clone();
        save_settings(dir, &s).unwrap();
        assert_eq!(load_settings(dir), s, "{b:?}");
    }

    // A backdrop this version doesn't know keeps the rest of the settings.
    std::fs::write(
        dir.join("settings.json"),
        r#"{ "install_dir": "C:\\Shell", "preview_backdrop": "Hologram" }"#,
    )
    .unwrap();
    let s = load_settings(dir);
    assert_eq!(s.preview_backdrop, Backdrop::Dark);
    assert_eq!(s.install_dir.as_deref(), Some(Path::new(r"C:\Shell")));

    // A choice made in the app is saved, and the next start uses it.
    let mut app = App::new(None, Some(dir.to_path_buf()));
    app.set_backdrop(Backdrop::Light);
    assert_eq!(load_settings(dir).preview_backdrop, Backdrop::Light);
    assert_eq!(
        load_settings(dir).install_dir.as_deref(),
        Some(Path::new(r"C:\Shell"))
    );
    assert_eq!(
        App::new(None, Some(dir.to_path_buf())).backdrop(),
        &Backdrop::Light
    );
}

#[test]
fn missing_image_falls_back() {
    let (td, mut harness) = project(&[("shell.nss", MENU.as_bytes())]);
    // The size the window opens in: the bar has room for the backdrop.
    harness.set_size(vec2(1280.0, 800.0));

    harness
        .state_mut()
        .set_backdrop(Backdrop::Image(td.path().join("missing.png")));
    settle(&mut harness);
    assert!(harness.state().backdrop_note().is_some());
    assert!(checkered_under(&mut harness, "Alpha"));
    assert!(harness.query_by_label_contains("missing.png").is_some());

    let broken = td.path().join("broken.png");
    std::fs::write(&broken, b"not a png").unwrap();
    harness.state_mut().set_backdrop(Backdrop::Image(broken));
    settle(&mut harness);
    assert!(harness.state().backdrop_note().is_some());
    assert!(checkered_under(&mut harness, "Alpha"));

    // The harness's fake system has no wallpaper.
    harness.state_mut().set_backdrop(Backdrop::Wallpaper);
    settle(&mut harness);
    assert_eq!(harness.state().backdrop_note(), Some("No wallpaper image"));
    assert!(checkered_under(&mut harness, "Alpha"));
    assert!(harness.query_by_label("No wallpaper image").is_some());

    // A good choice clears the note.
    harness.state_mut().set_backdrop(Backdrop::Light);
    harness.run();
    assert_eq!(harness.state().backdrop_note(), None);
}

#[test]
fn switching_backdrop_changes_the_colour_under_the_menu() {
    let (_td, mut harness) = project(&[("shell.nss", MENU.as_bytes())]);
    harness.set_size(vec2(1280.0, 800.0));
    harness.run();
    assert_eq!(harness.state().backdrop(), &Backdrop::Dark);
    assert!(painted_under(&mut harness, "Alpha", DARK));
    assert!(!painted_under(&mut harness, "Alpha", LIGHT));

    let pressed = |h: &H, name: &str| {
        let button = h.get_by_label(name).accesskit_node().toggled();
        button == Some(Toggled::True)
    };
    assert!(pressed(&harness, "Dark backdrop"));
    harness.get_by_label("Light backdrop").click();
    harness.run();
    assert!(pressed(&harness, "Light backdrop") && !pressed(&harness, "Dark backdrop"));
    assert_eq!(harness.state().backdrop(), &Backdrop::Light);
    assert!(painted_under(&mut harness, "Alpha", LIGHT));
    assert!(!painted_under(&mut harness, "Alpha", DARK));
}

#[test]
fn blur_is_computed_once_not_per_frame() {
    let (td, mut harness) = acrylic_project();
    let png = td.path().join("sea.png");
    write_png(&png, 96, 64);
    harness.state_mut().set_backdrop(Backdrop::Image(png));
    settle(&mut harness);
    assert_eq!(harness.state().backdrop_note(), None);
    assert_eq!(harness.state().backdrop_blurs(), 1);

    // The image is drawn behind the menu, and its blurred copy inside the menu.
    let row = row_rect(&mut harness, "Alpha");
    let textured: Vec<Rect> = rects(&harness)
        .into_iter()
        .filter(|(r, _, tex)| *tex && r.contains_rect(row))
        .map(|(r, _, _)| r)
        .collect();
    assert_eq!(textured.len(), 2, "{textured:?}");

    for _ in 0..10 {
        harness.step();
    }
    assert_eq!(harness.state().backdrop_blurs(), 1, "no blur per frame");

    // A bigger preview needs a bigger copy: one more blur, then none again.
    harness.set_size(eframe::egui::vec2(1800.0, 1100.0));
    settle(&mut harness);
    assert_eq!(harness.state().backdrop_blurs(), 2);
    for _ in 0..10 {
        harness.step();
    }
    assert_eq!(harness.state().backdrop_blurs(), 2);
}

#[test]
fn opaque_menu_has_no_blurred_sample() {
    let (td, mut harness) = project(&[("shell.nss", MENU.as_bytes())]);
    let png = td.path().join("sea.png");
    write_png(&png, 96, 64);
    harness.state_mut().set_backdrop(Backdrop::Image(png));
    settle(&mut harness);
    let row = row_rect(&mut harness, "Alpha");
    let textured = rects(&harness)
        .into_iter()
        .filter(|(r, _, tex)| *tex && r.contains_rect(row))
        .count();
    assert_eq!(textured, 1, "only the backdrop itself");
}

#[test]
fn wallpaper_comes_from_the_system() {
    let (td, mut harness) = project(&[("shell.nss", MENU.as_bytes())]);
    let png = td.path().join("wall.png");
    write_png(&png, 32, 32);
    harness.state_mut().set_system(Box::new(
        nss_eval::FakeSystem::new().with_wallpaper(png.to_str().unwrap()),
    ));
    harness.state_mut().set_backdrop(Backdrop::Wallpaper);
    settle(&mut harness);
    assert_eq!(harness.state().backdrop_note(), None);
    let row = row_rect(&mut harness, "Alpha");
    assert!(
        rects(&harness)
            .iter()
            .any(|(r, _, tex)| *tex && r.contains_rect(row))
    );
}

#[test]
fn changing_the_system_resolves_the_wallpaper_again() {
    let (td, mut harness) = project(&[("shell.nss", MENU.as_bytes())]);
    let png = td.path().join("wall.png");
    write_png(&png, 32, 32);
    harness.state_mut().set_backdrop(Backdrop::Wallpaper);
    settle(&mut harness);
    assert_eq!(harness.state().backdrop_note(), Some("No wallpaper image"));
    harness.state_mut().set_system(Box::new(
        nss_eval::FakeSystem::new().with_wallpaper(png.to_str().unwrap()),
    ));
    settle(&mut harness);
    assert_eq!(harness.state().backdrop_note(), None);
}

#[test]
fn switching_away_during_a_load_drops_the_image() {
    let (td, mut harness) = acrylic_project();
    let png = td.path().join("sea.png");
    write_png(&png, 96, 64);
    harness.state_mut().set_backdrop(Backdrop::Image(png));
    // One frame starts the image's preparation; switch before it is collected.
    harness.step();
    assert!(harness.state().backdrop_loading());
    harness.state_mut().set_backdrop(Backdrop::Light);
    // Give the abandoned worker time to finish, then draw a few frames.
    std::thread::sleep(Duration::from_millis(500));
    settle(&mut harness);
    for _ in 0..5 {
        harness.step();
    }
    assert_eq!(harness.state().backdrop(), &Backdrop::Light);
    assert_eq!(harness.state().backdrop_note(), None);
    assert!(painted_under(&mut harness, "Alpha", LIGHT));
    let row = row_rect(&mut harness, "Alpha");
    assert!(
        !rects(&harness)
            .iter()
            .any(|(r, _, tex)| *tex && r.contains_rect(row)),
        "no image texture after switching to Light"
    );
}

/// Nothing of the window's own colour is left around the menu.
#[test]
fn the_backdrop_fills_the_room() {
    let (_td, mut harness) = project(&[("shell.nss", MENU.as_bytes())]);
    settle(&mut harness);
    let room = harness.state().preview_rect().unwrap();
    let bar = harness.get_by_label("Light backdrop").rect();
    let drawn = rects(&harness);
    let area = drawn.iter().find(|(_, c, _)| *c == DARK).unwrap().0;
    assert_eq!((area.min.x, area.max), (room.min.x, room.max));
    assert!(area.min.y - bar.max.y < 10.0, "{area:?} {bar:?}");
}
