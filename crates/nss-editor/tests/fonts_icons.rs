#![cfg(windows)]

use eframe::egui;
use nss_editor::fonts::{FontIndex, ensure_font, font_registered, glyph_codes};
use nss_editor::icons::IconCache;
use nss_eval::{FakeSystem, IconRef, Rgba, Scenario, Value, builtin_scenarios};
use nss_model::project::Project;
use nss_preview::{IconSource, PreviewEnv, build_menu_with_budget, icon_source, resolve_theme};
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

    assert!(index.find("Segoe UI").is_some());
    assert!(index.find("segoe ui").is_some());
    assert!(index.find("No Such Font 123").is_none());
    assert!(index.find("").is_none());

    let glyph = index.glyph_font().expect("a Segoe icon font");
    let g = glyph.file_name().unwrap().to_string_lossy().to_lowercase();
    assert!(g == "segoeicons.ttf" || g == "segmdl2.ttf", "{g}");

    let ctx = egui::Context::default();
    let (fam, note) = ensure_font(&ctx, index, "No Such Font 123", 400, false);
    assert_eq!(fam, egui::FontFamily::Proportional);
    assert_eq!(
        note.as_deref(),
        Some("font 'No Such Font 123' not found, using Segoe UI")
    );
    assert!(!font_registered(&ctx, "No Such Font 123"));
}

/// Needs a font that Windows doesn't come with.
#[test]
fn a_nerd_font_is_found_by_each_of_its_names() {
    let index = FontIndex::scan();
    let Some(jb) = index.find("JetBrainsMono NF") else {
        eprintln!("skipped: JetBrainsMono NF is not installed");
        return;
    };
    let name = jb.file_name().unwrap().to_string_lossy().to_lowercase();
    assert!(name.starts_with("jetbrainsmononerdfont"), "{name}");
    // The same family, spelled the other ways.
    assert_eq!(index.find("jetbrainsmono nf"), Some(jb.clone()));
    assert_eq!(index.find("JetBrainsMono Nerd Font"), Some(jb.clone()));
    assert_eq!(index.find("JetBrains Mono NF"), Some(jb.clone()));

    let ctx = egui::Context::default();
    let (fam, note) = ensure_font(&ctx, index, "JetBrainsMono NF", 400, false);
    assert_eq!(fam, egui::FontFamily::Name("JetBrainsMono NF".into()));
    assert_eq!(note, None);
    assert!(font_registered(&ctx, "JetBrainsMono NF"));
    let (again, note) = ensure_font(&ctx, index, "JetBrainsMono NF", 400, false);
    assert_eq!((again, note), (fam, None));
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
    let tree = build_menu_with_budget(&project, &env, None);
    let icon = Value::Icon(IconRef {
        name: name.into(),
        args: vec![],
    });
    match icon_source(&icon, &mut |n| tree.image_decl(n, &env)) {
        IconSource::Svg(s) => s.to_string(),
        other => panic!("{other:?}"),
    }
}

fn icons() -> IconCache {
    #[cfg(windows)]
    nss_editor::svg_process::use_exe(env!("CARGO_BIN_EXE_nss-editor"));
    IconCache::default()
}

fn opaque(img: &egui::ColorImage) -> usize {
    img.pixels().iter().filter(|p| p.a() > 0).count()
}

#[test]
fn svg_rasterises() {
    let svg = declared_svg("copy");
    let cache = icons();
    let img = cache
        .rasterise(&IconSource::Svg(svg.as_str().into()), 16)
        .expect("copy svg rasterises");
    assert_eq!(img.resolution(), [16, 16]);
    assert!(opaque(&img) > 10, "{}", opaque(&img));

    let mut cache = icons();
    let ctx = egui::Context::default();
    let tex = cache
        .get(&ctx, &IconSource::Svg(svg.into()), 16)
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
    let cache = icons();
    let img = cache.rasterise(&src, 16).expect("explorer icon");
    assert_eq!(img.resolution(), [16, 16]);
    assert!(opaque(&img) > 10);
    // Another size is scaled to fit.
    assert_eq!(cache.rasterise(&src, 24).unwrap().resolution(), [24, 24]);
}

#[test]
fn swatch_and_placeholder_textures() {
    let mut cache = icons();
    let ctx = egui::Context::default();
    let red = Rgba::parse("#f00").unwrap();
    let tex = cache.get(&ctx, &IconSource::Swatch(red), 12).unwrap();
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
    assert!(cache.get(&ctx, &glyph, 16).is_none());
    assert!(
        cache
            .get(&ctx, &IconSource::Builtin("copy".into()), 16)
            .is_none()
    );
    // An unknown id and a placeholder get a square.
    assert!(
        cache
            .get(&ctx, &IconSource::Builtin("no_such_id_zz".into()), 16)
            .is_some()
    );
    assert!(
        cache
            .get(&ctx, &IconSource::Placeholder("x".into()), 16)
            .is_some()
    );
}

#[test]
fn bad_icon_is_none_and_cached() {
    let mut cache = icons();
    let ctx = egui::Context::default();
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
        assert!(cache.get(&ctx, src, 16).is_none(), "{src:?}");
    }
    let tried = cache.raster_attempts();
    assert_eq!(tried, bad.len());
    for src in &bad {
        assert!(cache.get(&ctx, src, 16).is_none());
    }
    assert_eq!(cache.raster_attempts(), tried, "failures are not retried");
    // A different size is a different key.
    assert!(cache.get(&ctx, &bad[0], 20).is_none());
    assert_eq!(cache.raster_attempts(), tried + 1);

    // `clear` forgets failures too.
    cache.clear();
    assert!(cache.get(&ctx, &bad[0], 20).is_none());
    assert_eq!(cache.raster_attempts(), tried + 2);
}

#[test]
fn icon_files_on_network_or_device_paths_are_never_read() {
    let td = tempfile::tempdir().unwrap();
    let png = td.path().join("ok.png");
    image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 0, 0, 255]))
        .save(&png)
        .unwrap();
    let local = png.display().to_string();
    let cache = icons();
    let file = |path: String| IconSource::File { path, index: 0 };
    assert!(cache.rasterise(&file(local.clone()), 16).is_some());
    // The same local file through the device namespace: readable if the guard were missing.
    assert!(
        cache
            .rasterise(&file(format!(r"\\.\{local}")), 16)
            .is_none()
    );
    assert!(
        cache
            .rasterise(&file(format!(r"\\?\{local}")), 16)
            .is_some()
    );
    if Path::new(r"C:\Windows\explorer.exe").exists() {
        let exe = file(r"\\.\C:\Windows\explorer.exe".into());
        assert!(cache.rasterise(&exe, 16).is_none(), "exe icons too");
    }
    let mut cache = icons();
    let ctx = egui::Context::default();
    let started = std::time::Instant::now();
    for p in [
        r"\\unreachable-host-x\share\x.ico",
        r"\\.\pipe\nss-editor-test.png",
        r"//unreachable-host-x/share/x.svg",
        r"\\?\UNC\unreachable-host-x\share\x.dll",
    ] {
        assert!(cache.get(&ctx, &file(p.into()), 16).is_none());
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
}

fn opaque_count(img: &egui::ColorImage) -> usize {
    img.pixels().iter().filter(|p| p.a() > 0).count()
}

#[test]
fn svg_never_reads_files_named_inside_it() {
    let td = tempfile::tempdir().unwrap();
    let inner = td.path().join("a.svg");
    std::fs::write(
        &inner,
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'><rect width='16' height='16' fill='red'/></svg>",
    )
    .unwrap();
    let cache = icons();
    // Control: the same file drawn on purpose does fill the canvas.
    let direct = IconSource::File {
        path: inner.display().to_string(),
        index: 0,
    };
    assert_eq!(opaque_count(&cache.rasterise(&direct, 16).unwrap()), 256);
    for href in [
        inner.display().to_string(),
        format!("file:///{}", inner.display().to_string().replace('\\', "/")),
        r"\\localhost\c$\Windows\win.ini".to_string(),
    ] {
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' viewBox='0 0 16 16'><image width='16' height='16' href='{href}' xlink:href='{href}'/></svg>"
        );
        let img = cache.rasterise(&IconSource::Svg(svg.into()), 16);
        assert_eq!(img.map_or(0, |i| opaque_count(&i)), 0, "{href}");
    }
}

#[test]
fn svg_namespace_is_added_only_to_the_root() {
    let cache = icons();
    // The only xmlns here is on a child, so the root still needs its own: the old "xmlns= anywhere"
    // check skipped the injection and the parse failed.
    let svg = "<svg viewBox='0 0 16 16'><g xmlns='http://www.w3.org/2000/svg'><rect width='16' height='16' fill='red'/></g></svg>";
    let _ = cache.rasterise(&IconSource::Svg(svg.into()), 16);
    let plain = "<?xml version='1.0'?><!-- c --><svg viewBox='0 0 16 16'><rect width='16' height='16' fill='red'/></svg>";
    let img = cache.rasterise(&IconSource::Svg(plain.into()), 16).unwrap();
    assert_eq!(opaque_count(&img), 256);
    // A start tag that already has the namespace is left alone.
    let ns = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'><rect width='16' height='16'/></svg>";
    assert!(cache.rasterise(&IconSource::Svg(ns.into()), 16).is_some());
    // An uppercase tag name is not an SVG element in XML; it fails cleanly.
    assert!(
        cache
            .rasterise(&IconSource::Svg("<SVG viewBox='0 0 1 1'></SVG>".into()), 16)
            .is_none()
    );
}

#[test]
fn image_files_have_size_limits_and_unknown_extensions_are_none() {
    let td = tempfile::tempdir().unwrap();
    let cache = icons();
    let png = |name: &str, w: u32, h: u32| {
        let p = td.path().join(name);
        image::RgbaImage::from_pixel(w, h, image::Rgba([255, 0, 0, 255]))
            .save(&p)
            .unwrap();
        IconSource::File {
            path: p.display().to_string(),
            index: 0,
        }
    };
    let ok = cache.rasterise(&png("ok.png", 16, 16), 16).unwrap();
    assert_eq!(opaque_count(&ok), 256);
    assert!(cache.rasterise(&png("wide.png", 5000, 2), 16).is_none());
    assert!(cache.rasterise(&png("tall.png", 2, 5000), 16).is_none());

    if Path::new(r"C:\Windows\explorer.exe").exists() {
        let copy = td.path().join("explorer.xyz");
        std::fs::copy(r"C:\Windows\explorer.exe", &copy).unwrap();
        let src = IconSource::File {
            path: copy.display().to_string(),
            index: 0,
        };
        assert!(cache.rasterise(&src, 16).is_none(), "only exe and dll");
    }
}

#[test]
fn fonts_are_registered_once_per_face_and_misses_are_remembered() {
    if !fonts_readable() {
        return;
    }
    let index = FontIndex::scan();
    let ctx = egui::Context::default();
    let (a, _) = ensure_font(&ctx, index, "Segoe UI", 400, false);
    let (b, _) = ensure_font(&ctx, index, "segoe ui", 400, false);
    let (c, _) = ensure_font(&ctx, index, "SEGOE UI", 400, false);
    assert_eq!(a, b);
    assert_eq!(b, c);
    assert_eq!(nss_editor::fonts::fonts_loaded(&ctx), 1);
    for _ in 0..3 {
        let (f, note) = ensure_font(&ctx, index, "No Such Font 123", 400, false);
        assert_eq!(f, egui::FontFamily::Proportional);
        assert!(note.is_some());
    }
    assert_eq!(nss_editor::fonts::fonts_loaded(&ctx), 1);
    assert_eq!(nss_editor::fonts::font_misses(&ctx), 1);
}

#[test]
fn glyph_codes_and_families() {
    if !fonts_readable() {
        eprintln!("skipped: C:\\Windows\\Fonts is not readable");
        return;
    }
    let index = FontIndex::scan();
    let families = index.families();
    // As the fonts spell them, once each.
    assert!(
        families.iter().any(|f| f == "Segoe Fluent Icons"),
        "{families:?}"
    );
    assert_eq!(
        families
            .iter()
            .filter(|f| f.eq_ignore_ascii_case("segoe ui"))
            .count(),
        1
    );
    for name in ["Segoe Fluent Icons", "Segoe MDL2 Assets"] {
        let (path, face) = index.find_face(name, 400, false).expect(name);
        let codes = glyph_codes(&path, face);
        assert!(codes.contains(&'\u{E115}'), "{name}");
        assert!(codes.len() > 500, "{name}: {}", codes.len());
        assert!(codes.iter().all(|c| ('\u{E000}'..='\u{F8FF}').contains(c)));
        assert!(codes.windows(2).all(|w| w[0] < w[1]));
    }
    // A text font has few private-use glyphs; a missing file or face has none.
    let (path, face) = index.find_face("Segoe UI", 400, false).expect("Segoe UI");
    assert!(glyph_codes(&path, face).len() < 50);
    assert!(glyph_codes(Path::new(r"C:\no\such.ttf"), 0).is_empty());
    let (path, _) = index.find_face("Segoe Fluent Icons", 400, false).unwrap();
    assert!(glyph_codes(&path, 7).is_empty());
}

/// On this machine: the plain family name resolves to the Regular file, not a Nerd Font weight
/// file such as ExtraBold.
#[test]
#[ignore = "reads the machine's installed fonts"]
fn jetbrains_mono_nf_resolves_to_the_regular_file() {
    let index = FontIndex::scan();
    let (path, _) = index
        .find_face("JetBrainsMono NF", 400, false)
        .expect("JetBrainsMono NF installed");
    let name = path.file_name().unwrap().to_string_lossy().to_lowercase();
    assert!(name.contains("regular"), "got {name}");
}

/// On this machine: Shell's own glyph font, read from the installed `shell.dll` (read only, never
/// loaded), has Shell's glyphs and egui draws them with it.
#[test]
#[ignore = "reads the installed shell.dll"]
fn reads_real_fonticon() {
    use nss_editor::fonts::{ShellFont, glyph_family, set_shell_font, shell_glyphs};
    use std::sync::Arc;
    let dll = Path::new(r"C:\Program Files\Nilesoft Shell\shell.dll");
    let bytes = nss_editor::shell_font::shell_glyph_font(dll).expect("FONTICON in shell.dll");
    let face = ttf_parser::Face::parse(&bytes, 0).unwrap();
    for ch in ['\u{E253}', '\u{E0F3}'] {
        assert!(face.glyph_index(ch).is_some_and(|g| g.0 != 0), "{ch:?}");
    }
    let font = Arc::new(ShellFont::from_bytes(bytes));
    assert!(font.codes().contains(&'\u{E253}'));
    assert!(
        font.codes()
            .iter()
            .all(|c| ('\u{E000}'..='\u{E29A}').contains(c))
    );

    let ctx = egui::Context::default();
    set_shell_font(&ctx, Some(&font));
    let glyphs = shell_glyphs(&ctx).expect("registered");
    let family = glyph_family('\u{E253}', Some(&glyphs), None).unwrap();
    ctx.run_ui(Default::default(), |_| {})
        .textures_delta
        .clear();
    let id = egui::FontId::new(16.0, family);
    assert!(ctx.fonts_mut(|f| f.has_glyph(&id, '\u{E253}')));
}

#[test]
fn icons_outlive_a_build_until_their_file_changes_or_they_are_unused() {
    let td = tempfile::tempdir().unwrap();
    let file = td.path().join("i.svg");
    // Each save a second later: saves in the same tick of the clock look alike.
    let clock = std::cell::Cell::new(std::time::SystemTime::now());
    let save = |w: u32| {
        let svg = format!("<svg viewBox='0 0 16 16'><rect width='{w}' height='16'/></svg>");
        std::fs::write(&file, svg).unwrap();
        let written = std::fs::File::options().write(true).open(&file).unwrap();
        clock.set(clock.get() + std::time::Duration::from_secs(1));
        written.set_modified(clock.get()).unwrap();
    };
    save(4);
    let ctx = egui::Context::default();
    let mut cache = icons();
    let src = IconSource::File {
        path: file.to_string_lossy().into_owned(),
        index: 0,
    };
    let inline = IconSource::Svg("<svg viewBox='0 0 1 1'/>".into());
    assert!(cache.get(&ctx, &src, 16).is_some());
    cache.get(&ctx, &inline, 16);
    let mut tries = cache.raster_attempts();

    // Neither text changes nor redraws read it again.
    for _ in 0..3 {
        cache.next_build();
        assert!(cache.is_cached_in(&src, 16, None));
        cache.get(&ctx, &src, 16);
    }
    assert_eq!(cache.raster_attempts(), tries);
    // Not drawn since the build before: gone.
    assert!(!cache.is_cached_in(&inline, 16, None));

    // Saved by another program, also when only the window got the focus back.
    for (w, recheck) in [
        (16, IconCache::next_build as fn(&mut IconCache)),
        (8, IconCache::recheck_files),
        (12, IconCache::next_build),
    ] {
        save(w);
        recheck(&mut cache);
        assert!(!cache.is_cached_in(&src, 16, None), "{w}");
        assert!(cache.get(&ctx, &src, 16).is_some());
        tries += 1;
        assert_eq!(cache.raster_attempts(), tries);
    }
    // Missing, then there.
    std::fs::remove_file(&file).unwrap();
    cache.next_build();
    assert!(cache.get(&ctx, &src, 16).is_none());
    save(4);
    cache.next_build();
    assert!(cache.get(&ctx, &src, 16).is_some());
}
