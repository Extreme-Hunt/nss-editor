//! The preview's backdrop: what the simulated menu is drawn over, so a translucent or acrylic
//! menu can be judged against something. Dark, light, a checkerboard, an image file or the
//! desktop wallpaper; an image is drawn "cover" (scaled to fill the preview, centred).
//!
//! For an acrylic or mica menu the area under the menu shows a blurred copy of the backdrop,
//! tinted by the effect's colour. An image is decoded, scaled to the preview's size bucket and
//! blurred on a worker thread, once per backdrop and size bucket; a frame only draws the
//! uploaded textures. A missing or undecodable image falls back to the checkerboard with a
//! note. Nothing reads the disk on the UI thread, and nothing on a network path is read.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui::epaint::RectShape;
use eframe::egui::{
    Color32, ColorImage, Context, CornerRadius, Painter, Pos2, Rect, TextureHandle, TextureOptions,
    Vec2,
};
use image::RgbaImage;
use image::imageops::{self, FilterType};
use nss_eval::{System, is_network_path};
use serde::{Deserialize, Deserializer, Serialize};

/// The default backdrop, Windows 11's dark desktop grey.
const DARK: Color32 = Color32::from_rgb(0x20, 0x20, 0x20);
const LIGHT: Color32 = Color32::from_rgb(0xf3, 0xf3, 0xf3);
/// Checkerboard cells, in points, and their two greys.
const CHECKER_CELL: usize = 8;
const CHECKER: [Color32; 2] = [Color32::from_gray(200), Color32::from_gray(150)];
/// The checkerboard blurred: the average of its cells.
const CHECKER_BLURRED: Color32 = Color32::from_gray(175);
/// The longest side of an image kept for the backdrop, in pixels.
const MAX_LONG_SIDE: u32 = 2560;
/// Preview sizes (physical pixels) are rounded up to this, so resizing the window by a few
/// pixels does not blur again.
const SIZE_BUCKET: u32 = 256;
/// The box blur's radius in physical pixels at 1× scale, and how many times it runs (three box
/// blurs come close to a Gaussian).
const BLUR_RADIUS: f32 = 24.0;
const BLUR_PASSES: usize = 3;
/// Decoder limits: no image file may make the editor allocate without bound.
const MAX_IMAGE_EDGE: u32 = 16384;
const MAX_IMAGE_ALLOC: u64 = 256 << 20;
const NO_WALLPAPER: &str = "No wallpaper image";

/// `background.effect` values that blur what is behind the menu: acrylic (3), mica (4) and
/// tabbed, Windows' Mica Alt (5). Transparent (1) and blur (2) only show the menu's alpha.
fn blurs_behind(effect: u8) -> bool {
    matches!(effect, 3..=5)
}

/// What the preview draws behind the menu; saved in `settings.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Backdrop {
    #[default]
    Dark,
    Light,
    Checkered,
    Image(PathBuf),
    /// The desktop wallpaper's file, looked up when Wallpaper is picked (and at startup): after
    /// changing the Windows wallpaper, pick Wallpaper again to see the new one.
    Wallpaper,
}

impl Backdrop {
    /// The fixed choices of the selector ("Image…" picks a file).
    pub(crate) const FIXED: [Backdrop; 4] = [
        Backdrop::Dark,
        Backdrop::Light,
        Backdrop::Checkered,
        Backdrop::Wallpaper,
    ];

    /// The selector's text: the name, or the file name of an image.
    pub(crate) fn title(&self) -> String {
        match self {
            Backdrop::Dark => "Dark".into(),
            Backdrop::Light => "Light".into(),
            Backdrop::Checkered => "Checkered".into(),
            Backdrop::Wallpaper => "Wallpaper".into(),
            Backdrop::Image(p) => p
                .file_name()
                .map_or_else(|| "Image".into(), |n| n.to_string_lossy().into_owned()),
        }
    }

    /// Reads a saved backdrop; one this version doesn't know is the default, so the rest of
    /// the settings still load.
    pub(crate) fn lenient<'de, D: Deserializer<'de>>(d: D) -> Result<Backdrop, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        Ok(serde_json::from_value(value).unwrap_or_default())
    }
}

/// The backdrop as drawn: a flat colour, the checkerboard, or an image ready on the GPU.
enum Drawn<'a> {
    Flat(Color32),
    Checkered,
    Image(&'a Textures),
}

/// One size bucket of the image, in physical pixels, at a pixel scale (in thousandths).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Key {
    w: u32,
    h: u32,
    ppp_milli: u32,
}

impl Key {
    fn of(area: Rect, ppp: f32) -> Key {
        let bucket = |points: f32| {
            // Clamped first: a non-finite or huge size must not overflow the bucket arithmetic.
            let px = points * ppp;
            let px = if px.is_finite() {
                px.clamp(1.0, (MAX_LONG_SIDE * 4) as f32).ceil() as u32
            } else {
                1
            };
            px.div_ceil(SIZE_BUCKET).max(1) * SIZE_BUCKET
        };
        Key {
            w: bucket(area.width()),
            h: bucket(area.height()),
            ppp_milli: (ppp * 1000.0).round() as u32,
        }
    }
}

/// What a worker made for one size bucket.
struct Prepared {
    /// The decoded file, kept so another size bucket does not decode it again.
    source: Arc<RgbaImage>,
    sharp: ColorImage,
    blurred: ColorImage,
}

struct Textures {
    sharp: TextureHandle,
    blurred: TextureHandle,
    /// The image's size in pixels.
    size: Vec2,
}

/// The chosen backdrop and its image work.
pub(crate) struct BackdropView {
    choice: Backdrop,
    /// The image file of an `Image` or `Wallpaper` choice once resolved, or the note saying why
    /// there is none (the checkerboard is drawn then).
    file: Option<Result<PathBuf, String>>,
    source: Option<Arc<RgbaImage>>,
    job: Option<(Key, Receiver<Result<Prepared, String>>)>,
    shown: Option<(Key, Textures)>,
    checker: Option<TextureHandle>,
    /// The preview area last painted, in points.
    area: Rect,
    /// Blurs started so far (one per backdrop and size bucket).
    blurs: usize,
}

impl Default for BackdropView {
    fn default() -> Self {
        BackdropView::new(Backdrop::default())
    }
}

impl BackdropView {
    pub(crate) fn new(choice: Backdrop) -> BackdropView {
        BackdropView {
            choice,
            file: None,
            source: None,
            job: None,
            shown: None,
            checker: None,
            area: Rect::NOTHING,
            blurs: 0,
        }
    }

    pub(crate) fn choice(&self) -> &Backdrop {
        &self.choice
    }

    /// Chooses `choice`, dropping the previous image (an image chosen again is read again).
    pub(crate) fn set(&mut self, choice: Backdrop) {
        *self = BackdropView {
            choice,
            checker: self.checker.take(),
            blurs: self.blurs,
            ..BackdropView::default()
        };
    }

    /// Forgets the resolved image so the same choice is resolved again (the system changed).
    pub(crate) fn reset(&mut self) {
        self.set(self.choice.clone());
    }

    /// Why the chosen image is not drawn.
    pub(crate) fn note(&self) -> Option<&str> {
        match &self.file {
            Some(Err(note)) => Some(note),
            _ => None,
        }
    }

    /// An image is still being resolved or prepared.
    pub(crate) fn loading(&self) -> bool {
        self.wants_image() && (self.file.is_none() || self.job.is_some())
    }

    pub(crate) fn blurs(&self) -> usize {
        self.blurs
    }

    fn wants_image(&self) -> bool {
        matches!(self.choice, Backdrop::Image(_) | Backdrop::Wallpaper)
    }

    fn drawn(&self) -> Drawn<'_> {
        match &self.choice {
            Backdrop::Dark => Drawn::Flat(DARK),
            Backdrop::Light => Drawn::Flat(LIGHT),
            Backdrop::Checkered => Drawn::Checkered,
            Backdrop::Image(_) | Backdrop::Wallpaper => match (&self.file, &self.shown) {
                (Some(Ok(_)), Some((_, t))) => Drawn::Image(t),
                _ => Drawn::Checkered,
            },
        }
    }

    /// Paints the backdrop over `area` (the preview's visible area), first resolving the
    /// chosen image and starting or collecting its preparation.
    pub(crate) fn paint(
        &mut self,
        ctx: &Context,
        painter: &Painter,
        area: Rect,
        system: &dyn System,
    ) {
        self.area = area;
        if self.wants_image() && self.file.is_none() {
            self.file = Some(resolve(&self.choice, system));
        }
        if let Some(Ok(path)) = &self.file {
            let path = path.clone();
            self.update_image(ctx, &path, area);
        }
        match self.drawn() {
            Drawn::Flat(c) => {
                painter.rect_filled(area, 0.0, c);
            }
            Drawn::Checkered => {
                let checker = self.checker.get_or_insert_with(|| {
                    ctx.load_texture(
                        "nss-backdrop-checker",
                        checker_image(),
                        TextureOptions::NEAREST_REPEAT,
                    )
                });
                let tiles = area.size() / (2 * CHECKER_CELL) as f32;
                let uv = Rect::from_min_size(Pos2::ZERO, tiles);
                painter.add(
                    RectShape::filled(area, 0.0, Color32::WHITE).with_texture(checker.id(), uv),
                );
            }
            Drawn::Image(t) => {
                let uv = cover_uv(t.size, area);
                painter.add(
                    RectShape::filled(area, 0.0, Color32::WHITE).with_texture(t.sharp.id(), uv),
                );
            }
        }
    }

    /// Under a translucent acrylic or mica menu at `r`: the blurred backdrop, then the
    /// effect's tint. Nothing for other effects or an opaque menu: its colour is drawn with its
    /// real alpha straight over the backdrop.
    pub(crate) fn paint_under(
        &self,
        painter: &Painter,
        r: Rect,
        rad: CornerRadius,
        effect: u8,
        background: Color32,
        tint: Option<Color32>,
    ) {
        if !blurs_behind(effect) || background.a() == 255 {
            return;
        }
        match self.drawn() {
            Drawn::Flat(c) => {
                painter.rect_filled(r, rad, c);
            }
            Drawn::Checkered => {
                painter.rect_filled(r, rad, CHECKER_BLURRED);
            }
            Drawn::Image(t) => {
                let uv = sub_uv(cover_uv(t.size, self.area), self.area, r);
                painter.add(
                    RectShape::filled(r, rad, Color32::WHITE).with_texture(t.blurred.id(), uv),
                );
            }
        }
        if let Some(tint) = tint {
            painter.rect_filled(r, rad, tint);
        }
    }

    /// Collects a finished preparation, and starts one when the size bucket has none (one at
    /// a time: a newer size waits for the running one).
    fn update_image(&mut self, ctx: &Context, path: &Path, area: Rect) {
        if let Some((key, rx)) = &self.job {
            let key = *key;
            match rx.try_recv() {
                Ok(Ok(p)) => {
                    let sharp = ctx.load_texture("nss-backdrop", p.sharp, TextureOptions::LINEAR);
                    let blurred =
                        ctx.load_texture("nss-backdrop-blurred", p.blurred, TextureOptions::LINEAR);
                    let size = sharp.resolution_vec2();
                    self.source = Some(p.source);
                    self.shown = Some((
                        key,
                        Textures {
                            sharp,
                            blurred,
                            size,
                        },
                    ));
                    self.job = None;
                }
                Ok(Err(note)) => {
                    self.fail(note);
                    return;
                }
                Err(TryRecvError::Disconnected) => {
                    self.fail(format!(
                        "Backdrop image could not be read: {}",
                        path.display()
                    ));
                    return;
                }
                Err(TryRecvError::Empty) => return,
            }
        }
        let key = Key::of(area, ctx.pixels_per_point());
        if self.shown.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        self.blurs += 1;
        let (tx, rx) = mpsc::channel();
        let (ctx, path, source) = (ctx.clone(), path.to_path_buf(), self.source.clone());
        std::thread::spawn(move || {
            // A panic in a decoder or the blur is a failed image, never a stuck "loading".
            let result =
                std::panic::catch_unwind(|| prepare(source, &path, key)).unwrap_or_else(|_| {
                    Err(format!(
                        "Backdrop image could not be read: {}",
                        path.display()
                    ))
                });
            // The receiver may be gone (another backdrop was chosen): nothing to do then.
            let _ = tx.send(result);
            // Always, so the UI collects the result (or the failure) on the next frame.
            ctx.request_repaint();
        });
        self.job = Some((key, rx));
    }

    fn fail(&mut self, note: String) {
        let note = match self.choice {
            Backdrop::Wallpaper => NO_WALLPAPER.to_string(),
            _ => note,
        };
        self.file = Some(Err(note));
        self.job = None;
        self.shown = None;
    }
}

/// The image file of an `Image` or `Wallpaper` choice, or the note why there is none. Only
/// the path is looked at here; the worker reads the file.
fn resolve(choice: &Backdrop, system: &dyn System) -> Result<PathBuf, String> {
    let path = match choice {
        Backdrop::Image(p) => p.clone(),
        Backdrop::Wallpaper => system
            .desktop_wallpaper()
            .map(PathBuf::from)
            .ok_or(NO_WALLPAPER)?,
        _ => return Err(String::new()),
    };
    if is_network_path(&path.to_string_lossy()) {
        return Err(match choice {
            Backdrop::Wallpaper => NO_WALLPAPER.into(),
            _ => format!(
                "Backdrop image on a network path is not read: {}",
                path.display()
            ),
        });
    }
    Ok(path)
}

/// Decodes `path` (or reuses `source`), scales it to cover the size bucket and blurs it.
/// Runs on a worker thread.
fn prepare(source: Option<Arc<RgbaImage>>, path: &Path, key: Key) -> Result<Prepared, String> {
    let source = match source {
        Some(s) => s,
        None => Arc::new(load_image(path)?),
    };
    let (w, h) = cover_size(source.dimensions(), (key.w, key.h));
    let sharp = imageops::resize(source.as_ref(), w, h, FilterType::Triangle);
    // Image pixels per physical pixel: 1 unless the size cap shrank the image.
    let scale = (w as f32 / key.w as f32).min(h as f32 / key.h as f32);
    let radius = (BLUR_RADIUS * key.ppp_milli as f32 / 1000.0 * scale)
        .round()
        .max(1.0);
    let blurred = box_blur(&sharp, radius as usize);
    Ok(Prepared {
        source,
        sharp: color_image(&sharp),
        blurred: color_image(&blurred),
    })
}

/// The file decoded, at most [`MAX_LONG_SIDE`] on its long side and made opaque over the dark
/// backdrop colour.
fn load_image(path: &Path) -> Result<RgbaImage, String> {
    let unreadable = || format!("Backdrop image could not be read: {}", path.display());
    let reader = image::ImageReader::open(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("Backdrop image not found: {}", path.display()),
        _ => unreadable(),
    })?;
    let mut reader = reader.with_guessed_format().map_err(|_| unreadable())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_EDGE);
    limits.max_image_height = Some(MAX_IMAGE_EDGE);
    limits.max_alloc = Some(MAX_IMAGE_ALLOC);
    reader.limits(limits);
    let mut img = reader.decode().map_err(|_| unreadable())?.into_rgba8();
    let (w, h) = img.dimensions();
    if w.max(h) > MAX_LONG_SIDE {
        let f = MAX_LONG_SIDE as f32 / w.max(h) as f32;
        let (nw, nh) = (
            ((w as f32 * f) as u32).max(1),
            ((h as f32 * f) as u32).max(1),
        );
        img = imageops::resize(&img, nw, nh, FilterType::Triangle);
    }
    for px in img.pixels_mut() {
        let a = u32::from(px[3]);
        for (c, bg) in px.0.iter_mut().zip(DARK.to_array()).take(3) {
            *c = ((u32::from(*c) * a + u32::from(bg) * (255 - a)) / 255) as u8;
        }
        px[3] = 255;
    }
    Ok(img)
}

/// The size an image of `size` is scaled to so it covers `target`, keeping its aspect, with
/// the long side at most [`MAX_LONG_SIDE`].
fn cover_size(size: (u32, u32), target: (u32, u32)) -> (u32, u32) {
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let f = (target.0 as f32 / w)
        .max(target.1 as f32 / h)
        .min(MAX_LONG_SIDE as f32 / w.max(h));
    (
        ((w * f).round() as u32).max(1),
        ((h * f).round() as u32).max(1),
    )
}

/// The part of an image of `size` that "cover" shows in `area`: the whole of its short
/// dimension, the middle of the long one.
fn cover_uv(size: Vec2, area: Rect) -> Rect {
    let (ia, aa) = (
        size.x / size.y.max(1.0),
        area.width() / area.height().max(1.0),
    );
    let (uw, uh) = if ia > aa {
        (aa / ia, 1.0)
    } else {
        (1.0, ia / aa)
    };
    Rect::from_center_size(Pos2::new(0.5, 0.5), Vec2::new(uw, uh))
}

/// The texture coordinates of `r` when `area` shows `uv`.
fn sub_uv(uv: Rect, area: Rect, r: Rect) -> Rect {
    let at = |p: Pos2| {
        let t = (p - area.min) / area.size().max(Vec2::splat(1.0));
        uv.min + t * uv.size()
    };
    Rect::from_min_max(at(r.min), at(r.max))
}

fn color_image(img: &RgbaImage) -> ColorImage {
    let size = [img.width() as usize, img.height() as usize];
    ColorImage::from_rgba_unmultiplied(size, img.as_raw())
}

/// Two cells by two of the checkerboard, repeated by the texture.
fn checker_image() -> ColorImage {
    let n = 2 * CHECKER_CELL;
    let pixels = (0..n * n)
        .map(|i| CHECKER[((i % n) / CHECKER_CELL + (i / n) / CHECKER_CELL) % 2])
        .collect();
    ColorImage::new([n, n], pixels)
}

/// `img` blurred by [`BLUR_PASSES`] box blurs of `radius` pixels, each along the rows then
/// the columns; pixels past the edges repeat the edge.
fn box_blur(img: &RgbaImage, radius: usize) -> RgbaImage {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let mut a = img.as_raw().clone();
    let mut b = vec![0u8; a.len()];
    for _ in 0..BLUR_PASSES {
        blur_lines(&a, &mut b, w, h, 4, w * 4, radius);
        blur_lines(&b, &mut a, h, w, w * 4, 4, radius);
    }
    RgbaImage::from_raw(w as u32, h as u32, a).expect("the blur keeps the image's size")
}

/// One box blur along `lines` lines of `len` pixels: a pixel is `step` bytes from the next
/// along the line, a line `stride` bytes from the next.
fn blur_lines(
    src: &[u8],
    dst: &mut [u8],
    len: usize,
    lines: usize,
    step: usize,
    stride: usize,
    r: usize,
) {
    if len == 0 {
        return;
    }
    let window = (2 * r + 1) as u32;
    for line in 0..lines {
        let base = line * stride;
        for c in 0..4 {
            let at = |i: usize| u32::from(src[base + i.min(len - 1) * step + c]);
            // The window around pixel 0: `r` copies of the edge, then pixels 0..=r.
            let mut sum = r as u32 * at(0) + (0..=r).map(at).sum::<u32>();
            for i in 0..len {
                dst[base + i * step + c] = ((sum + window / 2) / window) as u8;
                sum = sum + at(i + r + 1) - at(i.saturating_sub(r));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_fills_the_target_and_caps_the_long_side() {
        assert_eq!(cover_size((100, 50), (512, 512)), (1024, 512));
        assert_eq!(cover_size((4000, 3000), (1280, 768)), (1280, 960));
        let (w, h) = cover_size((100, 10), (2560, 2560));
        assert_eq!(w, MAX_LONG_SIDE);
        assert_eq!(h, 256);
    }

    #[test]
    fn cover_uv_centres_the_long_side() {
        let area = Rect::from_min_size(Pos2::ZERO, Vec2::new(200.0, 100.0));
        let uv = cover_uv(Vec2::new(400.0, 100.0), area);
        assert_eq!(
            uv,
            Rect::from_min_max(Pos2::new(0.25, 0.0), Pos2::new(0.75, 1.0))
        );
        let half = Rect::from_min_size(Pos2::new(100.0, 0.0), Vec2::new(100.0, 50.0));
        assert_eq!(
            sub_uv(uv, area, half),
            Rect::from_min_max(Pos2::new(0.5, 0.0), Pos2::new(0.75, 0.5))
        );
    }

    #[test]
    fn blur_keeps_flat_colour_and_spreads_an_edge() {
        let flat = RgbaImage::from_pixel(20, 10, image::Rgba([40, 80, 120, 255]));
        assert_eq!(box_blur(&flat, 4), flat);
        let edge = RgbaImage::from_fn(40, 1, |x, _| {
            let v = if x < 20 { 0 } else { 255 };
            image::Rgba([v, v, v, 255])
        });
        let out = box_blur(&edge, 4);
        let v = |x: u32| out.get_pixel(x, 0)[0];
        assert_eq!(v(0), 0);
        assert_eq!(v(39), 255);
        assert!(v(19) > 0 && v(20) < 255, "{} {}", v(19), v(20));
        assert!((1..40).all(|x| v(x) >= v(x - 1)), "monotonic");
    }

    #[test]
    fn only_acrylic_and_mica_blur() {
        assert!(!blurs_behind(0));
        assert!(!blurs_behind(1));
        assert!(!blurs_behind(2));
        assert!(blurs_behind(3));
        assert!(blurs_behind(4));
        assert!(blurs_behind(5));
    }
}
