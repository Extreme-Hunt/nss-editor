#![cfg(windows)]

use eframe::egui;
use nss_editor::fonts::{FontIndex, ensure_font, font_registered};
use nss_editor::icons::IconCache;
use nss_eval::{FakeSystem, IconRef, Rgba, Scenario, Value, builtin_scenarios};
use nss_model::project::Project;
use nss_preview::{IconSource, PreviewEnv, build_menu, icon_source, resolve_theme};
use std::path::Path;

fn fonts_readable() -> bool {
    std::fs::read_dir(r"C:\Windows\Fonts").is_ok()
}

#[test]
fn font_lookup_matches_family_aliases_and_falls_back() {
    if !fonts_readable() {
        eprintln!("skipped: C:\\Windows\\Fonts is not readable");
        return;
    }
    let index = FontIndex::scan();

    let jb = index.find("JetBrainsMono NF").expect("JetBrainsMono NF");
    let name = jb.file_name().unwrap().to_string_lossy().to_lowercase();
    assert!(name.starts_with("jetbrainsmononerdfont"), "{name}");
    // The same family, spelled the other ways.
    assert_eq!(index.find("jetbrainsmono nf"), Some(jb.clone()));
    assert_eq!(index.find("JetBrainsMono Nerd Font"), Some(jb.clone()));
    assert_eq!(index.find("JetBrains Mono NF"), Some(jb.clone()));

    assert!(index.find("Segoe UI").is_some());
    assert!(index.find("segoe ui").is_some());
    assert!(index.find("No Such Font 123").is_none());
    assert!(index.find("").is_none());

    let glyph = index.glyph_font().expect("a Segoe icon font");
    let g = glyph.file_name().unwrap().to_string_lossy().to_lowercase();
    assert!(g == "segoeicons.ttf" || g == "segmdl2.ttf", "{g}");

    let ctx = egui::Context::default();
    let (fam, note) = ensure_font(&ctx, index, "JetBrainsMono NF");
    assert_eq!(fam, egui::FontFamily::Name("JetBrainsMono NF".into()));
    assert_eq!(note, None);
    assert!(font_registered(&ctx, "JetBrainsMono NF"));
    let (again, note) = ensure_font(&ctx, index, "JetBrainsMono NF");
    assert_eq!((again, note), (fam, None));

    let (fam, note) = ensure_font(&ctx, index, "No Such Font 123");
    assert_eq!(fam, egui::FontFamily::Proportional);
    assert_eq!(
        note.as_deref(),
        Some("font 'No Such Font 123' not found, using Segoe UI")
    );
    assert!(!font_registered(&ctx, "No Such Font 123"));
}

#[test]
fn empty_font_dirs_find_nothing() {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("notes.txt"), "x").unwrap();
    std::fs::write(td.path().join("broken.ttf"), [0u8; 7]).unwrap();
    let index = FontIndex::from_dirs(&[td.path().to_path_buf(), td.path().join("missing")]);
    assert!(index.find("Segoe UI").is_none());
    assert!(index.glyph_font().is_none());
}

#[test]
fn real_system_font_exists_uses_the_index() {
    use nss_eval::System;
    if !fonts_readable() {
        return;
    }
    assert!(nss_editor::real_system::RealSystem.font_exists("Segoe UI"));
    assert!(!nss_editor::real_system::RealSystem.font_exists("No Such Font 123"));
}

fn user_project() -> Project {
    Project::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user"))
        .unwrap()
}

fn declared_svg(name: &str) -> String {
    let project = user_project();
    let mut sc: Scenario = builtin_scenarios()
        .into_iter()
        .find(|s| s.name == "File")
        .unwrap();
    sc.dark = true;
    let system = FakeSystem::new();
    let th = resolve_theme(&project, &sc, &system);
    let env = PreviewEnv {
        scenario: &sc,
        system: &system,
        theme_dark: th.dark,
        image_colors: th.image_colors,
    };
    let tree = build_menu(&project, &env);
    let icon = Value::Icon(IconRef {
        name: name.into(),
        args: vec![],
    });
    match icon_source(&icon, &mut |n| tree.image_decl(n, &env), &th) {
        IconSource::Svg(s) => s,
        other => panic!("{other:?}"),
    }
}

fn opaque(img: &egui::ColorImage) -> usize {
    img.pixels().iter().filter(|p| p.a() > 0).count()
}

#[test]
fn svg_rasterises() {
    let svg = declared_svg("copy");
    let cache = IconCache::default();
    let img = cache
        .rasterise(&IconSource::Svg(svg.clone()), 16)
        .expect("copy svg rasterises");
    assert_eq!(img.resolution(), [16, 16]);
    assert!(opaque(&img) > 10, "{}", opaque(&img));

    let mut cache = IconCache::default();
    let ctx = egui::Context::default();
    let tex = cache
        .get(&ctx, &IconSource::Svg(svg), 16, FontIndex::scan())
        .expect("texture");
    assert_eq!(tex.resolution(), [16, 16]);
}

#[test]
fn exe_icon_extracts() {
    if !Path::new(r"C:\Windows\explorer.exe").exists() {
        return;
    }
    let src = IconSource::File {
        path: r"C:\Windows\explorer.exe".into(),
        index: 0,
    };
    let cache = IconCache::default();
    let img = cache.rasterise(&src, 16).expect("explorer icon");
    assert_eq!(img.resolution(), [16, 16]);
    assert!(opaque(&img) > 10);
    // Another size is scaled to fit.
    assert_eq!(cache.rasterise(&src, 24).unwrap().resolution(), [24, 24]);
}

#[test]
fn swatch_and_placeholder_textures() {
    let mut cache = IconCache::default();
    let ctx = egui::Context::default();
    let red = Rgba::parse("#f00").unwrap();
    let tex = cache
        .get(&ctx, &IconSource::Swatch(red), 12, FontIndex::scan())
        .unwrap();
    assert_eq!(tex.resolution(), [12, 12]);
    let img = cache.rasterise(&IconSource::Swatch(red), 12).unwrap();
    assert!(img.pixels().iter().all(|p| p.r() == 255 && p.a() == 255));

    // Glyphs and built-in glyph ids are text, not textures.
    let glyph = IconSource::Glyph {
        ch: '\u{E0F3}',
        color: None,
        size: None,
        font: None,
    };
    assert!(cache.get(&ctx, &glyph, 16, FontIndex::scan()).is_none());
    assert!(
        cache
            .get(
                &ctx,
                &IconSource::Builtin("copy".into()),
                16,
                FontIndex::scan()
            )
            .is_none()
    );
    // An unknown id and a placeholder get a square.
    assert!(
        cache
            .get(
                &ctx,
                &IconSource::Builtin("no_such_id_zz".into()),
                16,
                FontIndex::scan()
            )
            .is_some()
    );
    assert!(
        cache
            .get(
                &ctx,
                &IconSource::Placeholder("x".into()),
                16,
                FontIndex::scan()
            )
            .is_some()
    );
}

#[test]
fn bad_icon_is_none_and_cached() {
    let mut cache = IconCache::default();
    let ctx = egui::Context::default();
    let index = FontIndex::scan();
    let bad = [
        IconSource::Svg("<svg this is not xml".into()),
        IconSource::Svg("<svg><g></svg>".into()),
        IconSource::File {
            path: r"C:\no\such\file.png".into(),
            index: 0,
        },
        IconSource::File {
            path: r"C:\no\such\file.dll".into(),
            index: -999,
        },
        IconSource::File {
            path: "a\0b.ico".into(),
            index: 0,
        },
    ];
    for src in &bad {
        assert!(cache.get(&ctx, src, 16, index).is_none(), "{src:?}");
    }
    let tried = cache.raster_attempts();
    assert_eq!(tried, bad.len());
    for src in &bad {
        assert!(cache.get(&ctx, src, 16, index).is_none());
    }
    assert_eq!(cache.raster_attempts(), tried, "failures are not retried");
    // A different size is a different key.
    assert!(cache.get(&ctx, &bad[0], 20, index).is_none());
    assert_eq!(cache.raster_attempts(), tried + 1);
}
