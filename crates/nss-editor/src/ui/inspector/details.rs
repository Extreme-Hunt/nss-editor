//! The details of a menu entry: its title and command, where and when it shows, what else is set,
//! and what can be done with it.

use eframe::egui::containers::menu::MenuButton;
use eframe::egui::{self, Id, RichText, UiBuilder};
use nss_model::Entry;
use nss_model::ast::AstNode;
use nss_model::form::{FieldSpec, fields_for};
use nss_model::templates::NewEntry;
use nss_preview::Explain;
use rowan::TextRange;

use super::fields::field_row;
use super::icon::IconFor;
use super::{FormCx, add_property, places, preview_section, read_only_value, rules, when};
use crate::app::clipboard::EntryAction;
use crate::app::{App, Placement, Selection, Tab};
use crate::ui::columns::KINDS;
use crate::ui::top_bar::flat;
use crate::ui::{add_kind_buttons, link, style};
use nss_model::project::relative;

/// Between two fields.
pub(super) const GAP: f32 = 9.0;

/// Whether `entry` has this form.
pub(super) fn is_menu_entry(entry: &Entry) -> bool {
    matches!(entry, Entry::Item(_) | Entry::Menu(_) | Entry::Separator(_))
}

/// Whether the field shows with an empty editor while it is not set.
pub(super) fn is_always_shown(name: &str) -> bool {
    matches!(name, "title" | "cmd" | "args" | "where")
}

/// The field that Enter on the entry's row goes to.
pub(super) fn first_field(entry: &Entry) -> &'static str {
    match entry {
        Entry::Separator(_) => "where",
        Entry::VarDecl(_) | Entry::ImageDecl(_) => "name",
        Entry::Modify(_) | Entry::Remove(_) => match rules::is_always_shown(entry, "find") {
            true => "find",
            false => first_set(entry),
        },
        _ => "title",
    }
}

/// What a rule finds its entries by.
fn first_set(rule: &Entry) -> &'static str {
    match rule.prop("find") {
        Some(_) => "find",
        None => "where",
    }
}

/// The property `name` of an entry like the one shown, if it has one.
pub(super) fn spec_of(cx: &FormCx, name: &str) -> Option<&'static FieldSpec> {
    let mut fields = fields_for(cx.entry.kind_name()).into_iter();
    fields.find(|s| s.name == name)
}

pub(super) fn form(
    app: &mut App,
    ui: &mut egui::Ui,
    cx: &FormCx,
    explain: Option<Option<&Explain>>,
) {
    let mut others = fields_for(cx.entry.kind_name());
    let command = command(app, cx);
    for name in ["title", command, "args"] {
        if name == command {
            body_commands(app, ui, cx);
        }
        if let Some(i) = others.iter().position(|s| s.name == name) {
            field_row(app, ui, cx, others.remove(i));
            ui.add_space(GAP);
        }
    }
    others.retain(|s| !matches!(s.name, "type" | "where"));
    let menus = places::in_menus(app, cx);
    places::shows_on(app, ui, cx, &menus);
    ui.add_space(GAP);
    when::only_when(app, ui, cx, &menus);
    ui.add_space(GAP);

    let (set, unset): (Vec<_>, Vec<_>) = others.into_iter().partition(|s| {
        cx.entry.prop(s.name).is_some() || app.here.inspector.in_use(&cx.key(s.name))
    });
    for spec in set {
        field_row(app, ui, cx, spec);
        ui.add_space(GAP);
    }
    ui.label(RichText::new("In the preview").small().weak());
    preview_section(ui, explain);
    ui.add_space(GAP);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
        change_icon(app, ui, cx);
        add_property(app, ui, cx, unset);
    });
    ui.add_space(GAP);
    ui.separator();
    actions(app, ui, cx);
    source_link(app, ui, cx);
}

/// The property that stands in the command's place: the first that is set, or was just added.
/// None of them (an empty name) when the commands are in the entry's body.
fn command(app: &App, cx: &FormCx) -> &'static str {
    let Entry::Item(item) = &cx.entry else {
        return "";
    };
    let mut ways = fields_for("item");
    ways.retain(|s| s.name == "cmd" || s.name.starts_with("cmd-"));
    let in_use = |s: &&&'static FieldSpec| app.here.inspector.in_use(&cx.key(s.name));
    let set = ways.iter().find(|s| cx.entry.prop(s.name).is_some());
    match set.or_else(|| ways.iter().find(in_use)) {
        Some(spec) => spec.name,
        None if item.command_groups().is_empty() => "cmd",
        None => "",
    }
}

/// The commands in an item's braces, which are only changed in the text.
fn body_commands(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    let Entry::Item(item) = &cx.entry else { return };
    let groups = item.command_groups();
    if groups.is_empty() {
        return;
    }
    ui.label(RichText::new("Commands").small().weak());
    for group in groups {
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let range = TextRange::new(
            first.syntax().text_range().start(),
            last.syntax().text_range().end(),
        );
        let text: Vec<String> = group
            .iter()
            .map(|p| p.syntax().text().to_string())
            .collect();
        read_only_value(app, ui, &cx.file, &text.join(" "), range);
    }
    ui.add_space(GAP);
}

fn change_icon(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    let Some(spec) = spec_of(cx, "image") else {
        return;
    };
    let button = super::opener(ui, "change icon", true, "Change icon");
    if button.clicked() {
        IconFor::field(app, cx, spec).open(app, button.id);
    }
}

/// Move up, Move down, Add below (a list with an Add of its own does without) and Delete. They
/// keep their ids, and so the focus, when the form above them changes.
pub(super) fn actions(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    let place = UiBuilder::new().scope_id(Id::unique("details_actions"));
    ui.scope_builder(place, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let blocks = app.entry_blocks();
            let moves = [EntryAction::MoveUp, EntryAction::MoveDown];
            let [up, down] = moves.map(|action| {
                let why = blocks.why_not(action);
                let text = match action {
                    EntryAction::MoveUp => "Move up",
                    _ => "Move down",
                };
                let r = ui.add_enabled(why.is_none(), flat(text));
                r.on_disabled_hover_text(why.unwrap_or_default())
            });
            for (action, r, other) in [(moves[0], &up, &down), (moves[1], &down, &up)] {
                if r.clicked() && may_act(app, cx) {
                    app.run_entry_action(ui.ctx(), action);
                    if r.has_focus() && app.entry_blocks().why_not(action).is_some() {
                        // At the end of its menu: only the way back is left.
                        other.request_focus();
                    }
                }
            }
            if app.tab() != Tab::Rules
                && let Some(kind) = add_below_menu(app, ui)
                && may_act(app, cx)
            {
                add_below(app, kind);
            }
            let danger = style::palette(ui.visuals()).danger;
            if ui
                .add(flat(RichText::new(delete_text(&cx.entry)).color(danger)))
                .clicked()
                && may_act(app, cx)
            {
                app.delete_selected();
                if matches!(app.tab(), Tab::Menu | Tab::Preview | Tab::Rules) {
                    app.back_to_row(ui.ctx());
                }
            }
        });
    });
}

fn delete_text(entry: &Entry) -> &'static str {
    match entry {
        Entry::Modify(_) | Entry::Remove(_) => "Delete rule",
        Entry::VarDecl(_) => "Delete variable",
        Entry::ImageDecl(_) => "Delete image",
        _ => "Delete",
    }
}

fn add_below_menu(app: &App, ui: &mut egui::Ui) -> Option<NewEntry> {
    let add = MenuButton::from_button(flat("Add below")).config(style::menu_config());
    let (_, added) = add.ui(ui, |ui| match app.tab() {
        Tab::Menu | Tab::Preview => KINDS.iter().find_map(|(kind, label)| {
            ui.button(*label).clicked().then(|| {
                ui.close();
                *kind
            })
        }),
        _ => add_kind_buttons(ui),
    });
    added?.inner
}

/// Whether the entry may be changed; says why not.
fn may_act(app: &mut App, cx: &FormCx) -> bool {
    let why = app.errors_note(&cx.file);
    let may = why.is_none();
    if !may {
        app.status_note = why;
    }
    may
}

fn add_below(app: &mut App, kind: NewEntry) {
    let in_menu = matches!(app.tab(), Tab::Menu | Tab::Preview);
    let depth = app.selected_depth().filter(|_| in_menu);
    match depth {
        Some(depth) => app.add_to_column(depth, kind),
        None => app.add_entry_at(kind, Placement::After),
    }
}

/// The file it is in, which opens the text at it.
pub(super) fn source_link(app: &mut App, ui: &mut egui::Ui, cx: &FormCx) {
    let Some(ws) = app.ws.as_ref() else { return };
    let mut text = relative(ws.root(), &cx.file);
    if !is_menu_entry(&cx.entry) {
        let before = ws
            .doc(&cx.file)
            .and_then(|d| d.text().get(..cx.start().into()));
        let line = before.map_or(1, |t| t.matches('\n').count() + 1);
        text = format!("{text}:{line}");
    }
    let text = RichText::new(text).small();
    let link = link(ui, text).on_hover_text("Open its place in the text");
    if link.clicked() {
        app.select_text(Selection {
            file: cx.file.clone(),
            range: cx.entry.syntax().text_range(),
        });
    }
}
