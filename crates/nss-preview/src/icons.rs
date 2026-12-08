//! What an item's icon is. Layout carries it on each row; the mapping from an evaluated `image`
//! value to an [`IconSource`] lives here too (added later), and painting is the panel's job.

use nss_eval::Rgba;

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
    Svg(String),
    /// An image or icon resource file; `index` selects the icon within it.
    File { path: String, index: i32 },
    /// A flat colour square.
    Swatch(Rgba),
    /// A built-in icon by id name.
    Builtin(String),
    /// Drawn when the source cannot be resolved; holds the reason.
    Placeholder(String),
}
