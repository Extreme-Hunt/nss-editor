//! The process that draws SVGs can't be started for a while. On its own: which exe is started holds
//! for a whole test binary.
#![cfg(windows)]

use std::time::{Duration, Instant};

use eframe::egui;
use nss_editor::icons::{IconCache, Look};
use nss_preview::IconSource;

#[test]
fn icons_are_drawn_once_the_process_starts() {
    // Next to the exe, so that a hard link will do.
    let built = std::path::Path::new(env!("CARGO_BIN_EXE_nss-editor"));
    let td = tempfile::tempdir_in(built.parent().unwrap()).unwrap();
    let exe = td.path().join("nss-editor.exe");
    nss_editor::svg_process::use_exe(&exe);
    let ctx = egui::Context::default();
    let mut icons = IconCache::default();
    let icon = IconSource::Svg("<svg viewBox='0 0 1 1'><path d='M0 0h1v1z'/></svg>".into());
    let failed = |icons: &mut IconCache| match icons.look(&ctx, &icon, 16) {
        Look::Failed(why) => assert!(why.contains("again"), "{why}"),
        other => panic!("{other:?}"),
    };
    failed(&mut icons);
    failed(&mut icons);
    assert_eq!(icons.raster_attempts(), 1, "not in every frame");
    std::fs::hard_link(built, &exe).unwrap();
    let done = Instant::now() + Duration::from_secs(20);
    while icons.get(&ctx, &icon, 16).is_none() {
        assert!(Instant::now() < done, "it isn't tried again");
        std::thread::sleep(Duration::from_millis(50));
    }
}
