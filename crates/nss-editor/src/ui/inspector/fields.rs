//! One form field: its row (see `rows`), its widget and what it evaluates to. Setting, clearing
//! and editing become minimal text edits.

use eframe::egui::{self, Align, Layout, RichText, UiBuilder};
use nss_model::ast::{AstNode, PropValue};
use nss_model::edit::{EditError, TextEdit, set_decl_value};
use nss_model::form::{
    BoolStyle, ChoiceStyle, FieldSpec, FieldState, Literal, Stop, Widget, field_edits, field_state,
    preferred_choice_style,
};
use nss_model::locate::entry_at;
use nss_model::{Entry, Root};
use nss_preview::FieldValue;
use nss_syntax::SyntaxNode;

use super::add::{Trial, no_value};
use super::details::{is_always_shown, is_menu_entry};
use super::icon::IconFor;
use super::rows::{Part, Row, Switch};
use super::widgets::Numbers;
use super::{
    FieldKey, FormCx, edit, keep_draft, read_only_value, settle_draft, trial as try_edits,
    unapplied, widgets,
};
use crate::app::App;
use crate::document::EditKind;
use crate::ui::style::palette;

/// What `where` is called on a menu entry.
const ONLY_WHEN: &str = "Only when";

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
    let mode = app.here.inspector.mode_of(&key, &state);
    let alias = prop
        .as_ref()
        .map(|p| p.name_text())
        .filter(|w| w != spec.name);
    let shown = match prop.map(|p| p.value()) {
        Some(PropValue::Expr(_)) => evaluated(app, cx, spec.name),
        _ => None,
    };
    let stacked = is_menu_entry(&cx.entry);
    let always = stacked && is_always_shown(spec.name);
    let mode = match mode {
        Mode::Unset if always => first_way(spec.widget).to,
        mode => mode,
    };
    let label = match spec.name {
        "where" if stacked => ONLY_WHEN,
        _ => spec.label,
    };
    // Below "Only when" it is a sentence.
    let shown = shown.filter(|_| !(stacked && spec.name == "where"));
    let shown = unapplied(app, &key).or(shown);
    let row = Row {
        key: &key,
        label,
        stacked,
        always,
        unwritten: false,
        alias: alias.as_deref(),
        word: spec.bare.then_some((Mode::Flag, spec.name)),
        widget: spec.widget,
        numbers: Numbers::OnRelease,
        mode,
        state: &state,
    };
    ui.scope_builder(UiBuilder::new().accessibility_label(spec.name), |ui| {
        let mut word = None;
        let switched = row.show(app, ui, shown, |app, ui| {
            if mode == Mode::Block {
                if let Some(PropValue::Block(n)) = cx.entry.prop(spec.name).map(|p| p.value()) {
                    let text = n.text().to_string();
                    read_only_value(app, ui, &cx.file, &text, n.text_range());
                }
                return;
            }
            if mode == Mode::Flag {
                word = row.word_menu(app, ui);
            }
            field_value(app, ui, cx, spec, &key, mode, &state);
        });
        if let Some(to) = switched.or(word) {
            switch(app, ui, cx, spec, &key, to, &state);
        }
    });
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
            let name = match spec.name {
                "where" if is_menu_entry(&cx.entry) => ONLY_WHEN,
                name => name,
            };
            let new = expr_field(app, ui, key, spec.widget, current, node.as_ref(), name);
            let always = is_menu_entry(&cx.entry) && is_always_shown(spec.name);
            if let Some(new) = new {
                commit(app, ui, cx, spec, EditKind::Typing, |_| match new {
                    // It shows as an empty field while it is not set, too.
                    FieldState::Expr(t) if always && t.trim().is_empty() => Some(FieldState::Unset),
                    new => Some(new),
                });
            }
        }
        Mode::Unset | Mode::Flag | Mode::Block | Mode::Default => {}
    }
    if spec.widget == Widget::Image
        && let Some(opener) = widgets::pick_button(ui, spec.name)
    {
        IconFor::field(app, cx, spec).open(app, opener);
    }
    if spec.name == "image" && cx.entry.prop("image").is_some() {
        widgets::entry_icon(app, ui, cx);
    }
}

/// The id of a field's text-like widget.
pub(super) fn value_id(key: &FieldKey) -> egui::Id {
    egui::Id::unique(("inspector_value", key))
}

/// Shows the field as `to` asks, and writes it when that is more than another view of it: a
/// value starts as the widget's default.
fn switch(
    app: &mut App,
    ui: &egui::Ui,
    cx: &FormCx,
    spec: &'static FieldSpec,
    key: &FieldKey,
    to: Switch,
    state: &FieldState,
) {
    if !app.here.inspector.switch(ui, key, spec.widget, state, to) {
        return;
    }
    commit(app, ui, cx, spec, EditKind::Other, |root| match to.to {
        Mode::Unset => Some(FieldState::Unset),
        Mode::Flag => Some(FieldState::Bare),
        Mode::Value => default_literal(spec.widget, || preferred_choice_style(root, spec.name))
            .map(FieldState::Literal),
        _ => None,
    });
}

/// How a field starts when it is added: the first way to write it, with its editor focused.
pub(super) fn first_way(widget: Widget) -> Switch {
    Switch {
        to: match widget {
            Widget::ExprOnly => Mode::Expr,
            _ => Mode::Value,
        },
        focus: Some(Part::Editor),
    }
}

/// What setting a field to a value writes; `style` is how a choice is written.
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
pub(super) fn commit(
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
    let result = match refusal(app, cx) {
        Some(why) => Err(EditError::InvalidValue(why)),
        None => edit(app, &cx.file, kind, |root| match new(root) {
            Some(new) => plan(root, cx, spec, &new),
            None => Ok(Vec::new()),
        }),
    };
    settle_draft(app, ui, &key, result);
}

/// Why the entry can't be changed now.
pub(super) fn refusal(app: &App, cx: &FormCx) -> Option<String> {
    app.errors_note(&cx.file)
        .filter(|_| is_menu_entry(&cx.entry))
}

/// The edits that make the field hold `new`.
fn plan(
    root: &Root,
    cx: &FormCx,
    spec: &FieldSpec,
    new: &FieldState,
) -> Result<Vec<TextEdit>, EditError> {
    match entry_at(root, cx.at) {
        Some(entry) => field_edits(root, &entry, spec, new),
        None => Ok(Vec::new()),
    }
}

/// What the text says with `new` in the field, written as [`commit`] does.
pub(super) fn trial(
    app: &mut App,
    cx: &FormCx,
    spec: &FieldSpec,
    new: &FieldState,
) -> Result<Trial, EditError> {
    let (root, _) = try_edits(app, &cx.file, |root| plan(root, cx, spec, new))?;
    let entry = entry_at(&root, cx.at);
    let prop = entry.as_ref().and_then(|e| e.prop(spec.name));
    let (Some(entry), Some(prop)) = (&entry, prop) else {
        // An empty list of types is none.
        return Err(no_value());
    };
    Ok(Trial {
        written: prop.syntax().text().to_string(),
        raw: prop.value_text().unwrap_or_default(),
        state: field_state(entry, spec),
    })
}

/// The ƒx field of `key` (a property or a theme or settings key), whose value is written as
/// `current`; what was typed, to commit. A multi-line expression is edited in the text (`node`
/// is what to select there). `name` is what a screen reader calls it.
pub(super) fn expr_field(
    app: &mut App,
    ui: &mut egui::Ui,
    key: &FieldKey,
    widget: Widget,
    current: String,
    node: Option<&SyntaxNode>,
    name: &str,
) -> Option<FieldState> {
    if current.contains('\n') {
        if let Some(n) = node {
            read_only_value(app, ui, &key.file, &current, n.text_range());
        }
        return None;
    }
    let label = format!("{name} value");
    let hint = if name == ONLY_WHEN {
        "No condition"
    } else {
        ""
    };
    let after = if widget == Widget::Image {
        widgets::AFTER_IMAGE
    } else {
        0.0
    };
    let text = widgets::expr_edit(app, ui, key, &label, current, after, hint)?;
    // What is typed as ƒx stays ƒx, even when it reads back as a literal.
    app.here.inspector.expr_mode.insert(key.clone());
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
                widgets::expr_edit(app, ui, &key, "value value", current, after, "")
            {
                app.typing_into(&cx.file, value_id(&key));
                let at = cx.at;
                let result = edit(app, &cx.file, EditKind::Typing, |root| {
                    entry_at(root, at).map_or(Ok(Vec::new()), |e| set_decl_value(&e, &text))
                });
                settle_draft(app, ui, &key, result);
            }
            if let Entry::ImageDecl(d) = &cx.entry {
                if let Some(opener) = widgets::pick_button(ui, key.name) {
                    IconFor::decl(app, cx).open(app, opener);
                }
                if let Some(name) = d.names().first() {
                    widgets::decl_icon(app, ui, cx, name);
                }
            }
        });
    });
}

pub(super) fn decl_value(entry: &Entry) -> Option<SyntaxNode> {
    match entry {
        Entry::VarDecl(d) => d.value(),
        Entry::ImageDecl(d) => d.value(),
        _ => None,
    }
}

/// What property `name` evaluates to, from the text the preview was built from.
pub(super) fn evaluated(app: &mut App, cx: &FormCx, name: &str) -> Option<Shown> {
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

/// Longest evaluated text shown in the row; the rest is in the tooltip.
const SHOWN_CHARS: usize = 40;

pub(super) fn value_label(ui: &mut egui::Ui, shown: Option<Shown>) {
    let Some(shown) = shown else { return };
    let (text, hover) = shown_text(ui.visuals(), shown);
    let r = ui.add(egui::Label::new(text).truncate());
    if let Some(hover) = hover {
        r.on_hover_text(hover);
    }
}

/// The text for `shown`, and its tooltip.
pub(super) fn shown_text(v: &egui::Visuals, shown: Shown) -> (RichText, Option<String>) {
    let colored = |text: &str, color| RichText::new(text).color(color);
    match shown {
        Shown::Pending => (
            RichText::new("…").weak(),
            Some("waiting for the preview to catch up with the text".into()),
        ),
        Shown::NotApplied(why) => (
            colored(&format!("not applied: {why}"), v.error_fg_color),
            Some(format!(
                "The file keeps the old value until this is complete: {why}"
            )),
        ),
        Shown::Value(FieldValue::Yes) => (colored("✓", palette(v).accent), None),
        Shown::Value(FieldValue::No) => (colored("✗", v.error_fg_color), None),
        Shown::Value(FieldValue::Text(t)) => {
            let t = visible(&t);
            let short = match t.char_indices().nth(SHOWN_CHARS) {
                Some((cut, _)) => format!("{}…", &t[..cut]),
                None => t.clone(),
            };
            (RichText::new(short).weak(), Some(t))
        }
        Shown::Value(FieldValue::CantEvaluate(r)) => {
            let text = format!("can't evaluate: {}", visible(&r));
            (colored(&text, v.warn_fg_color), Some(text))
        }
        Shown::Value(FieldValue::SideEffect) => (RichText::new("side effect skipped").weak(), None),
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
