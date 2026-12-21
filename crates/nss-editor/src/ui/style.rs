//! Text colours that differ from egui's defaults, whose weak text (hints, evaluated values,
//! hidden rows) has a contrast under 3:1 on the panels.

use eframe::egui::{Color32, Context, Theme};

/// Weak text and normal text per theme. Weak text keeps at least 4.5:1 on the panel background;
/// in the dark theme normal text is raised with it, so the two still tell apart.
const DARK_WEAK: Color32 = Color32::from_gray(140);
const DARK_TEXT: Color32 = Color32::from_gray(190);
const LIGHT_WEAK: Color32 = Color32::from_gray(108);

pub(crate) fn apply(ctx: &Context) {
    ctx.style_mut_of(Theme::Dark, |s| {
        s.visuals.weak_text_color = Some(DARK_WEAK);
        s.visuals.widgets.noninteractive.fg_stroke.color = DARK_TEXT;
    });
    ctx.style_mut_of(Theme::Light, |s| {
        s.visuals.weak_text_color = Some(LIGHT_WEAK);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
