//! The Theme and Settings tabs: the groups of a section's keys, the keys of the chosen group, and
//! the chosen key's value with where it is set (see `inspector::key_form`). Beside the theme is
//! the menu, which follows each edit.
//!
//! What is chosen is a key, set or not. The app's selection is the statement that sets it, so that
//! the caret, Delete and the like go to that; a selection made elsewhere chooses its key here.

use std::rc::Rc;

use eframe::egui::{
    self, Id, Key, Label, Rect, RichText, ScrollArea, Sense, UiBuilder, Vec2, vec2,
};
use nss_model::keys::KeyField;

use super::columns::{back_button, named};
use super::inspector::{self, KeyList, KeyRow};
use super::over::{self, HEADING, INSET, Item, MARGIN, Over, Rows, row_id};
use super::property_search::Search;
use super::rules::heading;
use super::style::{palette, subheading};
use super::top_bar::flat;
use super::{preview, scenario_bar};
use crate::app::App;
use crate::app::columns::is_in;
use crate::drop::FILE_CHANGED;

const GROUPS: &str = "Groups";
const PROPERTIES: &str = "Properties";
/// The widest the value's column fills.
const MAX_VALUE: f32 = 480.0;

/// The columns, in a narrow window one at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Step {
    #[default]
    Groups,
    Keys,
    Value,
    Menu,
}

const STEPS: [Step; 4] = [Step::Groups, Step::Keys, Step::Value, Step::Menu];

/// What gets the focus once it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Search,
    Groups,
    Keys,
    /// The button that leads to the menu.
    ToMenu,
}

#[derive(Default)]
pub(crate) struct KeysState {
    /// The chosen group; `None`: the first.
    group: Option<&'static str>,
    key: Option<&'static KeyField>,
    search: Search,
    step: Step,
    /// The selection was made elsewhere, and its key is to be shown.
    pub arrived: bool,
    /// The statement that sets the key can't be selected yet: its file has errors, or was edited
    /// since the build.
    waiting: bool,
    /// Scroll to the chosen key, or to the first.
    reveal: bool,
    focus: Option<Focus>,
    /// The column that had the focus when last drawn, so that Escape leads back from it.
    focused: Option<Step>,
    /// The refresh and the build of the preview the list is of.
    list: Option<(u64, u64, Rc<KeyList>)>,
}

impl KeysState {
    fn take_focus(&mut self, what: Focus) -> bool {
        self.focus.take_if(|f| *f == what).is_some()
    }

    fn group(&self, list: &KeyList) -> &'static str {
        self.group
            .or_else(|| list.groups.first().map(|(g, _)| *g))
            .unwrap_or_default()
    }

    /// The numbers of the keys in the second column: those of the group, or what is found.
    fn listed(&self, list: &KeyList) -> Vec<usize> {
        if self.search.is_on() {
            return self.search.found(list.rows.iter().map(|r| &r.choice));
        }
        let group = self.group(list);
        let rows = list.rows.iter().enumerate();
        rows.filter(|(_, r)| r.field.group == group)
            .map(|(i, _)| i)
            .collect()
    }

    /// Whether a narrow window shows the chosen key: its value, or its row.
    pub(crate) fn shows_chosen(&self) -> bool {
        match self.step {
            Step::Value => return true,
            Step::Menu => return false,
            Step::Groups if !self.search.is_on() => return false,
            Step::Groups | Step::Keys => {}
        }
        let (Some((_, _, list)), Some(key)) = (&self.list, self.key) else {
            return false;
        };
        let listed = self.listed(list);
        listed.iter().any(|i| list.rows[*i].field.key == key.key)
    }

    /// Goes to `step`, with the focus on what the next one was opened from.
    fn back_to(&mut self, step: Step) {
        self.step = step;
        self.reveal |= step == Step::Keys;
        self.focus = Some(match step {
            Step::Groups => Focus::Groups,
            Step::Keys => Focus::Keys,
            _ => Focus::ToMenu,
        });
    }
}

/// Shows the key `field` that is not set, or no key.
fn show_unset(app: &mut App, field: Option<&'static KeyField>) {
    app.select_nothing();
    app.here.inspector.leave();
    let keys = &mut app.here.keys;
    keys.key = field;
    (keys.arrived, keys.waiting) = (false, false);
}

/// Shows no key, and nothing is selected.
pub(crate) fn show_none(app: &mut App) {
    show_unset(app, None);
}

/// Shows the key `field`, which is about to be added.
pub(crate) fn show_key(app: &mut App, field: &'static KeyField) {
    show_unset(app, Some(field));
    let keys = &mut app.here.keys;
    keys.group = Some(field.group);
    keys.search.clear();
    keys.step = Step::Value;
    keys.reveal = true;
}

/// Shows the key `field` of the list, and selects the statement that sets it.
fn choose(app: &mut App, section: &str, field: &'static KeyField) {
    show_unset(app, Some(field));
    app.here.keys.group = Some(field.group);
    app.here.keys.reveal = true;
    app.status_note = None;
    select_winner(app, section, field);
    if app.here.keys.waiting && !has_errors(app, section, field) {
        // Its form works all the same, and the build is on its way.
        app.status_note = None;
    }
}

fn select_winner(app: &mut App, section: &str, field: &KeyField) {
    if let Some(sel) = inspector::winner(app, section, field.key) {
        let selected = app.click_row(sel, true);
        app.here.keys.arrived = false;
        app.here.keys.waiting = !selected;
    }
}

fn has_errors(app: &App, section: &str, field: &KeyField) -> bool {
    let winner = inspector::winner(app, section, field.key);
    winner.is_some_and(|w| app.errors_note(&w.file).is_some())
}

/// Why the statement of the chosen key isn't selected (see `App::refused_note`).
pub(crate) fn refused_note(app: &App) -> Option<String> {
    let section = app.tab().section()?;
    let field = app.here.keys.key.filter(|_| app.here.keys.waiting)?;
    let winner = inspector::winner(app, section, field.key)?;
    let why = app.row_refusal(&winner.file, true);
    Some(why.unwrap_or_else(|| FILE_CHANGED.into()))
}

/// See `App::select_focused`.
pub(crate) fn choose_focused(app: &mut App, focused: Id) {
    let (Some(section), Some((_, _, list))) = (app.tab().section(), app.here.keys.list.clone())
    else {
        return;
    };
    let listed = app.here.keys.listed(&list);
    let row = (0..listed.len()).find(|i| row_id(PROPERTIES, *i) == focused);
    let Some(field) = row.map(|i| list.rows[listed[i]].field) else {
        return;
    };
    if !is_held(app, section, field) {
        choose(app, section, field);
    }
}

/// Whether the key `field` is chosen, and selected as far as it can be: an assignment of it is, or
/// there is none.
fn is_held(app: &mut App, section: &str, field: &KeyField) -> bool {
    if app.here.keys.key.is_none_or(|k| k.key != field.key) {
        return false;
    }
    match app.here.selection {
        Some(_) => inspector::selected_statement(app, section, field).is_some(),
        None => inspector::winner(app, section, field.key).is_none(),
    }
}

/// The keys as of the last build, with the one that was selected elsewhere chosen; `None` before
/// the first build.
fn sync(app: &mut App, section: &'static str) -> Option<Rc<KeyList>> {
    let built = (app.ws.as_ref()?.generation(), app.preview.rebuild_count());
    let list = match &app.here.keys.list {
        Some((generation, build, list)) if (*generation, *build) == built => list.clone(),
        _ => {
            let list = Rc::new(inspector::key_list(app, section)?);
            app.here.keys.list = Some((built.0, built.1, list.clone()));
            list
        }
    };
    if std::mem::take(&mut app.here.keys.arrived)
        && let Some((file, entry)) = app.current_entry()
        && let Some((of, names)) = inspector::keys_of(app, &file, &entry)
        && of == section
        && let Some((name, _)) = names.first()
    {
        let field = inspector::key_field(section, name);
        app.here.inspector.leave();
        let keys = &mut app.here.keys;
        keys.key = Some(field);
        keys.group = Some(field.group);
        keys.search.clear();
        keys.step = Step::Value;
        (keys.reveal, keys.waiting) = (true, false);
    }
    if app.here.keys.waiting
        && let Some(field) = app.here.keys.key
    {
        let winner = inspector::winner(app, section, field.key);
        match winner.map(|w| app.row_refusal(&w.file, true).is_none()) {
            Some(true) if app.here.selection.is_none() => select_winner(app, section, field),
            Some(false) => {}
            _ => app.here.keys.waiting = false,
        }
    }
    Some(list)
}

/// Escape goes a column back, and first empties the search. Call before the tab is drawn.
fn escape(app: &mut App, ctx: &egui::Context, narrow: bool) {
    let pressed = ctx.input(|i| i.key_pressed(Key::Escape));
    if !pressed || ctx.memory(|m| m.focused().is_some()) || app.modal_open() {
        return;
    }
    let keys = &mut app.here.keys;
    let Some(from) = keys.focused else { return };
    match from {
        Step::Groups if keys.search.escape() => {
            keys.focus = Some(Focus::Search);
            keys.reveal = true;
        }
        Step::Groups => return,
        Step::Keys => keys.back_to(Step::Groups),
        Step::Value => go_back_from_value(keys, narrow),
        Step::Menu => keys.back_to(Step::Value),
    }
    ctx.request_repaint();
}

fn go_back_from_value(keys: &mut KeysState, narrow: bool) {
    keys.back_to(Step::Keys);
    if narrow && keys.search.is_on() {
        // What was found is below the search field.
        keys.step = Step::Groups;
    }
}

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    let Some(section) = app.tab().section() else {
        return;
    };
    let Some(list) = sync(app, section) else {
        ui.weak("Reading the project…");
        return;
    };
    let ctx = ui.ctx().clone();
    let narrow = over::is_narrow(&ctx);
    escape(app, &ctx, narrow);
    let has_menu = section == "theme";
    let width = ui.available_width();
    let share = |share: f32, least: f32, most: f32| (width * share).clamp(least, most);
    let widths = match has_menu {
        true => vec![
            share(0.184, 166.0, 236.0),
            share(0.223, 205.0, 300.0),
            share(0.285, 262.0, 400.0),
        ],
        false => vec![share(0.239, 200.0, 306.0), share(0.286, 250.0, 366.0)],
    };
    let step = app.here.keys.step as usize;
    let mut areas = [Rect::NOTHING; STEPS.len()];
    over::columns(ui, &widths, step, |ui, i| {
        areas[i] = ui.max_rect();
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        match STEPS[i] {
            Step::Groups => groups(app, ui, section, &list, narrow),
            Step::Keys => {
                keys_heading(app, ui, &list, narrow);
                keys(app, ui, section, &list);
            }
            Step::Value => value(app, ui, section, narrow),
            Step::Menu => menu(app, ui, narrow),
        }
    });
    let focused = ctx.memory(|m| m.focused());
    let column = match focused {
        // Escape closes these first.
        _ if egui::Popup::is_any_open(&ctx) || app.complete.is_open(&ctx) => None,
        Some(id) => (0..areas.len()).find(|i| is_in(&ctx, id, areas[*i])),
        None => narrow.then_some(step),
    };
    app.here.keys.focused = column.map(|i| STEPS[i]);
}

fn groups(app: &mut App, ui: &mut egui::Ui, section: &'static str, list: &KeyList, narrow: bool) {
    let any = list.rows.iter().any(|r| r.text.is_none());
    let mut add = None;
    heading(
        ui,
        app.tab().name(),
        |_| {},
        |ui| {
            // It gets the focus back when the page is left, whatever is drawn before it then.
            let place = UiBuilder::new().scope_id(Id::unique(("opener", "add key")));
            ui.scope_builder(place, |ui| {
                let button = named(ui.add_enabled(any, flat("Add")), "Add property".into());
                let button = button.on_disabled_hover_text("Everything is set");
                add = button.clicked().then_some(button.id);
            });
        },
    );
    if let Some(opener) = add
        && let Some(page) = inspector::add_page(app, section)
    {
        app.open_over(Over::AddProperty(Box::new(page)), opener);
        ui.ctx().request_repaint();
    }
    let state = &mut app.here.keys;
    let was_on = state.search.is_on();
    let focus = state.take_focus(Focus::Search);
    let on = state.search.show(ui, "find_key", focus);
    if on {
        state.focus = Some(match state.search.is_on() {
            true => Focus::Keys,
            false => Focus::Groups,
        });
    }
    if narrow && state.search.is_on() {
        keys(app, ui, section, list);
        return;
    }
    state.reveal |= was_on && !state.search.is_on();
    let items: Vec<Item> = list
        .groups
        .iter()
        .map(|(group, set)| Item {
            title: group,
            name: (*group).to_string(),
            description: match set {
                0 => "Nothing set".into(),
                n => format!("{n} set"),
            },
            aside: (*set > 0).then(|| set.to_string()),
            ..Item::default()
        })
        .collect();
    let group = state.group(list);
    let chosen = list.groups.iter().position(|(g, _)| *g == group);
    let chosen = chosen.filter(|_| !state.search.is_on());
    let focus = state.take_focus(Focus::Groups);
    let did = over::list(ui, GROUPS, &items, chosen, focus);
    if let Some(i) = did.chosen.filter(|i| chosen != Some(*i)) {
        show_unset(app, None);
        app.status_note = None;
        let state = &mut app.here.keys;
        state.group = Some(list.groups[i].0);
        state.search.clear();
        state.reveal = true;
        ui.ctx().request_repaint();
    }
    if did.click || did.enter {
        let state = &mut app.here.keys;
        state.step = Step::Keys;
        if did.enter {
            state.focus = Some(Focus::Keys);
        }
        ui.ctx().request_repaint();
    }
}

fn keys_heading(app: &mut App, ui: &mut egui::Ui, list: &KeyList, narrow: bool) {
    let state = &app.here.keys;
    let title = match state.search.is_on() {
        true => "Found",
        false => state.group(list),
    };
    let tab = app.tab().name();
    let mut back = false;
    heading(
        ui,
        title,
        |ui| {
            if narrow {
                ui.scope(|ui| {
                    ui.set_max_width(ui.available_width() * 0.45);
                    back = back_button(ui, tab).clicked();
                });
            }
        },
        |_| {},
    );
    if back {
        app.here.keys.back_to(Step::Groups);
        ui.ctx().request_repaint();
    }
}

fn keys(app: &mut App, ui: &mut egui::Ui, section: &'static str, list: &KeyList) {
    let state = &mut app.here.keys;
    let listed = state.listed(list);
    if listed.is_empty() {
        let place = ui.available_rect_before_wrap();
        let place = place.shrink2(vec2(INSET + MARGIN, 0.0));
        ui.new_child(UiBuilder::new().max_rect(place))
            .weak("Nothing found.");
        return;
    }
    let searching = state.search.is_on();
    let is_chosen = |row: &KeyRow| state.key.is_some_and(|k| k.key == row.field.key);
    let chosen = listed.iter().position(|i| is_chosen(&list.rows[*i]));
    let stop = chosen.unwrap_or(0);
    let shown = Rows {
        name: PROPERTIES,
        count: listed.len(),
        tall: listed.len(),
        stop,
        reveal: std::mem::take(&mut state.reveal).then_some(stop),
    };
    let mut to = None;
    if state.take_focus(Focus::Keys) {
        ui.memory_mut(|m| m.request_focus(row_id(PROPERTIES, stop)));
        to = chosen.is_none().then_some(stop);
    }
    let did = over::rows(ui, &shown, |ui, place| {
        let row = &list.rows[listed[place.index]];
        let (label, group) = (row.field.label, row.field.group);
        let text = row.text.as_deref().unwrap_or("default");
        let item = Item {
            title: label,
            name: match searching {
                true => format!("{label}, {group}"),
                false => label.to_string(),
            },
            description: text.to_string(),
            about: Some(text),
            aside: searching.then(|| group.to_string()),
            ..Item::default()
        };
        let is_chosen = chosen == Some(place.index);
        over::row(ui, &place, &item, is_chosen, Sense::CLICK)
    });
    if let Some(field) = did.chosen.or(to).map(|i| list.rows[listed[i]].field)
        && !is_held(app, section, field)
    {
        choose(app, section, field);
        ui.ctx().request_repaint();
    }
    if did.click || did.enter {
        app.here.keys.step = Step::Value;
        if did.enter
            && let Some(field) = app.here.keys.key
        {
            over::surrender_focus(ui.ctx());
            inspector::focus_editor(app, section, field);
        }
        ui.ctx().request_repaint();
    }
}

fn value(app: &mut App, ui: &mut egui::Ui, section: &'static str, narrow: bool) {
    let place = ui.max_rect().shrink2(vec2(16.0, 0.0));
    let label = UiBuilder::new().accessibility_label("Inspector");
    ui.scope_builder(label.max_rect(place), |ui| {
        ui.spacing_mut().item_spacing.x = INSET;
        if narrow {
            value_bar(app, ui, section);
        }
        let key = app.here.keys.key;
        ScrollArea::vertical()
            .id_salt(("key_value", key.map(|f| f.key)))
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                // The scroll bar has room of its own.
                ui.set_max_width((ui.available_width() - INSET).min(MAX_VALUE));
                match key {
                    Some(field) => {
                        let title = match section {
                            "theme" => subheading(field.label),
                            _ => RichText::new(field.label).heading(),
                        };
                        value_heading(ui, title, narrow);
                        inspector::key_form(app, ui, section, field);
                    }
                    None => {
                        if !narrow {
                            // On the line of the headings.
                            ui.add_space(INSET + MARGIN);
                        }
                        let text = "Choose a property to see what it does and to set its value.";
                        ui.label(RichText::new(text).color(palette(ui.visuals()).muted));
                    }
                }
                ui.separator();
                inspector::target_picker(app, ui, section);
                if section == "theme" {
                    backdrop(app, ui);
                }
                ui.add_space(MARGIN);
            });
    });
}

/// `title` on the line of the other columns' headings.
fn value_heading(ui: &mut egui::Ui, title: RichText, narrow: bool) {
    let title = Label::new(title).truncate();
    if narrow {
        ui.add(title);
        return;
    }
    let (_, place) = ui.allocate_space(vec2(ui.available_width(), HEADING - INSET));
    let middle = egui::Layout::left_to_right(egui::Align::Center);
    let place = place.translate(vec2(0.0, INSET / 2.0));
    ui.new_child(UiBuilder::new().max_rect(place).layout(middle))
        .add(title);
}

/// Back, and the way to the menu, above the value in a narrow window.
fn value_bar(app: &mut App, ui: &mut egui::Ui, section: &str) {
    let state = &mut app.here.keys;
    let back_to = match (state.search.is_on(), state.key) {
        (true, _) => "what was found",
        (false, key) => key.map_or("the properties", |k| k.group),
    };
    let to_menu = state.take_focus(Focus::ToMenu);
    let (mut back, mut on) = (false, false);
    ui.add_space(INSET);
    ui.horizontal(|ui| {
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width() * 0.6);
            back = back_button(ui, back_to).clicked();
        });
        if section == "theme" {
            let right = egui::Layout::right_to_left(egui::Align::Center);
            ui.with_layout(right, |ui| {
                let button = ui.add(flat("See the menu"));
                if to_menu {
                    button.request_focus();
                }
                on = button.clicked();
            });
        }
    });
    ui.add_space(INSET);
    if back {
        go_back_from_value(&mut app.here.keys, true);
    }
    if on {
        app.here.keys.step = Step::Menu;
    }
    if back || on {
        ui.ctx().request_repaint();
    }
}

fn backdrop(app: &mut App, ui: &mut egui::Ui) {
    let label = over::field_label(ui, "Behind the menu");
    let current = app.backdrop.choice().clone();
    let width = ui.available_width();
    let picked = ui
        .horizontal(|ui| scenario_bar::backdrop_picker(ui, label, &current, Some(width)))
        .inner;
    if let Some(picked) = picked {
        app.set_backdrop(picked);
    }
    if let Some(why) = app.backdrop.note().filter(|n| !n.is_empty()) {
        ui.label(RichText::new(why).color(ui.visuals().warn_fg_color));
    }
}

fn menu(app: &mut App, ui: &mut egui::Ui, narrow: bool) {
    if narrow {
        let to = app.here.keys.key.map_or("the value", |k| k.label);
        let mut back = false;
        ui.add_space(INSET);
        ui.horizontal(|ui| {
            ui.add_space(INSET);
            back = back_button(ui, to).clicked();
        });
        ui.add_space(INSET);
        if back {
            app.here.keys.back_to(Step::Value);
            ui.ctx().request_repaint();
        }
    }
    preview::menu(app, ui);
}
