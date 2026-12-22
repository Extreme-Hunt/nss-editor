//! One form field: its label (and the alias it is written with), the mode selector, the widget
//! and what it evaluates to. Mode switches and edits become minimal text edits.

use eframe::egui::{self, Align, Button, Color32, Layout, RichText, UiBuilder};
use nss_model::ast::{AstNode, PropValue};
use nss_model::edit::set_decl_value;
use nss_model::form::{
    BoolStyle, ChoiceStyle, FieldSpec, FieldState, Literal, Stop, Widget, field_edits, field_state,
    preferred_choice_style,
};
use nss_model::image_raw::image_raw;
use nss_model::locate::entry_at;
use nss_model::{Entry, Root};
use nss_preview::FieldValue;
use nss_syntax::SyntaxNode;

use super::widgets::Numbers;
use super::{
    FieldKey, FormCx, edit, keep_draft, read_only_value, settle_draft, unapplied, widgets,
};
use crate::app::App;
use crate::document::EditKind;

/// How a field is shown and edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Unset,
    /// A bare flag: `admin`.
    Flag,
    /// The bare word `default` (theme keys that take it).
    Default,
    /// A literal in the field's widget.
    Value,
    /// The raw expression.
    Expr,
    /// A block value (`args{…}`), read-only.
    Block,
}

/// What the value column shows.
pub(super) enum Shown {
    /// The preview has not caught up with the text yet.
    Pending,
    Value(FieldValue),
    /// The field holds text that is not in the file, and why.
    NotApplied(String),
}

pub(super) fn field_row(app: &mut App, ui: &mut egui::Ui, cx: &FormCx, spec: &'static FieldSpec) {
    let key = cx.key(spec.name);
    let prop = cx.entry.prop(spec.name);
    // `name=` without a value is not the same as no `name`.
    let written = prop.as_ref().map(|p| p.value_text().unwrap_or_default());
    keep_draft(app, ui, &key, written);
    let state = field_state(&cx.entry, spec);
    let prefer_expr = app.inspector.expr_mode.contains(&key);
    let mode = app
        .inspector
        .drafts
        .get(&key)
        .map_or_else(|| mode_of(&state, prefer_expr), |d| d.mode);
    let alias = prop
        .as_ref()
        .map(|p| p.name_text())
        .filter(|w| w != spec.name);
    let shown = match prop.map(|p| p.value()) {
        Some(PropValue::Expr(_)) => evaluated(app, cx, spec.name),
        _ => None,
    };
    let shown = unapplied(app, &key).or(shown);
    ui.scope_builder(UiBuilder::new().accessibility_label(spec.name), |ui| {
        ui.horizontal(|ui| {
            ui.label(spec.label);
            if let Some(w) = &alias {
                ui.weak(w);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                value_label(ui, shown);
            });
        });
        let own_line = needs_own_line(mode, spec.widget);
        let extra = spec.bare.then_some((Mode::Flag, "flag"));
        let go_on = ui
            .horizontal_wrapped(|ui| {
                if mode == Mode::Block {
                    if let Some(PropValue::Block(n)) = cx.entry.prop(spec.name).map(|p| p.value()) {
                        let text = n.text().to_string();
                        read_only_value(app, ui, &cx.file, &text, n.text_range());
                    }
                    return false;
                }
                if let Some(to) = mode_selector(ui, extra, spec.widget, mode, &state) {
                    switch(app, ui, cx, spec, &key, to, &state);
                    return false;
                }
                if !own_line {
                    field_value(app, ui, cx, spec, &key, mode, &state);
                }
                true
            })
            .inner;
        if go_on && own_line {
            ui.horizontal_wrapped(|ui| field_value(app, ui, cx, spec, &key, mode, &state));
        }
    });
    ui.add_space(2.0);
}

/// Whether a value goes on a line of its own under the mode buttons: beside them a wide one would
/// have no room, or widen the panel.
pub(super) fn needs_own_line(mode: Mode, widget: Widget) -> bool {
    match mode {
        Mode::Expr => true,
        Mode::Value => matches!(
            widget,
            Widget::Text | Widget::Image | Widget::TypeList | Widget::Gradient
        ),
        _ => false,
    }
}

/// The field's value in `mode`: its widget, and for an image the picker and the icon.
fn field_value(
    app: &mut App,
    ui: &mut egui::Ui,
    cx: &FormCx,
    spec: &'static FieldSpec,
    key: &FieldKey,
    mode: Mode,
    state: &FieldState,
) {
    match mode {
        Mode::Value => {
            let change = widgets::value_widget(
                app,
                ui,
                spec.name,
                spec.widget,
                key,
                state,
                Numbers::OnRelease,
            );
            if let Some(c) = change {
                commit(app, ui, cx, spec, c.kind, c.new);
            }
        }
        Mode::Expr => {
            let current = match state {
                FieldState::Expr(t) => t.clone(),
                FieldState::Literal(_) => cx
                    .entry
                    .prop(spec.name)
                    .and_then(|p| p.value_text())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            let node = cx.entry.prop(spec.name).map(|p| p.syntax().clone());
            if let Some(new) = expr_field(app, ui, key, spec.widget, current, node.as_ref()) {
                commit(app, ui, cx, spec, EditKind::Typing, |_| Some(new));
            }
        }
        Mode::Unset | Mode::Flag | Mode::Block | Mode::Default => {}
    }
    if spec.widget == Widget::Image {
        let current = cx
            .entry
            .prop(spec.name)
            .and_then(|p| p.value_text())
            .unwrap_or_default();
        if let Some(choice) = widgets::image_picker(app, ui, key, &current) {
            let change = widgets::picked(current, choice);
            commit(app, ui, cx, spec, change.kind, change.new);
        }
    }
    if spec.name == "image" && cx.entry.prop("image").is_some() {
        widgets::entry_icon(app, ui, cx);
    }
}

/// The id of a field's text-like widget.
pub(super) fn value_id(key: &FieldKey) -> egui::Id {
    egui::Id::unique(("inspector_value", key))
}

/// The mode `state` is shown in; an unset or literal one in ƒx when the user chose that.
pub(super) fn mode_of(state: &FieldState, prefer_expr: bool) -> Mode {
    match state {
        FieldState::Block(_) => Mode::Block,
        FieldState::Expr(_) => Mode::Expr,
        _ if prefer_expr => Mode::Expr,
        FieldState::Unset => Mode::Unset,
        FieldState::Bare => Mode::Flag,
        FieldState::Literal(Literal::Default(_)) => Mode::Default,
        FieldState::Literal(_) => Mode::Value,
    }
}

/// The `unset` / (`extra`) / `value` / `ƒx` row; the mode clicked, if it is another one.
pub(super) fn mode_selector(
    ui: &mut egui::Ui,
    extra: Option<(Mode, &str)>,
    widget: Widget,
    mode: Mode,
    state: &FieldState,
) -> Option<Mode> {
    let mut to = None;
    let mut option = |ui: &mut egui::Ui, m: Mode, text: &str, why_not: Option<&str>| {
        let r = ui.add_enabled(why_not.is_none(), Button::selectable(mode == m, text));
        let r = match why_not {
            Some(why) => r.on_disabled_hover_text(why),
            None => r,
        };
        if r.clicked() && mode != m {
            to = Some(m);
        }
    };
    option(ui, Mode::Unset, "unset", None);
    if let Some((mode, text)) = extra {
        option(ui, mode, text, None);
    }
    if widget != Widget::ExprOnly {
        // An expression becomes a value only when it is a literal the widget shows exactly.
        let why = (mode == Mode::Expr && matches!(state, FieldState::Expr(_)))
            .then_some("this expression can't be shown as a value");
        option(ui, Mode::Value, "value", why);
    }
    option(ui, Mode::Expr, "ƒx", None);
    to
}

/// Switches a field's mode: `unset` and `flag` write at once, `value` writes the widget's
/// default unless the text already is a literal, `ƒx` writes nothing until edited.
fn switch(
    app: &mut App,
    ui: &egui::Ui,
    cx: &FormCx,
    spec: &'static FieldSpec,
    key: &FieldKey,
    to: Mode,
    state: &FieldState,
) {
    app.inspector.drafts.remove(key);
    if to == Mode::Expr {
        app.inspector.expr_mode.insert(key.clone());
        return;
    }
    app.inspector.expr_mode.remove(key);
    match to {
        Mode::Unset => commit(app, ui, cx, spec, EditKind::Other, |_| {
            Some(FieldState::Unset)
        }),
        Mode::Flag => commit(app, ui, cx, spec, EditKind::Other, |_| {
            Some(FieldState::Bare)
        }),
        Mode::Value if !matches!(state, FieldState::Literal(_)) => {
            commit(app, ui, cx, spec, EditKind::Other, |root| {
                default_literal(spec.widget, || preferred_choice_style(root, spec.name))
                    .map(FieldState::Literal)
            });
        }
        _ => {}
    }
}

/// What switching a field to `value` writes; `style` is how a choice is written.
pub(super) fn default_literal(
    widget: Widget,
    style: impl FnOnce() -> ChoiceStyle,
) -> Option<Literal> {
    const BLACK: &str = "#000000";
    let stop = |offset, color: &str| Stop {
        offset,
        color: color.into(),
        opacity: None,
    };
    Some(match widget {
        Widget::Text | Widget::Image => Literal::Text(String::new()),
        Widget::Number { min, .. } => Literal::Number(min.unwrap_or(0.0).max(0.0)),
        Widget::Bool => Literal::Bool(true, BoolStyle::Word),
        Widget::Choice(members) | Widget::ChoiceOrInt(members) => {
            Literal::Choice((*members.first()?).to_string(), style())
        }
        Widget::TypeList => Literal::TypeList(vec![("file".into(), false)]),
        Widget::Color => Literal::Color(BLACK.into()),
        Widget::Sides => Literal::Sides(vec![0.0]),
        Widget::ColorList(n) => Literal::Colors(vec![BLACK.into(); usize::from(n)]),
        Widget::Gradient => Literal::Stops(vec![stop(0.0, BLACK), stop(1.0, "#ffffff")]),
        Widget::ExprOnly => return None,
    })
}

/// Makes the field hold what `new` plans on the live parse, through the edit path. The entry is
/// found again at the selection's start in that parse.
fn commit(
    app: &mut App,
    ui: &egui::Ui,
    cx: &FormCx,
    spec: &'static FieldSpec,
    kind: EditKind,
    new: impl FnOnce(&Root) -> Option<FieldState>,
) {
    let key = cx.key(spec.name);
    if kind == EditKind::Typing {
        app.typing_into(&cx.file, value_id(&key));
    }
    let at = cx.at;
    let result = edit(app, &cx.file, kind, |root| {
        match (entry_at(root, at), new(root)) {
            (Some(entry), Some(new)) => field_edits(root, &entry, spec, &new),
            _ => Ok(Vec::new()),
        }
    });
    settle_draft(app, ui, &key, result);
}

/// The ƒx field of `key` (a property or a theme or settings key), whose value is written as
/// `current`; what was typed, to commit. A multi-line expression is edited in the text (`node`
/// is what to select there).
pub(super) fn expr_field(
    app: &mut App,
    ui: &mut egui::Ui,
    key: &FieldKey,
    widget: Widget,
    current: String,
    node: Option<&SyntaxNode>,
) -> Option<FieldState> {
    if current.contains('\n') {
        if let Some(n) = node {
            read_only_value(app, ui, &key.file, &current, n.text_range());
        }
        return None;
    }
    let label = format!("{} value", key.name);
    let after = if widget == Widget::Image {
        widgets::AFTER_IMAGE
    } else {
        0.0
    };
    let text = widgets::expr_edit(app, ui, key, &label, current, after)?;
    // What is typed as ƒx stays ƒx, even when it reads back as a literal.
    app.inspector.expr_mode.insert(key.clone());
    Some(FieldState::Expr(text))
}

/// Variables and image declarations: the name, the value as ƒx, what it evaluates to (and
/// for an image, the icon).
pub(super) fn decl_form(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    let (label, names, value) = match &cx.entry {
        Entry::VarDecl(d) => ("Name", format!("${}", d.name()), d.value()),
        Entry::ImageDecl(d) => ("Names", d.names().join(", "), d.value()),
        _ => return,
    };
    egui::Grid::new("inspector_decl")
        .num_columns(2)
        .show(ui, |ui| {
            ui.label(label);
            ui.monospace(&names);
            ui.end_row();
        });
    let key = cx.key("value");
    let written = value.as_ref().map(|v| v.text().to_string());
    keep_draft(app, ui, &key, written);
    let shown = value
        .is_some()
        .then(|| match cx.refreshed.as_ref().and_then(decl_value) {
            Some(expr) => evaluated_expr(app, cx, "value", &expr),
            None => Some(Shown::Pending),
        });
    let shown = unapplied(app, &key).or(shown.flatten());
    ui.scope_builder(UiBuilder::new().accessibility_label("value"), |ui| {
        ui.horizontal(|ui| {
            ui.label("Value");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                value_label(ui, shown);
            });
        });
        ui.horizontal_wrapped(|ui| {
            let Some(value) = value else {
                ui.weak("(no value: edit in text)");
                return;
            };
            let current = value.text().to_string();
            let after = match &cx.entry {
                Entry::ImageDecl(_) => widgets::AFTER_IMAGE,
                _ => 0.0,
            };
            if current.contains('\n') {
                read_only_value(app, ui, &cx.file, &current, value.text_range());
            } else if let Some(text) =
                widgets::expr_edit(app, ui, &key, "value value", current, after)
            {
                app.typing_into(&cx.file, value_id(&key));
                let at = cx.at;
                let result = edit(app, &cx.file, EditKind::Typing, |root| {
                    entry_at(root, at).map_or(Ok(Vec::new()), |e| set_decl_value(&e, &text))
                });
                settle_draft(app, ui, &key, result);
            }
            if let Entry::ImageDecl(d) = &cx.entry {
                let current = value.text().to_string();
                if let Some(choice) = widgets::image_picker(app, ui, &key, &current) {
                    let at = cx.at;
                    let result = edit(app, &cx.file, EditKind::Other, |root| {
                        let raw = image_raw(root, &choice);
                        match entry_at(root, at) {
                            Some(e) if raw != current.trim() => set_decl_value(&e, &raw),
                            _ => Ok(Vec::new()),
                        }
                    });
                    settle_draft(app, ui, &key, result);
                }
                if let Some(name) = d.names().first() {
                    widgets::decl_icon(app, ui, cx, name);
                }
            }
        });
    });
}

fn decl_value(entry: &Entry) -> Option<SyntaxNode> {
    match entry {
        Entry::VarDecl(d) => d.value(),
        Entry::ImageDecl(d) => d.value(),
        _ => None,
    }
}

/// What property `name` evaluates to, from the text the preview was built from.
fn evaluated(app: &mut App, cx: &FormCx, name: &str) -> Option<Shown> {
    let Some(entry) = &cx.refreshed else {
        return Some(Shown::Pending);
    };
    match entry.prop(name)?.value() {
        PropValue::Expr(expr) => evaluated_expr(app, cx, name, &expr),
        _ => None,
    }
}

fn evaluated_expr(app: &mut App, cx: &FormCx, name: &str, expr: &SyntaxNode) -> Option<Shown> {
    let range = cx.refreshed.as_ref()?.syntax().text_range();
    app.preview
        .field_value(app.system.as_ref(), &cx.file, range, name, expr)
        .map(Shown::Value)
}

const GREEN: Color32 = Color32::from_rgb(0x3f, 0xb9, 0x50);
const RED: Color32 = Color32::from_rgb(0xe5, 0x48, 0x4d);
const ORANGE: Color32 = Color32::from_rgb(0xf0, 0x8c, 0x2a);
/// Longest evaluated text shown in the row; the rest is in the tooltip.
const SHOWN_CHARS: usize = 40;

pub(super) fn value_label(ui: &mut egui::Ui, shown: Option<Shown>) {
    let Some(shown) = shown else { return };
    match shown {
        Shown::Pending => {
            ui.weak("…")
                .on_hover_text("waiting for the preview to catch up with the text");
        }
        Shown::NotApplied(why) => {
            let text = RichText::new(format!("not applied: {why}"));
            ui.add(egui::Label::new(text.color(ui.visuals().error_fg_color)).truncate())
                .on_hover_text(format!(
                    "The file keeps the old value until this is complete: {why}"
                ));
        }
        Shown::Value(FieldValue::Yes) => {
            ui.label(RichText::new("✓").color(GREEN));
        }
        Shown::Value(FieldValue::No) => {
            ui.label(RichText::new("✗").color(RED));
        }
        Shown::Value(FieldValue::Text(t)) => {
            let t = visible(&t);
            let short = match t.char_indices().nth(SHOWN_CHARS) {
                Some((cut, _)) => format!("{}…", &t[..cut]),
                None => t.clone(),
            };
            ui.add(egui::Label::new(RichText::new(short).weak()).truncate())
                .on_hover_text(t);
        }
        Shown::Value(FieldValue::CantEvaluate(r)) => {
            let text = format!("can't evaluate: {}", visible(&r));
            ui.add(egui::Label::new(RichText::new(&text).color(ORANGE)).truncate())
                .on_hover_text(text);
        }
        Shown::Value(FieldValue::SideEffect) => {
            ui.weak("side effect skipped");
        }
    }
}

/// `text` with private-use characters (icon-font glyphs, which the UI font lacks) written as
/// `\uXXXX`.
fn visible(text: &str) -> String {
    let private = |c: char| matches!(u32::from(c), 0xE000..=0xF8FF | 0xF0000..=0xFFFFD | 0x10_0000..=0x10_FFFD);
    if !text.chars().any(private) {
        return text.to_string();
    }
    text.chars()
        .map(|c| {
            if private(c) {
                format!("\\u{:04X}", u32::from(c))
            } else {
                c.to_string()
            }
        })
        .collect()
}
