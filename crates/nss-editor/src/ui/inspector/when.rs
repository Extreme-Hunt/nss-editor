//! "Only when": the entry's `where`, what it and the submenus around it say in words, and a button
//! for each of the conditions wanted most.

use std::path::Path;

use eframe::egui::{self, Button, Id, Label, RichText, UiBuilder, vec2};
use nss_model::ast::AstNode;
use nss_model::conditions::{QuickPick, in_words};
use nss_model::edit::{EditError, TextEdit, apply_edits, diff_edit};
use nss_model::form::{
    FieldState, Literal, field_edits, field_state, fields_for, label_of, preferred_choice_style,
};
use nss_model::locate::entry_at;
use nss_model::{Entry, Root};
use nss_preview::places::{Cause, Chain, Place, Shows, TypeEdit, and_list, shows, with_place};
use nss_preview::{FieldValue, ONLY_REAL, SourceRef, capitalised};
use rowan::TextSize;

use super::details::spec_of;
use super::fields::{Shown, evaluated, field_row};
use super::places::InMenus;
use super::{FormCx, collapse, edit, settle_draft};
use crate::app::App;
use crate::document::EditKind;
use crate::ui::direction::shown;

const PICK_HEIGHT: f32 = 32.0;

pub(super) fn only_when(app: &mut App, ui: &mut egui::Ui, cx: &FormCx, menus: &InMenus) {
    let Some(spec) = spec_of(cx, "where") else {
        return;
    };
    field_row(app, ui, cx, spec);
    let small = |ui: &mut egui::Ui, text: String| {
        let text = shown(ui, RichText::new(text).small().weak());
        ui.add(Label::new(text).wrap());
    };
    let written = cx.entry.prop("where").and_then(|p| p.value_text());
    for sentence in its_own(&menus.chain, written.as_deref()) {
        small(ui, sentence);
    }
    if written.is_some()
        && let Some(now) = evaluated(app, cx, "where")
    {
        small(ui, situation(now));
    }
    for sentence in the_submenus(&menus.chain) {
        small(ui, sentence);
    }
    ui.add_space(4.0);
    let active = written.as_deref().and_then(QuickPick::of);
    picks(app, ui, cx, &menus.chain, active);
    if active == Some(QuickPick::Several) {
        offer_several(app, ui, menus);
    }
}

/// Which of the entry's own properties decide whether it shows where it can.
fn its_own(chain: &Chain, written: Option<&str>) -> Vec<String> {
    if let Shows::No { by: Cause::Vis, .. } = shows(chain, Place::File)
        && let TypeEdit::Refused(why) = with_place(chain, Place::File, true)
    {
        return vec![why];
    }
    let mut own = chain.conditions();
    let has_where = own.contains(&"where");
    own.retain(|c| *c != "where");
    let mut out = Vec::new();
    if has_where {
        out.push(format!("Shows only when {}.", condition(written)));
    }
    if !own.is_empty() {
        let too = if has_where { ", too" } else { "" };
        let (names, verb) = names(&own);
        out.push(format!("Its {names} {verb}{too}."));
    }
    if chain.one_only() {
        out.push("Not shown when more than one is selected.".into());
    }
    // What the submenus decide is said below.
    if out.is_empty() && the_submenus(chain).is_empty() {
        out.push("Always, where it shows.".into());
    }
    out
}

/// What the submenus around the entry decide.
fn the_submenus(chain: &Chain) -> Vec<String> {
    let mut out = Vec::new();
    for menu in chain.around() {
        let submenu = format!("submenu '{}'", menu.name);
        let mut others = menu.conditions;
        if others.contains(&"where") {
            let written = menu.menu.prop("where").and_then(|p| p.value_text());
            let when = condition(written.as_deref());
            out.push(format!("The {submenu} shows only when {when}."));
            others.retain(|c| *c != "where");
        }
        if !others.is_empty() {
            let (names, verb) = names(&others);
            out.push(format!("The {names} of the {submenu} {verb}, too."));
        }
        if menu.one_only {
            out.push(format!(
                "The {submenu} isn't shown when more than one is selected."
            ));
        }
    }
    out
}

/// A `where` as it follows "only when".
fn condition(written: Option<&str>) -> String {
    let written = written.unwrap_or_default();
    in_words(written).unwrap_or_else(|| format!("`{}` is true", collapse(written)))
}

/// "'Find' and 'Selection mode'", "decide"
fn names(properties: &[&'static str]) -> (String, &'static str) {
    let names: Vec<String> = properties
        .iter()
        .map(|p| format!("'{}'", label_of(p)))
        .collect();
    let verb = if names.len() == 1 {
        "decides"
    } else {
        "decide"
    };
    (and_list(&names), verb)
}

/// What the condition gives for what the preview right-clicks.
fn situation(shown: Shown) -> String {
    match shown {
        Shown::Value(FieldValue::Yes) => "True for the current right-click.".into(),
        Shown::Value(FieldValue::No) => "Not true for the current right-click.".into(),
        Shown::Value(FieldValue::Text(t)) => format!("Gives {t} for the current right-click."),
        Shown::Value(FieldValue::CantEvaluate(why)) => {
            format!("Can't tell for the current right-click: {why}")
        }
        Shown::Value(FieldValue::SideEffect) => format!("{}.", capitalised(ONLY_REAL)),
        Shown::Pending | Shown::NotApplied(_) => "…".into(),
    }
}

// ---- quick picks ----

fn name(pick: QuickPick) -> &'static str {
    match pick {
        QuickPick::Several => "Several selected",
        QuickPick::Shift => "Shift held",
        QuickPick::HasExtension => "Has an extension",
    }
}

fn picks(app: &mut App, ui: &mut egui::Ui, cx: &FormCx, chain: &Chain, active: Option<QuickPick>) {
    let other = active.is_none() && chain.conditions().contains(&"where");
    let scope = UiBuilder::new().scope_id(Id::unique("details_quick_picks"));
    let wrapped = |ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        ui.spacing_mut().interact_size.y = PICK_HEIGHT;
        ui.spacing_mut().button_padding.y = 6.0;
        for pick in QuickPick::ALL {
            let is_on = active == Some(pick);
            let text = RichText::new(name(pick)).small();
            let r = ui.add(Button::new(text).selected(is_on));
            let r = r.on_hover_text(match () {
                () if is_on => "Click to clear the condition".to_string(),
                () if other => format!("`{}` replaces the condition above", pick.expr()),
                () => format!("`{}`", pick.expr()),
            });
            if r.clicked() {
                write_pick(app, ui, cx, chain, active, (!is_on).then_some(pick));
            }
        }
    };
    ui.scope_builder(scope, |ui| ui.horizontal_wrapped(wrapped));
}

/// Makes `new` the condition in place of `old`. "Several selected" is of no use to an entry whose
/// `mode` leaves several out, so that goes along, and away again when it was only there for it.
fn write_pick(
    app: &mut App,
    ui: &egui::Ui,
    cx: &FormCx,
    chain: &Chain,
    old: Option<QuickPick>,
    new: Option<QuickPick>,
) {
    let several = Some(QuickPick::Several);
    let set_mode = new == several && chain.one_only();
    let clear_mode = old == several && new != several && {
        let mode = spec_of(cx, "mode").map(|s| field_state(&cx.entry, s));
        let multiple = matches!(mode, Some(FieldState::Literal(Literal::Choice(m, _)))
            if m.eq_ignore_ascii_case("multiple"));
        // In a submenu it goes without one.
        multiple && chain.written_in.is_empty()
    };
    let key = cx.key("where");
    app.here.inspector.drop_draft(&key);
    let result = match app.errors_note(&cx.file) {
        Some(why) => Err(EditError::InvalidValue(why)),
        None => edit(app, &cx.file, EditKind::Other, |root| {
            let condition = new.map_or(FieldState::Unset, |p| FieldState::Expr(p.expr().into()));
            let mut fields = vec![("where", condition)];
            if set_mode {
                fields.push(("mode", multiple(root)));
            } else if clear_mode {
                fields.push(("mode", FieldState::Unset));
            }
            set_fields(root, cx.at, &fields)
        }),
    };
    settle_draft(app, ui, &key, result);
}

fn multiple(root: &Root) -> FieldState {
    let style = preferred_choice_style(root, "mode");
    FieldState::Literal(Literal::Choice("multiple".into(), style))
}

/// The edit that sets all of `fields` of the entry at `at`. One after the other: two properties
/// side by side can't be removed at once, both would take the blank between them.
fn set_fields(
    root: &Root,
    at: TextSize,
    fields: &[(&str, FieldState)],
) -> Result<Vec<TextEdit>, EditError> {
    let before = root.syntax().text().to_string();
    let mut text = before.clone();
    for (name, state) in fields {
        let (root, _) = Root::parse(&text);
        let Some(entry) = entry_at(&root, at) else {
            return Ok(Vec::new());
        };
        let spec = fields_for(entry.kind_name())
            .into_iter()
            .find(|s| s.name == *name);
        if let Some(spec) = spec {
            text = apply_edits(&text, &field_edits(&root, &entry, spec, state)?)?;
        }
    }
    Ok(diff_edit(&before, &text).into_iter().collect())
}

/// `mode` takes one word, so nothing says "with nothing selected or several".
const LOST: &str = "Sets the submenu's `mode` to multiple. With nothing selected it then doesn't \
                    show on a title bar, on Start or in a text box.";

/// A button for each submenu around the entry that never shows for several.
fn offer_several(app: &mut App, ui: &mut egui::Ui, menus: &InMenus) {
    for menu in menus.chain.around().iter().filter(|m| m.one_only) {
        ui.add_space(4.0);
        let button = Button::new(shown(ui, format!("Show {} for several too", menu.name))).wrap();
        let r = ui.add(button).on_hover_text(LOST);
        ui.ctx()
            .accesskit_node_builder(r.id, |n| n.set_description(LOST));
        if r.clicked()
            && let Some(source) = source_of(menus, menu.menu)
        {
            show_for_several(app, source);
        }
    }
}

fn source_of<'a>(menus: &'a InMenus, menu: &Entry) -> Option<&'a SourceRef> {
    let nesting = &menus.nesting;
    let mut all = nesting
        .written_in
        .iter()
        .chain(nesting.lands_in.iter().flatten());
    all.find(|(_, e)| e == menu).map(|(source, _)| source)
}

fn show_for_several(app: &mut App, source: &SourceRef) {
    let file: &Path = &source.file;
    if let Some(why) = app.row_refusal(file, true) {
        app.status_note = Some(why);
        return;
    }
    let at = source.range.start();
    let result = edit(app, file, EditKind::Other, |root| {
        set_fields(root, at, &[("mode", multiple(root))])
    });
    if let Err(e) = result {
        app.status_error = Some(format!("Could not change the submenu: {e}"));
    }
}
