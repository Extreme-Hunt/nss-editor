//! The icon picker: a page (see `ui::over`) with the kinds of image (built-in icons and the
//! project's declarations, font glyphs, files, inline SVG, colour swatches), what there is of the
//! chosen kind, and the menu with the chosen one in it. It opens on the current value;
//! [`IconFor`] knows what it is for and writes it.
//!
//! Grids draw only their visible rows and rasterise at most [`NEW_IMAGES_PER_FRAME`] images a
//! frame; the rest show as empty cells and fill in over the next frames.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use eframe::egui::color_picker::Alpha;
use eframe::egui::{
    self, Color32, ComboBox, EventFilter, FontId, Id, Key, Rect, RichText, ScrollArea, Sense,
    Stroke, StrokeKind, UiBuilder, Vec2, WidgetInfo, accesskit::Role, vec2,
};
use nss_eval::Rgba;
use nss_model::Root;
use nss_model::ast::{AstNode, ImageDecl};
use nss_model::edit::{EditError, TextEdit};
use nss_model::image_raw::{ImageChoice, image_choice};
use nss_model::literal::parse_color;
use nss_preview::{IconSource, substitute_svg_colors};
use rowan::TextRange;

use crate::app::App;
use crate::app::busy::Ask;
use crate::fonts::{FontIndex, ShellGlyphs, glyph_codes, shell_glyphs};
use crate::icons::{Look, is_text};
use crate::shell_font::SHELL_FONT_FAMILY;
use crate::ui::direction::{cut, in_box, in_field, shown};
use crate::ui::inspector::{IconFor, InMenu};
use crate::ui::number::NumberField;
use crate::ui::over::{self, Item, Listed, Next, Over};
use crate::ui::preview::{
    Picture, PictureIcon, glyph_font_named, paint_icon_on, recolored, usable,
};
use crate::ui::style::palette;
use crate::ui::{color_button, focus_ring};
use crate::ui::{drop_down, option};

/// The most images a picker grid rasterises in one frame.
pub(crate) const NEW_IMAGES_PER_FRAME: usize = 16;
/// The least width of a grid cell, its height, the room between two and the icon in it.
const CELL: Vec2 = Vec2::new(72.0, 48.0);
const GAP: f32 = 6.0;
const ICON: f32 = 20.0;
/// The live preview of a file or an SVG, in points.
const PREVIEW: f32 = 32.0;
/// The height of the picture of the menu, and of the SVG text.
const PICTURE: f32 = 150.0;
const SVG_HEIGHT: f32 = 260.0;
const FLUENT: &str = "Segoe Fluent Icons";
const MDL2: &str = "Segoe MDL2 Assets";
pub(crate) const FILE_TYPES: [&str; 6] = ["exe", "dll", "ico", "png", "bmp", "svg"];
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Icons,
    Glyphs,
    File,
    Svg,
    Swatch,
}

/// Each with its name and what it is.
const KINDS: [(Kind, &str, &str); 5] = [
    (Kind::Icons, "Icons", "Shell's own icons"),
    (Kind::Glyphs, "Glyphs", "Characters of an icon font"),
    (Kind::File, "File", "A picture, program or library"),
    (Kind::Svg, "SVG", "Drawn with text"),
    (Kind::Swatch, "Swatch", "A plain color"),
];

/// The columns, in a narrow window one at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Kinds,
    Images,
    Use,
}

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

/// The page.
pub(crate) struct IconPage {
    target: IconFor,
    step: Step,
    /// The column that gets the focus once it is drawn.
    focus: Option<Step>,
    kind: Kind,
    // Icons.
    filter: String,
    /// The filter had the focus when last drawn. Esc takes it before it can be asked for.
    in_filter: bool,
    icon: Option<ImageChoice>,
    /// As of the preview's build with that number.
    decls: (u64, Vec<Decl>),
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
    // Swatch.
    swatch: Colour,
    swatch_size: Option<f64>,
    /// What the preview of a file or an SVG shows, and at what size.
    preview: Option<(IconSource, u32)>,
    /// What is written with the choice, and the choice it is of.
    written: Option<(ImageChoice, Result<String, EditError>)>,
    /// The menu with the choice in it.
    picture: Option<Picture>,
}

impl IconPage {
    /// Takes a file that was chosen with "Browse…".
    pub(crate) fn file_chosen(&mut self, file: &Path) {
        self.path = file.display().to_string();
    }

    /// The page for `target`, with its current image chosen.
    pub(crate) fn new(app: &mut App, target: IconFor) -> IconPage {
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
        let current = target.current();
        let mut p = IconPage {
            target,
            step: Step::Kinds,
            focus: Some(Step::Kinds),
            kind: Kind::Icons,
            filter: String::new(),
            in_filter: false,
            icon: None,
            decls: (app.preview.rebuild_count(), declarations(app)),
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
            swatch: Colour::from_shown(Color32::from_rgb(0x80, 0x80, 0x80)),
            swatch_size: None,
            preview: None,
            written: None,
            picture: None,
        };
        match image_choice(&current) {
            None => {}
            Some(c @ (ImageChoice::Builtin(_) | ImageChoice::Decl(_))) => p.icon = Some(c),
            Some(ImageChoice::Glyph {
                ch,
                color,
                size,
                font,
            }) => {
                p.kind = Kind::Glyphs;
                p.code = format!("{:04X}", u32::from(ch));
                p.glyph_color = color.as_deref().and_then(Colour::of);
                p.glyph_size = size;
                if let Some(f) = font {
                    p.font = f;
                    p.write_font = true;
                }
            }
            Some(ImageChoice::File { path, index }) => {
                p.kind = Kind::File;
                p.path = path;
                p.index = index;
            }
            Some(ImageChoice::Svg(svg)) => {
                p.kind = Kind::Svg;
                p.svg = svg;
            }
            Some(ImageChoice::Swatch { color, size }) => {
                p.kind = Kind::Swatch;
                if let Some(c) = Colour::of(&color) {
                    p.swatch = c;
                }
                p.swatch_size = size;
            }
        }
        // Typing finds an icon at once.
        if p.kind == Kind::Icons {
            p.focus = Some(Step::Images);
        }
        p
    }

    pub(crate) fn name(&self) -> &str {
        self.target.name()
    }

    pub(crate) fn file(&self) -> &Path {
        self.target.file()
    }

    /// See `Over::follow`.
    pub(crate) fn follow(&mut self, root: &Root, edits: &[TextEdit]) -> bool {
        self.written = None;
        self.target.follow(root, edits)
    }

    /// Esc in the filter: it empties the field first.
    pub(crate) fn empty_filter(&mut self) -> bool {
        let empties = self.in_filter && !self.filter.is_empty();
        if empties {
            self.filter.clear();
            self.focus = Some(Step::Images);
        }
        empties
    }

    pub(crate) fn back(mut self: Box<Self>, narrow: bool) -> Next {
        match self.step {
            Step::Images if narrow => self.go_to(Step::Kinds),
            Step::Use if narrow => self.go_to(Step::Images),
            _ => return self.target.cancel(),
        }
        Next::Open(Over::Icon(self))
    }

    pub(crate) fn forget(&self, app: &mut App) {
        self.target.forget(app);
    }

    fn go_to(&mut self, step: Step) {
        self.step = step;
        self.focus = Some(step);
    }

    /// What is written for the chosen kind; `None` while nothing valid is chosen.
    fn choice(&self) -> Option<ImageChoice> {
        match self.kind {
            Kind::Icons => self.icon.clone(),
            Kind::Glyphs => Some(ImageChoice::Glyph {
                ch: glyph_of(&self.code)?,
                color: self.glyph_color.as_ref().map(|c| c.text.clone()),
                size: self.glyph_size,
                font: self.write_font.then(|| self.font.clone()),
            }),
            Kind::File => {
                let path = self.path.trim();
                (!path.is_empty()).then(|| ImageChoice::File {
                    path: path.to_string(),
                    index: self.index,
                })
            }
            Kind::Svg => (!self.svg.trim().is_empty()).then(|| ImageChoice::Svg(self.svg.clone())),
            Kind::Swatch => Some(ImageChoice::Swatch {
                color: self.swatch.text.clone(),
                size: self.swatch_size,
            }),
        }
    }

    /// What `choice` draws.
    fn source(&self, app: &mut App, choice: &ImageChoice) -> Option<IconSource> {
        Some(match choice {
            ImageChoice::Builtin(name) => IconSource::Builtin(name.clone()),
            ImageChoice::Decl(name) => {
                let d = self.decls.1.iter().find(|d| &d.name == name)?;
                let system = app.system.as_ref();
                return app.preview.icon(system, &d.file, d.range, Some(&d.name));
            }
            ImageChoice::Glyph { ch, size, font, .. } => IconSource::Glyph {
                ch: *ch,
                color: self.glyph_color.as_ref().map(|c| rgba(c.shown)),
                size: size.map(|s| s as f32),
                font: font.clone(),
            },
            ImageChoice::File { path, index } => IconSource::File {
                path: path.clone(),
                index: *index,
            },
            ImageChoice::Svg(svg) => IconSource::Svg(themed_svg(app, svg).into()),
            ImageChoice::Swatch { .. } => IconSource::Swatch(rgba(self.swatch.shown)),
        })
    }

    pub(crate) fn show(mut self: Box<Self>, app: &mut App, ui: &mut egui::Ui) -> Next {
        let build = app.preview.rebuild_count();
        if self.decls.0 != build {
            self.decls = (build, declarations(app));
        }
        let width = ui.available_width();
        let first = (width * 0.242).clamp(236.0, 310.0);
        let last = (width * 0.356).clamp(300.0, 456.0);
        let mut budget = NEW_IMAGES_PER_FRAME;
        let mut end = None;
        let step = self.step as usize;
        let widths = [first, width - first - last];
        over::columns(ui, &widths, step, |ui, column| match column {
            0 => self.kinds_column(ui),
            1 => {
                if self.images_column(app, ui, &mut budget) {
                    end = Some(End::Use);
                }
            }
            _ => end = end.take().or(self.use_column(app, ui)),
        });
        if budget == 0 {
            // Images are still waiting for their turn.
            ui.ctx().request_repaint();
        }
        match end {
            None => Next::Stay(Over::Icon(self)),
            Some(End::Cancel) => self.target.cancel(),
            Some(End::Use) => match self.choice() {
                Some(choice) if self.why_not(app, ui).is_none() => {
                    self.target.write(app, ui, &choice)
                }
                _ => Next::Stay(Over::Icon(self)),
            },
        }
    }

    fn kinds_column(&mut self, ui: &mut egui::Ui) {
        ui.add_space(10.0);
        let items = KINDS.map(|(_, title, about)| Item {
            title,
            name: title.to_string(),
            description: about.to_string(),
            about: Some(about),
            ..Item::default()
        });
        let chosen = KINDS.iter().position(|(k, ..)| *k == self.kind);
        let narrow = over::is_narrow(ui.ctx());
        // The page opens on the filter where there is one, but a narrow window has only this.
        let focus = self
            .focus
            .take_if(|f| *f == Step::Kinds || (narrow && self.step == Step::Kinds));
        let did = over::list(ui, "Kinds of icons", &items, chosen, focus.is_some());
        if let Some(i) = did.chosen {
            self.kind = KINDS[i].0;
        }
        if did.enter || (did.click && narrow) {
            self.go_to(Step::Images);
        }
    }

    /// What there is of the chosen kind; whether Enter or a double click is to use the choice.
    fn images_column(&mut self, app: &mut App, ui: &mut egui::Ui, budget: &mut usize) -> bool {
        let title = KINDS.iter().find(|(k, ..)| *k == self.kind);
        let heading = ui.available_rect_before_wrap();
        over::column_heading(ui, title.map_or("", |(_, title, _)| title));
        let narrow = over::is_narrow(ui.ctx());
        let place = ui.available_rect_before_wrap();
        let heading = heading.with_max_y(place.top());
        // In the lowest window the way on is beside the heading.
        let below = narrow && place.height() >= 200.0;
        let place = Rect::from_min_max(
            place.min + vec2(18.0, 0.0),
            place.max - vec2(12.0, if below { 52.0 } else { 8.0 }),
        );
        let mut content =
            ui.new_child(UiBuilder::new().id_salt(title.map(|t| t.1)).max_rect(place));
        content.shrink_clip_rect(place.expand(4.0));
        content.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let focus = self.focus.take_if(|f| *f == Step::Images).is_some();
        self.in_filter = false;
        let did = match self.kind {
            Kind::Icons => icons(app, &mut content, self, focus, budget),
            Kind::Glyphs => glyphs(&mut content, self, focus),
            Kind::File => {
                ScrollArea::vertical()
                    .id_salt("image_picker_file")
                    .show(&mut content, |ui| file(app, ui, self, focus))
                    .inner
            }
            Kind::Svg => svg(app, &mut content, self, focus),
            Kind::Swatch => swatch(&mut content, self, focus),
        };
        if !narrow {
            return did.enter;
        }
        let (bar, layout) = match below {
            true => (
                Rect::from_min_max(place.left_bottom(), ui.max_rect().max),
                egui::Layout::left_to_right(egui::Align::Center),
            ),
            false => (
                heading.shrink2(vec2(12.0, 0.0)),
                egui::Layout::right_to_left(egui::Align::Center),
            ),
        };
        let next = ui
            .new_child(UiBuilder::new().max_rect(bar).layout(layout))
            .button("Next");
        if next.clicked() || did.enter {
            self.go_to(Step::Use);
        }
        false
    }

    /// The menu with the choice in it, its name and options, what is written and the buttons.
    fn use_column(&mut self, app: &mut App, ui: &mut egui::Ui) -> Option<End> {
        let choice = self.choice();
        self.menu_picture(app, ui, choice.as_ref());
        let place = ui.available_rect_before_wrap().shrink2(vec2(20.0, 16.0));
        let mut ui = ui.new_child(UiBuilder::new().max_rect(place));
        over::above_buttons(&mut ui, "image_picker_use", |ui| {
            // The scroll bar has room of its own.
            ui.set_max_width(ui.available_width() - 8.0);
            self.chosen(app, ui, choice);
        });
        let why = self.why_not(app, &ui).map(|(why, _)| why);
        let [done, cancel] = over::both_end_buttons(&mut ui, "Use this icon", why.as_deref());
        if self.focus.take_if(|f| *f == Step::Use).is_some() {
            let first = if why.is_none() { &done } else { &cancel };
            first.request_focus();
        }
        match () {
            () if done.clicked() => Some(End::Use),
            () if cancel.clicked() => Some(End::Cancel),
            () => None,
        }
    }

    fn menu_picture(&mut self, app: &mut App, ui: &mut egui::Ui, choice: Option<&ImageChoice>) {
        let entry = match self.target.in_menu(app) {
            InMenu::No => return,
            InMenu::Pending => None,
            InMenu::At(entry) => Some(entry),
        };
        // In a low window it makes room for the rest, and in a very low one it goes.
        let height = (ui.available_height() - 190.0).min(PICTURE);
        if height < PICTURE / 3.0 {
            return;
        }
        let muted = palette(ui.visuals()).muted;
        let muted = |text: &str| RichText::new(text).color(muted);
        let Some(entry) = entry else {
            let (_, rect) = ui.allocate_space(vec2(ui.available_width(), height));
            ui.put(rect, egui::Label::new(muted("…")));
            return;
        };
        let icon = choice.and_then(|c| self.source(app, c));
        let icon = PictureIcon::Other(icon);
        Picture::update(&mut self.picture, app, ui.ctx(), &entry, icon);
        let picture = self.picture.as_ref();
        if let Some(picture) = picture.filter(|p| p.has_entry()) {
            let (_, rect) = ui.allocate_space(vec2(ui.available_width(), height));
            picture.paint(app, ui, rect);
        } else {
            let place = ui.available_rect_before_wrap().shrink2(vec2(20.0, 16.0));
            let text = muted("There is no picture of the menu: the entry isn't in it now.");
            let shown = ui
                .new_child(UiBuilder::new().max_rect(place))
                .add(egui::Label::new(text).wrap());
            ui.add_space(shown.rect.height() + 16.0);
        }
    }

    /// The choice's name, its options and what is written, or why it can't be.
    fn chosen(&mut self, app: &mut App, ui: &mut egui::Ui, choice: Option<ImageChoice>) {
        let title = match &choice {
            Some(ImageChoice::Builtin(n) | ImageChoice::Decl(n)) => format!("icon.{n}"),
            Some(ImageChoice::Glyph { ch, .. }) => format!("Glyph {:04X}", u32::from(*ch)),
            Some(ImageChoice::File { path, .. }) => {
                let name = path.rsplit(['\\', '/']).next();
                name.unwrap_or(path).to_string()
            }
            Some(ImageChoice::Svg(_)) => "SVG".into(),
            Some(ImageChoice::Swatch { color, .. }) => color.clone(),
            None => "Nothing chosen".into(),
        };
        cut(ui, RichText::new(title).heading());
        ui.add_space(12.0);
        self.options(ui);
        // The options may just have changed it.
        match (self.why_not(app, ui), &self.written) {
            (Some((why, color)), _) => {
                ui.label(shown(ui, RichText::new(why).color(color)));
            }
            (None, Some((_, Ok(text)))) => over::source_text(ui, text),
            _ => {}
        }
    }

    /// Why the choice can't be used, and the color to say it in. The buttons, Enter and a double
    /// click all go by it.
    fn why_not(&mut self, app: &mut App, ui: &egui::Ui) -> Option<(String, Color32)> {
        let look = palette(ui.visuals());
        let choice = self.choice();
        if let Some(c) = &choice
            && self.written.as_ref().is_none_or(|(of, _)| of != c)
        {
            self.written = Some((c.clone(), self.target.written(app, c)));
        }
        let written = self.written.as_ref().filter(|_| choice.is_some());
        match (self.target.refusal(app), written) {
            (Some(why), _) => Some((why, look.danger)),
            (None, None) => Some((self.missing().to_string(), look.muted)),
            (None, Some((_, Err(e)))) => Some((format!("Not valid yet: {e}"), look.danger)),
            (None, Some((_, Ok(_)))) => None,
        }
    }

    /// The colour and size of the choice, where its kind has them.
    fn options(&mut self, ui: &mut egui::Ui) {
        if !matches!(self.kind, Kind::Glyphs | Kind::Swatch) {
            return;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if self.kind == Kind::Swatch {
                optional_size(ui, "swatch size", &mut self.swatch_size);
                return;
            }
            let mut on = self.glyph_color.is_some();
            let r = ui.checkbox(&mut on, "Color");
            ui.ctx()
                .accesskit_node_builder(r.id, |n| n.set_label("color"));
            if r.changed() {
                self.glyph_color = on.then(|| Colour::from_shown(Color32::WHITE));
            }
            if let Some(c) = &mut self.glyph_color {
                let mut shown = c.shown;
                let r = color_button(ui, &mut shown, Alpha::OnlyBlend);
                ui.ctx()
                    .accesskit_node_builder(r.id, |n| n.set_label("glyph color"));
                if r.changed() {
                    *c = Colour::from_shown(shown);
                }
            }
            optional_size(ui, "glyph size", &mut self.glyph_size);
        });
        ui.add_space(4.0);
    }

    /// Why there is no choice.
    fn missing(&self) -> &'static str {
        match self.kind {
            Kind::Icons => "Choose an icon.",
            Kind::Glyphs => "Choose a glyph, or type its code.",
            Kind::File => "Choose a file, or type its path.",
            Kind::Svg => "Type or paste the SVG.",
            Kind::Swatch => "Choose a color.",
        }
    }
}

/// What the buttons ask for.
enum End {
    Use,
    Cancel,
}

fn rgba(c: Color32) -> Rgba {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    Rgba { r, g, b, a }
}

/// `svg` with the theme's image colours in it.
fn themed_svg(app: &App, svg: &str) -> String {
    match app.preview.theme.as_ref() {
        Some(t) => substitute_svg_colors(svg, t.image_colors),
        None => svg.to_string(),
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

/// What [`paint_budgeted`] did.
pub(crate) enum Painted {
    /// Drawn (or drawn as text).
    Yes,
    /// It is not there yet: being drawn, or for a later frame, whose budget it takes.
    Later,
    /// It cannot be drawn (a malformed SVG, an unreadable file); the failure is cached.
    Failed,
}

/// Paints `src` into `rect` when that rasterises no more than `budget` new images this frame
/// (each new one costs one); cached images and glyphs are free. It is legible on `back`, with
/// `text` as the colour of what has none. Every grid of images goes through this, so none can
/// stall a frame.
pub(crate) fn paint_budgeted(
    app: &mut App,
    ui: &egui::Ui,
    rect: Rect,
    src: &IconSource,
    [back, text]: [Color32; 2],
    budget: &mut usize,
) -> Painted {
    let ctx = ui.ctx();
    let px = (rect.width() * ctx.pixels_per_point())
        .round()
        .clamp(1.0, 256.0) as u32;
    let Some((src, colors)) = recolored(app, src, [back, text], palette(ui.visuals())) else {
        return Painted::Later;
    };
    if !app.icons.is_cached_in(&src, px, Some(colors)) {
        if *budget == 0 {
            return Painted::Later;
        }
        *budget -= 1;
    }
    paint_icon_on(app, ui, rect, &src, back, text);
    if is_text(&src) {
        return Painted::Yes;
    }
    match app.icons.look_in(ctx, &src, px, Some(colors)) {
        Look::Ready(_) => Painted::Yes,
        Look::Drawing => Painted::Later,
        Look::Failed(_) => Painted::Failed,
    }
}

/// `count` cells to choose one from, in rows of as many as fit; only the visible rows are drawn,
/// and the cell that Tab gets to. The arrows, Home and End go through them and choose, Enter or a
/// double click also uses it. `describe`: a cell's name and tooltip; `paint` draws the icon in it.
fn grid(
    ui: &mut egui::Ui,
    kind: Kind,
    count: usize,
    chosen: Option<usize>,
    describe: impl Fn(usize) -> (String, String),
    mut paint: impl FnMut(&mut egui::Ui, usize, Rect, [Color32; 2]),
) -> Listed {
    let mut out = Listed::default();
    let builder = UiBuilder::new().accessibility_label("Icons to choose from");
    ui.scope_builder(builder, |ui| {
        ScrollArea::vertical()
            .id_salt(("image_picker_grid", kind as u8))
            .auto_shrink(false)
            .show_viewport(ui, |ui, seen| {
                // Room for the focus ring, and for the scroll bar.
                let width = ui.available_width() - 12.0;
                let columns = ((width + GAP) / (CELL.x + GAP)).floor().max(1.0) as usize;
                let cell = vec2((width + GAP) / columns as f32 - GAP, CELL.y);
                let rows = count.div_ceil(columns);
                let origin = ui.max_rect().min + Vec2::splat(2.0);
                let pitch = cell + Vec2::splat(GAP);
                ui.set_height(rows as f32 * pitch.y + 4.0);
                let place = |i: usize| {
                    let at = vec2((i % columns) as f32, (i / columns) as f32);
                    Rect::from_min_size(origin + at * pitch, cell)
                };
                let id = |i: usize| Id::unique(("image_picker_cell", kind as u8, i));
                let stop = chosen.unwrap_or(0);
                let first = (seen.top() / pitch.y).floor().max(0.0) as usize;
                let end = (seen.bottom() / pitch.y).ceil().max(0.0) as usize;
                let mut drawn: BTreeSet<usize> =
                    (first * columns..(end * columns).min(count)).collect();
                if count > 0 {
                    drawn.insert(stop);
                }
                for i in drawn {
                    let rect = place(i);
                    let (name, tip) = describe(i);
                    let selected = chosen == Some(i);
                    let mut sense = Sense::CLICK;
                    if i == stop || ui.memory(|m| m.has_focus(id(i))) {
                        sense |= Sense::FOCUSABLE;
                    }
                    let r = ui.interact(rect, id(i), sense);
                    r.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, &name));
                    let colors = paint_cell(ui, rect, &r, selected);
                    if ui.is_rect_visible(rect) {
                        paint(ui, i, rect, colors);
                    }
                    if r.has_focus() {
                        match cell_keys(ui, r.id, i, count, columns) {
                            Some(None) => (out.chosen, out.enter) = (Some(i), true),
                            Some(Some(to)) => {
                                out.chosen = Some(to);
                                ui.memory_mut(|m| m.request_focus(id(to)));
                                ui.scroll_to_rect(place(to), None);
                            }
                            None => {}
                        }
                    }
                    if r.clicked() {
                        r.request_focus();
                        out.chosen = Some(i);
                    }
                    out.enter |= r.double_clicked();
                    r.on_hover_text(shown(ui, tip));
                }
            });
    });
    out
}

/// The keys of the focused cell `i`: the cell to go to, or `Some(None)` for Enter.
fn cell_keys(
    ui: &egui::Ui,
    id: Id,
    i: usize,
    count: usize,
    columns: usize,
) -> Option<Option<usize>> {
    let ours = EventFilter {
        vertical_arrows: true,
        horizontal_arrows: true,
        ..EventFilter::default()
    };
    let keys = [
        Key::Enter,
        Key::ArrowLeft,
        Key::ArrowRight,
        Key::ArrowUp,
        Key::ArrowDown,
        Key::Home,
        Key::End,
    ];
    let last = count - 1;
    Some(match over::take_key(ui, id, ours, &keys)? {
        Key::Enter => None,
        Key::ArrowLeft => Some(i.saturating_sub(1)),
        Key::ArrowRight => Some((i + 1).min(last)),
        // In its column, as long as there is a cell.
        Key::ArrowUp => Some(i.checked_sub(columns).unwrap_or(i)),
        Key::ArrowDown => Some(Some(i + columns).filter(|to| *to <= last).unwrap_or(i)),
        Key::Home => Some(0),
        _ => Some(last),
    })
}

/// The cell's own look; the colours of what is behind the icon and of text on it.
fn paint_cell(ui: &egui::Ui, rect: Rect, r: &egui::Response, selected: bool) -> [Color32; 2] {
    let look = palette(ui.visuals());
    let back = match () {
        () if selected => look.soft_accent,
        () if r.hovered() => look.hover,
        () => look.background,
    };
    // The fill alone is too faint to see.
    let line = if selected {
        look.accent
    } else {
        look.control_line
    };
    let painter = ui.painter();
    painter.rect(rect, 4.0, back, Stroke::new(1.0, line), StrokeKind::Inside);
    focus_ring(ui, r);
    [back, look.text]
}

/// Built-in icons (those with a glyph) and the project's declarations, filtered by name.
fn icons(
    app: &mut App,
    ui: &mut egui::Ui,
    p: &mut IconPage,
    focus: bool,
    budget: &mut usize,
) -> Listed {
    let mut field = |ui: &mut egui::Ui| {
        ui.name_inputs("icon filter", |ui| {
            let filter = egui::TextEdit::singleline(&mut p.filter).desired_width(f32::INFINITY);
            let filter = ui.add(filter);
            if focus {
                filter.request_focus();
            }
            p.in_filter = filter.has_focus();
        });
    };
    if is_low(ui) {
        ui.horizontal(|ui| {
            ui.label("Find");
            field(ui);
        });
    } else {
        over::field_label(ui, "Find");
        field(ui);
    }
    let filter = p.filter.trim().to_lowercase();
    let hit = |text: &str| filter.is_empty() || text.to_lowercase().contains(&filter);
    let decls = p.decls.1.iter().filter(|d| hit(&d.names)).map(|d| {
        let choice = ImageChoice::Decl(d.name.clone());
        (choice, d.name.clone(), format!("@{}", d.names))
    });
    let builtins = nss_eval::all_ids()
        .filter(|i| i.glyph.is_some() && (hit(&i.name) || hit(&i.title)))
        .map(|i| {
            let choice = ImageChoice::Builtin(i.name.clone());
            let tip = format!("icon.{} ({})", i.name, i.title);
            (choice, i.name.clone(), tip)
        });
    let entries: Vec<(ImageChoice, String, String)> = decls.chain(builtins).collect();
    if entries.is_empty() {
        ui.weak("Nothing found.");
        return Listed::default();
    }
    let chosen = entries
        .iter()
        .position(|(c, ..)| p.icon.as_ref() == Some(c));
    let describe = |i: usize| (entries[i].1.clone(), entries[i].2.clone());
    let did = grid(
        ui,
        Kind::Icons,
        entries.len(),
        chosen,
        describe,
        |ui, i, rect, colors| {
            if let Some(src) = p.source(app, &entries[i].0) {
                let at = Rect::from_center_size(rect.center(), Vec2::splat(ICON));
                paint_budgeted(app, ui, at, &src, colors, budget);
            }
        },
    );
    if let Some(i) = did.chosen {
        p.icon = Some(entries[i].0.clone());
    }
    did
}

/// Whether a column is so low that its fields have to be beside their labels for two rows of a
/// grid to be in sight.
fn is_low(ui: &egui::Ui) -> bool {
    ui.max_rect().height() < 230.0
}

/// Two fields beside each other, each below its label.
fn fields(ui: &mut egui::Ui, labels: [&str; 2], mut field: impl FnMut(&mut egui::Ui, usize)) {
    ui.columns(2, |columns| {
        for (i, ui) in columns.iter_mut().enumerate() {
            ui.spacing_mut().item_spacing.y = 0.0;
            over::field_label(ui, labels[i]);
            field(ui, i);
        }
    });
}

/// A font combo, the glyph's code, and a grid of the font's glyphs.
fn glyphs(ui: &mut egui::Ui, p: &mut IconPage, focus: bool) -> Listed {
    let index = FontIndex::ready();
    let loaded = shell_glyphs(ui.ctx());
    // Built once, when the installed fonts are known (the first few until then).
    if p.fonts.is_none() || (index.is_some() && !p.fonts_complete) {
        p.fonts = Some(font_list(&p.default_font, loaded.is_some(), index));
        p.fonts_complete = index.is_some();
    }
    let mut picked = None;
    let mut field = |ui: &mut egui::Ui, i: usize| {
        if i == 0 {
            ui.name_inputs("glyph font", |ui| {
                let width = ui.available_width();
                let combo = ComboBox::from_id_salt("image_picker_font")
                    .selected_text(in_box(ui, &p.font, width))
                    .truncate()
                    .width(width);
                drop_down(ui, combo, |ui| {
                    for f in p.fonts.iter().flatten() {
                        if option(ui, f == &p.font, f).clicked() {
                            picked = Some(f.clone());
                        }
                    }
                });
            });
        } else {
            ui.name_inputs("glyph code", |ui| {
                let code = egui::TextEdit::singleline(&mut p.code)
                    .font(egui::TextStyle::Monospace)
                    .align(egui::Align2::LEFT_CENTER)
                    .desired_width(f32::INFINITY);
                let code = ui.add(code);
                if focus {
                    code.request_focus();
                }
            });
        }
    };
    let write_font = |ui: &mut egui::Ui, on: &mut bool| {
        let write = ui.checkbox(on, "Write the font's name");
        ui.ctx()
            .accesskit_node_builder(write.id, |n| n.set_label("write font name"));
    };
    if is_low(ui) {
        ui.horizontal_wrapped(|ui| {
            for (i, (label, width)) in [("Font", 170.0), ("Code", 72.0)].into_iter().enumerate() {
                ui.label(label);
                let size = vec2(width, ui.spacing().interact_size.y);
                ui.allocate_ui(size, |ui| field(ui, i));
            }
            write_font(ui, &mut p.write_font);
        });
    } else {
        fields(ui, ["Font", "Code"], field);
        write_font(ui, &mut p.write_font);
    }
    if let Some(f) = picked {
        p.write_font = !f.eq_ignore_ascii_case(&p.default_font);
        p.font = f;
    }
    // The font's glyphs: only installed fonts, and Shell's own glyph font, can be listed.
    let shell = shell_font_for(&p.font, loaded);
    let face = || index.and_then(|i| i.find_face(&p.font, 400, false));
    if shell.is_none() && face().is_none() {
        ui.weak(if index.is_none() {
            "Reading the installed fonts…"
        } else {
            "This font is not installed: type the glyph's code."
        });
        return Listed::default();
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
        return Listed::default();
    }
    let current = glyph_of(&p.code);
    let chosen = codes.iter().position(|c| Some(*c) == current);
    let code = |i: usize| format!("{:04X}", u32::from(codes[i]));
    let describe = |i: usize| (code(i), format!("\\u{}", code(i)));
    let did = grid(
        ui,
        Kind::Glyphs,
        codes.len(),
        chosen,
        describe,
        |ui, i, rect, [_, text]| {
            if let Some(f) = &family {
                let font = FontId::new(ICON, f.clone());
                let middle = egui::Align2::CENTER_CENTER;
                ui.painter()
                    .text(rect.center(), middle, codes[i], font, text);
            }
        },
    );
    if let Some(i) = did.chosen {
        p.code = code(i);
    }
    did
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

/// A checkbox "Size" (named `label`) and, when on, a number (named `label value`).
fn optional_size(ui: &mut egui::Ui, label: &str, size: &mut Option<f64>) {
    let mut on = size.is_some();
    let r = ui.checkbox(&mut on, "Size");
    ui.ctx()
        .accesskit_node_builder(r.id, |n| n.set_label(label.to_string()));
    if r.changed() {
        *size = on.then_some(16.0);
    }
    if let Some(n) = size {
        ui.name_inputs(format!("{label} value"), |ui| {
            let field = NumberField::new(n, 0.2).decimals(1).range(1.0..=256.0);
            // A size written out of range stays as written: only an edit is clamped.
            ui.add(field.with(|f| f.clamp_existing_to_range(false)))
        });
    }
}

/// A path, "Browse…", the icon index and a preview. Enter in the path uses it.
fn file(app: &mut App, ui: &mut egui::Ui, p: &mut IconPage, focus: bool) -> Listed {
    let mut did = Listed::default();
    over::field_label(ui, "Path");
    ui.horizontal(|ui| {
        let browse = 96.0;
        ui.name_inputs("file path", |ui| {
            let width = ui.available_width() - browse;
            let mut layouter = in_field(egui::FontSelection::Default);
            let path = egui::TextEdit::singleline(&mut p.path).layouter(&mut layouter);
            let path = ui.add(path.desired_width(width));
            if focus {
                path.request_focus();
            }
            did.enter = path.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        });
        if ui.button("Browse…").clicked() {
            app.ask(Ask::Icon);
        }
    });
    over::field_label(ui, "Icon index");
    ui.name_inputs("file index", |ui| {
        ui.add(NumberField::new(&mut p.index, 0.1))
    });
    let src = IconSource::File {
        path: p.path.trim().to_string(),
        index: p.index,
    };
    if !p.path.trim().is_empty() && live_preview(app, ui, p, src).is_some() {
        ui.weak("This file can't be drawn");
    }
    did
}

/// The SVG source, its render with the theme's image colours, and why it can't render.
fn svg(app: &mut App, ui: &mut egui::Ui, p: &mut IconPage, focus: bool) -> Listed {
    over::field_label(ui, "Text");
    let room = ui.available_height() - PREVIEW - 16.0;
    ScrollArea::vertical()
        .id_salt("image_picker_svg")
        .max_height(room.clamp(60.0, SVG_HEIGHT))
        .show(ui, |ui| {
            ui.name_inputs("svg text", |ui| {
                let text = egui::TextEdit::multiline(&mut p.svg)
                    // `code_editor` would keep Tab in it.
                    .font(egui::TextStyle::Monospace)
                    .desired_rows(10)
                    .desired_width(f32::INFINITY);
                let text = ui.add(text);
                if focus {
                    text.request_focus();
                }
            });
        });
    let svg = themed_svg(app, &p.svg);
    if !p.svg.trim().is_empty()
        && let Some(why) = live_preview(app, ui, p, IconSource::Svg(svg.into()))
    {
        let why = RichText::new(format!("Can't be drawn: {why}"));
        ui.label(shown(ui, why.color(ui.visuals().warn_fg_color)));
    }
    Listed::default()
}

/// `src` at [`PREVIEW`] points, or why it can't be drawn.
fn live_preview(
    app: &mut App,
    ui: &mut egui::Ui,
    p: &mut IconPage,
    src: IconSource,
) -> Option<String> {
    let px = (PREVIEW * ui.ctx().pixels_per_point())
        .round()
        .clamp(1.0, 256.0) as u32;
    let now = Some((src, px));
    if p.preview != now {
        // Else every key pressed leaves a picture behind.
        if let Some((old, px)) = std::mem::replace(&mut p.preview, now) {
            app.icons.forget(&old, px);
        }
    }
    let (src, px) = p.preview.as_ref()?;
    match app.icons.look(ui.ctx(), src, *px) {
        Look::Failed(why) => return Some(why),
        look => {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(PREVIEW), Sense::hover());
            if let Look::Ready(tex) = look {
                let whole = Rect::from_min_max(egui::Pos2::ZERO, egui::Pos2::new(1.0, 1.0));
                ui.painter().image(tex.id(), rect, whole, Color32::WHITE);
            }
        }
    }
    None
}

/// A colour button, which shows the swatch, and the CSS colour names.
fn swatch(ui: &mut egui::Ui, p: &mut IconPage, focus: bool) -> Listed {
    let mut chosen = None;
    fields(ui, ["Color", "By name"], |ui, i| {
        if i == 0 {
            let mut shown = p.swatch.shown;
            let r = color_button(ui, &mut shown, Alpha::Opaque);
            ui.ctx()
                .accesskit_node_builder(r.id, |n| n.set_label("swatch color"));
            if focus {
                r.request_focus();
            }
            if r.changed() {
                chosen = Some(shown.to_opaque());
            }
            return;
        }
        ui.name_inputs("named color", |ui| {
            let combo = ComboBox::from_id_salt("image_picker_named")
                .selected_text("Choose…")
                .width(ui.available_width());
            drop_down(ui, combo, |ui| {
                for (name, c) in nss_eval::css_color_names() {
                    if ui.selectable_label(false, *name).clicked() {
                        chosen = Some(Color32::from_rgb(c.r, c.g, c.b));
                    }
                }
            });
        });
    });
    if let Some(c) = chosen {
        p.swatch = Colour::from_shown(c);
    }
    Listed::default()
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
