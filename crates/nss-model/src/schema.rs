//! Static schema of item/menu properties and `settings` / `theme` key paths,
//! transcribed from the language reference (sections 3, 4 and 5).

use std::sync::LazyLock;

/// What a value is. Diagnostics check `Number` (its range) and `TypeList` only; the other kinds
/// document the reference and are not checked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ValueKind {
    Bool,
    /// Inclusive range; `None` means unbounded on that side.
    Number {
        min: Option<f64>,
        max: Option<f64>,
    },
    Color,
    Str,
    Enum(&'static [&'static str]),
    TypeList,
    Image,
    Expr,
    BoxSides,
    Array,
    Any,
}

/// The set of entry kinds a property may appear on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryKinds(u8);

impl EntryKinds {
    pub const ITEM: EntryKinds = EntryKinds(1);
    pub const MENU: EntryKinds = EntryKinds(2);
    pub const SEPARATOR: EntryKinds = EntryKinds(4);
    pub const MODIFY: EntryKinds = EntryKinds(8);
    pub const REMOVE: EntryKinds = EntryKinds(16);

    pub const fn or(self, other: EntryKinds) -> EntryKinds {
        EntryKinds(self.0 | other.0)
    }

    /// `kind_name` is `Entry::kind_name()`: "item", "menu", "separator",
    /// "modify" or "remove". Any other name is not contained.
    pub fn contains(self, kind_name: &str) -> bool {
        let bit = match kind_name {
            "item" => Self::ITEM,
            "menu" => Self::MENU,
            "separator" => Self::SEPARATOR,
            "modify" => Self::MODIFY,
            "remove" => Self::REMOVE,
            _ => return false,
        };
        self.0 & bit.0 != 0
    }
}

#[derive(Debug)]
pub struct PropSpec {
    /// Canonical (lowercase) name; see `aliases::canonical_prop`.
    pub name: &'static str,
    pub value: ValueKind,
    /// Valid without `=value`.
    pub bare: bool,
    pub on: EntryKinds,
}

#[derive(Debug)]
pub struct KeySpec {
    /// Lowercase dotted path relative to the section, e.g. `tip.opacity`.
    pub path: &'static str,
    pub value: ValueKind,
}

pub enum KeyLookup {
    Known(&'static KeySpec),
    /// A strict prefix of known paths that is not itself a value.
    Group,
    Unknown {
        suggestion: Option<String>,
    },
}

/// Reference section 5 `type` names, lowercase, without the `~` / `-` exclusion prefix.
pub const TYPE_NAMES: &[&str] = &[
    "*",
    "file",
    "dir",
    "directory",
    "drive",
    "root",
    "fixed",
    "usb",
    "dvd",
    "vhd",
    "removable",
    "remote",
    "back",
    "desktop",
    "namespace",
    "computer",
    "recyclebin",
    "taskbar",
    "start",
    "edit",
    "titlebar",
];

const I: EntryKinds = EntryKinds::ITEM;
const M: EntryKinds = EntryKinds::MENU;
const S: EntryKinds = EntryKinds::SEPARATOR;
const MO: EntryKinds = EntryKinds::MODIFY;
const R: EntryKinds = EntryKinds::REMOVE;

const fn range(min: f64, max: f64) -> ValueKind {
    ValueKind::Number {
        min: Some(min),
        max: Some(max),
    }
}

const NUM: ValueKind = ValueKind::Number {
    min: None,
    max: None,
};
const PCT: ValueKind = range(0.0, 100.0);
const BOOL: ValueKind = ValueKind::Bool;
const COLOR: ValueKind = ValueKind::Color;
const ARR: ValueKind = ValueKind::Array;
const ANY: ValueKind = ValueKind::Any;
const EXPR: ValueKind = ValueKind::Expr;

const WINDOW: &[&str] = &[
    "hidden",
    "show",
    "visible",
    "normal",
    "minimized",
    "maximized",
];
const VERB: &[&str] = &[
    "open",
    "openas",
    "runas",
    "edit",
    "explore",
    "properties",
    "print",
    "find",
    "null",
];

const fn p(name: &'static str, value: ValueKind, bare: bool, on: EntryKinds) -> PropSpec {
    PropSpec {
        name,
        value,
        bare,
        on,
    }
}

static PROPS: &[PropSpec] = &[
    // Validation and filters.
    p("where", EXPR, false, I.or(M).or(S).or(MO).or(R)),
    p("mode", ANY, false, I.or(M).or(S).or(MO)),
    p(
        "type",
        ValueKind::TypeList,
        false,
        I.or(M).or(S).or(MO).or(R),
    ),
    // Documented for modify/remove, but upstream and user configs also filter items and menus by `find`.
    p("find", ValueKind::Str, false, I.or(M).or(MO).or(R)),
    p("in", ValueKind::Str, false, MO.or(R)),
    p("clsid", ValueKind::Str, false, MO.or(R)),
    // Menu items.
    p("title", EXPR, false, I.or(M).or(MO)),
    p("vis", ANY, false, I.or(M).or(S).or(MO)),
    p("sep", ANY, true, I.or(M).or(MO)),
    p("pos", ANY, false, I.or(M).or(S).or(MO)),
    p("image", ValueKind::Image, true, I.or(M).or(MO)),
    p("image.sel", ValueKind::Image, false, I.or(M).or(MO)),
    p("menu", ValueKind::Str, false, I.or(M).or(S).or(MO)),
    p("checked", range(0.0, 2.0), true, I.or(MO)),
    p("default", BOOL, false, I),
    p("expanded", BOOL, true, M),
    p("col", NUM, true, I.or(M).or(S)),
    p("keys", EXPR, false, I.or(MO)),
    p("tip", ANY, false, I.or(M).or(MO)),
    p("id", ANY, false, I.or(M)),
    // Commands (items).
    p("cmd", EXPR, true, I),
    p("cmd-line", EXPR, false, I),
    p("cmd-ps", EXPR, false, I),
    p("cmd-pwsh", EXPR, false, I),
    p("cmd-shell", EXPR, false, I),
    p("cmd-explorer", EXPR, false, I),
    p("args", EXPR, true, I),
    p("dir", EXPR, true, I),
    p("admin", BOOL, true, I),
    p("window", ValueKind::Enum(WINDOW), false, I),
    p("wait", BOOL, true, I),
    p("invoke", ANY, true, I.or(MO)),
    p("verb", ValueKind::Enum(VERB), false, I),
    p("commands", ANY, false, I),
];

/// The property with this canonical name (apply `canonical_prop` first).
pub fn prop_spec(canonical: &str) -> Option<&'static PropSpec> {
    PROPS.iter().find(|s| s.name == canonical)
}

pub fn prop_specs() -> &'static [PropSpec] {
    PROPS
}

pub(crate) const THEME_NAMES: &[&str] = &[
    "auto",
    "system",
    "classic",
    "light",
    "dark",
    "highcontrast",
    "black",
    "white",
    "modern",
    "custom",
];

const STATES: &[&str] = &[
    "normal",
    "normal.disabled",
    "normal-disabled",
    "select",
    "select.disabled",
    "select-disabled",
];

/// Tooltip keys shared by `settings.tip` and `theme.tip`, relative to `tip`.
const TIP_KEYS: &[(&str, ValueKind)] = &[
    ("enabled", BOOL),
    ("default", ARR),
    ("primary", ARR),
    ("info", ARR),
    ("success", ARR),
    ("warning", ARR),
    ("danger", ARR),
    ("border", COLOR),
    ("width", range(200.0, 2000.0)),
    ("opacity", PCT),
    ("radius", range(0.0, 3.0)),
    (
        "time",
        ValueKind::Number {
            min: Some(0.0),
            max: None,
        },
    ),
    ("padding", ValueKind::BoxSides),
];

const SETTINGS_KEYS: &[(&str, ValueKind)] = &[
    ("priority", NUM),
    ("showdelay", range(0.0, 4000.0)),
    ("exclude", EXPR),
    ("exclude.where", EXPR),
    ("exclude.window", ANY),
    ("exclude.process", ANY),
    ("modify", BOOL),
    ("modify.enabled", BOOL),
    ("modify.image", range(0.0, 2.0)),
    ("modify.title", BOOL),
    ("modify.visibility", BOOL),
    ("modify.parent", BOOL),
    ("modify.position", BOOL),
    ("modify.separator", BOOL),
    ("modify.auto", BOOL),
    ("modify.remove.duplicate", BOOL),
    ("modify.remove.disabled", BOOL),
    ("modify.remove.separator", BOOL),
    ("new.enabled", BOOL),
    ("new.image", ANY),
    ("screenshot.enabled", BOOL),
    ("screenshot.directory", ValueKind::Str),
];

const THEME_KEYS: &[(&str, ValueKind)] = &[
    ("name", ValueKind::Enum(THEME_NAMES)),
    ("dark", ANY),
    ("view", ANY),
    ("view.auto", ANY),
    ("view.compact", ANY),
    ("view.small", ANY),
    ("view.medium", ANY),
    ("view.large", ANY),
    ("view.wide", ANY),
    ("background.color", COLOR),
    ("background.opacity", PCT),
    ("background.effect", ANY),
    ("background.effect.mica", ANY),
    ("background.effect.tabbed", ANY),
    ("background.tintcolor", COLOR),
    ("background.image", ValueKind::Image),
    ("background.gradient.enabled", BOOL),
    ("background.gradient.linear", ARR),
    ("background.gradient.radial", ARR),
    ("background.gradient.stop", ARR),
    ("item.opacity", PCT),
    ("item.radius", range(0.0, 3.0)),
    ("item.prefix", ANY),
    ("item.text.align", ANY),
    ("item.padding", ValueKind::BoxSides),
    ("item.margin", ValueKind::BoxSides),
    ("border.enabled", BOOL),
    ("border.size", range(0.0, 10.0)),
    ("border.color", COLOR),
    ("border.opacity", PCT),
    ("border.radius", NUM),
    ("border.padding", ValueKind::BoxSides),
    ("shadow.enabled", BOOL),
    ("shadow.size", range(0.0, 30.0)),
    ("shadow.color", COLOR),
    ("shadow.opacity", PCT),
    ("shadow.offset", range(0.0, 30.0)),
    (
        "font.size",
        ValueKind::Number {
            min: Some(6.0),
            max: None,
        },
    ),
    ("font.name", ValueKind::Str),
    ("font.weight", range(1.0, 9.0)),
    ("font.italic", BOOL),
    ("separator.size", range(0.0, 40.0)),
    ("separator.color", COLOR),
    ("separator.opacity", PCT),
    ("separator.margin", ValueKind::BoxSides),
    ("image.enabled", BOOL),
    ("image.color", ARR),
    ("image.color1", COLOR),
    ("image.color2", COLOR),
    ("image.color3", COLOR),
    ("image.gap", NUM),
    ("image.size", NUM),
    ("image.glyph", ValueKind::Str),
    ("image.scale", NUM),
    ("image.align", ANY),
    ("image.display", ANY),
    ("layout.rtl", BOOL),
    ("layout.popup", ANY),
    ("layout.popup.align", range(-20.0, 20.0)),
    ("layout.width", NUM),
];

/// Theme state families: the family key is itself a value (it sets every
/// state), and each state spelling below it takes the same kind of value.
const THEME_STATE_FAMILIES: &[&str] = &[
    "item.text",
    "item.back",
    "item.border",
    "symbol",
    "symbol.chevron",
    "symbol.checkmark",
    "symbol.bullet",
];

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// `tip` (a bool in settings, the same in theme) and its sub-keys.
fn tip_specs() -> Vec<KeySpec> {
    let mut v = vec![KeySpec {
        path: "tip",
        value: BOOL,
    }];
    v.extend(TIP_KEYS.iter().map(|&(k, value)| KeySpec {
        path: leak(format!("tip.{k}")),
        value,
    }));
    v
}

fn plain_specs(keys: &[(&'static str, ValueKind)]) -> Vec<KeySpec> {
    keys.iter()
        .map(|&(path, value)| KeySpec { path, value })
        .collect()
}

static SETTINGS: LazyLock<Vec<KeySpec>> = LazyLock::new(|| {
    let mut v = plain_specs(SETTINGS_KEYS);
    v.extend(tip_specs());
    v
});

static THEME: LazyLock<Vec<KeySpec>> = LazyLock::new(|| {
    let mut v = plain_specs(THEME_KEYS);
    for family in THEME_STATE_FAMILIES {
        v.push(KeySpec {
            path: family,
            value: COLOR,
        });
        v.extend(STATES.iter().map(|st| KeySpec {
            path: leak(format!("{family}.{st}")),
            value: COLOR,
        }));
    }
    v.extend(tip_specs());
    v
});

/// Every key of `section` ("settings" or "theme"; any other name has none).
pub fn section_keys(section: &str) -> &'static [KeySpec] {
    if section.eq_ignore_ascii_case("theme") {
        &THEME
    } else if section.eq_ignore_ascii_case("settings") {
        &SETTINGS
    } else {
        &[]
    }
}

/// Looks up a key path (lowercase pieces, relative to `section`: "settings" or "theme").
pub fn section_key(section: &str, path: &[String]) -> KeyLookup {
    let table = section_keys(section);
    if table.is_empty() {
        return KeyLookup::Unknown { suggestion: None };
    }
    let pieces: Vec<String> = path.iter().map(|s| s.to_lowercase()).collect();
    if pieces.is_empty() {
        // `theme = "modern"` assigns the theme name.
        return match table.iter().find(|k| k.path == "name") {
            Some(k) => KeyLookup::Known(k),
            None => KeyLookup::Group,
        };
    }
    let is_known = |p: &str| table.iter().find(|k| k.path == p);
    let is_group = |p: &str| {
        table.iter().any(|k| {
            k.path
                .strip_prefix(p)
                .is_some_and(|rest| rest.starts_with('.'))
        })
    };
    let joined = pieces.join(".");
    if let Some(k) = is_known(&joined) {
        return KeyLookup::Known(k);
    }
    if is_group(&joined) {
        return KeyLookup::Group;
    }
    // The first piece that leads nowhere; suggest among its siblings.
    let mut parent = String::new();
    for piece in &pieces {
        let next = if parent.is_empty() {
            piece.clone()
        } else {
            format!("{parent}.{piece}")
        };
        if is_known(&next).is_none() && !is_group(&next) {
            let mut siblings: Vec<&str> = Vec::new();
            for k in table {
                let rest = if parent.is_empty() {
                    Some(k.path)
                } else {
                    k.path
                        .strip_prefix(parent.as_str())
                        .and_then(|r| r.strip_prefix('.'))
                };
                if let Some(seg) = rest.and_then(|r| r.split('.').next())
                    && !siblings.contains(&seg)
                {
                    siblings.push(seg);
                }
            }
            return KeyLookup::Unknown {
                suggestion: suggest(piece, siblings),
            };
        }
        parent = next;
    }
    KeyLookup::Unknown { suggestion: None }
}

/// The closest candidate within a Damerau-Levenshtein distance of at most 2
/// and under half the word's length; ties go to the first candidate.
pub fn suggest<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let word = word.to_lowercase();
    let len = word.chars().count();
    candidates
        .into_iter()
        .map(|c| (strsim::damerau_levenshtein(&word, &c.to_lowercase()), c))
        .filter(|&(d, _)| d <= 2 && d * 2 < len)
        .min_by_key(|&(d, _)| d)
        .map(|(_, c)| c.to_string())
}
