//! The `theme` / `settings` key catalog: one canonical spelling per key, and the
//! form field (label, group, widget) each key gets. Forms are built from it;
//! `schema` stays the source of what is valid.

use crate::form::Widget;
use crate::schema::THEME_NAMES;
use std::sync::LazyLock;

/// The lowercased dotted key for a path under a section, with every spelling
/// Shell accepts folded into one. An empty path (`theme = "modern"`) is `name`.
pub fn canonical_key(path: &[String]) -> String {
    if path.is_empty() {
        return "name".into();
    }
    let key = path
        .join(".")
        .to_lowercase()
        .replace("-disabled", ".disabled");
    let key = ["chevron", "checkmark", "bullet"]
        .iter()
        .find_map(|sub| {
            key.strip_prefix(&format!("symbol.{sub}"))
                .map(|rest| format!("{sub}{rest}"))
        })
        .unwrap_or(key);
    match key.as_str() {
        "image.display" => "image.align".into(),
        "layout.popup" => "layout.popup.align".into(),
        "tip" => "tip.enabled".into(),
        "modify" => "modify.enabled".into(),
        "exclude" => "exclude.where".into(),
        // `view = view.small`, `background.effect = effect.mica`: one key, namespaced values.
        k if k.strip_prefix("view.").is_some_and(|v| VIEWS.contains(&v)) => "view".into(),
        "background.effect.mica" | "background.effect.tabbed" => "background.effect".into(),
        _ => key,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyField {
    /// Canonical key (see `canonical_key`).
    pub key: &'static str,
    /// The spelling written when the key is new.
    pub write_as: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub widget: Widget,
    /// Shell accepts the word `default` here.
    pub default_word: bool,
}

/// The fields of `section` ("theme" or "settings"; any other name has none), grouped, in
/// display order.
pub fn key_fields(section: &str) -> &'static [KeyField] {
    if section.eq_ignore_ascii_case("theme") {
        &THEME_FIELDS
    } else if section.eq_ignore_ascii_case("settings") {
        &SETTINGS_FIELDS
    } else {
        &[]
    }
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

const fn field(
    key: &'static str,
    label: &'static str,
    group: &'static str,
    widget: Widget,
) -> KeyField {
    KeyField {
        key,
        write_as: key,
        label,
        group,
        widget,
        default_word: false,
    }
}

/// A key that accepts the word `default`.
const fn dflt(
    key: &'static str,
    label: &'static str,
    group: &'static str,
    widget: Widget,
) -> KeyField {
    KeyField {
        default_word: true,
        ..field(key, label, group, widget)
    }
}

const fn num(min: Option<f64>, max: Option<f64>, int: bool) -> Widget {
    Widget::Number { min, max, int }
}

const fn range(min: f64, max: f64) -> Widget {
    num(Some(min), Some(max), false)
}

const COUNT: Widget = num(Some(0.0), None, true);
const PERCENT: Widget = range(0.0, 100.0);
const BOOL: Widget = Widget::Bool;
const COLOR: Widget = Widget::Color;
const SIDES: Widget = Widget::Sides;

const VIEWS: &[&str] = &["auto", "compact", "small", "medium", "large", "wide"];
const EFFECTS: &[&str] = &["none", "transparent", "blur", "acrylic", "mica", "tabbed"];

/// The four states every state family takes, with their labels.
const STATE_LABELS: [(&str, &str); 4] = [
    ("normal", "normal"),
    ("normal.disabled", "normal, disabled"),
    ("select", "selected"),
    ("select.disabled", "selected, disabled"),
];

/// The state families: key, how it is written when new, label, group.
const FAMILIES: [(&str, &str, &str, &str); 7] = [
    ("item.text", "item.text", "Text", "Item"),
    ("item.back", "item.back", "Background", "Item"),
    ("item.border", "item.border", "Border", "Item"),
    ("symbol", "symbol", "Symbol", "Symbols"),
    ("chevron", "symbol.chevron", "Chevron", "Symbols"),
    ("checkmark", "symbol.checkmark", "Checkmark", "Symbols"),
    ("bullet", "symbol.bullet", "Bullet", "Symbols"),
];

/// A family's own key (sets every state) and its four states, all colours.
fn family_fields(
    out: &mut Vec<KeyField>,
    (key, write, label, group): (&'static str, &'static str, &'static str, &'static str),
) {
    out.push(KeyField {
        write_as: write,
        ..dflt(key, label, group, COLOR)
    });
    for (state, state_label) in STATE_LABELS {
        out.push(KeyField {
            write_as: leak(format!("{write}.{state}")),
            label: leak(format!("{label}, {state_label}")),
            ..dflt(leak(format!("{key}.{state}")), "", group, COLOR)
        });
    }
}

/// Tooltip keys, shared by `settings.tip` and `theme.tip`. Colours and the like only take
/// `default` in the theme.
fn tip_fields(out: &mut Vec<KeyField>, theme: bool) {
    const G: &str = "Tooltip";
    let d = |f: KeyField| KeyField {
        default_word: theme && f.default_word,
        ..f
    };
    out.push(field("tip.enabled", "Tooltips", G, BOOL));
    for (key, label) in [
        ("tip.default", "Default"),
        ("tip.primary", "Primary"),
        ("tip.info", "Info"),
        ("tip.success", "Success"),
        ("tip.warning", "Warning"),
        ("tip.danger", "Danger"),
    ] {
        out.push(field(key, label, G, Widget::ColorList(2)));
    }
    out.push(d(dflt("tip.border", "Border colour", G, COLOR)));
    out.push(field("tip.width", "Width", G, range(200.0, 2000.0)));
    out.push(d(dflt("tip.opacity", "Opacity", G, PERCENT)));
    out.push(field("tip.radius", "Corner radius", G, range(0.0, 3.0)));
    out.push(field("tip.time", "Time", G, num(Some(0.0), None, false)));
    out.push(field("tip.padding", "Padding", G, SIDES));
}

static THEME_FIELDS: LazyLock<Vec<KeyField>> = LazyLock::new(theme_fields);

fn theme_fields() -> Vec<KeyField> {
    let mut v = vec![
        field("name", "Theme", "General", Widget::Choice(THEME_NAMES)),
        field(
            "dark",
            "Dark mode",
            "General",
            Widget::Choice(&["true", "false", "default", "auto"]),
        ),
        field("view", "View", "General", Widget::Choice(VIEWS)),
        // Background
        dflt("background.color", "Colour", "Background", COLOR),
        dflt("background.opacity", "Opacity", "Background", PERCENT),
        dflt(
            "background.effect",
            "Effect",
            "Background",
            Widget::ChoiceOrInt(EFFECTS),
        ),
        dflt("background.tintcolor", "Tint colour", "Background", COLOR),
        field("background.image", "Image", "Background", Widget::Image),
        field(
            "background.gradient.enabled",
            "Gradient",
            "Background",
            BOOL,
        ),
        field(
            "background.gradient.linear",
            "Linear gradient",
            "Background",
            Widget::ExprOnly,
        ),
        field(
            "background.gradient.radial",
            "Radial gradient",
            "Background",
            Widget::ExprOnly,
        ),
        field(
            "background.gradient.stop",
            "Gradient stops",
            "Background",
            Widget::Gradient,
        ),
        // Item
        dflt("item.opacity", "Opacity", "Item", PERCENT),
        field("item.radius", "Corner radius", "Item", range(0.0, 3.0)),
        field(
            "item.prefix",
            "Prefix",
            "Item",
            Widget::ChoiceOrInt(&["auto", "0", "1", "2"]),
        ),
        field(
            "item.text.align",
            "Text alignment",
            "Item",
            Widget::ExprOnly,
        ),
        field("item.padding", "Padding", "Item", SIDES),
        field("item.margin", "Margin", "Item", SIDES),
        // Border
        field("border.enabled", "Border", "Border", BOOL),
        dflt("border.size", "Size", "Border", range(0.0, 10.0)),
        dflt("border.color", "Colour", "Border", COLOR),
        dflt("border.opacity", "Opacity", "Border", PERCENT),
        field("border.radius", "Corner radius", "Border", COUNT),
        field("border.padding", "Padding", "Border", SIDES),
        // Shadow
        field("shadow.enabled", "Shadow", "Shadow", BOOL),
        dflt("shadow.size", "Size", "Shadow", range(0.0, 30.0)),
        dflt("shadow.color", "Colour", "Shadow", COLOR),
        dflt("shadow.opacity", "Opacity", "Shadow", PERCENT),
        dflt("shadow.offset", "Offset", "Shadow", range(0.0, 30.0)),
        // Font
        dflt("font.size", "Size", "Font", num(Some(6.0), None, false)),
        field("font.name", "Name", "Font", Widget::Text),
        field(
            "font.weight",
            "Weight",
            "Font",
            num(Some(1.0), Some(9.0), true),
        ),
        field("font.italic", "Italic", "Font", BOOL),
        // Separator
        dflt("separator.size", "Size", "Separator", range(0.0, 40.0)),
        dflt("separator.color", "Colour", "Separator", COLOR),
        dflt("separator.opacity", "Opacity", "Separator", PERCENT),
        field("separator.margin", "Margin", "Separator", SIDES),
    ];
    for family in FAMILIES {
        family_fields(&mut v, family);
    }
    v.extend([
        field("image.enabled", "Images", "Image", BOOL),
        field("image.color", "Colours", "Image", Widget::ColorList(3)),
        field("image.color1", "Colour 1", "Image", COLOR),
        field("image.color2", "Colour 2", "Image", COLOR),
        field("image.color3", "Colour 3", "Image", COLOR),
        field("image.gap", "Gap", "Image", COUNT),
        dflt("image.size", "Size", "Image", COUNT),
        field("image.glyph", "Glyph font", "Image", Widget::Text),
        field("image.scale", "Scale", "Image", COUNT),
        field(
            "image.align",
            "Checkmark / image / both",
            "Image",
            Widget::ChoiceOrInt(&["0", "1", "2"]),
        ),
        field("layout.rtl", "Right to left", "Layout", BOOL),
        field(
            "layout.popup.align",
            "Popup alignment",
            "Layout",
            range(-20.0, 20.0),
        ),
        field("layout.width", "Width", "Layout", COUNT),
    ]);
    tip_fields(&mut v, true);
    // Display order: by group in the declared order, catalog order within a group.
    const ORDER: [&str; 11] = [
        "General",
        "Background",
        "Item",
        "Border",
        "Shadow",
        "Font",
        "Separator",
        "Symbols",
        "Image",
        "Layout",
        "Tooltip",
    ];
    v.sort_by_key(|f| ORDER.iter().position(|g| *g == f.group));
    v
}

static SETTINGS_FIELDS: LazyLock<Vec<KeyField>> = LazyLock::new(settings_fields);

fn settings_fields() -> Vec<KeyField> {
    let mut v = vec![
        field("priority", "Priority", "General", COUNT),
        field(
            "showdelay",
            "Show delay (ms)",
            "General",
            num(Some(0.0), Some(4000.0), true),
        ),
        field("exclude.where", "Where", "Exclude", Widget::ExprOnly),
        field("exclude.window", "Windows", "Exclude", Widget::Text),
        field("exclude.process", "Processes", "Exclude", Widget::Text),
    ];
    tip_fields(&mut v, false);
    v.extend([
        field("modify.enabled", "Modify items", "Modify", BOOL),
        field(
            "modify.image",
            "Image",
            "Modify",
            num(Some(0.0), Some(2.0), true),
        ),
        field("modify.title", "Title", "Modify", BOOL),
        field("modify.visibility", "Visibility", "Modify", BOOL),
        field("modify.parent", "Parent", "Modify", BOOL),
        field("modify.position", "Position", "Modify", BOOL),
        field("modify.separator", "Separator", "Modify", BOOL),
        field("modify.auto", "Auto", "Modify", BOOL),
        field(
            "modify.remove.duplicate",
            "Remove duplicates",
            "Modify",
            BOOL,
        ),
        field("modify.remove.disabled", "Remove disabled", "Modify", BOOL),
        field(
            "modify.remove.separator",
            "Remove separators",
            "Modify",
            BOOL,
        ),
        field("new.enabled", "New items", "New items", BOOL),
        field("new.image", "Image", "New items", Widget::Text),
        field("screenshot.enabled", "Screenshots", "Screenshot", BOOL),
        field(
            "screenshot.directory",
            "Directory",
            "Screenshot",
            Widget::Text,
        ),
    ]);
    v
}
