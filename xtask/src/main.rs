//! Developer tasks for NSS Editor. Never shipped.
//!
//! - `cargo xtask icons`: renders `crates/nss-editor/assets/icon.svg` to `icon.png` (the window
//!   icon) and `icon.ico` (the exe and the installer). Both are committed.
//! - `cargo xtask notices`: writes the Rust crates' licence texts (see [`notices`]).
//! - `cargo xtask check-notices`: fails when those are for other versions than `Cargo.lock` has.
//! - `cargo xtask licence-rtf <out.rtf>`: writes the installer's licence page (see [`licence`]).

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs};

use image::codecs::ico::{IcoEncoder, IcoFrame};
use resvg::{tiny_skia, usvg};

mod licence;
mod notices;

/// The sizes inside `icon.ico`: what Explorer and the taskbar use from 100 % to 200 %.
const ICO_SIZES: [u32; 7] = [16, 20, 24, 32, 48, 64, 256];

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let outcome = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["icons"] => icons(),
        ["notices"] => notices::notices(),
        ["check-notices"] => notices::check(),
        ["licence-rtf", out] => {
            licence::write_rtf(workspace_dir(), Path::new(out)).map_err(Into::into)
        }
        _ => {
            Err("usage: cargo xtask icons | notices | check-notices | licence-rtf <out.rtf>".into())
        }
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn workspace_dir() -> &'static Path {
    let xtask = Path::new(env!("CARGO_MANIFEST_DIR"));
    xtask.parent().expect("xtask sits in the workspace")
}

fn assets_dir() -> PathBuf {
    workspace_dir().join("crates/nss-editor/assets")
}

fn icons() -> Result<()> {
    let assets = assets_dir();
    let svg = fs::read(assets.join("icon.svg"))?;
    let tree = usvg::Tree::from_data(&svg, &usvg::Options::default())?;
    write(&assets.join("icon.png"), &png(&tree, 256)?)?;
    let frames = ICO_SIZES
        .iter()
        .map(|&size| {
            let kind = image::ExtendedColorType::Rgba8;
            Ok(IcoFrame::with_encoded(png(&tree, size)?, size, size, kind)?)
        })
        .collect::<Result<Vec<_>>>()?;
    let mut ico = Vec::new();
    IcoEncoder::new(&mut ico).encode_images(&frames)?;
    write(&assets.join("icon.ico"), &ico)
}

/// The SVG as a `size` × `size` PNG.
fn png(tree: &usvg::Tree, size: u32) -> Result<Vec<u8>> {
    let mut pixmap = tiny_skia::Pixmap::new(size, size).ok_or("empty icon size")?;
    let scale = size as f32 / tree.size().width();
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(tree, transform, &mut pixmap.as_mut());
    Ok(pixmap.encode_png()?)
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::write(path, bytes)?;
    println!("wrote {}", path.display());
    Ok(())
}
