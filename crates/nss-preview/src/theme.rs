//! Theme resolution: the `theme{}` and `settings{}` sections as concrete colours, metrics and
//! fonts for the preview.
//!
//! Every assignment is evaluated against the scenario in import order. A later value wins; an
//! explicit `default`/`auto` resets the key to the base default (even if an earlier file set it),
//! and an undetermined value leaves the previously resolved value alone and leaves a note.
//! The values see the top-level `$variables` and the `loc` texts, as the rest of the preview does.
//!
//! Deliberately ignored (the preview does not draw them): `background.tintcolor`,
//! `background.image`, `item.text.align`, `border.padding`, `image.scale`, `layout.width`,
//! and a single non-array `image.color` (only the `[c1, c2, c3]` form, or `image.color1/2/3`, is read).
//!
//! The gradient focus point (`background.gradient.radial = [cx, cy, r, fx, fy]`) is ignored; when
//! given, `sources` carries `background.gradient.radial.focus` so a caller can say so.
//!
//! Limitation: the evaluator gives the bare word `default` and the string literal `"default"` the
//! same value, so a quoted `"default"` or `"auto"` also resets the key.

use crate::pipeline::{GlobalDecl, PreviewEnv, eval_global_vars, project_globals};
use crate::tree::SourceRef;
use nss_eval::{Evaluator, Rgba, Scenario, ScenarioCtx, System, Value};
use nss_model::flatten_project;
use nss_model::keys::canonical_key;
use nss_model::project::Project;
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Compact,
    Small,
    Medium,
    Large,
    Wide,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sides {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl Sides {
    const fn new(left: f32, right: f32, top: f32, bottom: f32) -> Sides {
        Sides {
            left,
            right,
            top,
            bottom,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StateColors {
    pub normal: Rgba,
    pub normal_disabled: Rgba,
    pub select: Rgba,
    pub select_disabled: Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Border {
    pub size: f32,
    pub color: Rgba,
    pub radius: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    pub size: f32,
    pub color: Rgba,
    pub offset: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeparatorStyle {
    pub size: f32,
    pub color: Rgba,
    pub margin: Sides,
}

/// A tooltip kind's background and text colours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TipColors {
    pub back: Rgba,
    pub text: Rgba,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TipStyle {
    pub enabled: bool,
    pub width: f32,
    pub radius: f32,
    /// Seconds.
    pub time: f32,
    pub padding: Sides,
    pub border: Rgba,
    pub default: TipColors,
    pub primary: TipColors,
    pub info: TipColors,
    pub success: TipColors,
    pub warning: TipColors,
    pub danger: TipColors,
}

/// Per-view row metrics in pixels at 100% scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    pub row_height: f32,
    pub item_padding: Sides,
    pub item_margin: Sides,
    pub font_size: f32,
    pub image_size: f32,
    pub image_gap: f32,
}

/// The one table the row height and paddings come from.
pub fn metrics(view: View) -> Metrics {
    let m = |row_height, pad_x, pad_y, margin: f32, font_size, image_size, image_gap| Metrics {
        row_height,
        item_padding: Sides::new(pad_x, pad_x, pad_y, pad_y),
        item_margin: Sides::new(margin * 2.0, margin * 2.0, margin, margin),
        font_size,
        image_size,
        image_gap,
    };
    match view {
        View::Compact => m(22.0, 6.0, 2.0, 1.0, 11.0, 14.0, 6.0),
        View::Small => m(26.0, 8.0, 3.0, 2.0, 12.0, 16.0, 8.0),
        View::Medium => m(32.0, 12.0, 6.0, 2.0, 12.0, 16.0, 10.0),
        View::Large => m(40.0, 14.0, 9.0, 2.0, 14.0, 20.0, 12.0),
        View::Wide => m(48.0, 16.0, 12.0, 2.0, 14.0, 24.0, 14.0),
    }
}

/// Where a gradient runs, as fractions of the panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GradientShape {
    Linear { x1: f32, x2: f32, y1: f32, y2: f32 },
    Radial { cx: f32, cy: f32, r: f32 },
}

/// `background.gradient.*`: at least two stops, sorted by offset (0 to 1).
#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    pub shape: GradientShape,
    pub stops: Vec<(f32, Rgba)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTheme {
    pub dark: bool,
    pub view: View,
    pub background: Rgba,
    pub background_effect: u8,
    /// The tint of `background.effect = [effect, tint, opacity]`, with its opacity (100 when
    /// left out); `None` for a plain effect number.
    pub effect_tint: Option<Rgba>,
    pub gradient: Option<Gradient>,
    pub item_text: StateColors,
    pub item_back: StateColors,
    pub item_border: StateColors,
    /// Pixels (the 0-3 `radius` keys map through a small table).
    pub item_radius: f32,
    pub item_padding: Sides,
    pub item_margin: Sides,
    pub item_prefix: u8,
    pub border: Option<Border>,
    pub shadow: Option<Shadow>,
    pub font_name: String,
    pub font_size: f32,
    /// CSS weight (100-900): `font.weight` (1-9, rounded) times 100.
    pub font_weight: u16,
    pub font_italic: bool,
    pub separator: SeparatorStyle,
    pub symbol: StateColors,
    pub chevron: StateColors,
    pub checkmark: StateColors,
    pub bullet: StateColors,
    pub image_enabled: bool,
    pub image_colors: [Rgba; 3],
    pub image_gap: f32,
    pub image_size: f32,
    pub image_align: u8,
    pub glyph_font: Option<String>,
    pub rtl: bool,
    pub popup_align: i8,
    pub tip: TipStyle,
    /// Dotted key to where it was last set (`default` resets count).
    pub sources: HashMap<String, SourceRef>,
    /// Theme keys that could not be evaluated, for the user.
    pub notes: Vec<String>,
    /// Dotted key to the colours the menu has for it, in the order they are written in.
    colors: HashMap<String, Vec<Rgba>>,
}

impl ResolvedTheme {
    /// The colours that set `key` to what the menu has now, without the opacity that has a key of
    /// its own. The key of a whole family gives its normal state. Empty for what is no colour.
    pub fn colors_of(&self, key: &str) -> &[Rgba] {
        self.colors.get(key).map_or(&[], Vec::as_slice)
    }
}

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba { r, g, b, a }
}

const CLEAR: Rgba = rgba(0, 0, 0, 0);

const fn states(
    normal: Rgba,
    normal_disabled: Rgba,
    select: Rgba,
    select_disabled: Rgba,
) -> StateColors {
    StateColors {
        normal,
        normal_disabled,
        select,
        select_disabled,
    }
}

/// `radius` keys run 0-3; the preview draws them as these pixel radii.
const RADIUS_PX: [f32; 4] = [0.0, 4.0, 6.0, 8.0];

/// The Windows 11 base the overrides are applied to. Tuned values, not measurements.
fn defaults(dark: bool) -> ResolvedTheme {
    let view = View::Medium;
    let m = metrics(view);
    let (background, text, text_disabled, hover, hover_disabled, sep, border_color, image_colors) =
        if dark {
            (
                rgba(0x2C, 0x2C, 0x2C, 255),
                rgba(0xFF, 0xFF, 0xFF, 255),
                rgba(0x7F, 0x7F, 0x7F, 255),
                rgba(0xFF, 0xFF, 0xFF, 26),
                rgba(0xFF, 0xFF, 0xFF, 12),
                rgba(0x40, 0x40, 0x40, 255),
                rgba(0x48, 0x48, 0x48, 255),
                [
                    rgba(0xFF, 0xFF, 0xFF, 255),
                    rgba(0x60, 0xCD, 0xFF, 255),
                    rgba(0x2C, 0x2C, 0x2C, 255),
                ],
            )
        } else {
            (
                rgba(0xF9, 0xF9, 0xF9, 255),
                rgba(0x00, 0x00, 0x00, 255),
                rgba(0x8A, 0x8A, 0x8A, 255),
                rgba(0x00, 0x00, 0x00, 23),
                rgba(0x00, 0x00, 0x00, 10),
                rgba(0xE5, 0xE5, 0xE5, 255),
                rgba(0xD9, 0xD9, 0xD9, 255),
                [
                    rgba(0x00, 0x00, 0x00, 255),
                    rgba(0x00, 0x67, 0xC0, 255),
                    rgba(0xF9, 0xF9, 0xF9, 255),
                ],
            )
        };
    let text_states = states(text, text_disabled, text, text_disabled);
    let tip = |back: Rgba| TipColors {
        back,
        text: rgba(255, 255, 255, 255),
    };
    ResolvedTheme {
        dark,
        view,
        background,
        background_effect: 0,
        effect_tint: None,
        gradient: None,
        item_text: text_states,
        item_back: states(CLEAR, CLEAR, hover, hover_disabled),
        item_border: states(CLEAR, CLEAR, CLEAR, CLEAR),
        item_radius: RADIUS_PX[1],
        item_padding: m.item_padding,
        item_margin: m.item_margin,
        item_prefix: 0,
        border: Some(Border {
            size: 1.0,
            color: border_color,
            radius: RADIUS_PX[2],
        }),
        shadow: Some(Shadow {
            size: 4.0,
            color: rgba(0, 0, 0, 64),
            offset: 0.0,
        }),
        font_name: "Segoe UI".into(),
        font_size: m.font_size,
        font_weight: 400,
        font_italic: false,
        separator: SeparatorStyle {
            size: 1.0,
            color: sep,
            margin: Sides::new(4.0, 4.0, 3.0, 3.0),
        },
        symbol: text_states,
        chevron: text_states,
        checkmark: text_states,
        bullet: text_states,
        image_enabled: true,
        image_colors,
        image_gap: m.image_gap,
        image_size: m.image_size,
        image_align: 1,
        glyph_font: None,
        rtl: false,
        popup_align: 0,
        tip: TipStyle {
            enabled: false,
            width: 400.0,
            radius: RADIUS_PX[1],
            time: 5.0,
            padding: Sides::new(8.0, 8.0, 6.0, 6.0),
            border: border_color,
            default: tip(rgba(0x2B, 0x2B, 0x2B, 255)),
            primary: tip(rgba(0x00, 0x67, 0xC0, 255)),
            info: tip(rgba(0x0D, 0x99, 0xD6, 255)),
            success: tip(rgba(0x0F, 0x7B, 0x0F, 255)),
            warning: tip(rgba(0x9D, 0x5D, 0x00, 255)),
            danger: tip(rgba(0xC4, 0x2B, 0x1C, 255)),
        },
        sources: HashMap::new(),
        notes: Vec::new(),
        colors: HashMap::new(),
    }
}

/// `percent` (0-100) is multiplied into the colour's alpha.
fn with_opacity(c: Rgba, percent: f64) -> Rgba {
    let pct = percent.clamp(0.0, 100.0) as u32;
    Rgba {
        a: (u32::from(c.a) * pct / 100) as u8,
        ..c
    }
}

const STATES: [&str; 4] = ["normal", "normal.disabled", "select", "select.disabled"];

/// Keys that, written directly, set all four states.
const DIRECT_STATES: [&str; 7] = [
    "item.text",
    "item.back",
    "item.border",
    "symbol",
    "chevron",
    "checkmark",
    "bullet",
];

type Values = BTreeMap<String, Value>;

fn is_reset(v: &Value) -> bool {
    matches!(v, Value::Str(s) if s.eq_ignore_ascii_case("default") || s.eq_ignore_ascii_case("auto"))
}

fn as_color(v: &Value) -> Option<Rgba> {
    match v {
        Value::Color(c) => Some(*c),
        Value::Str(s) => Rgba::parse(s),
        _ => None,
    }
}

fn color(m: &Values, key: &str) -> Option<Rgba> {
    as_color(m.get(key)?)
}

fn num(m: &Values, key: &str) -> Option<f64> {
    m.get(key)?.as_number()
}

fn flag(m: &Values, key: &str) -> Option<bool> {
    m.get(key).map(Value::truthy)
}

fn text(m: &Values, key: &str) -> Option<String> {
    match m.get(key)? {
        Value::Str(s) | Value::Id(s) => Some(s.clone()),
        _ => None,
    }
}

/// `n`, `[x, y]` or `[l, r, t, b]` (reference section 4).
fn sides(m: &Values, key: &str) -> Option<Sides> {
    let n = |v: &Value| v.as_number().map(|n| n.clamp(0.0, 1000.0) as f32);
    match m.get(key)? {
        Value::Array(a) => match a.as_slice() {
            [x, y] => Some(Sides::new(n(x)?, n(x)?, n(y)?, n(y)?)),
            [l, r, t, b] => Some(Sides::new(n(l)?, n(r)?, n(t)?, n(b)?)),
            _ => None,
        },
        v => {
            let n = n(v)?;
            Some(Sides::new(n, n, n, n))
        }
    }
}

/// The furthest a shape coordinate may lie from the panel, in panel sizes.
const FRACTION_LIMIT: f64 = 10.0;

/// A fraction of the panel; values above 1 are percentages. Kept within a sane range, so a huge
/// number never becomes an infinite coordinate.
fn fraction(v: &Value) -> Option<f32> {
    let n = v.as_number().filter(|n| n.is_finite())?;
    let n = if n > 1.0 { n / 100.0 } else { n };
    let f = n.clamp(-FRACTION_LIMIT, FRACTION_LIMIT) as f32;
    f.is_finite().then_some(f)
}

/// `[offset, color(, opacity)]`.
fn gradient_stop(v: &Value) -> Option<(f32, Rgba)> {
    let Value::Array(a) = v else { return None };
    let offset = fraction(a.first()?)?.clamp(0.0, 1.0);
    let c = as_color(a.get(1)?)?;
    let c = a
        .get(2)
        .and_then(Value::as_number)
        .map_or(c, |o| with_opacity(c, o));
    Some((offset, c))
}

fn gradient(m: &Values) -> Option<Gradient> {
    if !flag(m, "background.gradient.enabled")? {
        return None;
    }
    let stops = match m.get("background.gradient.stop")? {
        Value::Array(a) if matches!(a.first(), Some(Value::Array(_))) => a.clone(),
        v => vec![v.clone()],
    };
    let mut stops: Vec<_> = stops.iter().filter_map(gradient_stop).collect();
    if stops.len() < 2 {
        return None;
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let nums = |key: &str| -> Option<Vec<f32>> {
        match m.get(key)? {
            Value::Array(a) => a.iter().map(fraction).collect(),
            _ => None,
        }
    };
    let shape = match (
        nums("background.gradient.radial"),
        nums("background.gradient.linear"),
    ) {
        (Some(r), _) if r.len() >= 3 => GradientShape::Radial {
            cx: r[0],
            cy: r[1],
            r: r[2],
        },
        (_, Some(l)) if l.len() == 4 => GradientShape::Linear {
            x1: l[0],
            x2: l[1],
            y1: l[2],
            y2: l[3],
        },
        _ => GradientShape::Linear {
            x1: 0.0,
            x2: 1.0,
            y1: 0.0,
            y2: 0.0,
        },
    };
    Some(Gradient { shape, stops })
}

fn radius_px(n: f64) -> f32 {
    RADIUS_PX[n.round().clamp(0.0, 3.0) as usize]
}

fn state_colors(
    m: &Values,
    base: &str,
    fallback: Option<&str>,
    default: StateColors,
) -> StateColors {
    let get = |state: &str, d: Rgba| {
        color(m, &format!("{base}.{state}"))
            .or_else(|| fallback.and_then(|f| color(m, &format!("{f}.{state}"))))
            .unwrap_or(d)
    };
    states(
        get(STATES[0], default.normal),
        get(STATES[1], default.normal_disabled),
        get(STATES[2], default.select),
        get(STATES[3], default.select_disabled),
    )
}

/// `tip.<kind> = [background, text]`.
fn tip_colors(m: &Values, kind: &str, default: TipColors) -> TipColors {
    match m.get(&format!("tip.{kind}")) {
        Some(Value::Array(a)) => TipColors {
            back: a.first().and_then(as_color).unwrap_or(default.back),
            text: a.get(1).and_then(as_color).unwrap_or(default.text),
        },
        _ => default,
    }
}

fn parse_view(name: &str) -> Option<View> {
    Some(
        match name.to_ascii_lowercase().trim_start_matches("view.") {
            "compact" => View::Compact,
            "small" => View::Small,
            "medium" => View::Medium,
            "large" => View::Large,
            "wide" => View::Wide,
            _ => return None,
        },
    )
}

/// The winning value per key, where each was set, and what could not be evaluated.
struct Collected {
    values: Values,
    sources: HashMap<String, SourceRef>,
    notes: Vec<String>,
}

/// Evaluates the override chain.
fn collect(
    project: &Project,
    scenario: &Scenario,
    system: &dyn System,
    dark: bool,
    globals: &(Vec<GlobalDecl>, HashMap<String, String>),
    deadline: Option<Instant>,
) -> Collected {
    let (decls, loc) = globals;
    let env = PreviewEnv {
        scenario,
        system,
        theme_dark: dark,
        image_colors: defaults(dark).image_colors,
    };
    let ctx = ScenarioCtx {
        scenario,
        system,
        this: None,
        loc,
        theme_dark: dark,
        image_colors: env.image_colors,
    };
    let mut ev = Evaluator::new(&ctx);
    ev.set_overall_deadline(deadline);
    for (name, value) in eval_global_vars(decls, loc, &env, deadline) {
        ev.set_var(&name, value);
    }
    let mut notes = Vec::new();
    let mut values = Values::new();
    let mut sources = HashMap::new();

    // Settings first (only the tooltip keys matter), then the theme, which wins.
    let settings = flatten_project(project, "settings")
        .into_iter()
        .filter(|a| a.assign.path.first().is_some_and(|p| p == "tip"));
    for pa in settings.chain(flatten_project(project, "theme")) {
        let out = ev.eval(&pa.assign.value);
        let key = canonical_key(&pa.assign.path);
        if let Some(why) = out.undetermined {
            let file = pa.file.file_name().unwrap_or_default().to_string_lossy();
            notes.push(format!(
                "the theme's `{key}` in {file} is left out of the preview: {why}"
            ));
            continue;
        }
        let keys: Vec<String> = if DIRECT_STATES.contains(&key.as_str()) {
            STATES.iter().map(|s| format!("{key}.{s}")).collect()
        } else {
            vec![key]
        };
        for k in keys {
            if is_reset(&out.value) {
                values.remove(&k);
            } else {
                values.insert(k.clone(), out.value.clone());
            }
            sources.insert(
                k,
                SourceRef {
                    file: pa.file.clone(),
                    range: pa.assign.range,
                },
            );
        }
    }
    Collected {
        values,
        sources,
        notes,
    }
}

/// The time one [`resolve_theme`] may spend evaluating; later values are left out with a note.
pub const THEME_BUDGET: Duration = Duration::from_millis(500);

/// The theme of `project`, evaluated within [`THEME_BUDGET`].
pub fn resolve_theme(project: &Project, scenario: &Scenario, system: &dyn System) -> ResolvedTheme {
    resolve_theme_with_budget(project, scenario, system, Some(THEME_BUDGET))
}

/// [`resolve_theme`] with an explicit time budget. `None` is no overall deadline (the
/// per-expression caps still apply), so the result does not depend on the machine's speed.
pub fn resolve_theme_with_budget(
    project: &Project,
    scenario: &Scenario,
    system: &dyn System,
    budget: Option<Duration>,
) -> ResolvedTheme {
    let dark_of = |m: &Values| {
        let name = text(m, "name").map(|n| n.to_ascii_lowercase());
        match name.as_deref() {
            Some("light" | "white") => false,
            Some("dark" | "black") => true,
            _ => flag(m, "dark").unwrap_or(scenario.dark),
        }
    };
    let deadline = budget.map(|d| Instant::now() + d);
    let globals = project_globals(project);
    let mut found = collect(project, scenario, system, scenario.dark, &globals, deadline);
    let mut dark = dark_of(&found.values);
    if dark != scenario.dark {
        // `theme.isdark` and the image colours must see the resolved mode: evaluate again.
        found = collect(project, scenario, system, dark, &globals, deadline);
        dark = dark_of(&found.values);
    }
    let m = found.values;
    let mut t = defaults(dark);
    t.sources = found.sources;
    t.notes = found.notes;

    t.view = text(&m, "view")
        .and_then(|v| parse_view(&v))
        .unwrap_or(t.view);
    let met = metrics(t.view);
    t.item_padding = met.item_padding;
    t.item_margin = met.item_margin;
    t.font_size = met.font_size;
    t.image_size = met.image_size;
    t.image_gap = met.image_gap;

    let opacity = |key: &str| num(&m, key).unwrap_or(100.0);
    let mut colors: HashMap<String, Vec<Rgba>> = HashMap::new();
    // The colour `key` with the opacity beside it.
    let mut faded = |key: &str, default: Rgba, percent: &str| {
        let c = color(&m, key).unwrap_or(default);
        colors.insert(key.to_string(), vec![c]);
        with_opacity(c, opacity(percent))
    };

    let border_default = t.border.map_or(CLEAR, |b| b.color);
    let shadow_default = t.shadow.map_or(CLEAR, |s| s.color);
    t.background = faded("background.color", t.background, "background.opacity");
    let border_color = faded("border.color", border_default, "border.opacity");
    let shadow_color = faded("shadow.color", shadow_default, "shadow.opacity");
    let separator_color = faded("separator.color", t.separator.color, "separator.opacity");
    t.tip.border = faded("tip.border", t.tip.border, "tip.opacity");
    if let Some(e) = m.get("background.effect") {
        let (first, tint) = match e {
            Value::Array(a) => {
                let pct = a.get(2).and_then(Value::as_number).unwrap_or(100.0);
                let tint = a.get(1).and_then(as_color).map(|c| with_opacity(c, pct));
                (a.first().and_then(Value::as_number), tint)
            }
            v => (v.as_number(), None),
        };
        t.background_effect = first.map_or(t.background_effect, |n| n.clamp(0.0, 5.0) as u8);
        t.effect_tint = tint;
    }

    t.gradient = gradient(&m);
    if matches!(
        t.gradient,
        Some(Gradient {
            shape: GradientShape::Radial { .. },
            ..
        })
    ) {
        let focus = matches!(
            m.get("background.gradient.radial"),
            Some(Value::Array(a)) if a.len() >= 5
        );
        if let Some(src) = focus
            .then(|| t.sources.get("background.gradient.radial").cloned())
            .flatten()
        {
            t.sources
                .insert("background.gradient.radial.focus".to_string(), src);
        }
    }

    t.item_text = state_colors(&m, "item.text", None, t.item_text);
    let back = state_colors(&m, "item.back", None, t.item_back);
    let item_opacity = opacity("item.opacity");
    t.item_back = states(
        with_opacity(back.normal, item_opacity),
        with_opacity(back.normal_disabled, item_opacity),
        with_opacity(back.select, item_opacity),
        with_opacity(back.select_disabled, item_opacity),
    );
    t.item_border = state_colors(&m, "item.border", None, t.item_border);
    t.item_radius = num(&m, "item.radius").map_or(t.item_radius, radius_px);
    t.item_padding = sides(&m, "item.padding").unwrap_or(t.item_padding);
    t.item_margin = sides(&m, "item.margin").unwrap_or(t.item_margin);
    t.item_prefix = num(&m, "item.prefix").map_or(t.item_prefix, |n| n.clamp(0.0, 2.0) as u8);

    t.border = match (t.border, flag(&m, "border.enabled").unwrap_or(true)) {
        (Some(b), true) => Some(Border {
            size: num(&m, "border.size").map_or(b.size, |n| n.clamp(0.0, 10.0) as f32),
            color: border_color,
            radius: num(&m, "border.radius").map_or(b.radius, radius_px),
        }),
        _ => None,
    };
    t.shadow = match (t.shadow, flag(&m, "shadow.enabled").unwrap_or(true)) {
        (Some(s), true) => Some(Shadow {
            size: num(&m, "shadow.size").map_or(s.size, |n| n.clamp(0.0, 30.0) as f32),
            color: shadow_color,
            offset: num(&m, "shadow.offset").map_or(s.offset, |n| n.clamp(0.0, 30.0) as f32),
        }),
        _ => None,
    };

    if let Some(n) = text(&m, "font.name").filter(|n| !n.is_empty()) {
        t.font_name = n;
    }
    if let Some(n) = num(&m, "font.size") {
        t.font_size = n.clamp(1.0, 200.0) as f32;
    }
    if let Some(n) = num(&m, "font.weight") {
        t.font_weight = n.round().clamp(1.0, 9.0) as u16 * 100;
    }
    t.font_italic = flag(&m, "font.italic").unwrap_or(t.font_italic);

    let sep = t.separator;
    t.separator = SeparatorStyle {
        size: num(&m, "separator.size").map_or(sep.size, |n| n.clamp(0.0, 40.0) as f32),
        color: separator_color,
        margin: sides(&m, "separator.margin").unwrap_or(sep.margin),
    };

    t.symbol = state_colors(&m, "symbol", None, t.symbol);
    t.chevron = state_colors(&m, "chevron", Some("symbol"), t.chevron);
    t.checkmark = state_colors(&m, "checkmark", Some("symbol"), t.checkmark);
    t.bullet = state_colors(&m, "bullet", Some("symbol"), t.bullet);

    t.image_enabled = flag(&m, "image.enabled").unwrap_or(t.image_enabled);
    if let Some(Value::Array(a)) = m.get("image.color") {
        for (slot, v) in t.image_colors.iter_mut().zip(a) {
            *slot = as_color(v).unwrap_or(*slot);
        }
    }
    for (i, slot) in t.image_colors.iter_mut().enumerate() {
        if let Some(c) = color(&m, &format!("image.color{}", i + 1)) {
            *slot = c;
        }
    }
    t.image_gap = num(&m, "image.gap").map_or(t.image_gap, |n| n.clamp(0.0, 100.0) as f32);
    t.image_size = num(&m, "image.size").map_or(t.image_size, |n| n.clamp(1.0, 256.0) as f32);
    t.image_align = num(&m, "image.align").map_or(t.image_align, |n| n.clamp(0.0, 2.0) as u8);
    t.glyph_font = text(&m, "image.glyph").filter(|g| !g.is_empty());

    t.rtl = flag(&m, "layout.rtl").unwrap_or(false);
    t.popup_align = num(&m, "layout.popup.align").map_or(0, |n| n.clamp(-20.0, 20.0) as i8);

    let tip_opacity = opacity("tip.opacity");
    let tip = &mut t.tip;
    tip.enabled = flag(&m, "tip.enabled").unwrap_or(tip.enabled);
    tip.width = num(&m, "tip.width").map_or(tip.width, |n| n.clamp(200.0, 2000.0) as f32);
    tip.radius = num(&m, "tip.radius").map_or(tip.radius, radius_px);
    tip.time = num(&m, "tip.time").map_or(tip.time, |n| n.clamp(0.0, 3600.0) as f32);
    tip.padding = sides(&m, "tip.padding").unwrap_or(tip.padding);
    for (slot, kind) in [
        (&mut tip.default, "default"),
        (&mut tip.primary, "primary"),
        (&mut tip.info, "info"),
        (&mut tip.success, "success"),
        (&mut tip.warning, "warning"),
        (&mut tip.danger, "danger"),
    ] {
        let c = tip_colors(&m, kind, *slot);
        colors.insert(format!("tip.{kind}"), vec![c.back, c.text]);
        *slot = TipColors {
            back: with_opacity(c.back, tip_opacity),
            ..c
        };
    }

    let tint = t.effect_tint.unwrap_or(colors["background.color"][0]);
    colors.insert("background.tintcolor".into(), vec![tint]);
    for (i, c) in t.image_colors.iter().enumerate() {
        colors.insert(format!("image.color{}", i + 1), vec![*c]);
    }
    colors.insert("image.color".into(), t.image_colors.to_vec());
    for (family, of) in [
        ("item.text", t.item_text),
        ("item.back", back),
        ("item.border", t.item_border),
        ("symbol", t.symbol),
        ("chevron", t.chevron),
        ("checkmark", t.checkmark),
        ("bullet", t.bullet),
    ] {
        let of = [of.normal, of.normal_disabled, of.select, of.select_disabled];
        colors.insert(family.into(), vec![of[0]]);
        for (state, c) in STATES.iter().zip(of) {
            colors.insert(format!("{family}.{state}"), vec![c]);
        }
    }
    t.colors = colors;
    t
}
