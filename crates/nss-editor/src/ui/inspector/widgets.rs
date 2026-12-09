//! The value widgets of the form: text, number, checkbox, choice, type grid, image, and the
//! highlighted expression edit. Text-like widgets show a draft while focused and commit every
//! change as typing; the others commit once per change.

use eframe::egui::{self, Button, Checkbox, ComboBox, DragValue, RichText, TextBuffer};
use nss_model::Root;
use nss_model::form::{FieldSpec, FieldState, Literal, Widget, preferred_choice_style};
use nss_model::schema::TYPE_NAMES;
use rowan::TextSize;

use super::fields::{Mode, commit, value_id};
use super::{FieldKey, FormCx, set_draft};
use crate::app::App;
use crate::document::EditKind;
use crate::highlight::{HighlightTheme, classify, layout_job};
use crate::ui::preview;

const GREEN: egui::Color32 = egui::Color32::from_rgb(0x3f, 0xb9, 0x50);
const RED: egui::Color32 = egui::Color32::from_rgb(0xe5, 0x48, 0x4d);
/// Type-grid columns.
const TYPE_COLUMNS: usize = 4;
/// The size of a rendered icon, in points.
const ICON: f32 = 18.0;

/// The widget of a field in `value` mode.
pub(super) fn value_widget(
    app: &mut App,
    ui: &mut egui::Ui,
    cx: &FormCx,
    spec: &'static FieldSpec,
    key: &FieldKey,
    state: &FieldState,
) {
    let label = format!("{} value", spec.name);
    let lit = match state {
        FieldState::Literal(l) => Some(l),
        _ => None,
    };
    match (spec.widget, lit) {
        // A text keeps its draft while focused, even when what was typed reads back as an
        // expression (`%` in a single-quoted string).
        (Widget::Text, _) | (Widget::Image, None | Some(Literal::Text(_))) => {
            let current = match lit {
                Some(Literal::Text(s)) => s.clone(),
                _ => String::new(),
            };
            if let Some(text) = text_edit(app, ui, key, &label, current, false) {
                commit(app, cx, spec, EditKind::Typing, |_| {
                    Some(FieldState::Literal(Literal::Text(text)))
                });
            }
        }
        (Widget::Image, Some(Literal::Glyph(c))) => {
            let current = format!("{:04X}", u32::from(*c));
            if let Some(text) = text_edit(app, ui, key, &label, current, true) {
                let glyph = u32::from_str_radix(text.trim().trim_start_matches("\\u"), 16)
                    .ok()
                    .and_then(char::from_u32);
                if let Some(c) = glyph {
                    commit(app, cx, spec, EditKind::Typing, |_| {
                        Some(FieldState::Literal(Literal::Glyph(c)))
                    });
                }
            }
            ui.weak("glyph (hex)");
        }
        (Widget::Number { min, max, int }, Some(Literal::Number(n))) => {
            if let Some(v) = number(ui, key, &label, *n, min, max, int) {
                commit(app, cx, spec, EditKind::Other, |_| {
                    Some(FieldState::Literal(Literal::Number(v)))
                });
            }
        }
        (Widget::Bool, Some(Literal::Bool(b, style))) => {
            let mut on = *b;
            let changed = ui
                .name_inputs(&label, |ui| ui.add(Checkbox::without_text(&mut on)))
                .changed();
            if changed {
                let style = *style;
                commit(app, cx, spec, EditKind::Other, |_| {
                    Some(FieldState::Literal(Literal::Bool(on, style)))
                });
            }
        }
        (Widget::Choice(members) | Widget::ChoiceOrInt(members), Some(lit)) => {
            choice(app, ui, cx, spec, key, &label, members, lit);
        }
        (Widget::TypeList, Some(Literal::TypeList(list))) => {
            if let Some(new) = type_grid(ui, key, list) {
                commit(app, cx, spec, EditKind::Other, |_| {
                    Some(FieldState::Literal(Literal::TypeList(new)))
                });
            }
        }
        _ => {
            ui.weak("(edit as ƒx)");
        }
    }
}

/// A single-line text edit showing the draft while focused; the new text when it changed.
fn text_edit(
    app: &mut App,
    ui: &mut egui::Ui,
    key: &FieldKey,
    label: &str,
    current: String,
    monospace: bool,
) -> Option<String> {
    let id = value_id(key);
    let mut buf = match app.inspector.drafts.get(key) {
        Some(d) if d.mode == Mode::Value => d.text.clone(),
        _ => current,
    };
    let mut edit = egui::TextEdit::singleline(&mut buf)
        .id(id)
        .desired_width(ui.available_width().clamp(80.0, 220.0));
    if monospace {
        edit = edit.font(egui::TextStyle::Monospace);
    }
    let changed = ui.name_inputs(label, |ui| ui.add(edit)).changed();
    changed.then(|| {
        set_draft(app, key, Mode::Value, buf.clone());
        buf
    })
}

/// The monospace, highlighted ƒx edit; the new text when it changed.
pub(super) fn expr_edit(
    app: &mut App,
    ui: &mut egui::Ui,
    key: &FieldKey,
    label: &str,
    current: String,
) -> Option<String> {
    let id = value_id(key);
    let mut buf = match app.inspector.drafts.get(key) {
        Some(d) if d.mode == Mode::Expr => d.text.clone(),
        _ => current,
    };
    let theme = if ui.visuals().dark_mode {
        HighlightTheme::dark()
    } else {
        HighlightTheme::light()
    };
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let mut layouter = |ui: &egui::Ui, text: &dyn TextBuffer, _wrap: f32| {
        let job = expr_job(text.as_str(), &theme, font.clone());
        ui.ctx().fonts_mut(|f| f.layout_job(job))
    };
    let edit = egui::TextEdit::singleline(&mut buf)
        .id(id)
        .code_editor()
        .desired_width(ui.available_width().clamp(120.0, 260.0))
        .layouter(&mut layouter);
    let changed = ui.name_inputs(label, |ui| ui.add(edit)).changed();
    changed.then(|| {
        set_draft(app, key, Mode::Expr, buf.clone());
        buf
    })
}

/// The highlighting of an expression: classified as the value of a declaration.
fn expr_job(text: &str, theme: &HighlightTheme, font: egui::FontId) -> egui::text::LayoutJob {
    const PREFIX: &str = "$_=";
    let shift = TextSize::of(PREFIX);
    let (root, _) = Root::parse(&format!("{PREFIX}{text}"));
    let classes: Vec<_> = classify(&root)
        .into_iter()
        .filter(|(r, _)| r.start() >= shift)
        .map(|(r, c)| (r - shift, c))
        .collect();
    layout_job(text, &classes, &[], theme, font)
}

/// A `DragValue` within the field's range. A drag commits once, on release.
fn number(
    ui: &mut egui::Ui,
    key: &FieldKey,
    label: &str,
    current: f64,
    min: Option<f64>,
    max: Option<f64>,
    int: bool,
) -> Option<f64> {
    let id = value_id(key);
    let mut v = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(current);
    let lo = min.unwrap_or(f64::MIN);
    let hi = max.unwrap_or(f64::MAX).max(lo);
    let r = ui.name_inputs(label, |ui| {
        ui.add(
            DragValue::new(&mut v)
                .range(lo..=hi)
                .speed(if int { 0.1 } else { 0.05 })
                .max_decimals(if int { 0 } else { 6 })
                // Typed digits commit once, on Enter or when focus leaves.
                .update_while_editing(false),
        )
    });
    if int {
        v = v.round();
    }
    v = v.clamp(lo, hi);
    if r.dragged() {
        ui.data_mut(|d| d.insert_temp(id, v));
        return None;
    }
    let done = r.drag_stopped() || r.changed();
    ui.data_mut(|d| d.remove::<f64>(id));
    (done && v != current).then_some(v)
}

/// A combo of the members (and for `pos`, a number).
#[allow(clippy::too_many_arguments)]
fn choice(
    app: &mut App,
    ui: &mut egui::Ui,
    cx: &FormCx,
    spec: &'static FieldSpec,
    key: &FieldKey,
    label: &str,
    members: &'static [&'static str],
    lit: &Literal,
) {
    const NUMBER: &str = "number";
    let with_number = matches!(spec.widget, Widget::ChoiceOrInt(_));
    let (shown, style) = match lit {
        Literal::Choice(text, style) => (text.clone(), Some(*style)),
        Literal::Number(_) => (NUMBER.to_string(), None),
        _ => return,
    };
    let mut picked: Option<&'static str> = None;
    ui.name_inputs(label, |ui| {
        ComboBox::from_id_salt(("inspector_combo", key))
            .selected_text(&shown)
            .show_ui(ui, |ui| {
                for m in members {
                    if ui
                        .selectable_label(m.eq_ignore_ascii_case(&shown), *m)
                        .clicked()
                    {
                        picked = Some(m);
                    }
                }
                if with_number && ui.selectable_label(style.is_none(), NUMBER).clicked() {
                    picked = Some(NUMBER);
                }
            });
    });
    if let Literal::Number(n) = lit
        && let Some(v) = number(ui, key, &format!("{label} number"), *n, None, None, true)
    {
        commit(app, cx, spec, EditKind::Other, |_| {
            Some(FieldState::Literal(Literal::Number(v)))
        });
    }
    let Some(m) = picked else { return };
    let new = match (m, style) {
        (NUMBER, None) => return,
        (NUMBER, Some(_)) => Literal::Number(0.0),
        // The member as written when it is the current one: no case-only rewrite.
        (m, Some(style)) if m.eq_ignore_ascii_case(&shown) => Literal::Choice(shown, style),
        (m, Some(style)) => Literal::Choice(m.to_string(), style),
        (m, None) => {
            let name = spec.name;
            commit(app, cx, spec, EditKind::Other, |root| {
                Some(FieldState::Literal(Literal::Choice(
                    m.to_string(),
                    preferred_choice_style(root, name),
                )))
            });
            return;
        }
    };
    commit(app, cx, spec, EditKind::Other, |_| {
        Some(FieldState::Literal(new))
    });
}

/// The type names, each off, included (green) or excluded (red, struck through). A click
/// cycles one name; the new list when one was clicked. Names keep their place and spelling.
fn type_grid(
    ui: &mut egui::Ui,
    key: &FieldKey,
    list: &[(String, bool)],
) -> Option<Vec<(String, bool)>> {
    let find = |name: &str| list.iter().position(|(n, _)| n.eq_ignore_ascii_case(name));
    let mut clicked = None;
    egui::Grid::new(("inspector_types", key)).show(ui, |ui| {
        for (i, name) in TYPE_NAMES.iter().enumerate() {
            let state = find(name).map(|i| list[i].1);
            let text = match state {
                None => RichText::new(*name),
                Some(false) => RichText::new(*name).color(GREEN),
                Some(true) => RichText::new(*name).color(RED).strikethrough(),
            };
            let hover = match state {
                None => "not listed: click to include",
                Some(false) => "included: click to exclude",
                Some(true) => "excluded: click to remove",
            };
            if ui
                .add(Button::selectable(state.is_some(), text))
                .on_hover_text(hover)
                .clicked()
            {
                clicked = Some(*name);
            }
            if (i + 1) % TYPE_COLUMNS == 0 {
                ui.end_row();
            }
        }
    });
    let name = clicked?;
    let mut new = list.to_vec();
    match find(name) {
        None => new.push((name.to_string(), false)),
        Some(i) if !new[i].1 => new[i].1 = true,
        Some(i) => {
            new.remove(i);
        }
    }
    Some(new)
}

/// The icon the selected item or menu shows in the preview.
pub(super) fn entry_icon(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    let Some(entry) = &cx.refreshed else { return };
    let range = entry.syntax().text_range();
    if let Some(icon) = app.preview.icon(app.system.as_ref(), &cx.file, range, None) {
        preview::paint_icon_in(app, ui, &icon, ICON);
    }
}

/// The icon an image declaration (named `name`) gives.
pub(super) fn decl_icon(app: &mut App, ui: &mut egui::Ui, cx: &FormCx, name: &str) {
    let Some(entry) = &cx.refreshed else { return };
    let range = entry.syntax().text_range();
    if let Some(icon) = app
        .preview
        .icon(app.system.as_ref(), &cx.file, range, Some(name))
    {
        preview::paint_icon_in(app, ui, &icon, ICON);
    }
}
