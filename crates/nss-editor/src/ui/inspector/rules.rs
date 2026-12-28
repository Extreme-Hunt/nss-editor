//! The form of a rule: which entries it finds, what it does to them and what it changes now. That
//! of a variable or an image is its name and value. A new rule has only what it is to find.

use eframe::egui::{self, Align, Align2, Id, Layout, RichText, TextEdit, UiBuilder, vec2};
use nss_model::Entry;
use nss_model::edit::{set_decl_name, set_decl_value};
use nss_model::form::{FieldState, Widget, fields_for, label_of};
use nss_model::locate::entry_at;
use nss_model::templates::NewEntry;
use nss_preview::shown_title;

use super::details::{GAP, actions, source_link};
use super::fields::{
    ExprName, Mode, Shown, decl_value, evaluated_expr, expr_field, field_row, refusal, value_id,
    value_label,
};
use super::icon::IconFor;
use super::rows::LABEL_LINE;
use super::{
    FieldKey, FormCx, InspectorState, add_property, edit, keep_draft, set_draft, settle_draft,
    unapplied, widgets,
};
use crate::app::App;
use crate::document::EditKind;
use crate::ui::direction::{in_field, shown};
use crate::ui::over::field_label;
use crate::ui::shown_name;
use crate::ui::top_bar::flat;

/// How many of the entries a rule changes are named.
const NAMED: usize = 6;

const FINDS: &str = "Finds entries named";

/// What the property `name` of a rule is called, when that says more than its own label.
pub(super) fn label(name: &str) -> Option<&'static str> {
    Some(match name {
        "find" => FINDS,
        "menu" => "To the submenu",
        // As the reasons say it: "Only applies on folders".
        "type" => "Applies on",
        _ => return None,
    })
}

/// Whether the field shows with an empty editor while it is not set: a rule has to find something.
pub(super) fn is_always_shown(entry: &Entry, name: &str) -> bool {
    name == "find" && entry.prop("where").is_none()
}

pub(super) fn form(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    let heading = shown_name(app, &cx.file, &cx.entry, cx.refreshed.as_ref());
    let heading = shown(ui, RichText::new(heading).heading());
    ui.label(heading);
    ui.add_space(GAP);
    match &cx.entry {
        Entry::VarDecl(_) | Entry::ImageDecl(_) => {
            let part = |name: &str| UiBuilder::new().accessibility_label(name);
            ui.scope_builder(part("name"), |ui| name_field(app, ui, cx));
            ui.add_space(GAP);
            ui.scope_builder(part("value"), |ui| value_field(app, ui, cx));
            ui.add_space(GAP);
        }
        _ => properties(app, ui, cx),
    }
    ui.separator();
    actions(app, ui, cx);
    source_link(app, ui, cx);
}

fn properties(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    let mut specs = fields_for(cx.entry.kind_name());
    // What it finds, then what it does.
    let first = ["find", "where", "in", "menu", "pos"];
    specs.sort_by_key(|s| {
        first
            .iter()
            .position(|f| *f == s.name)
            .unwrap_or(first.len())
    });
    let (shown, unset): (Vec<_>, Vec<_>) = specs.into_iter().partition(|s| {
        cx.entry.prop(s.name).is_some()
            || is_always_shown(&cx.entry, s.name)
            || app.here.inspector.in_use(&cx.key(s.name))
    });
    for spec in shown {
        field_row(app, ui, cx, spec);
        ui.add_space(GAP);
    }
    changes(app, ui, cx);
    ui.add_space(GAP);
    add_property(app, ui, cx, unset);
    ui.add_space(GAP);
}

/// What the rule does in the menu of the right-click that is shown.
fn changes(app: &App, ui: &mut egui::Ui, cx: &FormCx) {
    let Some(rule) = &cx.refreshed else {
        ui.weak("…");
        return;
    };
    let Some(log) = app.rule_log(&cx.file, rule.syntax().text_range()) else {
        ui.weak("The menu isn't built with this rule");
        return;
    };
    let found: Vec<String> = log
        .evaluated
        .iter()
        .map(|(name, value)| {
            let label = label(name).unwrap_or_else(|| label_of(name));
            format!("{label}: {value}")
        })
        .collect();
    let found = found.join("\n");
    let r = match &log.idle {
        Some(idle) => {
            let r = ui.label(shown(ui, &idle.short));
            if let Some(why) = &idle.why {
                ui.label(shown(ui, RichText::new(why).weak()));
            }
            r
        }
        None => {
            let mut names = log
                .applied
                .iter()
                .map(|t| shown_title(t).trim().to_string());
            let named: Vec<_> = names.by_ref().take(NAMED).collect();
            let mut text = format!("Changes now: {}", named.join(", "));
            let more = names.count();
            if more > 0 {
                text.push_str(&format!(" and {more} more"));
            }
            ui.label(shown(ui, text))
        }
    };
    if !found.is_empty() {
        ui.ctx()
            .accesskit_node_builder(r.id, |n| n.set_description(found.as_str()));
        r.on_hover_text(shown(ui, found));
    }
}

/// The label above a field, and what its value comes to.
fn caption(ui: &mut egui::Ui, text: &str, shown: Option<Shown>) {
    let line = vec2(ui.available_width(), LABEL_LINE);
    ui.allocate_ui_with_layout(line, Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_height(LABEL_LINE);
        ui.label(RichText::new(text).small().weak());
        value_label(ui, shown);
    });
}

/// The name of a variable, or those of an image. What uses the old one stays as it is.
fn name_field(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    let (label, written) = match &cx.entry {
        Entry::VarDecl(d) => ("Name", d.name()),
        Entry::ImageDecl(d) if d.names().len() > 1 => ("Names", d.names().join(", ")),
        Entry::ImageDecl(d) => ("Name", d.names().join(", ")),
        _ => return,
    };
    let key = cx.key("name");
    keep_draft(app, ui, &key, Some(written.clone()));
    caption(ui, label, unapplied(app, &key));
    let opens = app.here.inspector.opens(&key);
    let new = widgets::text_edit(app, ui, &key, "name value", written, false, 0.0);
    let id = value_id(&key);
    if opens && ui.memory(|m| m.has_focus(id)) {
        widgets::select_all(ui.ctx(), id);
    }
    if let Some(new) = new {
        write(app, ui, cx, &key, |entry| set_decl_name(entry, &new));
    }
    if ui.memory(|m| m.has_focus(id)) {
        ui.weak("What uses the old name keeps it.");
    }
}

/// The value of a variable or an image: an expression, what it comes to, and the image.
fn value_field(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    let value = decl_value(&cx.entry);
    let key = cx.key("value");
    let current = value.as_ref().map(|v| v.text().to_string());
    keep_draft(app, ui, &key, current.clone());
    let shown = match cx.refreshed.as_ref().map(decl_value) {
        Some(Some(expr)) => evaluated_expr(app, cx, "value", &expr),
        Some(None) => None,
        None => Some(Shown::Pending),
    };
    let shown = unapplied(app, &key).or(shown.filter(|_| value.is_some()));
    caption(ui, "Value", shown);
    ui.horizontal_wrapped(|ui| {
        let Some(current) = current else {
            ui.weak("(no value: edit in text)");
            return;
        };
        let widget = match &cx.entry {
            Entry::ImageDecl(_) => Widget::Image,
            _ => Widget::ExprOnly,
        };
        let name = ExprName::from("value");
        let new = expr_field(app, ui, &key, widget, current, value.as_ref(), name);
        if let Some(FieldState::Expr(new)) = new {
            write(app, ui, cx, &key, |entry| set_decl_value(entry, &new));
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
}

/// Writes what was typed into `key` of a declaration.
fn write(
    app: &mut App,
    ui: &egui::Ui,
    cx: &FormCx,
    key: &FieldKey,
    plan: impl FnOnce(&Entry) -> Result<Vec<nss_model::edit::TextEdit>, nss_model::edit::EditError>,
) {
    app.typing_into(&cx.file, value_id(key));
    let result = match refusal(app, cx) {
        Some(why) => Err(nss_model::edit::EditError::InvalidValue(why)),
        None => edit(app, &cx.file, EditKind::Typing, |root| {
            entry_at(root, cx.at).map_or(Ok(Vec::new()), |e| plan(&e))
        }),
    };
    settle_draft(app, ui, key, result);
}

/// What `find` still needs to be written: one with nothing but the marks of a pattern in a part
/// could find everything.
fn missing_in(find: &str) -> Option<&'static str> {
    let is_mark = |c: char| matches!(c, '*' | '!' | '"') || c.is_whitespace();
    if !find.split('|').any(|part| part.chars().all(is_mark)) {
        return None;
    }
    Some(match find.contains('|') {
        true => "Type part of a title on each side of the |. The rule is written then.",
        false => "Type part of a title, too. The rule is written then.",
    })
}

/// The form of a rule that isn't written yet. With enough to find it is, and its own form goes on
/// with the same field.
pub(super) fn new_rule(app: &mut App, ui: &mut egui::Ui) {
    let Some(rule) = &mut app.here.new_rule else {
        return;
    };
    let heading = match rule.kind {
        NewEntry::Remove => "New rule that hides",
        _ => "New rule",
    };
    ui.heading(heading);
    ui.add_space(GAP);
    field_label(ui, FINDS);
    let id = Id::unique("new_rule_find");
    let mut layouter = in_field(egui::FontSelection::Default);
    let field = TextEdit::singleline(&mut rule.find)
        .layouter(&mut layouter)
        .id(id)
        .align(Align2::LEFT_CENTER)
        .desired_width(ui.available_width());
    let r = ui.name_inputs(FINDS, |ui| ui.add(field));
    if std::mem::take(&mut rule.focus) {
        r.request_focus();
    }
    let missing = missing_in(&rule.find);
    let written = r.changed() && missing.is_none();
    ui.weak("The words of a title. * stands for any text, and | is between several titles.");
    if let Some(missing) = missing.filter(|_| !rule.find.trim().is_empty()) {
        ui.label(missing);
    }
    if let Some(why) = &rule.refused {
        ui.label(shown(
            ui,
            RichText::new(why).color(ui.visuals().error_fg_color),
        ));
    }
    ui.add_space(GAP);
    if ui.add(flat("Cancel")).clicked() {
        app.back_to_row(ui.ctx());
        return;
    }
    if written {
        write_new_rule(app, ui, id);
    }
}

/// Writes the new rule, and lets the field of the written one go on where `typed` was.
fn write_new_rule(app: &mut App, ui: &egui::Ui, typed: Id) {
    let Some(find) = app.here.new_rule.as_ref().map(|r| r.find.clone()) else {
        return;
    };
    if !app.write_new_rule(typed) {
        return;
    }
    let Some((file, entry)) = app.current_entry() else {
        return;
    };
    let start = entry.syntax().text_range().start();
    let key = FieldKey {
        file: file.clone(),
        start: Some(start),
        name: "find",
    };
    let id = value_id(&key);
    app.here.inspector = InspectorState {
        entry: (Some((file.clone(), start)), None),
        refocus: Some((typed, id)),
        windows: std::mem::take(&mut app.here.inspector.windows),
        ..InspectorState::default()
    };
    set_draft(app, &key, Mode::Value, find);
    app.typing_goes_on(&file, id);
    ui.ctx().request_repaint();
}
