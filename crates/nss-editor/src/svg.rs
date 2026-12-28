//! Draws the SVG icons of a config. The text comes from whoever wrote the project, and a few lines
//! of it can describe a picture that no machine can draw, so what it asks for is added up before
//! usvg expands it, and again before resvg draws it. Needs a stack of [`STACK`].

use std::collections::HashMap;

use eframe::egui::ColorImage;
use resvg::tiny_skia::{self, Transform};
use resvg::usvg::roxmltree::{self, Document, Node};
use resvg::usvg::{self, filter};

/// The longest text read.
pub const MAX_TEXT: usize = 2 << 20;
/// The most elements and pieces of text in it.
const MAX_NODES: u32 = 20_000;
/// The stack of the thread that draws. The parser calls itself for each level of nesting and only
/// knows a limit for the nodes, which can all be nested: it takes less than 8 KB for each in a debug
/// build. What comes after it is held to [`MAX_DEPTH`]. Only what is used takes memory.
pub const STACK: usize = 256 << 20;
/// How deep elements may be nested, also through what they refer to.
const MAX_DEPTH: u32 = 64;
/// The most elements drawn, counted each time something refers to them.
const MAX_ELEMENTS: u64 = 20_000;
/// The most attribute text of those elements (paths, mostly), in bytes.
const MAX_ATTRIBUTES: u64 = 8 << 20;
/// The most text that entities may turn into, in bytes.
const MAX_ENTITY_TEXT: usize = 64 << 20;
/// The most rules of a style sheet that refer to an element.
const MAX_STYLE_LINKS: usize = 1_000;
/// The largest canvas for a part of the picture, in pixels.
const MAX_CANVAS: f64 = 2048.0 * 2048.0;
/// The most work of all canvases, filters and dashes, in pixels touched.
const MAX_WORK: f64 = (1u64 << 28) as f64;

const TOO_COMPLEX: &str = "too complex";

/// The picture at `size` x `size` pixels, or in a few words why it can't be drawn.
pub fn draw(text: &str, size: u32) -> Result<ColorImage, String> {
    if text.len() > MAX_TEXT {
        return Err("too large".into());
    }
    let text = with_namespace(text).ok_or("no <svg> element")?;
    if grows(&text) {
        return Err(TOO_COMPLEX.into());
    }
    let options = roxmltree::ParsingOptions {
        // Drawing programs write a DOCTYPE.
        allow_dtd: true,
        nodes_limit: MAX_NODES,
    };
    let doc = Document::parse_with_options(&text, options)
        .map_err(|e| usvg::Error::from(e).to_string())?;
    let expanded = Expansion::of(&doc)?;
    if expanded.elements > MAX_ELEMENTS || expanded.attributes > MAX_ATTRIBUTES {
        return Err(TOO_COMPLEX.into());
    }
    let tree =
        usvg::Tree::from_xmltree(&doc, &options_without_files()).map_err(|e| e.to_string())?;
    let (w, h) = (tree.size().width(), tree.size().height());
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return Err("it has no size".into());
    }
    let scale = size as f32 / w.max(h);
    let transform = Transform::from_scale(scale, scale).post_translate(
        (size as f32 - w * scale) / 2.0,
        (size as f32 - h * scale) / 2.0,
    );
    let mut work = Work {
        // What resvg cuts a layer to.
        layer: 25.0 * f64::from(size) * f64::from(size),
        left: MAX_WORK,
    };
    work.children(tree.root(), transform).ok_or(TOO_COMPLEX)?;
    let mut pixmap = tiny_skia::Pixmap::new(size, size).ok_or("it has no size")?;
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Ok(ColorImage::from_rgba_premultiplied(
        [size as usize; 2],
        pixmap.data(),
    ))
}

/// Options that touch neither the disk nor the network: what `<image>` names (file paths, UNC
/// shares, `file:` URLs) resolves to nothing, `resources_dir` is unset and the font database stays
/// empty (it is never loaded). Nor is an image written inside the SVG drawn: resvg is built without
/// decoders, and an SVG in an SVG would be past the limits here.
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

/// Whether reading `text` could fill the memory: each of its entities may be long, and each
/// reference may lead to 255 more (roxmltree's limit).
fn grows(text: &str) -> bool {
    let references = text.bytes().filter(|b| *b == b'&').count();
    text.contains("<!ENTITY")
        && text.len().saturating_mul(references).saturating_mul(256) > MAX_ENTITY_TEXT
}

/// What an element asks for, with its children and all it refers to.
#[derive(Clone, Copy)]
struct Expansion {
    elements: u64,
    /// Bytes of attributes.
    attributes: u64,
    depth: u32,
}

impl Expansion {
    fn of(doc: &Document) -> Result<Expansion, &'static str> {
        let mut ids = HashMap::new();
        for node in doc.descendants() {
            if let Some(id) = node.attribute("id") {
                ids.entry(id).or_insert(node);
            }
        }
        let styles = style_links(doc);
        if styles.len() > MAX_STYLE_LINKS {
            return Err(TOO_COMPLEX);
        }
        let mut expander = Expander {
            ids,
            styles,
            known: HashMap::new(),
        };
        expander.expand(doc.root_element(), 1)
    }

    fn add(&mut self, other: Expansion, times: u64) {
        let add = |to: &mut u64, n: u64| *to = to.saturating_add(n.saturating_mul(times));
        add(&mut self.elements, other.elements);
        add(&mut self.attributes, other.attributes);
        self.depth = self.depth.max(other.depth + 1);
    }
}

struct Expander<'a, 'input> {
    ids: HashMap<&'a str, Node<'a, 'input>>,
    styles: Vec<StyleLink>,
    /// `None` for an element that is being added up: met again, it contains itself.
    known: HashMap<u32, Option<Expansion>>,
}

impl<'a, 'input> Expander<'a, 'input> {
    /// `depth`: how deep `node` is in what is being added up.
    fn expand(&mut self, node: Node<'a, 'input>, depth: u32) -> Result<Expansion, &'static str> {
        const TOO_DEEP: &str = "nested too deeply";
        let id = node.id().get();
        let known = match self.known.get(&id) {
            Some(None) => return Err("a part of it contains itself"),
            Some(Some(known)) => Some(*known),
            None => None,
        };
        if depth + known.map_or(1, |k| k.depth) > MAX_DEPTH {
            return Err(TOO_DEEP);
        }
        if let Some(known) = known {
            return Ok(known);
        }
        self.known.insert(id, None);
        let mut all = Expansion {
            elements: 1,
            attributes: node.attributes().map(|a| a.value().len() as u64).sum(),
            depth: 1,
        };
        for child in node.children().filter(Node::is_element) {
            all.add(self.expand(child, depth + 1)?, 1);
        }
        let own = all;
        for target in self.targets(node) {
            // Those of gradients are only colours, however many shapes name them.
            let times = match target.tag_name().name() {
                "linearGradient" | "radialGradient" => 0,
                // Inherited by all shapes in it: drawn for each, or at each point of their paths.
                "pattern" => own.elements,
                "marker" => own.attributes,
                _ => 1,
            };
            all.add(self.expand(target, depth + 1)?, times);
        }
        self.known.insert(id, Some(all));
        Ok(all)
    }

    /// The elements that `node` refers to, by its attributes or by the style sheets.
    fn targets(&self, node: Node<'a, 'input>) -> Vec<Node<'a, 'input>> {
        let mut out = Vec::new();
        for attribute in node.attributes() {
            let value = attribute.value();
            // `a` only leads somewhere when it is clicked.
            if attribute.name() == "href" && node.tag_name().name() != "a" {
                out.extend(
                    value
                        .trim()
                        .strip_prefix('#')
                        .and_then(|id| self.ids.get(id)),
                );
            }
            out.extend(links(value).filter_map(|id| self.ids.get(id)));
        }
        let styles = self.styles.iter().filter(|s| s.may_match(node));
        out.extend(styles.filter_map(|s| self.ids.get(s.target.as_str())));
        out
    }
}

/// The ids in the `url(#id)` of `value`.
fn links(value: &str) -> impl Iterator<Item = &str> {
    value.split("url(").skip(1).filter_map(|rest| {
        let quoted = |c: char| c.is_whitespace() || matches!(c, '"' | '\'');
        let id = rest.trim_start_matches(quoted).strip_prefix('#')?;
        id.split(|c| c == ')' || quoted(c)).next()
    })
}

/// A rule of a style sheet that refers to an element.
struct StyleLink {
    /// The last part of its selector: `path`, `.cls-1`, `g.a:first-child`.
    selector: String,
    target: String,
}

impl StyleLink {
    /// Whether the rule may be about `node`. Only a class, id or name that the node hasn't rules it
    /// out; the rest of the selector is not looked at.
    fn may_match(&self, node: Node) -> bool {
        let named = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii();
        let end = |s: &str| s.find(|c| !named(c)).unwrap_or(s.len());
        let (name, rest) = self.selector.split_at(end(&self.selector));
        if !name.is_empty() && name != node.tag_name().name() {
            return false;
        }
        let Some(mark) = rest.chars().next() else {
            return true;
        };
        let value = &rest[mark.len_utf8()..];
        let value = &value[..end(value)];
        match mark {
            '.' => node
                .attribute("class")
                .is_some_and(|c| c.split_whitespace().any(|c| c == value)),
            '#' => node.attribute("id") == Some(value),
            _ => true,
        }
    }
}

fn style_links(doc: &Document) -> Vec<StyleLink> {
    let mut out = Vec::new();
    let sheets = doc.descendants().filter(|n| n.tag_name().name() == "style");
    for text in sheets.flat_map(|n| n.children().filter_map(|t| t.text())) {
        for rule in without_comments(text).split('}') {
            let Some((selectors, body)) = rule.rsplit_once('{') else {
                continue;
            };
            // Inside of an `@media`, its own `{` comes before.
            let selectors = selectors.rsplit('{').next().unwrap_or(selectors);
            for target in links(body) {
                for selector in selectors.split(',') {
                    // What isn't understood here may be about any element.
                    let plain = !selector.contains(['[', '(', '\\', '"', '\'']);
                    let last = selector
                        .split(|c: char| c.is_whitespace() || matches!(c, '>' | '+' | '~'))
                        .rfind(|s| plain && !s.is_empty());
                    out.push(StyleLink {
                        selector: last.unwrap_or("").to_string(),
                        target: target.to_string(),
                    });
                    if out.len() > MAX_STYLE_LINKS {
                        return out;
                    }
                }
            }
        }
    }
    out
}

fn without_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some((before, comment)) = rest.split_once("/*") {
        out.push_str(before);
        rest = comment.split_once("*/").map_or("", |(_, after)| after);
    }
    out + rest
}

/// Adds up what resvg would do for a picture, going through it as resvg does. `None`: too much.
struct Work {
    layer: f64,
    left: f64,
}

impl Work {
    fn spend(&mut self, pixels: f64) -> Option<()> {
        self.left -= pixels;
        // Not so for a size that is no number either.
        (self.left >= 0.0).then_some(())
    }

    /// A canvas of its own for a part, worked over `times`.
    fn canvas(&mut self, width: f32, height: f32, times: f64) -> Option<()> {
        let pixels = f64::from(width.max(1.0)) * f64::from(height.max(1.0));
        (pixels <= MAX_CANVAS).then_some(())?;
        self.spend(pixels * times)
    }

    fn children(&mut self, group: &usvg::Group, transform: Transform) -> Option<()> {
        for child in group.children() {
            self.spend(1.0)?;
            match child {
                usvg::Node::Group(group) => self.group(group, transform)?,
                usvg::Node::Path(path) => self.path(path, transform)?,
                // There are none: see `options_without_files`, and no fonts are loaded.
                usvg::Node::Image(_) | usvg::Node::Text(_) => {}
            }
        }
        Some(())
    }

    fn group(&mut self, group: &usvg::Group, transform: Transform) -> Option<()> {
        let transform = transform.pre_concat(group.transform());
        if group.should_isolate() {
            let layer = group.layer_bounding_box().transform(transform);
            let pixels = layer.map_or(0.0, |b| f64::from(b.width()) * f64::from(b.height()));
            self.spend(pixels.min(self.layer))?;
        }
        for filter in group.filters() {
            self.filter(filter, transform)?;
        }
        let mut clip = group.clip_path();
        while let Some(path) = clip {
            self.children(path.root(), transform.pre_concat(path.transform()))?;
            clip = path.clip_path();
        }
        let mut mask = group.mask();
        while let Some(inner) = mask {
            self.children(inner.root(), transform)?;
            mask = inner.mask();
        }
        self.children(group, transform)
    }

    fn filter(&mut self, filter: &filter::Filter, transform: Transform) -> Option<()> {
        let Some(region) = filter.rect().transform(transform) else {
            return Some(());
        };
        let (sx, sy) = transform.get_scale();
        for primitive in filter.primitives() {
            // How often each pixel is looked at.
            let times = match primitive.kind() {
                filter::Kind::Turbulence(t) => 16.0 * f64::from(t.num_octaves()),
                filter::Kind::Morphology(m) => {
                    let side =
                        |r: f32, all: f32| f64::from((2.0 * r).ceil().clamp(1.0, all.max(1.0)));
                    side(m.radius_x().get() * sx, region.width())
                        * side(m.radius_y().get() * sy, region.height())
                }
                filter::Kind::ConvolveMatrix(m) => {
                    f64::from(m.matrix().columns()) * f64::from(m.matrix().rows())
                }
                filter::Kind::Image(image) => {
                    self.children(image.root(), transform)?;
                    4.0
                }
                _ => 4.0,
            };
            self.canvas(region.width(), region.height(), times)?;
        }
        Some(())
    }

    fn path(&mut self, path: &usvg::Path, transform: Transform) -> Option<()> {
        let paints = [
            path.fill().map(|f| f.paint()),
            path.stroke().map(|s| s.paint()),
        ];
        for paint in paints.into_iter().flatten() {
            if let usvg::Paint::Pattern(pattern) = paint {
                let (sx, sy) = transform.pre_concat(pattern.transform()).get_scale();
                let tile = pattern.rect();
                self.canvas(tile.width() * sx, tile.height() * sy, 1.0)?;
                self.children(pattern.root(), Transform::from_scale(sx, sy))?;
            }
        }
        if let Some(dashes) = path.stroke().and_then(|s| s.dasharray()) {
            let round: f32 = dashes.iter().sum();
            let count = length(path.data()) / f64::from(round) * dashes.len() as f64;
            // resvg gives up on a path with more, and draws none.
            self.spend(20.0 * count.min(1e6))?;
        }
        Some(())
    }
}

/// The length of `path`, at least: along the points that its curves are drawn by.
fn length(path: &tiny_skia::Path) -> f64 {
    let far = |a: &tiny_skia::Point, b: &tiny_skia::Point| {
        f64::from(b.x - a.x).hypot(f64::from(b.y - a.y))
    };
    path.points().windows(2).map(|p| far(&p[0], &p[1])).sum()
}
