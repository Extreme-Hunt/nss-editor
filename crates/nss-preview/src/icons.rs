//! What an item's icon is. Layout carries it on each row, [`icon_source`] maps an evaluated `image`
//! value to an [`IconSource`], and painting is the panel's job.

use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, OnceLock};

use nss_eval::{Rgba, System, Value, expand_env, is_network_path};

#[derive(Debug, Clone, PartialEq)]
pub enum IconSource {
    /// A glyph from an icon font.
    Glyph {
        ch: char,
        color: Option<Rgba>,
        size: Option<f32>,
        font: Option<String>,
    },
    /// Inline SVG markup.
    Svg(SvgText),
    /// An image or icon resource file; `index` selects the icon within it.
    File { path: String, index: i32 },
    /// A flat colour square.
    Swatch(Rgba),
    /// A built-in icon by id name.
    Builtin(String),
    /// Drawn when the source cannot be resolved; holds the reason.
    Placeholder(String),
}

/// The markup of an SVG. It may be long and is looked up for every frame, so copies share it and it
/// is hashed once.
#[derive(Clone)]
pub struct SvgText(Arc<(String, OnceLock<u64>)>);

impl SvgText {
    /// A number for this text, to look it up by.
    pub fn key(&self) -> u64 {
        *self.0.1.get_or_init(|| {
            let mut hasher = DefaultHasher::new();
            self.0.0.hash(&mut hasher);
            hasher.finish()
        })
    }
}

impl From<String> for SvgText {
    fn from(text: String) -> Self {
        SvgText(Arc::new((text, OnceLock::new())))
    }
}

impl From<&str> for SvgText {
    fn from(text: &str) -> Self {
        text.to_string().into()
    }
}

impl std::ops::Deref for SvgText {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0.0
    }
}

impl PartialEq for SvgText {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.0 == other.0.0
    }
}

impl fmt::Debug for SvgText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&**self, f)
    }
}

/// How many declarations may point at each other before the mapping gives up.
const MAX_HOPS: u8 = 4;

const FILE_EXTS: [&str; 5] = [".exe", ".dll", ".ico", ".png", ".bmp"];

/// What an evaluated `image` value draws.
///
/// `images` looks up a project `@name` declaration by (lowercase) name; the caller evaluates it
/// lazily. Layered glyph arrays draw their first layer only.
pub fn icon_source(value: &Value, images: &mut dyn FnMut(&str) -> Option<Value>) -> IconSource {
    map(value, images, 0)
}

fn placeholder(why: impl Into<String>) -> IconSource {
    IconSource::Placeholder(why.into())
}

fn map(value: &Value, images: &mut dyn FnMut(&str) -> Option<Value>, hops: u8) -> IconSource {
    match value {
        Value::Glyph(ch) => IconSource::Glyph {
            ch: *ch,
            color: None,
            size: None,
            font: None,
        },
        Value::Color(c) => IconSource::Swatch(*c),
        Value::Array(items) => array(items),
        Value::Str(s) => string(s),
        Value::Icon(r) => {
            let name = r.name.to_lowercase();
            let declared = if hops < MAX_HOPS { images(&name) } else { None };
            match declared {
                None => IconSource::Builtin(name),
                // A declaration that is itself an icon id is followed; the hop cap ends loops.
                Some(v) => match map(&v, images, hops + 1) {
                    IconSource::Placeholder(_) => IconSource::Builtin(name),
                    s => s,
                },
            }
        }
        Value::Null => placeholder("no image"),
        other => placeholder(format!("not an image: {}", clip(&other.to_text()))),
    }
}

fn number(v: Option<&Value>) -> Option<f32> {
    match v {
        Some(Value::Number(n)) if n.is_finite() && *n > 0.0 => Some(*n as f32),
        _ => None,
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::Str(f)) if !f.is_empty() => Some(f.clone()),
        _ => None,
    }
}

fn array(items: &[Value]) -> IconSource {
    match items.first() {
        Some(Value::Glyph(ch)) => IconSource::Glyph {
            ch: *ch,
            color: match items.get(1) {
                Some(Value::Color(c)) => Some(*c),
                _ => None,
            },
            size: number(items.get(2)),
            font: text(items.get(3)),
        },
        // `image.rect(color, size)`.
        Some(Value::Color(c)) => IconSource::Swatch(*c),
        // Layers `[[glyph, color], ..., size, font]`: the first layer, with the shared size/font.
        Some(Value::Array(layer)) => match array(layer) {
            IconSource::Glyph { ch, color, .. } => {
                let rest = items.get(1..).unwrap_or_default();
                IconSource::Glyph {
                    ch,
                    color,
                    size: rest.iter().find_map(|v| number(Some(v))),
                    font: rest.iter().find_map(|v| text(Some(v))),
                }
            }
            other => other,
        },
        _ => placeholder("unrecognised image array"),
    }
}

fn string(s: &str) -> IconSource {
    let t = s.trim_start();
    if t.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("<svg")) {
        return IconSource::Svg(s.into());
    }
    if let Some(path) = t.strip_prefix("svgf:") {
        return IconSource::File {
            path: path.to_string(),
            index: 0,
        };
    }
    let (path, index) = match s.rsplit_once(',') {
        Some((p, i)) => match i.trim().parse::<i32>() {
            Ok(n) => (p, n),
            Err(_) => (s, 0),
        },
        None => (s, 0),
    };
    let lower = path.trim_end().to_lowercase();
    if FILE_EXTS.iter().any(|e| lower.ends_with(e)) {
        IconSource::File {
            path: path.trim().to_string(),
            index,
        }
    } else {
        placeholder(format!("unrecognised image text '{}'", clip(s)))
    }
}

/// Files whose own icon a bare `image` can show.
const COMMAND_ICON_EXTS: [&str; 3] = [".exe", ".dll", ".ico"];

/// `path` when it is an existing file whose icon can be drawn (an exe, dll or ico).
pub(crate) fn icon_file(path: &str, system: &dyn System) -> Option<String> {
    let lower = path.to_lowercase();
    let usable = COMMAND_ICON_EXTS.iter().any(|e| lower.ends_with(e))
        && !is_network_path(path)
        && system.path_exists(path)
        && !system.is_dir(path);
    usable.then(|| path.to_string())
}

/// The file a bare `image` takes its icon from, for an evaluated `cmd` value: a quoted program
/// (`"x y.exe" -a`) is unquoted, an absolute path is used as is, and a bare name is looked up with
/// [`System::which`]. URIs, relative paths, shortcuts and anything not found give `None`.
pub(crate) fn command_exe(cmd: &str, system: &dyn System) -> Option<String> {
    let expanded = expand_env(cmd, |name| system.env(name));
    let t = expanded.trim();
    let program = match t.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or_default(),
        None => t,
    }
    .trim();
    let mut c = program.chars();
    let absolute = matches!(
        (c.next(), c.next(), c.next()),
        (Some(d), Some(':'), Some('\\' | '/')) if d.is_ascii_alphabetic()
    );
    if absolute {
        icon_file(program, system)
    } else if program.is_empty() || program.contains(['\\', '/', ':']) {
        None
    } else {
        icon_file(&system.which(program)?, system)
    }
}

fn clip(s: &str) -> String {
    s.chars().take(40).collect()
}

/// Replaces literal `@image.color1`..`@image.color3` (any case) with the colours' hex.
pub fn substitute_svg_colors(svg: &str, colors: [Rgba; 3]) -> String {
    const KEY: &str = "@image.color";
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(at) = rest.find('@') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let digit = tail
            .get(..KEY.len())
            .filter(|p| p.eq_ignore_ascii_case(KEY))
            .and_then(|_| tail.as_bytes().get(KEY.len()))
            .and_then(|b| match b {
                b'1'..=b'3' => Some(usize::from(b - b'1')),
                _ => None,
            });
        match digit.and_then(|d| colors.get(d)) {
            Some(c) => {
                out.push_str(&c.to_hex());
                rest = &tail[KEY.len() + 1..];
            }
            None => {
                out.push('@');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}
