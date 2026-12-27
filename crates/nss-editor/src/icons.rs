//! Turns an [`IconSource`] into an egui texture, once per (source, size, state of its file). Glyphs are text and
//! stay with the painter; everything that can fail fails to `None`, is remembered, and is never
//! retried until its file changes.

use eframe::egui::{Color32, ColorImage, Context, TextureHandle, TextureOptions};
use nss_eval::Rgba;
use nss_preview::{IconSource, substitute_svg_colors};
use resvg::usvg;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::fmt::{self, Write as _};
use std::hash::{Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::SystemTime;

/// Largest icon edge produced.
const MAX_SIZE: u32 = 256;
/// Largest SVG or image file read.
const MAX_FILE: u64 = 16 << 20;
const MAX_SVG: usize = 2 << 20;
/// Decoded image limits: edge in pixels and total decoder allocation in bytes.
const MAX_IMAGE_EDGE: u32 = 4096;
const MAX_IMAGE_ALLOC: u64 = 64 << 20;

struct Cached {
    texture: Option<TextureHandle>,
    /// The build it was last drawn in.
    used: u64,
}

/// Modified time and size; `None` for a file that is missing or never read.
type Stamp = Option<(SystemTime, u64)>;

#[derive(Default)]
pub struct IconCache {
    textures: HashMap<u64, Cached>,
    /// The state of each icon file, asked once per build.
    stamps: HashMap<String, Stamp>,
    /// Counts the builds.
    build: u64,
    attempts: usize,
    /// `@image.color1`..`3` in `svgf:` files; `None` leaves them as written.
    image_colors: Option<[Rgba; 3]>,
}

impl IconCache {
    /// The texture for `src` at `size_px`. `None` when the painter draws it as text (glyphs and
    /// built-in ids that have a glyph) and when it cannot be drawn at all.
    pub fn get(&mut self, ctx: &Context, src: &IconSource, size_px: u32) -> Option<TextureHandle> {
        self.get_in(ctx, src, size_px, self.image_colors)
    }

    /// [`Self::get`] with other colours for `@image.color1`..`3` in SVG files than the theme's.
    pub fn get_in(
        &mut self,
        ctx: &Context,
        src: &IconSource,
        size_px: u32,
        colors: Option<[Rgba; 3]>,
    ) -> Option<TextureHandle> {
        match src {
            IconSource::Glyph { .. } => return None,
            IconSource::Builtin(name) if builtin_glyph(name).is_some() => return None,
            _ => {}
        }
        let size = size_px.clamp(1, MAX_SIZE);
        let key = self.key(src, size, colors);
        if let Some(hit) = self.textures.get_mut(&key) {
            hit.used = self.build;
            return hit.texture.clone();
        }
        self.attempts += 1;
        let tex = self
            .rasterise_in(src, size, colors)
            .map(|img| ctx.load_texture("nss-icon", img, TextureOptions::LINEAR));
        let cached = Cached {
            texture: tex.clone(),
            used: self.build,
        };
        self.textures.insert(key, cached);
        tex
    }

    /// Whether [`Self::get_in`] for `src` at `size_px` would rasterise nothing: the result (or the
    /// failure) is cached, or the painter draws it as text.
    pub fn is_cached_in(
        &mut self,
        src: &IconSource,
        size_px: u32,
        colors: Option<[Rgba; 3]>,
    ) -> bool {
        match src {
            IconSource::Glyph { .. } => true,
            IconSource::Builtin(name) if builtin_glyph(name).is_some() => true,
            _ => {
                let key = self.key(src, size_px.clamp(1, MAX_SIZE), colors);
                self.textures.contains_key(&key)
            }
        }
    }

    fn key(&mut self, src: &IconSource, size: u32, colors: Option<[Rgba; 3]>) -> u64 {
        let stamp = match src {
            IconSource::File { path, .. } => match self.stamps.get(path) {
                Some(stamp) => *stamp,
                None => {
                    let stamp = file_stamp(path);
                    self.stamps.insert(path.clone(), stamp);
                    stamp
                }
            },
            _ => None,
        };
        cache_key(src, size, stamp, colors)
    }

    /// After a build of the preview: forgets what was not drawn since the previous one, so edited
    /// SVGs don't pile up, and looks at the icon files again.
    pub fn next_build(&mut self) {
        let last = self.build;
        self.textures.retain(|_, c| c.used == last);
        self.build += 1;
        self.recheck_files();
    }

    /// Looks at the icon files again when they are next drawn: a changed one is read again.
    pub fn recheck_files(&mut self) {
        self.stamps.clear();
    }

    /// Forgets every texture and every remembered failure.
    pub fn clear(&mut self) {
        self.textures.clear();
    }

    /// The theme's image colours, substituted for `@image.color1`..`3` in SVG files (`svgf:`).
    /// Changing them forgets every texture.
    pub fn set_image_colors(&mut self, colors: [Rgba; 3]) {
        if self.image_colors != Some(colors) {
            self.image_colors = Some(colors);
            self.clear();
        }
    }

    /// How many times a source was actually rasterised (cache misses).
    pub fn raster_attempts(&self) -> usize {
        self.attempts
    }

    /// The pixels of `src` at `size_px` x `size_px`, without touching the cache. Never panics.
    pub fn rasterise(&self, src: &IconSource, size_px: u32) -> Option<ColorImage> {
        self.rasterise_in(src, size_px, self.image_colors)
    }

    fn rasterise_in(
        &self,
        src: &IconSource,
        size_px: u32,
        colors: Option<[Rgba; 3]>,
    ) -> Option<ColorImage> {
        let size = size_px.clamp(1, MAX_SIZE);
        catch_unwind(AssertUnwindSafe(|| match src {
            IconSource::Svg(text) => svg_image(text, size),
            IconSource::File { path, index } => file_image(path, *index, size, colors),
            IconSource::Swatch(c) => Some(ColorImage::filled(
                [size as usize; 2],
                Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a),
            )),
            IconSource::Builtin(_) | IconSource::Placeholder(_) => Some(placeholder_image(size)),
            IconSource::Glyph { .. } => None,
        }))
        .ok()
        .flatten()
    }
}

fn file_stamp(path: &str) -> Stamp {
    if path.is_empty() || path.contains('\0') || !safe_to_read(path) {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Hashes the source's `Debug` text, the size, the file's state and, for a file, the colours it may
/// take, without building the string.
fn cache_key(src: &IconSource, size: u32, stamp: Stamp, colors: Option<[Rgba; 3]>) -> u64 {
    struct Feed(DefaultHasher);
    impl fmt::Write for Feed {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            self.0.write(s.as_bytes());
            Ok(())
        }
    }
    let mut feed = Feed(DefaultHasher::new());
    let _ = write!(feed, "{src:?}");
    feed.0.write_u32(size);
    stamp.hash(&mut feed.0);
    if matches!(src, IconSource::File { .. }) {
        for c in colors.iter().flatten() {
            feed.0.write(&[c.r, c.g, c.b, c.a]);
        }
    }
    feed.0.finish()
}

/// The Segoe Fluent Icons code point of a built-in id, if it has one.
pub fn builtin_glyph(name: &str) -> Option<char> {
    nss_eval::id_info(name).and_then(|i| i.glyph)
}

fn placeholder_image(size: u32) -> ColorImage {
    let n = size as usize;
    let edge = Color32::from_rgba_unmultiplied(160, 160, 160, 200);
    let mut img = ColorImage::filled([n, n], Color32::TRANSPARENT);
    for y in 0..n {
        for x in 0..n {
            if x == 0 || y == 0 || x + 1 == n || y + 1 == n {
                img.pixels_mut()[y * n + x] = edge;
            }
        }
    }
    img
}

/// Options that never touch the disk or the network: `<image href>` strings (file paths, UNC
/// shares, `file:` URLs) resolve to nothing, `resources_dir` is unset and the font database stays
/// empty (it is never loaded). Only inline `data:` URLs are resolved.
fn svg_options() -> usvg::Options<'static> {
    usvg::Options {
        resources_dir: None,
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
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

/// Why inline SVG `text` can't be drawn, in a few words; `None` when it parses.
pub fn svg_problem(text: &str) -> Option<String> {
    if text.len() > MAX_SVG {
        return Some("too large".into());
    }
    let Some(doc) = with_namespace(text) else {
        return Some("no <svg> element".into());
    };
    let parsed = catch_unwind(AssertUnwindSafe(|| {
        usvg::Tree::from_str(&doc, &svg_options()).map(|t| (t.size().width(), t.size().height()))
    }));
    match parsed {
        Err(_) => Some("the SVG crashed the parser".into()),
        Ok(Err(e)) => Some(e.to_string()),
        Ok(Ok((w, h))) if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) => {
            Some("it has no size".into())
        }
        Ok(Ok(_)) => None,
    }
}

fn svg_image(text: &str, size: u32) -> Option<ColorImage> {
    use resvg::tiny_skia;
    if text.len() > MAX_SVG {
        return None;
    }
    let doc = with_namespace(text)?;
    let tree = usvg::Tree::from_str(&doc, &svg_options()).ok()?;
    let (w, h) = (tree.size().width(), tree.size().height());
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return None;
    }
    let scale = size as f32 / w.max(h);
    let mut pixmap = tiny_skia::Pixmap::new(size, size)?;
    let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(
        (size as f32 - w * scale) / 2.0,
        (size as f32 - h * scale) / 2.0,
    );
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Some(ColorImage::from_rgba_premultiplied(
        [size as usize; 2],
        pixmap.data(),
    ))
}

#[cfg(windows)]
use crate::real_system::safe_to_read;
#[cfg(not(windows))]
fn safe_to_read(path: &str) -> bool {
    !nss_eval::is_network_path(path)
}

/// The pixels of an icon file. Network and device paths, mapped drives included, are refused
/// before anything is read.
fn file_image(path: &str, index: i32, size: u32, colors: Option<[Rgba; 3]>) -> Option<ColorImage> {
    if path.is_empty() || path.contains('\0') || !safe_to_read(path) {
        return None;
    }
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase)
        .unwrap_or_default();
    let readable = |p: &str| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE);
    match ext.as_str() {
        "svg" => {
            if !readable(path) {
                return None;
            }
            let text = std::fs::read_to_string(path).ok()?;
            match colors {
                Some(c) => svg_image(&substitute_svg_colors(&text, c), size),
                None => svg_image(&text, size),
            }
        }
        "png" | "ico" | "bmp" => {
            if !readable(path) {
                return None;
            }
            let mut reader = image::ImageReader::open(path)
                .ok()?
                .with_guessed_format()
                .ok()?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(MAX_IMAGE_EDGE);
            limits.max_image_height = Some(MAX_IMAGE_EDGE);
            limits.max_alloc = Some(MAX_IMAGE_ALLOC);
            reader.limits(limits);
            let img = reader.decode().ok()?.to_rgba8();
            fitted(img.width(), img.height(), img.into_raw(), size)
        }
        #[cfg(windows)]
        "exe" | "dll" => {
            let bmp = crate::winicon::extract(path, index, size)?;
            fitted(bmp.width as u32, bmp.height as u32, bmp.rgba, size)
        }
        #[cfg(not(windows))]
        "exe" | "dll" => {
            let _ = index;
            None
        }
        _ => None,
    }
}

/// Straight-alpha RGBA of any size scaled to fit a `size` square, centred.
fn fitted(w: u32, h: u32, rgba: Vec<u8>, size: u32) -> Option<ColorImage> {
    let src = image::RgbaImage::from_raw(w, h, rgba)?;
    if w == 0 || h == 0 {
        return None;
    }
    if w == size && h == size {
        return Some(ColorImage::from_rgba_unmultiplied(
            [size as usize; 2],
            src.as_raw(),
        ));
    }
    let scale = f64::from(size) / f64::from(w.max(h));
    let nw = ((f64::from(w) * scale).round() as u32).clamp(1, size);
    let nh = ((f64::from(h) * scale).round() as u32).clamp(1, size);
    let small = image::imageops::resize(&src, nw, nh, image::imageops::FilterType::Triangle);
    let mut canvas = image::RgbaImage::new(size, size);
    image::imageops::overlay(
        &mut canvas,
        &small,
        i64::from((size - nw) / 2),
        i64::from((size - nh) / 2),
    );
    Some(ColorImage::from_rgba_unmultiplied(
        [size as usize; 2],
        canvas.as_raw(),
    ))
}
