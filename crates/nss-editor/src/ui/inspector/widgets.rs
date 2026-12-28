//! The value widgets of the form: text, number, checkbox, choice, type grid, image, colour,
//! sides and colour list, and the highlighted expression edit. Text-like widgets show a draft
//! while focused and commit every change as typing, as do typed numbers (what is typed is always
//! in the document when it is saved) and drags in the theme and settings forms (one undo step per
//! drag); the others commit once per change.

use eframe::egui::color_picker::Alpha;
use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::text_edit::TextEditState;
use eframe::egui::{
    self, Atom, Button, Checkbox, Color32, ComboBox, FontSelection, RichText, Slider, vec2,
};
use eframe::egui::{Response, TextBuffer};
use nss_model::complete::Owner;
use nss_model::edit::EditError;
use nss_model::form::{FieldState, Literal, Widget, preferred_choice_style};
use nss_model::keys::key_fields;
use nss_model::literal::parse_color;
use nss_model::locate::entry_starting_at;
use nss_model::schema::TYPE_NAMES;
use nss_model::{Entry, Root};
use rowan::TextSize;

use super::fields::{Mode, value_id};
use super::places::{no_mark, yes_mark};
use super::rows::{focus_editor, text_width};
use super::{FieldKey, FormCx, set_draft, settle_draft, unapplied};
use crate::app::App;
use crate::document::EditKind;
use crate::highlight::{HighlightTheme, classify, layout_job};
use crate::ui::color_button;
use crate::ui::complete;
use crate::ui::direction::in_field;
use crate::ui::number::NumberField;
use crate::ui::preview;
use crate::ui::style::add_slider;

/// The size of the mark of a type in the grid.
const MARK: f32 = 12.0;
/// The size of a rendered icon, in points.
const ICON: f32 = 18.0;
/// What follows an image field on its line: the "…" button and the icon.
pub(super) const AFTER_IMAGE: f32 = 64.0;
/// The "glyph (hex)" label after a glyph's field.
const AFTER_GLYPH: f32 = 84.0;

/// The field's new state, planned on the live parse.
pub(super) type Planned = Box<dyn FnOnce(&Root) -> Option<FieldState>>;

/// A change a widget asks for: how it is committed, and what the field becomes.
pub(super) struct Change {
    pub kind: EditKind,
    pub new: Planned,
}

impl Change {
    pub(super) fn to(kind: EditKind, lit: Literal) -> Change {
        Change {
            kind,
            new: Box::new(move |_| Some(FieldState::Literal(lit))),
        }
    }
}

/// How a number is edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Numbers {
    /// A field: a drag commits once, on release (item properties).
    OnRelease,
    /// A slider over the range (a field when unbounded) committed while dragged, one undo
    /// step per drag (theme and settings keys).
    Live,
}

/// The widget of a field (property `name`, or a key) in `value` mode; the change asked for.
pub(super) fn value_widget(
    app: &mut App,
    ui: &mut egui::Ui,
    name: &'static str,
    widget: Widget,
    key: &FieldKey,
    state: &FieldState,
    numbers: Numbers,
) -> Option<Change> {
    let label = format!("{name} value");
    let lit = match state {
        FieldState::Literal(l) => Some(l),
        _ => None,
    };
    match (widget, lit) {
        // A text keeps its draft while focused, even when what was typed reads back as an
        // expression (`%` in a single-quoted string).
        (Widget::Text, _) | (Widget::Image, None | Some(Literal::Text(_))) => {
            let current = match lit {
                Some(Literal::Text(s)) => s.clone(),
                _ => String::new(),
            };
            let after = if matches!(widget, Widget::Image) {
                AFTER_IMAGE
            } else {
                0.0
            };
            let text = text_edit(app, ui, key, &label, current, false, after)?;
            Some(Change::to(EditKind::Typing, Literal::Text(text)))
        }
        (Widget::Image, Some(Literal::Glyph(c))) => {
            let current = format!("{:04X}", u32::from(*c));
            let after = AFTER_IMAGE + AFTER_GLYPH;
            let text = text_edit(app, ui, key, &label, current, true, after);
            ui.weak("glyph (hex)");
            let glyph = u32::from_str_radix(text?.trim().trim_start_matches("\\u"), 16)
                .ok()
                .and_then(char::from_u32);
            let Some(glyph) = glyph else {
                let why = "this is not the hex code of a character";
                settle_draft(app, ui, key, Err(EditError::InvalidValue(why.into())));
                return None;
            };
            Some(Change::to(EditKind::Typing, Literal::Glyph(glyph)))
        }
        (Widget::Number { min, max, int }, Some(Literal::Number(n))) => match numbers {
            Numbers::OnRelease => {
                let (kind, v) = number(app, ui, key, &label, *n, min, max, int)?;
                Some(Change::to(kind, Literal::Number(v)))
            }
            Numbers::Live => {
                let v = live_number(app, ui, key, &label, *n, min, max, int)?;
                Some(Change::to(EditKind::Typing, Literal::Number(v)))
            }
        },
        (Widget::Bool, Some(Literal::Bool(b, style))) => {
            let mut on = *b;
            // Its place is a square as high as a field, with the box in the middle: below a label
            // that sticks out, so that the box starts where the label does.
            let s = ui.spacing();
            let (size, box_size) = (s.interact_size.y, s.icon_width);
            let out = match ui.layout().main_dir() {
                egui::Direction::LeftToRight => (size - box_size) / 2.0,
                _ => 0.0,
            };
            let (_, place) = ui.allocate_space(egui::vec2(size - out, size));
            let place = place.with_min_x(place.left() - out);
            let r = ui
                .new_child(egui::UiBuilder::new().max_rect(place))
                .name_inputs(&label, |ui| ui.add(Checkbox::without_text(&mut on)));
            focus_editor(app, ui, key, &r);
            r.changed()
                .then(|| Change::to(EditKind::Other, Literal::Bool(on, *style)))
        }
        (Widget::Choice(members) | Widget::ChoiceOrInt(members), Some(lit)) => {
            choice(app, ui, name, widget, key, &label, members, lit)
        }
        (Widget::TypeList, Some(Literal::TypeList(list))) => {
            let new = type_grid(app, ui, key, list)?;
            Some(Change::to(EditKind::Other, Literal::TypeList(new)))
        }
        (Widget::Color, Some(Literal::Color(c))) => {
            let new = color_field(app, ui, key, &label, c)?;
            Some(Change::to(EditKind::Typing, Literal::Color(new)))
        }
        (Widget::ColorList(_), Some(Literal::Colors(list))) => {
            let mut new = None;
            for (i, c) in list.iter().enumerate() {
                if let Some(c) = color_field(app, ui, key, &format!("{label} {}", i + 1), c) {
                    let mut list = list.clone();
                    list[i] = c;
                    new = Some(list);
                }
            }
            Some(Change::to(EditKind::Typing, Literal::Colors(new?)))
        }
        (Widget::Sides, Some(Literal::Sides(v))) => sides(app, ui, key, &label, v),
        (Widget::Gradient, Some(Literal::Stops(stops))) => {
            super::gradient::editor(app, ui, key, stops)
        }
        _ => {
            ui.weak("(edit as ƒx)");
            None
        }
    }
}

/// A colour button opening egui's picker (with alpha); the new colour, `#rrggbbaa`, when the
/// picker changed it. Changes while the picker is open commit as typing: opening it starts a
/// new undo step. A token egui cannot show is left to ƒx.
pub(super) fn color_field(
    app: &mut App,
    ui: &mut egui::Ui,
    key: &FieldKey,
    label: &str,
    current: &str,
) -> Option<String> {
    let Some([r, g, b, a]) = parse_color(current) else {
        ui.weak("(edit as ƒx)");
        return None;
    };
    let mut color = Color32::from_rgba_unmultiplied(r, g, b, a);
    let response = color_button(ui, &mut color, Alpha::OnlyBlend);
    let name = label.to_string();
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label(name));
    focus_editor(app, ui, key, &response);
    if response.clicked() {
        app.end_typing();
    }
    if !response.changed() {
        return None;
    }
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    Some(format!("#{r:02x}{g:02x}{b:02x}{a:02x}"))
}

/// A number over the field's range: a slider (with a box to type the value) when bounded, a
/// field otherwise. The new value on every change; a new drag starts a new undo step.
#[expect(clippy::too_many_arguments)]
fn live_number(
    app: &mut App,
    ui: &mut egui::Ui,
    key: &FieldKey,
    label: &str,
    current: f64,
    min: Option<f64>,
    max: Option<f64>,
    int: bool,
) -> Option<f64> {
    let lo = min.unwrap_or(f64::MIN);
    let hi = max.unwrap_or(f64::MAX).max(lo);
    let mut v = current;
    let typed = |ui: &mut egui::Ui, v: &mut f64| {
        let field = NumberField::new(v, 0.1).whole(int).decimals(2);
        ui.add(field.range(lo..=hi))
    };
    // A new drag, a click on the slider or typing into a box starts a new undo step.
    let starts = |r: &Response| r.drag_started() || r.clicked() || r.gained_focus();
    let (response, new_step): (Response, bool) = match (min, max) {
        (Some(lo), Some(hi)) => {
            let mut slider = Slider::new(&mut v, lo..=hi).show_value(false);
            if int {
                slider = slider.integer();
            }
            let slid = ui.name_inputs(label, |ui| add_slider(ui, slider));
            let boxed = ui.name_inputs(format!("{label} number"), |ui| typed(ui, &mut v));
            focus_editor(app, ui, key, &slid);
            let new_step = starts(&slid) || starts(&boxed);
            (slid | boxed, new_step)
        }
        _ => {
            let r = ui.name_inputs(label, |ui| typed(ui, &mut v));
            focus_editor(app, ui, key, &r);
            let new_step = starts(&r);
            (r, new_step)
        }
    };
    if new_step {
        app.end_typing();
    }
    // Only what the user changed is rounded and written: looking never edits.
    if !response.changed() {
        return None;
    }
    v = if int {
        v.round()
    } else {
        (v * 100.0).round() / 100.0
    };
    v = v.clamp(lo, hi);
    (v != current).then_some(v)
}

/// `n`, `[x, y]` or `[l, r, t, b]`: an arity selector and one field per number.
fn sides(
    app: &mut App,
    ui: &mut egui::Ui,
    key: &FieldKey,
    label: &str,
    v: &[f64],
) -> Option<Change> {
    let mut change = None;
    for (n, text) in [(1, "n"), (2, "x,y"), (4, "l,r,t,b")] {
        let selected = v.len() == n;
        if ui.add(Button::selectable(selected, text)).clicked() && !selected {
            change = Some(Change::to(EditKind::Other, Literal::Sides(arity(v, n))));
        }
    }
    for (i, x) in v.iter().enumerate() {
        let mut x2 = *x;
        let response = ui.name_inputs(format!("{label} {}", i + 1), |ui| {
            ui.add(NumberField::new(&mut x2, 0.1).decimals(2))
        });
        focus_editor(app, ui, key, &response);
        if response.drag_started() || response.clicked() || response.gained_focus() {
            app.end_typing();
        }
        if response.changed() && x2 != *x {
            let mut new = v.to_vec();
            new[i] = (x2 * 100.0).round() / 100.0;
            change = Some(Change::to(EditKind::Typing, Literal::Sides(new)));
        }
    }
    change
}

/// `v` as `n` numbers: `[x, y]` is left and right `x`, top and bottom `y`.
fn arity(v: &[f64], n: usize) -> Vec<f64> {
    let (x, y) = match v {
        [n] => (*n, *n),
        [x, y] => (*x, *y),
        [l, _, t, _] => (*l, *t),
        _ => (0.0, 0.0),
    };
    match n {
        1 => vec![x],
        2 => vec![x, y],
        _ => vec![x, x, y, y],
    }
}

/// The width of a text field that leaves `after` for what follows it on its line.
fn field_width(ui: &egui::Ui, after: f32) -> f32 {
    (ui.available_width() - after).max(80.0)
}

/// A single-line text edit showing the draft while focused; the new text when it changed. It
/// fills its line but for `after`.
pub(super) fn text_edit(
    app: &mut App,
    ui: &mut egui::Ui,
    key: &FieldKey,
    label: &str,
    current: String,
    monospace: bool,
    after: f32,
) -> Option<String> {
    let id = value_id(key);
    let mut buf = match app.here.inspector.drafts.get(key) {
        Some(d) if d.mode == Mode::Value => d.text.clone(),
        _ => current,
    };
    let font = match monospace {
        true => FontSelection::from(egui::TextStyle::Monospace),
        false => FontSelection::Default,
    };
    let mut layouter = in_field(font.clone());
    let edit = egui::TextEdit::singleline(&mut buf)
        .id(id)
        .font(font)
        .align(egui::Align2::LEFT_CENTER)
        .desired_width(field_width(ui, after))
        .layouter(&mut layouter);
    let response = ui.name_inputs(label, |ui| ui.add(edit));
    focus_editor(app, ui, key, &response);
    mark_unapplied(app, ui, key, &response);
    response.changed().then(|| {
        set_draft(app, key, Mode::Value, buf.clone());
        buf
    })
}

/// Selects all the text of the field `id`, which has the focus and was drawn: what is typed next
/// takes its place.
pub(super) fn select_all(ctx: &egui::Context, id: egui::Id) {
    let mut state = TextEditState::load(ctx, id).unwrap_or_default();
    let all = CCursorRange::two(CCursor::new(0), CCursor::new(usize::MAX));
    state.cursor.set_char_range(Some(all));
    state.store(ctx, id);
}

/// Outlines the field `response` while its text is not applied (the row says why).
fn mark_unapplied(app: &App, ui: &egui::Ui, key: &FieldKey, response: &Response) {
    if unapplied(app, key).is_some() {
        let stroke = egui::Stroke::new(1.0, ui.visuals().error_fg_color);
        ui.painter()
            .rect_stroke(response.rect, 2.0, stroke, egui::StrokeKind::Inside);
    }
}

/// The monospace, highlighted ƒx edit; the new text to commit when it changed (not when it is
/// back to what is written, `current`). It fills its line but for `after`; `hint` is in it while
/// it is empty.
pub(super) fn expr_edit(
    app: &mut App,
    ui: &mut egui::Ui,
    key: &FieldKey,
    label: &str,
    current: String,
    after: f32,
    hint: &'static str,
) -> Option<String> {
    let id = value_id(key);
    let mut buf = match app.here.inspector.drafts.get(key) {
        Some(d) if d.mode == Mode::Expr => d.text.clone(),
        _ => current.clone(),
    };
    let accepted = complete::accept_in_field(app, ui, id, &mut buf);
    let theme = HighlightTheme::of(ui.visuals());
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let mut layouter = |ui: &egui::Ui, text: &dyn TextBuffer, _wrap: f32| {
        let job = expr_job(text.as_str(), &theme, font.clone());
        ui.ctx().fonts_mut(|f| f.layout_job(job))
    };
    let edit = egui::TextEdit::singleline(&mut buf)
        .id(id)
        // `code_editor` would keep Tab in it.
        .font(egui::TextStyle::Monospace)
        .hint_text(hint)
        .align(egui::Align2::LEFT_CENTER)
        .desired_width(field_width(ui, after))
        .layouter(&mut layouter);
    let output = edit.show(ui);
    // Its hint would pass for its name.
    ui.ctx().accesskit_node_builder(id, |n| n.set_label(label));
    let response = &output.response.response;
    focus_editor(app, ui, key, response);
    mark_unapplied(app, ui, key, response);
    if response.has_focus() || app.complete.concerns(id) {
        let owner = value_owner(app, key);
        complete::show_in_field(app, ui, &key.file, owner, &output, &buf);
    }
    if !accepted && !response.changed() {
        return None;
    }
    set_draft(app, key, Mode::Expr, buf.clone());
    if buf.trim() == current.trim() {
        settle_draft(app, ui, key, Ok(()));
        return None;
    }
    Some(buf)
}

/// Whose value the field `key` writes, for completion.
fn value_owner(app: &mut App, key: &FieldKey) -> Owner<'static> {
    let Some(start) = key.start else {
        let of = |section: &str| key_fields(section).iter().any(|f| f.key == key.name);
        return Owner::Key {
            section: if of("settings") { "settings" } else { "theme" },
            key: key.name,
        };
    };
    let doc = app.ws.as_mut().and_then(|ws| ws.doc_mut(&key.file));
    match doc.and_then(|d| entry_starting_at(&d.parsed().root, start)) {
        Some(e) if !matches!(e, Entry::VarDecl(_) | Entry::ImageDecl(_)) => Owner::Property {
            kind: e.kind_name(),
            name: key.name,
        },
        _ => Owner::Declaration,
    }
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

/// A field within the property's range; the new value and how to commit it. A drag commits
/// once, on release; what is typed, as it is typed.
#[expect(clippy::too_many_arguments)]
fn number(
    app: &mut App,
    ui: &mut egui::Ui,
    key: &FieldKey,
    label: &str,
    current: f64,
    min: Option<f64>,
    max: Option<f64>,
    int: bool,
) -> Option<(EditKind, f64)> {
    let id = value_id(key);
    let mut v = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(current);
    let lo = min.unwrap_or(f64::MIN);
    let hi = max.unwrap_or(f64::MAX).max(lo);
    let r = ui.name_inputs(label, |ui| {
        let drag = if int { 0.1 } else { 0.05 };
        ui.add(NumberField::new(&mut v, drag).whole(int).range(lo..=hi))
    });
    focus_editor(app, ui, key, &r);
    if int {
        v = v.round();
    }
    v = v.clamp(lo, hi);
    if r.dragged() {
        ui.data_mut(|d| d.insert_temp(id, v));
        return None;
    }
    let kind = if r.has_focus() {
        EditKind::Typing
    } else {
        EditKind::Other
    };
    let done = r.drag_stopped() || r.changed();
    ui.data_mut(|d| d.remove::<f64>(id));
    (done && v != current).then_some((kind, v))
}

/// What a choice of an integer is called among the members.
const NUMBER: &str = "number";

/// What `member` of the field `name` means, where Shell's word doesn't say it.
pub(super) fn choice_words(name: &str, member: &str) -> Option<&'static str> {
    (name == "pos").then_some(())?;
    Some(match &*member.to_ascii_lowercase() {
        "auto" => "Automatic",
        "top" => "First",
        "middle" => "In the middle",
        "bottom" => "Last",
        NUMBER => "At a number",
        _ => return None,
    })
}

/// A combo of the members (and for `pos`, a number); the change picked.
#[expect(clippy::too_many_arguments)]
fn choice(
    app: &mut App,
    ui: &mut egui::Ui,
    name: &'static str,
    widget: Widget,
    key: &FieldKey,
    label: &str,
    members: &'static [&'static str],
    lit: &Literal,
) -> Option<Change> {
    let with_number = matches!(widget, Widget::ChoiceOrInt(_));
    let (shown, style) = match lit {
        Literal::Choice(text, style) => (text.clone(), Some(*style)),
        Literal::Number(_) => (NUMBER.to_string(), None),
        _ => return None,
    };
    let mut picked: Option<&'static str> = None;
    let words = |member: &str| choice_words(name, member).map(str::to_string);
    let selected = words(&shown).unwrap_or_else(|| shown.clone());
    let r = ui.name_inputs(label, |ui| {
        ComboBox::from_id_salt(("inspector_combo", key))
            .selected_text(selected)
            .show_ui(ui, |ui| {
                for m in members {
                    let text = words(m).unwrap_or_else(|| m.to_string());
                    let r = ui.selectable_label(m.eq_ignore_ascii_case(&shown), text);
                    if r.clicked() {
                        picked = Some(m);
                    }
                    if words(m).is_some() {
                        r.on_hover_text(format!("{name}={m}"));
                    }
                }
                let number = words(NUMBER).unwrap_or_else(|| NUMBER.into());
                if with_number && ui.selectable_label(style.is_none(), number).clicked() {
                    picked = Some(NUMBER);
                }
            })
            .response
    });
    focus_editor(app, ui, key, &r);
    if words(&shown).is_some() && style.is_some() {
        r.on_hover_text(format!("{name}={shown}"));
    }
    if let Literal::Number(n) = lit
        && let Some((kind, v)) = number(
            app,
            ui,
            key,
            &format!("{label} number"),
            *n,
            None,
            None,
            true,
        )
    {
        return Some(Change::to(kind, Literal::Number(v)));
    }
    let new = match (picked?, style) {
        (NUMBER, None) => return None,
        (NUMBER, Some(_)) => Literal::Number(0.0),
        // The member as written when it is the current one: no case-only rewrite.
        (m, Some(style)) if m.eq_ignore_ascii_case(&shown) => Literal::Choice(shown, style),
        (m, Some(style)) => Literal::Choice(m.to_string(), style),
        (m, None) => {
            return Some(Change {
                kind: EditKind::Other,
                new: Box::new(move |root| {
                    Some(FieldState::Literal(Literal::Choice(
                        m.to_string(),
                        preferred_choice_style(root, name),
                    )))
                }),
            });
        }
    };
    Some(Change::to(EditKind::Other, new))
}

/// The type names, and what else `list` has, each off, included (with a tick) or excluded (with a
/// line, and struck through). A click cycles one name; the new list when one was clicked. Names
/// keep their place and spelling.
fn type_grid(
    app: &mut App,
    ui: &mut egui::Ui,
    key: &FieldKey,
    list: &[(String, bool)],
) -> Option<Vec<(String, bool)>> {
    let find = |name: &str| list.iter().position(|(n, _)| n.eq_ignore_ascii_case(name));
    let mut clicked = None;
    let is_known = |n: &str| TYPE_NAMES.iter().any(|t| t.eq_ignore_ascii_case(n));
    let others = list.iter().map(|(n, _)| &**n).filter(|n| !is_known(n));
    let names: Vec<&str> = TYPE_NAMES.iter().copied().chain(others).collect();
    // As wide as the widest with its mark, so that nothing moves with a click.
    let gap = ui.spacing().item_spacing.x;
    let around = MARK + ui.spacing().icon_spacing + 2.0 * ui.spacing().button_padding.x;
    let widest = names.iter().map(|n| text_width(ui, n)).fold(0.0, f32::max);
    let column = widest + around;
    let columns = (((ui.available_width() + gap) / (column + gap)) as usize).max(1);
    let grid = egui::Grid::new(("inspector_types", key)).min_col_width(column);
    grid.show(ui, |ui| {
        for (i, name) in names.iter().enumerate() {
            let state = find(name).map(|i| list[i].1);
            let text = match state {
                None | Some(false) => RichText::new(*name),
                Some(true) => RichText::new(*name).strikethrough(),
            };
            let hover = match state {
                None => "not listed: click to include",
                Some(false) => "included: click to exclude",
                Some(true) => "excluded: click to remove",
            };
            let r = match state {
                None => ui.add(Button::selectable(false, text)),
                Some(excluded) => {
                    let mark = Atom::paint(vec2(MARK, MARK), move |ui, args| match excluded {
                        true => no_mark(ui, args.rect.center()),
                        false => yes_mark(ui, args.rect.center()),
                    });
                    ui.add(Button::selectable(true, (mark, text)))
                }
            };
            let r = r.on_hover_text(hover);
            focus_editor(app, ui, key, &r);
            if r.clicked() {
                clicked = Some(name.to_string());
            }
            if (i + 1) % columns == 0 {
                ui.end_row();
            }
        }
    });
    let name = clicked?;
    let mut new = list.to_vec();
    match find(&name) {
        None => new.push((name, false)),
        Some(i) if !new[i].1 => new[i].1 = true,
        Some(i) => {
            new.remove(i);
        }
    }
    Some(new)
}

/// The "…" button of the image field `name`, which opens the icon picker; its id when
/// it was pressed.
pub(super) fn pick_button(ui: &mut egui::Ui, name: &str) -> Option<egui::Id> {
    let r = super::opener(ui, name, true, "…").on_hover_text("Pick an image");
    ui.ctx()
        .accesskit_node_builder(r.id, |n| n.set_label("pick image"));
    r.clicked().then_some(r.id)
}

/// In the menu's colours, as far as they show on the form.
fn paint_icon(app: &mut App, ui: &egui::Ui, rect: egui::Rect, icon: &nss_preview::IconSource) {
    let look = crate::ui::style::palette(ui.visuals());
    preview::paint_icon_on(app, ui, rect, icon, look.panel, look.text);
}

/// The icon the selected item or menu shows in the preview.
/// Its slot is taken while the preview catches up too, so the row never reflows when it shows.
pub(super) fn entry_icon(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(ICON), egui::Sense::hover());
    let Some(entry) = &cx.refreshed else { return };
    let range = entry.syntax().text_range();
    if let Some(icon) = app.preview.icon(app.system.as_ref(), &cx.file, range, None) {
        paint_icon(app, ui, rect, &icon);
    }
}

/// The icon an image declaration (named `name`) gives.
/// Like [`entry_icon`], its slot is always taken.
pub(super) fn decl_icon(app: &mut App, ui: &mut egui::Ui, cx: &FormCx, name: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(ICON), egui::Sense::hover());
    let Some(entry) = &cx.refreshed else { return };
    let range = entry.syntax().text_range();
    if let Some(icon) = app
        .preview
        .icon(app.system.as_ref(), &cx.file, range, Some(name))
    {
        paint_icon(app, ui, rect, &icon);
    }
}
