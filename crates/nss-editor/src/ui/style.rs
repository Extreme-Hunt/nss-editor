//! Text colours that differ from egui's defaults, whose weak text (hints, evaluated values,
//! hidden rows), errors, warnings and links are too faint on the panels in one or both themes.

use eframe::egui::{Color32, Context, Theme, Visuals};

/// Weak text and normal text per theme. Weak text keeps at least 4.5:1 on the panel background;
/// in the dark theme normal text is raised with it, so the two still tell apart.
const DARK_WEAK: Color32 = Color32::from_gray(140);
const DARK_TEXT: Color32 = Color32::from_gray(190);
const LIGHT_WEAK: Color32 = Color32::from_gray(108);

/// Errors, warnings, links and "yes", at least 4.5:1 too. egui's own warning and link colours do
/// in the dark theme.
const DARK_ERROR: Color32 = Color32::from_rgb(255, 105, 105);
const DARK_OK: Color32 = Color32::from_rgb(63, 185, 80);
const LIGHT_ERROR: Color32 = Color32::from_rgb(196, 0, 0);
const LIGHT_WARN: Color32 = Color32::from_rgb(158, 76, 0);
const LIGHT_LINK: Color32 = Color32::from_rgb(0, 98, 180);
const LIGHT_OK: Color32 = Color32::from_rgb(20, 122, 50);

/// The colour of a check mark, which egui's visuals have no field for.
pub(crate) fn ok_color(visuals: &Visuals) -> Color32 {
    if visuals.dark_mode { DARK_OK } else { LIGHT_OK }
}

pub(crate) fn apply(ctx: &Context) {
    ctx.style_mut_of(Theme::Dark, |s| {
        s.visuals.weak_text_color = Some(DARK_WEAK);
        s.visuals.widgets.noninteractive.fg_stroke.color = DARK_TEXT;
        s.visuals.error_fg_color = DARK_ERROR;
    });
    ctx.style_mut_of(Theme::Light, |s| {
        s.visuals.weak_text_color = Some(LIGHT_WEAK);
        s.visuals.error_fg_color = LIGHT_ERROR;
        s.visuals.warn_fg_color = LIGHT_WARN;
        s.visuals.hyperlink_color = LIGHT_LINK;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::HighlightTheme;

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

    fn contrast(a: Color32, b: Color32) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn weak_text_is_readable_in_both_themes() {
        let ctx = Context::default();
        apply(&ctx);
        for theme in [Theme::Dark, Theme::Light] {
            let v = ctx.style_of(theme).visuals.clone();
            let weak = contrast(v.weak_text_color(), v.panel_fill);
            assert!(weak >= 4.5, "{theme:?}: {weak}");
            let text = contrast(v.text_color(), v.panel_fill);
            assert!(text >= weak + 1.0, "{theme:?}: text {text}, weak {weak}");
        }
    }

    /// Every other colour text is drawn in, on every background it is drawn on: panels, windows
    /// and (hints, code in the form) text fields.
    #[test]
    fn coloured_text_is_readable_in_both_themes() {
        let ctx = Context::default();
        apply(&ctx);
        let mut faint = Vec::new();
        for (theme, code) in [
            (Theme::Dark, HighlightTheme::dark()),
            (Theme::Light, HighlightTheme::light()),
        ] {
            let v = ctx.style_of(theme).visuals.clone();
            let colors = [
                ("weak", v.weak_text_color()),
                ("error", v.error_fg_color),
                ("warning", v.warn_fg_color),
                ("link", v.hyperlink_color),
                ("ok", ok_color(&v)),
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
            for (name, c) in colors {
                for back in [v.panel_fill, v.window_fill, v.text_edit_bg_color()] {
                    let ratio = contrast(c, back);
                    if ratio < 4.5 {
                        faint.push(format!("{theme:?} {name} on {back:?}: {ratio:.2}"));
                    }
                }
            }
            // Code on a find match, and a match in the search results.
            for (name, c) in &colors[5..] {
                let ratio = contrast(*c, code.find_match);
                if ratio < 4.5 {
                    faint.push(format!("{theme:?} {name} on a match: {ratio:.2}"));
                }
            }
            let selected = contrast(v.selection.stroke.color, v.selection.bg_fill);
            assert!(selected >= 4.5, "{theme:?} selected: {selected}");
        }
        assert!(faint.is_empty(), "{faint:#?}");
    }
}
