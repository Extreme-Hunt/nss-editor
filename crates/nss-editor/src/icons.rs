//! Turns an [`IconSource`] into an egui texture, once per (source, size, state of its file). Glyphs are text and
//! stay with the painter; everything that can fail fails with a reason, is remembered, and is never
//! retried until its file changes.
//!
//! What is read or parsed comes from the project, which may be someone else's: that is done on a
//! thread of its own, so nothing in it can hold the window, and for SVGs, which have no limits of
//! their own, in a process of its own.

use eframe::egui::{Color32, ColorImage, Context, TextureHandle, TextureOptions};
use nss_eval::Rgba;
use nss_model::links::Known;
use nss_preview::{IconSource, SvgText, substitute_svg_colors};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::fmt::{self, Write as _};
use std::hash::{Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use crate::svg;
use crate::svg_process::{Failure, Painter};

/// Largest icon edge produced.
const MAX_SIZE: u32 = 256;
/// Largest SVG or image file read.
const MAX_FILE: u64 = 16 << 20;
/// Decoded image limits: edge in pixels and total decoder allocation in bytes.
const MAX_IMAGE_EDGE: u32 = 4096;
const MAX_IMAGE_ALLOC: u64 = 64 << 20;
/// When a picture that could not be drawn through no fault of its own is tried again.
const AGAIN: Duration = Duration::from_secs(5);
/// How long the process that draws SVGs is kept with nothing to draw.
const IDLE: Duration = Duration::from_secs(30);
/// How long a frame of the app waits for pictures in all. Most take less, and then never flicker.
pub const FRAME_PATIENCE: Duration = Duration::from_millis(8);

/// What there is of a picture.
#[derive(Clone)]
pub enum Look {
    /// It is being drawn; a repaint is asked for when it is done.
    Drawing,
    Ready(TextureHandle),
    /// It can't be drawn, and why.
    Failed(String),
}

impl fmt::Debug for Look {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Look::Drawing => f.write_str("Drawing"),
            Look::Ready(t) => write!(f, "Ready({:?})", t.resolution()),
            Look::Failed(why) => write!(f, "Failed({why})"),
        }
    }
}

struct Cached {
    look: Look,
    /// When to try again, for one that failed through no fault of its own.
    again: Option<Instant>,
    /// The build it was last drawn in.
    used: u64,
}

/// Modified time and size; `None` for a file that is missing or never read.
type Stamp = Option<(SystemTime, u64)>;

pub struct IconCache {
    textures: HashMap<u64, Cached>,
    /// The state of each icon file, asked once per build.
    stamps: HashMap<String, Stamp>,
    /// The links on the way to those files.
    links: Known,
    /// Counts the builds.
    build: u64,
    attempts: usize,
    /// `@image.color1`..`3` in `svgf:` files; `None` leaves them as written.
    image_colors: Option<[Rgba; 3]>,
    /// The thread that draws, once there was something to draw.
    artist: Option<Artist>,
    idle: Duration,
    /// How long a frame waits for pictures, and how long the one with that number did.
    patience: Duration,
    waited: (u64, Duration),
}

impl Default for IconCache {
    /// Waits for each picture; the app sets [`FRAME_PATIENCE`].
    fn default() -> Self {
        IconCache {
            textures: HashMap::new(),
            stamps: HashMap::new(),
            links: Known::default(),
            build: 0,
            attempts: 0,
            image_colors: None,
            artist: None,
            idle: IDLE,
            patience: Duration::MAX,
            waited: (0, Duration::ZERO),
        }
    }
}

impl IconCache {
    /// How long a frame waits for pictures that aren't drawn yet, in all.
    pub fn set_patience(&mut self, patience: Duration) {
        self.patience = patience;
    }

    /// How long the process that draws SVGs is kept with nothing to draw, for the next one started
    /// (tests).
    pub fn set_idle(&mut self, idle: Duration) {
        self.idle = idle;
    }

    /// The id of the process that draws SVGs, while there is one (tests).
    pub fn svg_process(&self) -> Option<u32> {
        self.artist.as_ref()?.0.lock().process
    }

    /// The texture for `src` at `size_px`. `None` when the painter draws it as text (glyphs and
    /// built-in ids that have a glyph), while it is being drawn, and when it can't be.
    pub fn get(&mut self, ctx: &Context, src: &IconSource, size_px: u32) -> Option<TextureHandle> {
        match self.look(ctx, src, size_px) {
            Look::Ready(texture) => Some(texture),
            Look::Drawing | Look::Failed(_) => None,
        }
    }

    /// What there is of `src` at `size_px`; when it is new, it is drawn from now on.
    pub fn look(&mut self, ctx: &Context, src: &IconSource, size_px: u32) -> Look {
        self.look_in(ctx, src, size_px, self.image_colors)
    }

    /// [`Self::look`] with other colours for `@image.color1`..`3` in SVGs than the theme's.
    pub fn look_in(
        &mut self,
        ctx: &Context,
        src: &IconSource,
        size_px: u32,
        colors: Option<[Rgba; 3]>,
    ) -> Look {
        if is_text(src) {
            return Look::Failed("it is text".into());
        }
        self.collect(ctx);
        let size = size_px.clamp(1, MAX_SIZE);
        let key = self.key(src, size, colors);
        let now = Instant::now();
        let is_known = |c: &Cached| c.again.is_none_or(|at| now < at);
        if !self.textures.get(&key).is_some_and(is_known) {
            self.attempts += 1;
            let mut again = None;
            let look = match src {
                IconSource::Svg(_) | IconSource::File { .. } => {
                    let job = Job {
                        key,
                        src: src.clone(),
                        size,
                        colors,
                        theme: self.image_colors,
                        ctx: ctx.clone(),
                    };
                    match self.ask(job) {
                        true => Look::Drawing,
                        false => {
                            again = Some(now + AGAIN);
                            Look::Failed(NOT_NOW.into())
                        }
                    }
                }
                _ => finished(ctx, Ok(flat(src, size))),
            };
            self.textures.insert(
                key,
                Cached {
                    look,
                    again,
                    used: 0,
                },
            );
        }
        if self.is_drawing(key) {
            self.wait(ctx, key);
        }
        let Some(hit) = self.textures.get_mut(&key) else {
            return Look::Drawing;
        };
        hit.used = self.build;
        if let Some(at) = hit.again {
            ctx.request_repaint_after(at.saturating_duration_since(now));
        }
        hit.look.clone()
    }

    fn is_drawing(&self, key: u64) -> bool {
        let look = self.textures.get(&key).map(|c| &c.look);
        matches!(look, Some(Look::Drawing))
    }

    /// Has `job` drawn; false when no thread could be started.
    fn ask(&mut self, job: Job) -> bool {
        if self.artist.is_none() {
            self.artist = Artist::start(self.idle);
        }
        let Some(artist) = &self.artist else {
            return false;
        };
        artist.0.lock().queue.push_back(job);
        artist.0.changed.notify_all();
        true
    }

    /// Waits for the picture `key` as long as this frame may still wait.
    fn wait(&mut self, ctx: &Context, key: u64) {
        let frame = ctx.cumulative_frame_nr();
        if self.waited.0 != frame {
            self.waited = (frame, Duration::ZERO);
        }
        while self.is_drawing(key) {
            let left = self.patience.saturating_sub(self.waited.1);
            let Some(artist) = self.artist.as_ref().filter(|_| !left.is_zero()) else {
                return;
            };
            let started = Instant::now();
            let state = artist.0.lock();
            let waiting = |s: &mut State| !s.done.iter().any(|(k, _)| *k == key);
            let waited = artist.0.changed.wait_timeout_while(state, left, waiting);
            drop(waited);
            self.waited.1 = self.waited.1.saturating_add(started.elapsed());
            self.collect(ctx);
        }
    }

    /// Takes in the pictures that are done.
    fn collect(&mut self, ctx: &Context) {
        let Some(artist) = &self.artist else { return };
        let done = std::mem::take(&mut artist.0.lock().done);
        for (key, image) in done {
            // One that is no longer wanted has no entry.
            let Some(cached) = self.textures.get_mut(&key) else {
                continue;
            };
            if matches!(image, Err(Failure::Process)) {
                cached.again = Some(Instant::now() + AGAIN);
            }
            cached.look = finished(ctx, image);
        }
    }

    /// Whether [`Self::look_in`] for `src` at `size_px` would draw nothing new: the result (or the
    /// failure) is cached or on its way, or the painter draws it as text.
    pub fn is_cached_in(
        &mut self,
        src: &IconSource,
        size_px: u32,
        colors: Option<[Rgba; 3]>,
    ) -> bool {
        is_text(src) || {
            let key = self.key(src, size_px.clamp(1, MAX_SIZE), colors);
            self.textures.contains_key(&key)
        }
    }

    fn key(&mut self, src: &IconSource, size: u32, colors: Option<[Rgba; 3]>) -> u64 {
        let stamp = match src {
            IconSource::File { path, .. } => match self.stamps.get(path) {
                Some(stamp) => *stamp,
                None => {
                    let stamp = self.links.during(|| file_stamp(path));
                    self.stamps.insert(path.clone(), stamp);
                    stamp
                }
            },
            _ => None,
        };
        let colors = match src {
            IconSource::File { .. } => colors,
            IconSource::Svg(_) => colors.filter(|_| self.image_colors != colors),
            _ => None,
        };
        cache_key(src, size, stamp, colors)
    }

    /// After a build of the preview: forgets what was not drawn since the previous one, so edited
    /// SVGs don't pile up, and looks at the icon files again.
    pub fn next_build(&mut self) {
        let last = self.build;
        self.textures.retain(|_, c| c.used == last);
        self.drop_unwanted();
        self.build += 1;
        self.recheck_files();
    }

    /// Looks at the icon files again when they are next drawn: a changed one is read again.
    pub fn recheck_files(&mut self) {
        self.stamps.clear();
        self.links = Known::default();
    }

    /// Forgets every texture and every remembered failure.
    pub fn clear(&mut self) {
        self.textures.clear();
        self.drop_unwanted();
    }

    /// Forgets `src`, which was looked at while it was being typed.
    pub fn forget(&mut self, src: &IconSource, size_px: u32) {
        let key = self.key(src, size_px.clamp(1, MAX_SIZE), self.image_colors);
        self.textures.remove(&key);
        self.drop_unwanted();
    }

    /// Takes what is forgotten off the list of what is still to be drawn.
    fn drop_unwanted(&mut self) {
        if let Some(artist) = &self.artist {
            let wanted = &self.textures;
            let mut state = artist.0.lock();
            state.queue.retain(|job| wanted.contains_key(&job.key));
        }
    }

    /// The theme's image colours, substituted for `@image.color1`..`3` in SVG files (`svgf:`).
    /// Changing them forgets every texture.
    pub fn set_image_colors(&mut self, colors: [Rgba; 3]) {
        if self.image_colors != Some(colors) {
            self.image_colors = Some(colors);
            self.clear();
        }
    }

    /// The pixels of `src` at `size_px` x `size_px`, drawn on this thread and not kept (tests).
    pub fn rasterise(&self, src: &IconSource, size_px: u32) -> Option<ColorImage> {
        let size = size_px.clamp(1, MAX_SIZE);
        match contents(src, size, self.image_colors, None).ok()? {
            Contents::Svg(text) => svg::image(&svg::draw(&text, size).ok()?, size),
            Contents::Image(image) => Some(image),
        }
    }

    /// How many times a source was actually rasterised (cache misses).
    pub fn raster_attempts(&self) -> usize {
        self.attempts
    }
}

/// Whether the painter draws `src` as text.
pub fn is_text(src: &IconSource) -> bool {
    match src {
        IconSource::Glyph { .. } => true,
        IconSource::Builtin(name) => builtin_glyph(name).is_some(),
        _ => false,
    }
}

/// What is said of a picture that is tried again.
const NOT_NOW: &str = "drawing doesn't work now; it is tried again soon";

fn finished(ctx: &Context, image: Result<ColorImage, Failure>) -> Look {
    match image {
        Ok(image) => Look::Ready(ctx.load_texture("nss-icon", image, TextureOptions::LINEAR)),
        Err(Failure::Picture(why)) => Look::Failed(why),
        Err(Failure::Process) => Look::Failed(NOT_NOW.into()),
    }
}

struct Job {
    key: u64,
    src: IconSource,
    size: u32,
    colors: Option<[Rgba; 3]>,
    /// What an inline SVG has in place of `colors`.
    theme: Option<[Rgba; 3]>,
    /// Asked for a frame when the picture is done.
    ctx: Context,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Job>,
    done: Vec<(u64, Result<ColorImage, Failure>)>,
    /// The id of the process that draws SVGs.
    process: Option<u32>,
    /// The cache is gone.
    closed: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn work(&self, idle: Duration) {
        let mut painter = Painter::default();
        let mut state = self.lock();
        while !state.closed {
            let Some(job) = state.queue.pop_front() else {
                // Without a process there is nothing to end, so nothing to wake up for.
                let turn = painter.id().map_or(Duration::MAX, |_| idle);
                let empty = |s: &mut State| s.queue.is_empty() && !s.closed;
                let waited = self.changed.wait_timeout_while(state, turn, empty);
                let (still, waited) = waited.unwrap_or_else(PoisonError::into_inner);
                state = still;
                if waited.timed_out() {
                    painter.stop();
                    state.process = None;
                }
                continue;
            };
            drop(state);
            let image = draw(&job, &mut painter);
            state = self.lock();
            state.process = painter.id();
            state.done.push((job.key, image));
            drop(state);
            self.changed.notify_all();
            job.ctx.request_repaint();
            state = self.lock();
        }
    }
}

/// The thread that draws, for as long as this is kept.
struct Artist(Arc<Shared>);

impl Artist {
    fn start(idle: Duration) -> Option<Artist> {
        let shared = Arc::new(Shared::default());
        let own = shared.clone();
        let thread = std::thread::Builder::new().name("icons".into());
        thread.spawn(move || own.work(idle)).ok()?;
        Some(Artist(shared))
    }
}

impl Drop for Artist {
    fn drop(&mut self) {
        self.0.lock().closed = true;
        self.0.changed.notify_all();
    }
}

/// What is drawn of a source: the pixels, or what `svg_process` makes them of.
enum Contents {
    Svg(SvgText),
    Image(ColorImage),
}

/// Never panics.
fn draw(job: &Job, painter: &mut Painter) -> Result<ColorImage, Failure> {
    let read = || contents(&job.src, job.size, job.colors, job.theme);
    let read = catch_unwind(AssertUnwindSafe(read));
    match read.unwrap_or_else(|_| Err("it crashed the parser".into())) {
        Ok(Contents::Svg(text)) => painter.draw(&text, job.size),
        Ok(Contents::Image(image)) => Ok(image),
        Err(why) => Err(Failure::Picture(why)),
    }
}

fn contents(
    src: &IconSource,
    size: u32,
    colors: Option<[Rgba; 3]>,
    theme: Option<[Rgba; 3]>,
) -> Result<Contents, String> {
    match src {
        IconSource::Svg(text) => {
            let mut text = text.clone();
            for (old, new) in theme.iter().flatten().zip(colors.iter().flatten()) {
                if old != new {
                    text = text.replace(&old.to_hex(), &new.to_hex()).into();
                }
            }
            Ok(Contents::Svg(text))
        }
        IconSource::File { path, index } => {
            file_contents(path, *index, size, colors).ok_or("the file can't be read".into())
        }
        _ if is_text(src) => Err("it is text".into()),
        _ => Ok(Contents::Image(flat(src, size))),
    }
}

/// What needs no reading, so no thread of its own either.
fn flat(src: &IconSource, size: u32) -> ColorImage {
    match src {
        IconSource::Swatch(c) => ColorImage::filled(
            [size as usize; 2],
            Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a),
        ),
        _ => placeholder_image(size),
    }
}

fn file_stamp(path: &str) -> Stamp {
    if path.is_empty() || path.contains('\0') || !safe_to_read(path) {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Hashes the source's `Debug` text without building it, or the key of an SVG's, which may be long,
/// with the size, the file's state and the colours it is given.
fn cache_key(src: &IconSource, size: u32, stamp: Stamp, colors: Option<[Rgba; 3]>) -> u64 {
    struct Feed(DefaultHasher);
    impl fmt::Write for Feed {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            self.0.write(s.as_bytes());
            Ok(())
        }
    }
    let mut feed = Feed(DefaultHasher::new());
    let _ = match src {
        IconSource::Svg(text) => write!(feed, "svg {}", text.key()),
        _ => write!(feed, "{src:?}"),
    };
    feed.0.write_u32(size);
    stamp.hash(&mut feed.0);
    for c in colors.iter().flatten() {
        feed.0.write(&[c.r, c.g, c.b, c.a]);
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

#[cfg(windows)]
use crate::real_system::safe_to_read;
#[cfg(not(windows))]
fn safe_to_read(path: &str) -> bool {
    !nss_eval::is_network_path(path)
}

/// The pixels of an icon file. Network and device paths, mapped drives included, are refused
/// before anything is read. `None` when it isn't there or no picture.
fn file_contents(path: &str, index: i32, size: u32, colors: Option<[Rgba; 3]>) -> Option<Contents> {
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
            Some(Contents::Svg(match colors {
                Some(c) => substitute_svg_colors(&text, c).into(),
                None => text.into(),
            }))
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
fn fitted(w: u32, h: u32, rgba: Vec<u8>, size: u32) -> Option<Contents> {
    let src = image::RgbaImage::from_raw(w, h, rgba)?;
    if w == 0 || h == 0 {
        return None;
    }
    if w == size && h == size {
        let image = ColorImage::from_rgba_unmultiplied([size as usize; 2], src.as_raw());
        return Some(Contents::Image(image));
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
    let image = ColorImage::from_rgba_unmultiplied([size as usize; 2], canvas.as_raw());
    Some(Contents::Image(image))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgba = Rgba {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    const BLUE: Rgba = Rgba {
        r: 0,
        g: 0,
        b: 255,
        a: 255,
    };

    /// Other colours than the theme's are put in when it is drawn, and are another picture.
    #[test]
    fn an_inline_svg_takes_the_colours_of_its_place() {
        let mut icons = IconCache::default();
        icons.set_image_colors([RED; 3]);
        let icon = IconSource::Svg(format!("<svg fill='{}'/>", RED.to_hex()).into());
        let text = |colors| match contents(&icon, 16, colors, icons.image_colors) {
            Ok(Contents::Svg(text)) => text.to_string(),
            _ => panic!("no SVG"),
        };
        assert_eq!(
            text(Some([RED; 3])),
            format!("<svg fill='{}'/>", RED.to_hex())
        );
        assert_eq!(
            text(Some([BLUE; 3])),
            format!("<svg fill='{}'/>", BLUE.to_hex())
        );
        let own = icons.key(&icon, 16, icons.image_colors);
        assert_eq!(icons.key(&icon, 16, Some([RED; 3])), own);
        assert_ne!(icons.key(&icon, 16, Some([BLUE; 3])), own);
    }

    /// It is looked up for every item in every frame.
    #[test]
    fn a_long_svg_is_hashed_once() {
        let text = format!("<svg><!--{}--></svg>", "x".repeat(2 << 20));
        let icon = IconSource::Svg(text.into());
        let mut icons = IconCache::default();
        icons.key(&icon, 16, None);
        let started = Instant::now();
        for _ in 0..1000 {
            icons.key(&icon.clone(), 16, None);
        }
        // Even one hash of that text for each would take seconds.
        assert!(started.elapsed() < Duration::from_millis(500));
    }
}
