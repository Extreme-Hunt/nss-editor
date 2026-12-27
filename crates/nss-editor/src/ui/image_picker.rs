//! The image picker: a modal window over the inspector with a tab per kind of image (built-in
//! icons and the project's declarations, font glyphs, files, inline SVG, colour swatches). It
//! opens on the tab of the field's current value and answers the chosen [`ImageChoice`] on OK;
//! the caller writes it. Cancel (or Escape, or a click outside) answers nothing.
//!
//! Grids draw only their visible rows and rasterise at most [`NEW_IMAGES_PER_FRAME`] images a
//! frame; the rest show as empty cells and fill in over the next frames.

use std::path::PathBuf;

use eframe::egui::color_picker::{Alpha, color_edit_button_srgba};
use eframe::egui::{
    self, Button, Color32, ComboBox, DragValue, FontId, Rect, RichText, Sense, TextureHandle,
    TextureOptions, UiBuilder, Vec2, WidgetInfo, accesskit::Role,
};
use nss_model::ast::{AstNode, ImageDecl};
use nss_model::image_raw::{ImageChoice, image_choice};
use nss_model::literal::parse_color;
use nss_preview::{IconSource, substitute_svg_colors};
use rowan::TextRange;

use crate::app::App;
use crate::fonts::{FontIndex, ShellGlyphs, glyph_codes, shell_glyphs};
use crate::icons::{builtin_glyph, svg_problem};
use crate::shell_font::SHELL_FONT_FAMILY;
use crate::ui::preview::{glyph_font_named, paint_icon_at, usable};
use crate::ui::{dialog_width, focus_first, focus_ring};

/// The most images a picker grid rasterises in one frame.
pub(crate) const NEW_IMAGES_PER_FRAME: usize = 16;
/// Grid cell edge and the icon inside it, in points.
const CELL: f32 = 34.0;
const ICON: f32 = 20.0;
/// The live preview of the File and SVG tabs, in points.
const PREVIEW: f32 = 32.0;
const GRID_HEIGHT: f32 = 260.0;
const FLUENT: &str = "Segoe Fluent Icons";
const MDL2: &str = "Segoe MDL2 Assets";
const FILE_TYPES: [&str; 6] = ["exe", "dll", "ico", "png", "bmp", "svg"];
/// The picker's width, and the height of its tabs beside the grid's.
const WIDTH: f32 = 540.0;
const TAB_EXTRA: f32 = 90.0;
/// What the window's heading, tabs and buttons take beside a tab's content.
const CHROME: f32 = 150.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Icons,
    Glyphs,
    File,
    Svg,
    Swatch,
}

const TABS: [(Tab, &str); 5] = [
    (Tab::Icons, "Icons"),
    (Tab::Glyphs, "Glyphs"),
    (Tab::File, "File"),
    (Tab::Svg, "SVG"),
    (Tab::Swatch, "Swatch"),
];

/// An image declaration of the project, as the last refresh read it.
struct Decl {
    file: PathBuf,
    range: TextRange,
    /// Its first name (what `icon.<name>` refers to), and all of them.
    name: String,
    names: String,
}

/// A colour as written (`#fff`) and as shown.
#[derive(Clone)]
struct Colour {
    text: String,
    shown: Color32,
}

impl Colour {
    fn of(text: &str) -> Option<Colour> {
        let [r, g, b, a] = parse_color(text)?;
        Some(Colour {
            text: text.to_string(),
            shown: Color32::from_rgba_unmultiplied(r, g, b, a),
        })
    }

    fn from_shown(c: Color32) -> Colour {
        let [r, g, b, a] = c.to_srgba_unmultiplied();
        let text = if a == 255 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        };
        Colour { text, shown: c }
    }
}

/// What the picker window remembers between frames.
pub(crate) struct ImagePicker {
    tab: Tab,
    // Icons.
    filter: String,
    icon: Option<ImageChoice>,
    decls: Vec<Decl>,
    // Glyphs.
    font: String,
    /// The font the theme draws glyphs with when none is written.
    default_font: String,
    write_font: bool,
    code: String,
    glyph_color: Option<Colour>,
    glyph_size: Option<f64>,
    codes: Option<(String, Vec<char>)>,
    /// The font combo's entries, and whether they include the installed fonts.
    fonts: Option<Vec<String>>,
    fonts_complete: bool,
    // File.
    path: String,
    index: i32,
    // SVG.
    svg: String,
    /// The SVG text last checked, and why it can't be drawn.
    svg_checked: Option<(String, Option<String>)>,
    // Swatch.
    swatch: Colour,
    swatch_size: Option<f64>,
    /// The File or SVG tab's preview: what it shows, and its texture.
    preview: Option<(IconSource, u32, Option<TextureHandle>)>,
}

/// What a frame of the picker ended with.
pub(crate) enum Outcome {
    Open,
    Cancel,
    Ok(ImageChoice),
}

impl ImagePicker {
    /// A picker on the tab of `current`, the field's value as written (empty when unset).
    pub(crate) fn new(app: &mut App, current: &str) -> ImagePicker {
        let default_font = app
            .preview
            .theme
            .as_ref()
            .and_then(|t| t.glyph_font.clone())
            .or_else(|| {
                app.shell_font
                    .is_some()
                    .then(|| SHELL_FONT_FAMILY.to_string())
            })
            .unwrap_or_else(|| FLUENT.to_string());
        let mut p = ImagePicker {
            tab: Tab::Icons,
            filter: String::new(),
            icon: None,
            decls: declarations(app),
            font: default_font.clone(),
            default_font,
            write_font: false,
            code: String::new(),
            glyph_color: None,
            glyph_size: None,
            codes: None,
            fonts: None,
            fonts_complete: false,
            path: String::new(),
            index: 0,
            svg: String::new(),
            svg_checked: None,
            swatch: Colour::from_shown(Color32::from_rgb(0x80, 0x80, 0x80)),
            swatch_size: None,
            preview: None,
        };
        match image_choice(current) {
            None => {}
            Some(c @ (ImageChoice::Builtin(_) | ImageChoice::Decl(_))) => p.icon = Some(c),
            Some(ImageChoice::Glyph {
                ch,
                color,
                size,
                font,
            }) => {
                p.tab = Tab::Glyphs;
                p.code = format!("{:04X}", u32::from(ch));
                p.glyph_color = color.as_deref().and_then(Colour::of);
                p.glyph_size = size;
                if let Some(f) = font {
                    p.font = f;
                    p.write_font = true;
                }
            }
            Some(ImageChoice::File { path, index }) => {
                p.tab = Tab::File;
                p.path = path;
                p.index = index;
            }
            Some(ImageChoice::Svg(svg)) => {
                p.tab = Tab::Svg;
                p.svg = svg;
            }
            Some(ImageChoice::Swatch { color, size }) => {
                p.tab = Tab::Swatch;
                if let Some(c) = Colour::of(&color) {
                    p.swatch = c;
                }
                p.swatch_size = size;
            }
        }
        p
    }

    /// What OK writes on the current tab; `None` while nothing valid is chosen.
    fn choice(&self) -> Option<ImageChoice> {
        match self.tab {
            Tab::Icons => self.icon.clone(),
            Tab::Glyphs => Some(ImageChoice::Glyph {
                ch: glyph_of(&self.code)?,
                color: self.glyph_color.as_ref().map(|c| c.text.clone()),
                size: self.glyph_size,
                font: self.write_font.then(|| self.font.clone()),
            }),
            Tab::File => {
                let path = self.path.trim();
                (!path.is_empty()).then(|| ImageChoice::File {
                    path: path.to_string(),
                    index: self.index,
                })
            }
            Tab::Svg => (!self.svg.trim().is_empty()).then(|| ImageChoice::Svg(self.svg.clone())),
            Tab::Swatch => Some(ImageChoice::Swatch {
                color: self.swatch.text.clone(),
                size: self.swatch_size,
            }),
        }
    }
}

/// The project's image declarations, from the last refresh's text of every reachable file.
fn declarations(app: &mut App) -> Vec<Decl> {
    let Some(ws) = app.ws.as_mut() else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = ws
        .files()
        .filter(|f| ws.is_reachable(f))
        .map(PathBuf::from)
        .collect();
    files.sort();
    let mut out: Vec<Decl> = Vec::new();
    for file in files {
        let Some(root) = ws.parsed(&file) else {
            continue;
        };
        for decl in root.syntax().descendants().filter_map(ImageDecl::cast) {
            let names = decl.names();
            let Some(name) = names.first().cloned() else {
                continue;
            };
            if out.iter().any(|d| d.name == name) {
                continue;
            }
            out.push(Decl {
                file: file.clone(),
                range: decl.syntax().text_range(),
                name,
                names: names.join(", "),
            });
        }
    }
    out
}

/// `E115`, ``, `U+E115` or `0xE115` as a character.
fn glyph_of(code: &str) -> Option<char> {
    let t = code.trim();
    let hex = ["\\u", "\\U", "U+", "u+", "0x", "0X"]
        .iter()
        .find_map(|p| t.strip_prefix(p))
        .unwrap_or(t);
    if hex.is_empty() || hex.len() > 6 {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
}

/// One frame of the picker window.
pub(crate) fn show(app: &mut App, ctx: &egui::Context, p: &mut ImagePicker) -> Outcome {
    let mut outcome = Outcome::Open;
    let mut budget = NEW_IMAGES_PER_FRAME;
    // Smaller in a window (or at a zoom) without room for all of it.
    let size = Vec2::new(
        dialog_width(ctx, WIDTH),
        (ctx.content_rect().height() - CHROME).clamp(150.0, GRID_HEIGHT + TAB_EXTRA),
    );
    let modal = egui::Modal::new(egui::Id::unique("image_picker")).show(ctx, |ui| {
        ui.scope_builder(UiBuilder::new().accessibility_label("Image picker"), |ui| {
            ui.set_width(size.x);
            ui.heading("Pick an image");
            ui.horizontal(|ui| {
                for (tab, name) in TABS {
                    if ui.add(Button::selectable(p.tab == tab, name)).clicked() {
                        p.tab = tab;
                    }
                }
            });
            ui.separator();
            ui.allocate_ui(size, |ui| {
                ui.set_min_size(size);
                match p.tab {
                    Tab::Icons => icons_tab(app, ui, p, &mut budget),
                    Tab::Glyphs => glyphs_tab(ui, p),
                    Tab::File => file_tab(app, ui, p),
                    Tab::Svg => svg_tab(app, ui, p),
                    Tab::Swatch => swatch_tab(ui, p),
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                let choice = p.choice();
                let ok = ui.add_enabled(choice.is_some(), Button::new("OK"));
                if ok.clicked()
                    && let Some(c) = choice
                {
                    outcome = Outcome::Ok(c);
                }
                if ui.button("Cancel").clicked() {
                    outcome = Outcome::Cancel;
                }
            });
        });
    });
    if matches!(outcome, Outcome::Open) && modal.should_close() {
        outcome = Outcome::Cancel;
    }
    if budget == 0 {
        // Images are still waiting for their turn.
        ctx.request_repaint();
    }
    outcome
}

/// What [`paint_budgeted`] did.
pub(crate) enum Painted {
    /// Drawn (or drawn as text).
    Yes,
    /// It would rasterise a new image and the frame's budget is spent: try next frame.
    Later,
    /// It cannot be drawn (a malformed SVG, an unreadable file); the failure is cached.
    Failed,
}

/// Paints `src` into `rect` when that rasterises no more than `budget` new images this frame
/// (each new one costs one); cached images and glyphs are free. Every grid of images goes
/// through this, so none can stall a frame.
pub(crate) fn paint_budgeted(
    app: &mut App,
    ui: &egui::Ui,
    rect: Rect,
    src: &IconSource,
    budget: &mut usize,
) -> Painted {
    let ctx = ui.ctx();
    let px = (rect.width() * ctx.pixels_per_point())
        .round()
        .clamp(1.0, 256.0) as u32;
    let cached = app.icons.is_cached(src, px);
    if !cached {
        if *budget == 0 {
            return Painted::Later;
        }
        *budget -= 1;
    }
    paint_icon_at(app, ui, rect, src);
    // Text is always drawn; any other source drew a texture, or failed (and is remembered).
    let text = match src {
        IconSource::Glyph { .. } => true,
        IconSource::Builtin(name) => builtin_glyph(name).is_some(),
        _ => false,
    };
    if !text && app.icons.get(ctx, src, px).is_none() {
        return Painted::Failed;
    }
    Painted::Yes
}

/// A cell of a grid: a square button named `label`; clicked?
fn cell(ui: &mut egui::Ui, label: &str, hover: &str, selected: bool) -> (Rect, bool) {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(CELL), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
    if response.gained_focus() {
        // The next row too: only visible rows are laid out, so Tab could not go on to it.
        ui.scroll_to_rect(rect.expand(CELL), None);
    }
    let visuals = ui.style().interact_selectable(&response, selected);
    if selected || response.hovered() {
        ui.painter().rect_filled(rect, 3.0, visuals.weak_bg_fill);
    }
    if selected {
        // The fill alone is too faint to see.
        let line = visuals.bg_stroke;
        ui.painter()
            .rect_stroke(rect, 3.0, line, egui::StrokeKind::Inside);
    }
    focus_ring(ui, &response);
    let clicked = response.on_hover_text(hover).clicked();
    (rect, clicked)
}

/// `count` cells in rows of as many as fit, in a scroll area that lays out only visible rows.
fn grid(ui: &mut egui::Ui, id: &str, count: usize, mut each: impl FnMut(&mut egui::Ui, usize)) {
    let columns = ((ui.available_width() - 16.0) / (CELL + ui.spacing().item_spacing.x))
        .floor()
        .max(1.0) as usize;
    let rows = count.div_ceil(columns);
    egui::ScrollArea::vertical()
        .id_salt(id)
        // Room for the line under the grid.
        .max_height((ui.available_height() - 24.0).clamp(CELL, GRID_HEIGHT))
        .auto_shrink([false, true])
        .show_rows(ui, CELL, rows, |ui, range| {
            for row in range {
                ui.horizontal(|ui| {
                    for i in row * columns..((row + 1) * columns).min(count) {
                        each(ui, i);
                    }
                });
            }
        });
}

/// Built-in icons (those with a glyph) and the project's declarations, filtered by name.
fn icons_tab(app: &mut App, ui: &mut egui::Ui, p: &mut ImagePicker, budget: &mut usize) {
    ui.horizontal(|ui| {
        ui.label("Filter");
        ui.name_inputs("icon filter", |ui| {
            let filter = ui.add(egui::TextEdit::singleline(&mut p.filter).desired_width(200.0));
            focus_first(&filter);
        });
    });
    let filter = p.filter.trim().to_lowercase();
    let hit = |text: &str| filter.is_empty() || text.to_lowercase().contains(&filter);
    let mut entries: Vec<(ImageChoice, String)> = p
        .decls
        .iter()
        .filter(|d| hit(&d.names))
        .map(|d| (ImageChoice::Decl(d.name.clone()), format!("@{}", d.names)))
        .collect();
    entries.extend(
        nss_eval::all_ids()
            .filter(|i| i.glyph.is_some() && (hit(&i.name) || hit(&i.title)))
            .map(|i| {
                (
                    ImageChoice::Builtin(i.name.clone()),
                    format!("icon.{} ({})", i.name, i.title),
                )
            }),
    );
    let mut picked = None;
    grid(ui, "image_picker_icons", entries.len(), |ui, i| {
        let (choice, hover) = &entries[i];
        let (label, src) = match choice {
            ImageChoice::Decl(name) => {
                let d = p.decls.iter().find(|d| &d.name == name);
                let src = d.and_then(|d| {
                    app.preview
                        .icon(app.system.as_ref(), &d.file, d.range, Some(&d.name))
                });
                (name.clone(), src)
            }
            ImageChoice::Builtin(name) => (name.clone(), Some(IconSource::Builtin(name.clone()))),
            _ => return,
        };
        let selected = p.icon.as_ref() == Some(choice);
        let (rect, clicked) = cell(ui, &label, hover, selected);
        if clicked {
            picked = Some(choice.clone());
        }
        if let Some(src) = src {
            paint_budgeted(
                app,
                ui,
                Rect::from_center_size(rect.center(), Vec2::splat(ICON)),
                &src,
                budget,
            );
        }
    });
    if let Some(c) = picked {
        p.icon = Some(c);
    }
    let chosen = match &p.icon {
        Some(ImageChoice::Builtin(n) | ImageChoice::Decl(n)) => format!("icon.{n}"),
        _ => "nothing chosen".into(),
    };
    ui.monospace(chosen);
}

/// A font combo, the glyph's code, colour and size, and a grid of the font's glyphs.
fn glyphs_tab(ui: &mut egui::Ui, p: &mut ImagePicker) {
    let index = FontIndex::ready();
    let loaded = shell_glyphs(ui.ctx());
    ui.horizontal(|ui| {
        ui.label("Font");
        // Built once, when the installed fonts are known (the first few until then).
        if p.fonts.is_none() || (index.is_some() && !p.fonts_complete) {
            p.fonts = Some(font_list(&p.default_font, loaded.is_some(), index));
            p.fonts_complete = index.is_some();
        }
        let mut picked = None;
        ui.name_inputs("glyph font", |ui| {
            ComboBox::from_id_salt("image_picker_font")
                .selected_text(&p.font)
                .width(220.0)
                .show_ui(ui, |ui| {
                    for f in p.fonts.iter().flatten() {
                        if ui.selectable_label(f == &p.font, f).clicked() {
                            picked = Some(f.clone());
                        }
                    }
                });
        });
        if let Some(f) = picked {
            p.write_font = !f.eq_ignore_ascii_case(&p.default_font);
            p.font = f;
        }
        ui.checkbox(&mut p.write_font, "write font name");
    });
    ui.horizontal(|ui| {
        ui.label("Code");
        ui.name_inputs("glyph code", |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut p.code)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(70.0),
            )
        });
        let mut on = p.glyph_color.is_some();
        if ui.checkbox(&mut on, "color").changed() {
            p.glyph_color = on.then(|| Colour::from_shown(Color32::WHITE));
        }
        if let Some(c) = &mut p.glyph_color {
            let mut shown = c.shown;
            let r = color_edit_button_srgba(ui, &mut shown, Alpha::OnlyBlend);
            ui.ctx()
                .accesskit_node_builder(r.id, |n| n.set_label("glyph color"));
            if r.changed() {
                *c = Colour::from_shown(shown);
            }
        }
        optional_size(ui, "size", "glyph size", &mut p.glyph_size);
    });
    // The font's glyphs: only installed fonts, and Shell's own glyph font, can be listed.
    let shell = shell_font_for(&p.font, loaded);
    let face = || index.and_then(|i| i.find_face(&p.font, 400, false));
    if shell.is_none() && face().is_none() {
        ui.weak(if index.is_none() {
            "Reading the installed fonts…"
        } else {
            "This font is not installed: type the glyph's code."
        });
        return;
    }
    let family = match &shell {
        Some(g) => usable(ui.ctx(), g.family().clone()),
        None => glyph_font_named(ui.ctx(), index, &p.font),
    };
    if p.codes.as_ref().is_none_or(|(f, _)| f != &p.font) {
        let codes = match &shell {
            Some(g) => g.codes().to_vec(),
            None => face().map_or_else(Vec::new, |(path, face)| glyph_codes(&path, face)),
        };
        p.codes = Some((p.font.clone(), codes));
    }
    let codes: &[char] = p.codes.as_ref().map_or(&[], |(_, c)| c);
    if codes.is_empty() {
        ui.weak("This font has no private-use glyphs.");
        return;
    }
    let current = glyph_of(&p.code);
    let mut picked = None;
    grid(ui, "image_picker_glyphs", codes.len(), |ui, i| {
        let ch = codes[i];
        let code = format!("{:04X}", u32::from(ch));
        let (rect, clicked) = cell(ui, &code, &format!("\\u{code}"), current == Some(ch));
        if clicked {
            picked = Some(code);
        }
        if let Some(f) = &family {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                ch,
                FontId::new(ICON, f.clone()),
                ui.visuals().text_color(),
            );
        }
    });
    if let Some(code) = picked {
        p.code = code;
    }
}

/// Shell's own glyph font, when it is `loaded` and `font` names it: the picker lists its code
/// points.
fn shell_font_for(font: &str, loaded: Option<ShellGlyphs>) -> Option<ShellGlyphs> {
    loaded.filter(|_| font.trim().eq_ignore_ascii_case(SHELL_FONT_FAMILY))
}

/// The fonts the combo lists: the default glyph font, Shell's own glyph font (when `shell` is
/// loaded), Segoe Fluent Icons, Segoe MDL2 Assets, then every installed family, each once
/// (case-insensitively).
fn font_list(default_font: &str, shell: bool, index: Option<&FontIndex>) -> Vec<String> {
    let installed = index.map(FontIndex::families).unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    let shell = shell.then_some(SHELL_FONT_FAMILY);
    [Some(default_font), shell, Some(FLUENT), Some(MDL2)]
        .into_iter()
        .flatten()
        .map(str::to_string)
        .chain(installed)
        .filter(|f| seen.insert(f.to_lowercase()))
        .collect()
}

/// A checkbox "`text`" and, when on, a `DragValue` (named `label value`).
fn optional_size(ui: &mut egui::Ui, text: &str, label: &str, size: &mut Option<f64>) {
    let mut on = size.is_some();
    let r = ui.checkbox(&mut on, text);
    ui.ctx()
        .accesskit_node_builder(r.id, |n| n.set_label(label.to_string()));
    if r.changed() {
        *size = on.then_some(16.0);
    }
    if let Some(n) = size {
        ui.name_inputs(format!("{label} value"), |ui| {
            ui.add(
                DragValue::new(n)
                    .range(1.0..=256.0)
                    // A size written out of range stays as written: only an edit is clamped.
                    .clamp_existing_to_range(false)
                    .speed(0.2)
                    .max_decimals(1),
            )
        });
    }
}

/// A path, "Browse…", the icon index and a preview.
fn file_tab(app: &mut App, ui: &mut egui::Ui, p: &mut ImagePicker) {
    ui.horizontal(|ui| {
        ui.label("Path");
        ui.name_inputs("file path", |ui| {
            ui.add(egui::TextEdit::singleline(&mut p.path).desired_width(360.0))
        });
        if ui.button("Browse…").clicked()
            && let Some(file) = rfd::FileDialog::new()
                .add_filter("Images and icons", &FILE_TYPES)
                .pick_file()
        {
            p.path = file.display().to_string();
        }
    });
    ui.horizontal(|ui| {
        ui.label("Icon index");
        ui.name_inputs("file index", |ui| {
            ui.add(DragValue::new(&mut p.index).speed(0.1))
        });
    });
    let src = IconSource::File {
        path: p.path.trim().to_string(),
        index: p.index,
    };
    if !p.path.trim().is_empty() {
        live_preview(app, ui, p, src);
    }
}

/// The SVG source, its render with the theme's image colours, and why it can't render.
fn svg_tab(app: &mut App, ui: &mut egui::Ui, p: &mut ImagePicker) {
    egui::ScrollArea::vertical()
        .id_salt("image_picker_svg")
        .max_height(GRID_HEIGHT - PREVIEW)
        .show(ui, |ui| {
            ui.name_inputs("svg text", |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut p.svg)
                        .code_editor()
                        .desired_rows(10)
                        .desired_width(f32::INFINITY),
                )
            });
        });
    let svg = match app.preview.theme.as_ref() {
        Some(t) => substitute_svg_colors(&p.svg, t.image_colors),
        None => p.svg.clone(),
    };
    if p.svg_checked.as_ref().is_none_or(|(t, _)| t != &svg) {
        let problem = svg_problem(&svg);
        p.svg_checked = Some((svg.clone(), problem));
    }
    let problem = p.svg_checked.as_ref().and_then(|(_, w)| w.clone());
    match problem {
        Some(why) if !p.svg.trim().is_empty() => {
            ui.label(
                RichText::new(format!("can't render: {why}")).color(ui.visuals().warn_fg_color),
            );
        }
        Some(_) => {}
        None => live_preview(app, ui, p, IconSource::Svg(svg)),
    }
}

/// `src` drawn at [`PREVIEW`] points: rasterised again only when it changed.
fn live_preview(app: &mut App, ui: &mut egui::Ui, p: &mut ImagePicker, src: IconSource) {
    let px = (PREVIEW * ui.ctx().pixels_per_point())
        .round()
        .clamp(1.0, 256.0) as u32;
    let stale = p
        .preview
        .as_ref()
        .is_none_or(|(s, size, _)| s != &src || *size != px);
    if stale {
        let tex = app.icons.rasterise(&src, px).map(|img| {
            ui.ctx()
                .load_texture("image-picker", img, TextureOptions::LINEAR)
        });
        p.preview = Some((src, px, tex));
    }
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(PREVIEW), Sense::hover());
    match p.preview.as_ref().and_then(|(_, _, t)| t.as_ref()) {
        Some(tex) => {
            ui.painter().image(
                tex.id(),
                rect,
                Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        None => {
            ui.weak("can't render this file");
        }
    }
}

/// A colour button, the CSS colour names, an optional size and the swatch.
fn swatch_tab(ui: &mut egui::Ui, p: &mut ImagePicker) {
    ui.horizontal(|ui| {
        ui.label("Color");
        let mut shown = p.swatch.shown;
        let r = color_edit_button_srgba(ui, &mut shown, Alpha::Opaque);
        ui.ctx()
            .accesskit_node_builder(r.id, |n| n.set_label("swatch color"));
        if r.changed() {
            p.swatch = Colour::from_shown(shown.to_opaque());
        }
        let mut picked = None;
        ui.name_inputs("named color", |ui| {
            ComboBox::from_id_salt("image_picker_named")
                .selected_text("named color")
                .show_ui(ui, |ui| {
                    for (name, c) in nss_eval::css_color_names() {
                        if ui.selectable_label(false, *name).clicked() {
                            picked = Some(Color32::from_rgb(c.r, c.g, c.b));
                        }
                    }
                });
        });
        if let Some(c) = picked {
            p.swatch = Colour::from_shown(c);
        }
        optional_size(ui, "size", "swatch size", &mut p.swatch_size);
    });
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(PREVIEW), Sense::hover());
    ui.painter().rect_filled(rect, 2.0, p.swatch.shown);
    ui.monospace(&p.swatch.text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_list_offers_the_shell_font_when_loaded() {
        assert_eq!(font_list(FLUENT, false, None), [FLUENT, MDL2]);
        assert_eq!(
            font_list(FLUENT, true, None),
            [FLUENT, SHELL_FONT_FAMILY, MDL2]
        );
        // As the default it is listed once, first.
        assert_eq!(
            font_list(SHELL_FONT_FAMILY, true, None),
            [SHELL_FONT_FAMILY, FLUENT, MDL2]
        );
    }

    #[test]
    fn shell_font_glyphs_come_from_the_loaded_font() {
        let loaded = ShellGlyphs::for_test("nss-shell:Nilesoft.Shell", &['\u{E0F3}', '\u{E253}']);
        let shell = shell_font_for("nilesoft.shell", Some(loaded.clone())).unwrap();
        assert_eq!(shell.codes(), ['\u{E0F3}', '\u{E253}']);
        assert_eq!(shell_font_for(FLUENT, Some(loaded)), None);
        assert_eq!(shell_font_for(SHELL_FONT_FAMILY, None), None);
    }
}
