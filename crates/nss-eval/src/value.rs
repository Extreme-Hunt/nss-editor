//! Runtime values.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    /// Parses `#RGB #RGBA #RGBAA #RRGGBB #RRGGBBAA` (`#RGBAA` is a 3-digit colour with a
    /// two-digit alpha), as `nss_model::literal::parse_color` reads them.
    pub fn parse(text: &str) -> Option<Rgba> {
        let [r, g, b, a] = nss_model::literal::parse_color(text)?;
        Some(Rgba { r, g, b, a })
    }

    /// `#RRGGBB`, or `#RRGGBBAA` when not fully opaque.
    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }
}

/// `icon.x` or `icon.x(c1, c2, size)`.
#[derive(Debug, Clone, PartialEq)]
pub struct IconRef {
    pub name: String,
    pub args: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    Str(String),
    Color(Rgba),
    Array(Vec<Value>),
    Glyph(char),
    /// A lowercase identifier name.
    Id(String),
    Icon(IconRef),
}

impl Value {
    pub fn truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => *n != 0.0,
            Value::Str(s) => !s.is_empty(),
            Value::Array(a) => !a.is_empty(),
            Value::Color(_) | Value::Glyph(_) | Value::Id(_) | Value::Icon(_) => true,
        }
    }

    pub fn as_number(&self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(*n),
            Value::Bool(b) => Some(f64::from(u8::from(*b))),
            Value::Str(s) => {
                let t = s.trim();
                let starts_numeric = t
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.'));
                if !starts_numeric {
                    return None;
                }
                t.parse::<f64>().ok().filter(|n| n.is_finite())
            }
            _ => None,
        }
    }

    pub fn to_text(&self) -> String {
        match self {
            Value::Null => String::new(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => {
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", *n as i64)
                } else {
                    n.to_string()
                }
            }
            Value::Str(s) | Value::Id(s) => s.clone(),
            Value::Color(c) => c.to_hex(),
            Value::Array(_) => {
                let mut out = String::new();
                self.write_text(&mut out);
                out
            }
            Value::Glyph(c) => c.to_string(),
            Value::Icon(i) => i.name.clone(),
        }
    }

    /// Appends [`Self::to_text`] to `out`; nested arrays are written once, not once per level.
    fn write_text(&self, out: &mut String) {
        match self {
            Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    item.write_text(out);
                }
            }
            other => out.push_str(&other.to_text()),
        }
    }
}
