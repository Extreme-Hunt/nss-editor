//! Draws the SVG icons of a config. The text comes from whoever wrote the project, and a few lines
//! of it can describe a picture that no machine can draw: that needs more stack, memory or time
//! than there is. So the app draws none itself but has it done by [`crate::svg_process`], where
//! nothing but the picture is lost.

use eframe::egui::ColorImage;
use resvg::tiny_skia::{self, Transform};
use resvg::usvg;

/// The longest text read.
pub const MAX_TEXT: usize = 2 << 20;

/// The picture at `size` x `size` pixels, as premultiplied RGBA, or in a few words why it can't be
/// drawn.
pub fn draw(text: &str, size: u32) -> Result<Vec<u8>, String> {
    if text.len() > MAX_TEXT {
        return Err("too large".into());
    }
    let text = with_namespace(text).ok_or("no <svg> element")?;
    let tree = usvg::Tree::from_str(&text, &options_without_files()).map_err(|e| e.to_string())?;
    let (w, h) = (tree.size().width(), tree.size().height());
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return Err("it has no size".into());
    }
    let scale = size as f32 / w.max(h);
    let transform = Transform::from_scale(scale, scale).post_translate(
        (size as f32 - w * scale) / 2.0,
        (size as f32 - h * scale) / 2.0,
    );
    let mut pixmap = tiny_skia::Pixmap::new(size, size).ok_or("it has no size")?;
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Ok(pixmap.take())
}

/// How many bytes a picture of `size` x `size` pixels has.
pub fn bytes(size: u32) -> usize {
    size as usize * size as usize * 4
}

/// What [`draw`] gave; `None` when that isn't a whole picture.
pub fn image(pixels: &[u8], size: u32) -> Option<ColorImage> {
    (pixels.len() == bytes(size))
        .then(|| ColorImage::from_rgba_premultiplied([size as usize; 2], pixels))
}

/// Options that touch neither the disk nor the network: what `<image>` names (file paths, UNC
/// shares, `file:` URLs) resolves to nothing, `resources_dir` is unset and the font database stays
/// empty (it is never loaded). Nor is an image written inside the SVG drawn: resvg is built without
/// decoders for it.
fn options_without_files() -> usvg::Options<'static> {
    usvg::Options {
        resources_dir: None,
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    }
}

/// `text` with the SVG namespace on its root start tag when that tag has none.
fn with_namespace(text: &str) -> Option<String> {
    const NS: &str = " xmlns=\"http://www.w3.org/2000/svg\"";
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    let at = loop {
        let at = from + lower.get(from..)?.find("<svg")?;
        let after = lower.as_bytes().get(at + 4).copied();
        if matches!(after, Some(b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'>')) {
            break at;
        }
        from = at + 4;
    };
    let tag_end = at + lower.get(at..)?.find('>')?;
    // `xmlns:xlink=` does not count; the attribute must be exactly `xmlns=` (or `xmlns =`).
    let tag = text.get(at..tag_end)?;
    let has_ns = tag
        .split(|c: char| c.is_whitespace())
        .any(|part| part.starts_with("xmlns="))
        || tag.contains("xmlns =");
    if has_ns {
        return Some(text.to_string());
    }
    Some(format!(
        "{}{NS}{}",
        text.get(..at + 4)?,
        text.get(at + 4..)?
    ))
}
