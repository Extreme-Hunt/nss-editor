//! The app's light and dark look: every colour, size and text style the window is drawn with.
//! egui's own style is filled from them, so its widgets follow. The colours of the menu in the
//! preview are not here: they are the menu's own theme.

use eframe::egui::{
    self, Color32, Context, CornerRadius, FontFamily, FontId, Frame, RichText, Stroke, Style,
    TextStyle, Theme, ThemePreference, Visuals, containers::menu::MenuConfig, style::WidgetVisuals,
    vec2,
};

use crate::config::Look;
use crate::fonts;

/// The colours of one look. Text in any of them has a contrast of at least 4.5:1 on what it is
/// drawn on, marks and control lines 3:1.
#[derive(Debug)]
pub(crate) struct Palette {
    pub background: Color32,
    /// Behind the details of what is selected.
    pub panel: Color32,
    pub text: Color32,
    pub muted: Color32,
    /// Behind text that can be typed in.
    pub field: Color32,
    /// Around buttons and fields.
    pub control_line: Color32,
    /// Between panels and groups.
    pub hairline: Color32,
    pub focus_ring: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    /// Behind what is selected.
    pub soft_accent: Color32,
    pub hover: Color32,
    pub danger: Color32,
    /// Warnings, and what only shows sometimes.
    pub sometimes: Color32,
    pub windows_entry: Color32,
    pub behind_dialogs: Color32,
    pub string: Color32,
    pub keyword: Color32,
    pub comment: Color32,
    pub number: Color32,
}

/// `0xRRGGBB`
const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

static LIGHT: Palette = Palette {
    background: hex(0xffffff),
    panel: hex(0xf3f5f7),
    text: hex(0x16191d),
    muted: hex(0x4a535d),
    field: hex(0xffffff),
    control_line: hex(0x7a848f),
    hairline: hex(0xcdd3d9),
    focus_ring: hex(0x16191d),
    accent: hex(0x0a53a0),
    on_accent: hex(0xffffff),
    soft_accent: hex(0xdfeaf6),
    hover: hex(0xe4e7eb),
    danger: hex(0xa01c1c),
    sometimes: hex(0x8a5a00),
    windows_entry: hex(0x59636e),
    behind_dialogs: hex(0xe6eaee),
    string: hex(0x8f3a14),
    keyword: hex(0x0a53a0),
    comment: hex(0x476a35),
    number: hex(0x74359b),
};

static DARK: Palette = Palette {
    background: hex(0x1a1d21),
    panel: hex(0x23272c),
    text: hex(0xeef1f4),
    muted: hex(0xb1bac3),
    field: hex(0x121518),
    control_line: hex(0x8590a0),
    hairline: hex(0x3a4047),
    focus_ring: hex(0xffffff),
    accent: hex(0x7ab8ff),
    on_accent: hex(0x0b1c2c),
    soft_accent: hex(0x1c3f61),
    hover: hex(0x2e343a),
    danger: hex(0xffaaa5),
    sometimes: hex(0xf2c14e),
    windows_entry: hex(0xa3adb7),
    behind_dialogs: hex(0x14171a),
    string: hex(0xf0b48c),
    keyword: hex(0x8cc2ff),
    comment: hex(0xa3c08c),
    number: hex(0xd3a9ee),
};

/// The ring around the selected entry in the preview, and its edges. The same in both looks: it
/// lies on the menu's theme and a wallpaper.
pub(crate) const PREVIEW_RING: Color32 = hex(0xf2c14e);
pub(crate) const PREVIEW_RING_EDGE: Color32 = hex(0x16191d);
/// The "⚠" on a preview row, on the menu's theme as well.
pub(crate) const PREVIEW_WARNING: Color32 = hex(0xe6a000);

/// The height of buttons and fields.
const CONTROL_HEIGHT: f32 = 36.0;
const CORNERS: CornerRadius = CornerRadius::same(4);

/// The palette that goes with egui's current visuals.
pub(crate) fn palette(visuals: &Visuals) -> &'static Palette {
    if visuals.dark_mode { &DARK } else { &LIGHT }
}

/// The theme egui picks its style by for `look`.
pub(crate) fn theme(look: Look) -> ThemePreference {
    match look {
        Look::System => ThemePreference::System,
        Look::Light => ThemePreference::Light,
        Look::Dark => ThemePreference::Dark,
    }
}

pub(crate) fn subheading_style() -> TextStyle {
    TextStyle::Name("subheading".into())
}

/// `text` as the heading of a panel or a group, one step below `ui.heading`.
pub(crate) fn subheading(text: impl Into<String>) -> RichText {
    RichText::new(text).text_style(subheading_style())
}

/// The one button that matters most where it is: filled with the accent colour.
pub(crate) fn primary(style: &mut Style) {
    let p = palette(&style.visuals);
    let w = &mut style.visuals.widgets;
    for state in [&mut w.inactive, &mut w.hovered, &mut w.active] {
        state.weak_bg_fill = p.accent;
        state.fg_stroke.color = p.on_accent;
    }
    w.inactive.bg_stroke = Stroke::NONE;
}

/// Menus: egui's own style for them also takes the ring off the entry with the keyboard focus. Every
/// menu gets this one: `Popup::style`, or [`menu_config`] for one behind a `MenuButton`.
///
/// Entries have no line until they are pointed at. Boxes to tick would lose theirs with it, so a
/// menu that has any calls [`outline_marks`].
pub(crate) fn menu(style: &mut Style) {
    style.spacing.button_padding = vec2(2.0, 0.0);
    let entry = &mut style.visuals.widgets.inactive;
    entry.weak_bg_fill = Color32::TRANSPARENT;
    entry.bg_stroke = Stroke::NONE;
}

/// [`menu`] for the menus of a `MenuBar` or a `MenuButton`.
pub(crate) fn menu_config() -> MenuConfig {
    MenuConfig::new().style(menu)
}

/// The line around check boxes, radio buttons and the current choice in a [`menu`]. egui draws
/// plain entries with the same colours, so only around the part that has these.
pub(crate) fn outline_marks(style: &mut Style) {
    let line = Stroke::new(1.0, palette(&style.visuals).control_line);
    style.visuals.widgets.inactive.bg_stroke = line;
}

/// Adds `slider`. egui fills its track with the colour of boxes to tick, which hardly shows and,
/// unlike a box, the track has no line around it.
pub(crate) fn add_slider(ui: &mut egui::Ui, slider: egui::Slider<'_>) -> egui::Response {
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        visuals.widgets.inactive.bg_fill = palette(visuals).control_line;
        ui.add(slider)
    })
    .inner
}

/// The frame of the panel with the details of what is selected.
pub(crate) fn details_frame(style: &Style) -> Frame {
    Frame::side_top_panel(style)
        // On the right, the scroll bar has room of its own.
        .inner_margin(egui::Margin {
            left: 16,
            right: 8,
            top: 14,
            bottom: 14,
        })
        .fill(palette(&style.visuals).panel)
}

fn luminance(c: Color32) -> f32 {
    let f = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

/// How much two colours differ, from 1 to 21.
fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `color` for a mark on `back`, or `instead` where it would hardly show.
pub(crate) fn legible_mark(color: Color32, back: Color32, instead: Color32) -> Color32 {
    if contrast(color, back) >= 3.0 {
        color
    } else {
        instead
    }
}

/// The three colours of the menu's icons, for one drawn on `back` in `look`, by a text in `text`.
/// `menu` is what they were made for: lines, an accent, and a fill as the menu behind them.
pub(crate) fn icon_colors(
    [line, accent, fill]: [Color32; 3],
    menu: Color32,
    [back, text]: [Color32; 2],
    look: &Palette,
) -> [Color32; 3] {
    let line = legible_mark(line, back, text);
    let own = legible_mark(accent, back, text);
    // Where the window's accent is the row's, or its text: a softer text.
    let accents = [own, look.accent, text.lerp_to_gamma(back, 0.35)];
    let is_apart = |c: &Color32| *c != line && contrast(*c, back) >= 3.0;
    let accent = accents.into_iter().find(is_apart).unwrap_or(own);
    let is_see_through = contrast(fill, menu) < 3.0 || contrast(fill, line) < 3.0;
    [line, accent, if is_see_through { back } else { fill }]
}

/// Sets the fonts and both looks; which one shows is egui's theme preference.
pub(crate) fn apply(ctx: &Context) {
    let semibold = fonts::set_ui_fonts(ctx);
    ctx.style_mut_of(Theme::Light, |s| fill(s, &LIGHT, &semibold));
    ctx.style_mut_of(Theme::Dark, |s| fill(s, &DARK, &semibold));
}

/// Keeps the tooltips in the window: egui lets them be 500 wide in any.
pub(crate) fn fit_tooltips(ctx: &Context) {
    // The rest is their frame and some room beside it.
    let width = (ctx.content_rect().width() - 40.0).clamp(0.0, 500.0);
    if ctx.global_style().spacing.tooltip_width != width {
        ctx.all_styles_mut(|s| s.spacing.tooltip_width = width);
    }
}

fn fill(style: &mut Style, p: &Palette, semibold: &FontFamily) {
    style.text_styles = [
        (TextStyle::Small, FontId::proportional(13.0)),
        (TextStyle::Body, FontId::proportional(14.0)),
        (TextStyle::Button, FontId::proportional(14.0)),
        (TextStyle::Monospace, FontId::monospace(13.0)),
        (TextStyle::Heading, FontId::new(18.0, semibold.clone())),
        (subheading_style(), FontId::new(14.0, semibold.clone())),
    ]
    .into();

    let spacing = &mut style.spacing;
    spacing.interact_size.y = CONTROL_HEIGHT;
    // So high that text is in the middle of a field too: egui puts it at the top.
    spacing.button_padding = vec2(10.0, 8.0);
    spacing.icon_width = 16.0;
    spacing.icon_width_inner = 10.0;
    spacing.icon_spacing = 6.0;

    let widget = |back: Color32, line: Stroke| WidgetVisuals {
        weak_bg_fill: back,
        bg_fill: back,
        bg_stroke: line,
        corner_radius: CORNERS,
        fg_stroke: Stroke::new(1.5, p.text),
        expansion: 0.0,
    };
    let v = &mut style.visuals;
    let line = Stroke::new(1.0, p.control_line);
    v.widgets.noninteractive = widget(p.background, Stroke::new(1.0, p.hairline));
    v.widgets.inactive = WidgetVisuals {
        // Check boxes have to stand out from the panel.
        bg_fill: p.hover,
        ..widget(p.background, line)
    };
    v.widgets.hovered = widget(p.hover, line);
    // Pressed, or it has the keyboard focus.
    v.widgets.active = widget(p.soft_accent, Stroke::new(2.0, p.focus_ring));
    v.widgets.open = widget(p.soft_accent, line);
    v.selection.bg_fill = p.soft_accent;
    // Also the outline of the field being typed in.
    v.selection.stroke = Stroke::new(2.0, p.focus_ring);

    v.panel_fill = p.background;
    v.window_fill = p.background;
    v.window_stroke = line;
    v.window_corner_radius = CORNERS;
    v.menu_corner_radius = CORNERS;
    v.extreme_bg_color = p.field;
    v.faint_bg_color = p.panel;
    v.weak_text_color = Some(p.muted);
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.sometimes;
    v.error_fg_color = p.danger;
    v.text_cursor.stroke.color = p.text;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::HighlightTheme;

    /// Icons in the menu's colours are made for its own background.
    #[test]
    fn a_menus_colours_show_on_the_window() {
        let (white, black) = (hex(0xffffff), hex(0x000000));
        for look in [&LIGHT, &DARK] {
            for (back, text) in [
                (look.background, look.text),
                (look.soft_accent, look.text),
                (look.accent, look.on_accent),
                (look.panel, look.text),
            ] {
                for color in [white, black, hex(0x0a53a0), hex(0x60cdff)] {
                    let shown = legible_mark(color, back, text);
                    assert!(contrast(shown, back) >= 3.0, "{color:?} on {back:?}");
                    assert!(shown == color || shown == text);
                }
            }
        }
        assert_eq!(legible_mark(black, white, LIGHT.text), black);
    }

    /// An icon keeps its parts apart where it is drawn on the window: the lines and the accent show,
    /// and the fill lets both be seen.
    #[test]
    fn the_parts_of_an_icon_stay_apart() {
        let menus = [
            // The two of Windows 11.
            ([0x000000, 0x0067c0, 0xf9f9f9], 0xf9f9f9),
            ([0xffffff, 0x60cdff, 0x2c2c2c], 0x2c2c2c),
            // One whose third colour is no background.
            ([0x4c4f69, 0x1e66f5, 0xdf8e1d], 0xeff1f5),
        ];
        let mut found = Vec::new();
        for (name, look) in PALETTES {
            for (on, back, text) in [
                ("window", look.background, look.text),
                ("panel", look.panel, look.text),
                ("chosen", look.soft_accent, look.text),
                ("accent", look.accent, look.on_accent),
            ] {
                for (colors, menu) in menus {
                    let [line, accent, fill] =
                        icon_colors(colors.map(hex), hex(menu), [back, text], look);
                    let mut check = |what: &str, is_good: bool| {
                        if !is_good {
                            found.push(format!("{name}, {on}, {:06x}: {what}", colors[0]));
                        }
                    };
                    check("line on the row", contrast(line, back) >= 3.0);
                    check("accent on the row", contrast(accent, back) >= 3.0);
                    check("line on the fill", contrast(line, fill) >= 3.0);
                    check("line and accent are one", line != accent);
                }
            }
        }
        assert!(found.is_empty(), "{}", found.join("\n"));
        // On the menu's own background they are as they were.
        for (colors, menu) in &menus[..2] {
            let own = colors.map(hex);
            let row = [hex(*menu), own[0]];
            assert_eq!(icon_colors(own, hex(*menu), row, &LIGHT), own);
        }
    }

    const PALETTES: [(&str, &Palette); 2] = [("light", &LIGHT), ("dark", &DARK)];

    /// The pairs of `front` and `back` below `least`, as text.
    fn faint(
        look: &str,
        front: &[(&str, Color32)],
        back: &[(&str, Color32)],
        least: f32,
    ) -> Vec<String> {
        let mut out = Vec::new();
        for (name, f) in front {
            for (on, b) in back {
                let ratio = contrast(*f, *b);
                if ratio < least {
                    out.push(format!("{look}: {name} on {on}: {ratio:.2}"));
                }
            }
        }
        out
    }

    #[test]
    fn both_palettes_are_readable() {
        let mut found = Vec::new();
        for (look, p) in PALETTES {
            let still = [
                ("background", p.background),
                ("panel", p.panel),
                ("field", p.field),
            ];
            let pointed = [("hover", p.hover), ("soft accent", p.soft_accent)];
            let everywhere = [&still[..], &pointed[..]].concat();
            let text = [
                ("text", p.text),
                ("muted", p.muted),
                ("accent", p.accent),
                ("danger", p.danger),
                ("sometimes", p.sometimes),
                ("Windows entry", p.windows_entry),
            ];
            found.extend(faint(look, &text, &everywhere, 4.5));
            let on_accent = [("on accent", p.on_accent)];
            found.extend(faint(look, &on_accent, &[("accent", p.accent)], 4.5));
            let marks = [("control line", p.control_line), ("ring", p.focus_ring)];
            found.extend(faint(look, &marks, &still, 3.0));
        }
        assert!(found.is_empty(), "{found:#?}");
        let ring = contrast(PREVIEW_RING, PREVIEW_RING_EDGE);
        assert!(ring >= 3.0, "the ring on its edge: {ring}");
    }

    #[test]
    fn weak_text_differs_from_text_in_both_looks() {
        for (look, p) in PALETTES {
            let (text, weak) = (
                contrast(p.text, p.background),
                contrast(p.muted, p.background),
            );
            assert!(text >= weak + 1.0, "{look}: text {text}, weak {weak}");
        }
    }

    /// egui's own menu style takes these lines away; what is left is 1.2:1.
    #[test]
    fn marks_in_menus_are_clear_in_both_looks() {
        let ctx = Context::default();
        apply(&ctx);
        let mut found = Vec::new();
        for (look, theme) in [("light", Theme::Light), ("dark", Theme::Dark)] {
            let mut style = (*ctx.style_of(theme)).clone();
            menu(&mut style);
            assert!(style.visuals.widgets.inactive.bg_stroke.is_empty());
            outline_marks(&mut style);
            let w = &style.visuals.widgets;
            assert!(w.active.bg_stroke.width >= 2.0, "{look}: the focus ring");
            let lines = [
                ("a box", w.inactive.bg_stroke),
                ("a box pointed at", w.hovered.bg_stroke),
                ("the focus", w.active.bg_stroke),
                ("an open submenu", w.open.bg_stroke),
            ];
            assert!(lines.iter().all(|(_, line)| line.width >= 1.0));
            let lines = lines.map(|(name, line)| (name, line.color));
            found.extend(faint(
                look,
                &lines,
                &[("a menu", style.visuals.window_fill)],
                3.0,
            ));
        }
        assert!(found.is_empty(), "{found:#?}");
    }

    /// Every colour egui's widgets and the code are drawn in, on every background they are drawn
    /// on: panels, windows, the details, and (hints, code in the form) text fields.
    #[test]
    fn coloured_text_is_readable_in_both_looks() {
        let ctx = Context::default();
        apply(&ctx);
        let mut found = Vec::new();
        for (look, theme) in [("light", Theme::Light), ("dark", Theme::Dark)] {
            let v = ctx.style_of(theme).visuals.clone();
            let code = HighlightTheme::of(&v);
            let widgets = [
                ("text", v.text_color()),
                ("weak", v.weak_text_color()),
                ("error", v.error_fg_color),
                ("warning", v.warn_fg_color),
                ("link", v.hyperlink_color),
            ];
            let code_colors = [
                ("code", code.plain),
                ("comment", code.comment),
                ("string", code.string),
                ("number", code.number),
                ("color", code.color),
                ("keyword", code.keyword),
                ("property", code.property),
                ("key", code.key),
                ("variable", code.variable),
                ("operator", code.operator),
                ("punctuation", code.punct),
                ("code error", code.error),
                ("line number", code.line_number),
                ("current line number", code.line_number_current),
            ];
            let backs = [
                ("a panel", v.panel_fill),
                ("a window", v.window_fill),
                ("the details", palette(&v).panel),
                ("a field", v.text_edit_bg_color()),
            ];
            let all = [&widgets[..], &code_colors[..]].concat();
            found.extend(faint(look, &all, &backs, 4.5));
            // Code on a find match, and a match in the search results; selected code.
            let marked = [
                ("a match", code.find_match),
                ("a selection", v.selection.bg_fill),
            ];
            found.extend(faint(look, &code_colors, &marked, 4.5));
            for (state, w) in [
                ("at rest", v.widgets.inactive),
                ("hovered", v.widgets.hovered),
                ("active", v.widgets.active),
                ("open", v.widgets.open),
            ] {
                let text = [(state, w.text_color())];
                let backs = [("its button", w.weak_bg_fill), ("its box", w.bg_fill)];
                found.extend(faint(look, &text, &backs, 4.5));
            }
            let selected = [("selected", v.selection.stroke.color)];
            found.extend(faint(look, &selected, &[("it", v.selection.bg_fill)], 4.5));
        }
        assert!(found.is_empty(), "{found:#?}");
    }
}
