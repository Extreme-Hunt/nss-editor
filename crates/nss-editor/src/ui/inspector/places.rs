//! "Shows on": a button for each place that is right-clicked, which turns it on or off in the
//! entry's `type`.

use std::rc::Rc;

use eframe::egui::{
    self, Align, Button, FontId, Id, Label, Layout, Pos2, RichText, Shape, Stroke, UiBuilder, pos2,
    vec2,
};
use nss_model::Entry;
use nss_model::edit::{QuoteStyle, preferred_quote, string_literal_styled};
use nss_model::form::FieldState;
use nss_preview::SourceRef;
use nss_preview::columns::{Nesting, RowKey};
use nss_preview::places::{
    Chain, Place, Shows, TypeEdit, ignored_type, only_elsewhere, shows, with_place,
};

use super::details::spec_of;
use super::fields::{commit, field_row};
use super::{FormCx, rows};
use crate::app::App;
use crate::document::EditKind;
use crate::ui::columns::half_circle;
use crate::ui::direction::shown;
use crate::ui::style::palette;

const HEIGHT: f32 = 50.0;
const GAP: f32 = 4.0;
/// The least width "Taskbar" fits in.
const MIN_WIDTH: f32 = 52.0;

/// The entry with the submenus around it, and where those are written.
pub(super) struct InMenus {
    pub chain: Chain,
    pub nesting: Nesting,
}

/// What "Shows on" says of an entry.
pub(super) struct ShowsOn {
    chain: Chain,
    /// How it shows at each of [`Place::ALL`], and what a click there does to its `type`.
    places: Vec<(Shows, TypeEdit)>,
    /// Why it is on none of them.
    elsewhere: Option<String>,
}

impl ShowsOn {
    fn of(chain: &Chain) -> ShowsOn {
        let look = |place: &Place| {
            let shows = shows(chain, *place);
            let is_on = !matches!(shows, Shows::No { .. });
            (shows, with_place(chain, *place, !is_on))
        };
        ShowsOn {
            chain: chain.clone(),
            places: Place::ALL.iter().map(look).collect(),
            elsewhere: only_elsewhere(chain).map(|names| format!("Shows only on {names}.")),
        }
    }
}

/// [`ShowsOn`] of `chain`, which takes too long to be worked out for each frame.
fn shows_of(app: &mut App, chain: &Chain) -> Rc<ShowsOn> {
    let known = &mut app.here.inspector.shows;
    known.take_if(|known| known.chain != *chain);
    known
        .get_or_insert_with(|| Rc::new(ShowsOn::of(chain)))
        .clone()
}

/// The submenus are those of the last build. Until the next one has seen an edit they stay, and
/// for an entry it has not seen at all they are the ones in its own file.
pub(super) fn in_menus(app: &mut App, cx: &FormCx) -> InMenus {
    if let Some(entry) = &cx.refreshed {
        let source = SourceRef {
            file: cx.file.clone(),
            range: entry.syntax().text_range(),
        };
        // Of a file that is imported twice, the row that is selected counts.
        let row = app
            .selected_row()
            .filter(|key| matches!(key, RowKey::Own { source: s, .. } if s.range == source.range));
        let row = row.cloned().or_else(|| app.preview.path_to(&source)?.pop());
        app.here.inspector.nesting = row.and_then(|key| app.preview.menus_around(&key));
    }
    let nesting = match &app.here.inspector.nesting {
        Some(nesting) => nesting.clone(),
        None => written_around(cx),
    };
    let entries = |menus: &[(SourceRef, Entry)]| menus.iter().map(|(_, e)| e.clone()).collect();
    InMenus {
        chain: Chain {
            entry: cx.entry.clone(),
            written_in: entries(&nesting.written_in),
            lands_in: nesting.lands_in.as_deref().map(entries),
        },
        nesting,
    }
}

/// The submenus around the entry in its own file.
fn written_around(cx: &FormCx) -> Nesting {
    let around = cx.entry.syntax().ancestors().skip(1);
    let menus = around.filter_map(Entry::cast).filter_map(|e| {
        let source = SourceRef {
            file: cx.file.clone(),
            range: e.syntax().text_range(),
        };
        matches!(e, Entry::Menu(_)).then_some((source, e))
    });
    let mut written_in: Vec<_> = menus.collect();
    written_in.reverse();
    Nesting {
        written_in,
        lands_in: None,
    }
}

pub(super) fn shows_on(app: &mut App, ui: &mut egui::Ui, cx: &FormCx, menus: &InMenus) {
    let Some(spec) = spec_of(cx, "type") else {
        return;
    };
    let ignored = ignored_type(&cx.entry);
    let line = vec2(ui.available_width(), rows::LABEL_LINE);
    ui.allocate_ui_with_layout(line, Layout::left_to_right(Align::Center), |ui| {
        ui.label(RichText::new("Shows on").small().weak());
        if ignored.is_none() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().button_padding = vec2(4.0, 0.0);
                ui.spacing_mut().interact_size.y = rows::LABEL_LINE;
                let open = &mut app.here.inspector.all_places;
                let text = RichText::new("Other places").small();
                let text = if *open { text } else { text.weak() };
                let r = ui
                    .add(Button::selectable(*open, text))
                    .on_hover_text("Kinds of drives, the recycle bin and more");
                if r.clicked() {
                    *open = !*open;
                }
            });
        }
    });
    let width = ui.available_width();
    let columns = match ((width + GAP) / (MIN_WIDTH + GAP)) as usize {
        5.. => 5,
        n => n.clamp(1, 3),
    };
    let size = vec2(
        (width - GAP * (columns - 1) as f32) / columns as f32,
        HEIGHT,
    );
    let shows = shows_of(app, &menus.chain);
    let scope = UiBuilder::new()
        .scope_id(Id::unique("details_places"))
        .accessibility_label("Places");
    ui.scope_builder(scope, |ui| {
        if let Some(line) = &shows.elsewhere {
            ui.ctx()
                .accesskit_node_builder(ui.unique_id(), |n| n.set_description(line.clone()));
        }
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        let places: Vec<_> = Place::ALL.iter().zip(&shows.places).collect();
        for row in places.chunks(columns) {
            ui.horizontal(|ui| {
                for (place, (shows, edit)) in row {
                    place_button(app, ui, cx, (**place, shows, edit), size);
                }
            });
        }
    });
    if let Some(line) = &shows.elsewhere {
        ui.add(Label::new(shown(ui, RichText::new(line).small().weak())).wrap());
    }
    if let Some(why) = ignored {
        ui.add(Label::new(RichText::new(why).small().color(ui.visuals().warn_fg_color)).wrap());
    }
    if ignored.is_some() || app.here.inspector.all_places {
        ui.add_space(GAP);
        field_row(app, ui, cx, spec);
    }
}

fn name(place: Place) -> &'static str {
    match place {
        Place::File => "File",
        Place::Folder => "Folder",
        Place::Drive => "Drive",
        Place::Desktop => "Desktop",
        Place::Taskbar => "Taskbar",
    }
}

fn place_button(
    app: &mut App,
    ui: &mut egui::Ui,
    cx: &FormCx,
    (place, shows, edit): (Place, &Shows, &TypeEdit),
    size: egui::Vec2,
) {
    let is_on = !matches!(shows, Shows::No { .. });
    let state = match shows {
        Shows::Yes => "shows".to_string(),
        Shows::Sometimes { why } => format!("sometimes: {why}"),
        Shows::No { .. } => "doesn't show".to_string(),
    };
    let label = format!("{}, {state}", name(place));
    let refused = match edit {
        TypeEdit::Refused(why) => Some(why.clone()),
        _ => None,
    };
    let can_click = refused.is_none();
    let about = refused.unwrap_or_else(|| {
        let click = if is_on { "leave it out" } else { "show it" };
        format!("Click to {click} here")
    });
    let r = ui.add_enabled(can_click, Button::new("").min_size(size));
    ui.ctx().accesskit_node_builder(r.id, |n| {
        n.set_label(label);
        n.set_description(about.clone());
    });
    mark(ui, r.rect.center_top() + vec2(0.0, 16.0), shows);
    let look = palette(ui.visuals());
    let color = if can_click { look.text } else { look.muted };
    ui.painter().text(
        r.rect.center_bottom() - vec2(0.0, 16.0),
        egui::Align2::CENTER_CENTER,
        name(place),
        FontId::proportional(12.0),
        color,
    );
    let tip = match shows {
        Shows::Sometimes { why } => format!("Sometimes: {why}.\n{about}"),
        _ => about,
    };
    let r = r
        .on_hover_text(shown(ui, &tip))
        .on_disabled_hover_text(shown(ui, &tip));
    if !r.clicked() {
        return;
    }
    let (Some(spec), key) = (spec_of(cx, "type"), cx.key("type")) else {
        return;
    };
    app.here.inspector.drop_draft(&key);
    let written = cx.entry.prop("type").and_then(|p| p.value_text());
    let quote = written.as_deref().and_then(|t| match t.chars().next()? {
        '\'' => Some(QuoteStyle::Single),
        '`' => Some(QuoteStyle::Backtick),
        '"' => Some(QuoteStyle::Double),
        _ => None,
    });
    commit(app, ui, cx, spec, EditKind::Other, |root| {
        let quote = quote.unwrap_or_else(|| preferred_quote(root, "type"));
        match edit {
            TypeEdit::Set(text) => Some(FieldState::Expr(string_literal_styled(text, quote))),
            TypeEdit::Clear => Some(FieldState::Unset),
            TypeEdit::Refused(_) => None,
        }
    });
}

/// ✓, ◐ or –, drawn: not every font has them.
fn mark(ui: &egui::Ui, at: Pos2, shows: &Shows) {
    match shows {
        Shows::Yes => yes_mark(ui, at),
        Shows::Sometimes { .. } => {
            half_circle(ui.painter(), at, palette(ui.visuals()).sometimes);
        }
        Shows::No { .. } => no_mark(ui, at),
    }
}

/// ✓
pub(super) fn yes_mark(ui: &egui::Ui, at: Pos2) {
    let line = [(-5.0, 0.5), (-1.5, 4.0), (5.5, -4.0)];
    let line = line.map(|(x, y)| pos2(at.x + x, at.y + y));
    let stroke = Stroke::new(2.0, palette(ui.visuals()).accent);
    ui.painter().add(Shape::line(line.to_vec(), stroke));
}

/// –
pub(super) fn no_mark(ui: &egui::Ui, at: Pos2) {
    let line = Stroke::new(1.5, palette(ui.visuals()).muted);
    ui.painter().hline(at.x - 5.0..=at.x + 5.0, at.y, line);
}
