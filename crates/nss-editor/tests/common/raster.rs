//! Draws a harness's last frame to a picture without a window or a GPU: egui's triangles, filled
//! with its textures as its own renderers do (premultiplied, blended in gamma space).

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use eframe::egui::epaint::{ImageDelta, Mesh, Primitive, Vertex};
use eframe::egui::{
    Color32, ColorImage, Context, Id, ImageData, Pos2, Rect, TextureFilter, TextureId,
    TextureOptions, TextureWrapMode, TexturesDelta, pos2,
};
use egui_kittest::TestRenderer;

use super::H;

type Texture = (ColorImage, TextureOptions);
type Stored = HashMap<TextureId, Texture>;

/// The textures egui handed out so far. The harness feeds one of these, and its context keeps
/// another handle to it for [`shot`].
#[derive(Clone, Default)]
pub struct Textures(Arc<Mutex<Stored>>);

impl Textures {
    fn id() -> Id {
        Id::unique("test-textures")
    }

    pub fn share(&self, ctx: &Context) {
        ctx.data_mut(|d| d.insert_temp(Self::id(), self.clone()));
    }
}

impl TestRenderer for Textures {
    fn handle_delta(&mut self, delta: &mut TexturesDelta) {
        let mut stored = self.0.lock().unwrap();
        for (id, images) in delta.set.drain() {
            for image in images {
                update(&mut stored, id, image);
            }
        }
        for id in delta.free.drain() {
            stored.remove(&id);
        }
    }
}

fn update(stored: &mut Stored, id: TextureId, delta: ImageDelta) {
    let ImageData::Color(new) = delta.image;
    let Some([x, y]) = delta.pos else {
        stored.insert(id, ((*new).clone(), delta.options));
        return;
    };
    let (old, _) = stored.get_mut(&id).expect("a part of a known texture");
    for row in 0..new.height() {
        for col in 0..new.width() {
            old[(x + col, y + row)] = new[(col, row)];
        }
    }
}

/// Draws what `h` shows now to `target/screens/<name>.png`.
pub fn shot(h: &mut H, name: &str) -> image::RgbaImage {
    let unnamed = super::unnamed_widgets(h);
    assert!(unnamed.is_empty(), "{name}: {unnamed:#?}");
    let textures: Textures = h
        .ctx
        .data(|d| d.get_temp(Textures::id()))
        .expect("a harness made by tests/common");
    let ppp = h.ctx.pixels_per_point();
    let parts = h.ctx.tessellate(h.output().shapes.clone(), ppp);
    let size = h.ctx.content_rect().size() * ppp;
    let (width, height) = (size.x.round() as usize, size.y.round() as usize);
    // What the window is cleared to.
    let mut pixels = vec![h.ctx.global_style().visuals.panel_fill; width * height];
    let stored = textures.0.lock().unwrap();
    // In bands side by side: a debug build takes seconds for the whole window.
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    let band_height = height.div_ceil(workers);
    std::thread::scope(|scope| {
        for (i, pixels) in pixels.chunks_mut(width * band_height).enumerate() {
            let (parts, stored) = (&parts, &*stored);
            scope.spawn(move || {
                let top = i * band_height;
                let mut band = Band { pixels, width, top };
                for part in parts {
                    // Paint callbacks need a GPU; the app has none.
                    if let Primitive::Mesh(mesh) = &part.primitive {
                        band.draw(mesh, part.clip_rect, ppp, &stored[&mesh.texture_id]);
                    }
                }
            });
        }
    });
    let bytes = pixels.iter().flat_map(|c| c.to_array()).collect();
    let picture = image::RgbaImage::from_raw(width as u32, height as u32, bytes).unwrap();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/screens");
    std::fs::create_dir_all(&dir).unwrap();
    picture.save(dir.join(format!("{name}.png"))).unwrap();
    picture
}

/// Twice the area of the triangle `a`, `b`, `c`; positive when it turns clockwise on screen.
fn cross(a: Pos2, b: Pos2, c: Pos2) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

/// Some rows of the picture, from `top` on.
struct Band<'a> {
    pixels: &'a mut [Color32],
    width: usize,
    top: usize,
}

impl Band<'_> {
    fn draw(&mut self, mesh: &Mesh, clip: Rect, ppp: f32, texture: &Texture) {
        let edge = |v: f32| (v * ppp).round().max(0.0) as usize;
        let bottom = self.top + self.pixels.len() / self.width;
        let columns = edge(clip.min.x)..edge(clip.max.x).min(self.width);
        let rows = edge(clip.min.y).max(self.top)..edge(clip.max.y).min(bottom);
        for corners in mesh.indices.as_chunks::<3>().0 {
            let mut t = [0, 1, 2].map(|i| {
                let v = mesh.vertices[corners[i] as usize];
                Vertex {
                    pos: (v.pos.to_vec2() * ppp).to_pos2(),
                    ..v
                }
            });
            let area = cross(t[0].pos, t[1].pos, t[2].pos);
            if area == 0.0 || !area.is_finite() {
                continue;
            }
            if area < 0.0 {
                t.swap(1, 2);
            }
            self.triangle(&t, area.abs(), &columns, &rows, texture);
        }
    }

    /// Fills the pixels whose centre is inside `t`. A centre on an edge two triangles share
    /// belongs to the one it is the top or left edge of, so none is blended twice.
    fn triangle(
        &mut self,
        t: &[Vertex; 3],
        area: f32,
        columns: &Range<usize>,
        rows: &Range<usize>,
        texture: &Texture,
    ) {
        let around = Rect::from_points(&t.map(|v| v.pos));
        let within = |all: &Range<usize>, min: f32, max: f32| {
            all.start.max(min.max(0.0) as usize)..all.end.min(max.max(0.0).ceil() as usize)
        };
        let columns = within(columns, around.min.x, around.max.x);
        let rows = within(rows, around.min.y, around.max.y);
        let edges = [(1, 2), (2, 0), (0, 1)].map(|(a, b)| (t[a].pos, t[b].pos));
        let owned = edges.map(|(a, b)| b.y < a.y || (b.y == a.y && b.x > a.x));
        let colors = t.map(|v| v.color.to_array().map(f32::from));
        for y in rows {
            for x in columns.clone() {
                let centre = pos2(x as f32 + 0.5, y as f32 + 0.5);
                let weights = edges.map(|(a, b)| cross(a, b, centre));
                if (0..3).any(|i| weights[i] < 0.0 || (weights[i] == 0.0 && !owned[i])) {
                    continue;
                }
                let [a, b, c] = weights.map(|w| w / area);
                let mix = |x: f32, y: f32, z: f32| a * x + b * y + c * z;
                let u = mix(t[0].uv.x, t[1].uv.x, t[2].uv.x);
                let v = mix(t[0].uv.y, t[1].uv.y, t[2].uv.y);
                let texel = sample(texture, u, v);
                let source: [f32; 4] = std::array::from_fn(|i| {
                    texel[i] * mix(colors[0][i], colors[1][i], colors[2][i]) / 255.0
                });
                let pixel = &mut self.pixels[(y - self.top) * self.width + x];
                let under = pixel.to_array();
                let [r, g, b, a] = std::array::from_fn(|i| {
                    (source[i] + f32::from(under[i]) * (1.0 - source[3] / 255.0)).round() as u8
                });
                *pixel = Color32::from_rgba_premultiplied(r, g, b, a);
            }
        }
    }
}

/// The texture's colour at `u`, `v`, each channel 0 to 255. egui draws most pictures near their
/// own size, so one filter does for smaller and larger.
fn sample((texture, options): &Texture, u: f32, v: f32) -> [f32; 4] {
    let texel = |x: i64, y: i64| {
        let at = |i: i64, len: usize| {
            let len = len as i64;
            let i = match options.wrap_mode {
                TextureWrapMode::ClampToEdge => i.clamp(0, len - 1),
                TextureWrapMode::Repeat => i.rem_euclid(len),
                TextureWrapMode::MirroredRepeat => {
                    let i = i.rem_euclid(2 * len);
                    i.min(2 * len - 1 - i)
                }
            };
            i as usize
        };
        texture[(at(x, texture.width()), at(y, texture.height()))]
            .to_array()
            .map(f32::from)
    };
    let (x, y) = (u * texture.width() as f32, v * texture.height() as f32);
    if options.magnification == TextureFilter::Nearest {
        return texel(x.floor() as i64, y.floor() as i64);
    }
    let (x, y) = (x - 0.5, y - 0.5);
    let (left, top) = (x.floor(), y.floor());
    let (fx, fy) = (x - left, y - top);
    let (left, top) = (left as i64, top as i64);
    let corners = [
        (texel(left, top), (1.0 - fx) * (1.0 - fy)),
        (texel(left + 1, top), fx * (1.0 - fy)),
        (texel(left, top + 1), (1.0 - fx) * fy),
        (texel(left + 1, top + 1), fx * fy),
    ];
    std::array::from_fn(|i| corners.iter().map(|(c, w)| c[i] * w).sum())
}
