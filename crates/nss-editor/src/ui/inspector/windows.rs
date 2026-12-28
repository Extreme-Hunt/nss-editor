//! The details of one of Windows' own entries: what it is, hiding, renaming and moving it, and the
//! rules that change it. A change is a rule in the user's files (see [`App::change_windows`]).

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{
    Align, Align2, Button, ComboBox, FontSelection, Id, Key, Modifiers, Popup, Rect, Response,
    RichText, TextEdit, Ui, UiBuilder, vec2,
};
use nss_model::edit::{self, map_range};
use nss_preview::columns::RowKey;
use nss_preview::places::Reach;
use nss_preview::{SourceRef, Wish, capitalised};

use super::widgets::select_all;
use super::windows_facts::{Facts, MenuChoice, RuleLine, current_menus, facts_of, try_rules};
use crate::app::App;
use crate::drop::FILE_CHANGED;
use crate::ui::direction::{in_box, in_field, shown};
use crate::ui::drop_down;
use crate::ui::style::{self, palette};
use crate::ui::top_bar::flat;
use crate::ui::{link, page_error};
use crate::workspace::{REFRESH_DELAY, Workspace};

const GAP: f32 = 9.0;

/// What can be done to one of Windows' entries, here and in the menu of its row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowsAction {
    Hide,
    Show,
    Rename,
    Move,
}

#[derive(Default)]
pub(super) struct WindowsState {
    /// The entry the rest is of.
    key: Option<RowKey>,
    /// Since when.
    since: Option<Instant>,
    facts: Option<Arc<Facts>>,
    open: Option<Open>,
    /// Why the last change was not made, and the build that was said of.
    refused: Option<(String, u64)>,
    /// That was just said: it is scrolled into view.
    reveal_refused: bool,
    focus: Option<Focus>,
}

/// What is asked below the buttons.
enum Open {
    Rename(Rename),
    Move(Move),
}

struct Rename {
    text: String,
    /// It was only opened: it gets the focus, with all of its text selected.
    is_new: bool,
    /// It was drawn since [`WindowsState::is_left`] last looked.
    drawn: bool,
    /// It was in sight in the last frame.
    shown: bool,
    /// The focus was lost to a mouse button that is still down.
    leaving: bool,
}

struct Move {
    menu: Option<RowKey>,
    place: Place,
    /// The entry it goes before or after.
    beside: Option<RowKey>,
    is_new: bool,
    /// It was opened or got longer: it is scrolled into view.
    reveal: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    First,
    Last,
    Before,
    After,
}

impl Place {
    const ALL: [(Place, &str); 4] = [
        (Place::First, "First"),
        (Place::Last, "Last"),
        (Place::Before, "Before…"),
        (Place::After, "After…"),
    ];

    fn is_beside(self) -> bool {
        matches!(self, Place::Before | Place::After)
    }
}

/// The button that gets the focus.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    First,
    Rename,
    Move,
}

impl WindowsState {
    /// The first button gets the focus.
    pub(super) fn focus_first(&mut self) {
        self.focus = Some(Focus::First);
    }

    /// Whether a title was being typed in a field in sight, which then is dropped.
    pub(super) fn discard_title(&mut self) -> bool {
        let shown = self.shows_title();
        if shown {
            self.open = None;
        }
        shown
    }

    pub(super) fn shows_title(&self) -> bool {
        matches!(&self.open, Some(Open::Rename(r)) if r.shown)
    }

    /// Whether the field with the title being typed is no longer there. Leaving it writes it.
    fn is_left(&mut self) -> bool {
        let Some(Open::Rename(r)) = &mut self.open else {
            return false;
        };
        r.shown = std::mem::take(&mut r.drawn);
        !r.shown && !r.is_new && self.refused.is_none()
    }

    /// Another tab was opened. A title left as it was has nothing to say.
    pub(super) fn leave(&mut self) {
        self.focus = None;
        let now = self.facts.as_ref().map(|f| f.title.as_str());
        self.open
            .take_if(|open| matches!(open, Open::Rename(r) if now == Some(r.text.trim())));
        if let Some(Open::Rename(r)) = &mut self.open {
            r.shown = false;
        }
    }

    /// `edits` changed `file`: the rules listed move with them, as what is clicked to leave the
    /// title is one of these, and the title is written first.
    pub(super) fn follow(&mut self, file: &Path, edits: &[edit::TextEdit]) {
        let Some(facts) = &mut self.facts else { return };
        for rule in &mut Arc::make_mut(facts).rules {
            if rule.source.file == file {
                // One that is gone is nowhere, and found nowhere.
                let range = map_range(rule.source.range, edits);
                rule.source.range = range.unwrap_or_default();
            }
        }
    }

    /// Where the rule at `i` of those listed is now.
    fn rule_at(&self, i: usize) -> Option<SourceRef> {
        let rule = self.facts.as_ref()?.rules.get(i)?;
        Some(rule.source.clone())
    }

    fn take_title(&mut self) -> Option<(RowKey, String)> {
        let Some(Open::Rename(r)) = self.open.take_if(|o| matches!(o, Open::Rename(_))) else {
            return None;
        };
        let now = self.facts.as_ref().map(|f| f.title.as_str());
        let changed = now != Some(r.text.trim());
        self.key.clone().zip(changed.then_some(r.text))
    }

    /// The last known ones, when they are of `key`.
    fn facts_for(&self, key: &RowKey) -> Option<&Facts> {
        self.facts.as_deref().filter(|f| f.key == *key)
    }
}

/// Makes the state that of `key`. A title that was being typed for another one is written later.
fn turn_to(app: &mut App, key: Option<&RowKey>) {
    if app.here.inspector.windows.key.as_ref() == key {
        return;
    }
    let left = app.here.inspector.windows.take_title();
    app.left_title = left.or(app.left_title.take());
    app.here.inspector.windows = WindowsState {
        key: key.cloned(),
        since: Some(Instant::now()),
        ..WindowsState::default()
    };
}

/// Call before the details of something are drawn.
pub(super) fn follow_selection(app: &mut App) {
    let key = app.here.windows.clone();
    turn_to(app, key.as_ref());
}

/// Writes the title of a field that was left. Call after the panels.
pub(crate) fn write_left_title(app: &mut App) {
    let is_left = app.here.inspector.windows.is_left();
    if !is_left && app.left_title.is_none() {
        return;
    }
    let done = finish_title(app);
    let state = &mut app.here.inspector.windows;
    // The field may be out of sight.
    state.leave();
    if is_left && done {
        state.open = None;
    }
}

/// Writes the title that is being typed, before something that needs all of the text. `false` when
/// it is refused: then the field stays, with the reason. That is said once; what was asked for
/// after that goes on without the title. A refused one is only tried again while it is in sight.
pub(crate) fn finish_title(app: &mut App) -> bool {
    if let Some((key, title)) = app.left_title.take() {
        // A refusal is in the status bar: there are other details now.
        let _ = app.change_windows(&key, &Wish::Title(title));
    }
    let state = &app.here.inspector.windows;
    let (Some(Open::Rename(r)), Some(key)) = (&state.open, state.key.clone()) else {
        return true;
    };
    let title = r.text.clone();
    let now = state.facts.as_ref().map(|f| f.title.as_str());
    let out_of_sight = state.refused.is_some() && !r.shown;
    if now == Some(title.trim()) || out_of_sight || is_refused(app) {
        return true;
    }
    let done = change(app, &key, &Wish::Title(title));
    if done {
        let state = &mut app.here.inspector.windows;
        state.open = None;
        state.focus = Some(Focus::Rename);
    }
    done
}

/// What is known of `key`, brought up to date with the build; the last known while the next is to
/// come. Rules are tried once the selection has rested, or `at_once`.
fn facts(app: &mut App, key: &RowKey, at_once: bool) -> Option<Arc<Facts>> {
    let build = app.preview.rebuild_count();
    let known = &app.here.inspector.windows.facts;
    if known.as_ref().is_none_or(|f| f.build != build)
        && let Some(new) = facts_of(app, key)
    {
        app.here.inspector.windows.facts = Some(Arc::new(new));
    }
    let delay = app.ws.as_ref()?.refresh_delay();
    let state = &mut app.here.inspector.windows;
    let rested = state.since.is_some_and(|t| t.elapsed() >= delay);
    if (rested || at_once)
        && let Some(mut facts) = state.facts.take_if(|f| f.build == build && !f.tried)
    {
        try_rules(app, Arc::make_mut(&mut facts));
        app.here.inspector.windows.facts = Some(facts);
    }
    app.here.inspector.windows.facts.clone()
}

/// Whether the open menu of the selected row `key` has to wait for [`look_at`]: its details may
/// not be shown, or not for long enough.
pub(crate) fn needs_a_look(app: &App, key: &RowKey) -> bool {
    let current = |ws: &Workspace| app.preview.built_for == ws.generation();
    let build = app.preview.rebuild_count();
    let known = app.here.inspector.windows.facts_for(key);
    app.here.windows.as_ref() == Some(key)
        && app.ws.as_ref().is_some_and(current)
        && !known.is_some_and(|f| f.build == build && f.tried)
}

/// Finds out what can be done to `key`.
pub(crate) fn look_at(app: &mut App, key: &RowKey) {
    turn_to(app, Some(key));
    facts(app, key, true);
}

/// Starts `action` on `key`, which is selected.
pub(crate) fn start(app: &mut App, key: &RowKey, action: WindowsAction) {
    turn_to(app, Some(key));
    if !finish_title(app) {
        return;
    }
    app.build_now();
    let wish = match action {
        WindowsAction::Hide => Wish::Hide,
        WindowsAction::Show => Wish::Show,
        WindowsAction::Rename | WindowsAction::Move => {
            let Some(facts) = facts(app, key, false) else {
                app.status_note = Some(FILE_CHANGED.into());
                return;
            };
            let state = &mut app.here.inspector.windows;
            state.refused = None;
            state.open = Some(if action == WindowsAction::Rename {
                Open::Rename(Rename {
                    text: facts.title.clone(),
                    is_new: true,
                    drawn: false,
                    shown: false,
                    leaving: false,
                })
            } else {
                Open::Move(Move {
                    menu: home(&facts).and_then(|m| m.key.clone()),
                    place: Place::First,
                    beside: None,
                    is_new: true,
                    reveal: true,
                })
            });
            return;
        }
    };
    app.here.inspector.windows.open = None;
    change(app, key, &wish);
}

/// The menu it is in.
fn home(facts: &Facts) -> Option<&MenuChoice> {
    facts.menus.iter().find(|m| m.is_home)
}

/// Whether `wish` was done; the details say why not.
fn change(app: &mut App, key: &RowKey, wish: &Wish) -> bool {
    let refused = app.change_windows(key, wish).err();
    let done = refused.is_none();
    refuse(app, refused);
    done
}

fn refuse(app: &mut App, why: Option<String>) {
    let build = app.preview.rebuild_count();
    let state = &mut app.here.inspector.windows;
    state.reveal_refused = why.is_some();
    state.refused = why.map(|why| (why, build));
}

/// Whether the last change was refused, and is as it was.
fn is_refused(app: &App) -> bool {
    let refused = &app.here.inspector.windows.refused;
    let build = app.preview.rebuild_count();
    refused.as_ref().is_some_and(|(_, of)| *of == build)
}

/// The entries of the menu of its row; the one chosen. `focus`: the first gets it.
pub(crate) fn row_menu_entries(
    app: &App,
    ui: &mut Ui,
    key: &RowKey,
    is_hidden: bool,
    focus: bool,
) -> Option<WindowsAction> {
    let (can_show, why) = match app.here.inspector.windows.facts_for(key) {
        // Not known yet: trying it says so.
        None => (true, ""),
        Some(facts) => match &facts.show_again {
            Some(Ok(())) => (true, ""),
            Some(Err(why)) => (false, why.as_str()),
            None => (false, "No rule hides it"),
        },
    };
    let first = if is_hidden {
        (WindowsAction::Show, "Show it again", can_show, why)
    } else {
        (WindowsAction::Hide, "Hide it", true, "")
    };
    let actions = [
        first,
        (WindowsAction::Rename, "Rename it…", !is_hidden, NOT_SHOWN),
        (WindowsAction::Move, "Move it…", !is_hidden, NOT_SHOWN),
    ];
    let mut chosen = None;
    let mut to_focus = focus;
    for (action, name, can, why) in actions {
        let r = ui.add_enabled(can, Button::new(name));
        if can && std::mem::take(&mut to_focus) {
            r.request_focus();
        }
        if r.on_disabled_hover_text(shown(ui, why)).clicked() {
            ui.close();
            chosen = Some(action);
        }
    }
    chosen
}

const NOT_SHOWN: &str = "It has to show for that";

pub(super) fn show(app: &mut App, ui: &mut Ui, key: &RowKey) {
    if let Some(note) = app.absent_windows() {
        ui.label(shown(ui, RichText::new(note).weak()));
        return;
    }
    let Some(facts) = facts(app, key, false) else {
        ui.weak("The menu is being built…");
        return;
    };
    if !facts.tried {
        ui.ctx().request_repaint_after(REFRESH_DELAY);
    }
    ui.label(shown(ui, RichText::new(&facts.title).heading()));
    let muted = palette(ui.visuals()).muted;
    if let Some(name) = &facts.original {
        let text = RichText::new(format!("Windows calls it '{name}'")).color(muted);
        ui.label(shown(ui, text));
    }
    ui.add_space(GAP / 2.0);
    ui.label(shown(ui, RichText::new(about(&facts)).color(muted)));
    if facts.is_line {
        return;
    }
    if let Some(why) = &facts.hidden {
        ui.add_space(GAP / 2.0);
        ui.label(shown(ui, format!("Not shown here: {why}")));
        if let Some(Err(why)) = &facts.show_again {
            ui.label(shown(ui, why));
        }
    }
    ui.add_space(GAP);
    buttons(app, ui, &facts);
    // Not kept for a button that comes later.
    app.here.inspector.windows.focus = None;
    match app.here.inspector.windows.open.take() {
        Some(_) if facts.hidden.is_some() => {}
        Some(Open::Rename(open)) => rename(app, ui, &facts, open),
        Some(Open::Move(open)) => move_to(app, ui, &facts, open),
        None => {}
    }
    if is_refused(app)
        && let Some((why, _)) = app.here.inspector.windows.refused.clone()
    {
        ui.add_space(GAP);
        let why = page_error(ui, "windows_refused", &why);
        if std::mem::take(&mut app.here.inspector.windows.reveal_refused) {
            reveal(ui, why.rect);
        }
    }
    if !facts.rules.is_empty() {
        ui.add_space(GAP);
        ui.separator();
        ui.label(RichText::new("Rules that change it").small().weak());
        for (i, rule) in facts.rules.iter().enumerate() {
            rule_link(app, ui, (i, rule));
            if let Some(reach) = &rule.reach {
                rule_reach(app, ui, &facts.key, (i, rule), reach);
            }
        }
    }
}

fn about(facts: &Facts) -> String {
    const HERE: &str = "Windows puts this here.";
    // Of the same length as a name, so nothing moves when that is known.
    let file = facts.files.as_deref().unwrap_or("your files");
    match (&facts.hidden, &facts.show_again) {
        _ if facts.is_line => {
            "Windows puts this line here. No rule can change a line of Windows.".into()
        }
        (None, _) => format!("{HERE} You can hide, rename or move it with a rule in {file}."),
        (Some(_), Some(Ok(()))) => {
            let on = facts.hidden_on.as_ref().map(|on| format!(" {on}"));
            format!(
                "{HERE} A rule in {file} hides it{}.",
                on.unwrap_or_default()
            )
        }
        (Some(_), _) => HERE.into(),
    }
}

/// Hide it, Rename it and Move it. They keep their ids, and so the focus, when the text above them
/// changes.
fn buttons(app: &mut App, ui: &mut Ui, facts: &Facts) {
    let place = UiBuilder::new().scope_id(Id::unique("windows_actions"));
    ui.scope_builder(place, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            let is_hidden = facts.hidden.is_some();
            let first = match &facts.show_again {
                _ if !is_hidden => Some((WindowsAction::Hide, "Hide it")),
                Some(Ok(())) => Some((WindowsAction::Show, "Show it again")),
                _ => None,
            };
            let others = [
                (WindowsAction::Rename, "Rename it"),
                (WindowsAction::Move, "Move it"),
            ];
            for (action, name) in first.into_iter().chain(others) {
                let changes = matches!(action, WindowsAction::Rename | WindowsAction::Move);
                let can = !(is_hidden && changes);
                let r = ui.add_enabled(can, Button::new(name));
                let state = &mut app.here.inspector.windows;
                let wanted = match action {
                    WindowsAction::Rename => Focus::Rename,
                    WindowsAction::Move => Focus::Move,
                    _ => Focus::First,
                };
                if can
                    && state
                        .focus
                        .take_if(|f| *f == wanted || *f == Focus::First)
                        .is_some()
                {
                    r.request_focus();
                }
                if r.on_disabled_hover_text(NOT_SHOWN).clicked() {
                    start(app, &facts.key, action);
                }
            }
        });
    });
}

fn caption(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).small().weak());
}

/// The title field: Enter or leaving it writes, Escape doesn't.
fn rename(app: &mut App, ui: &mut Ui, facts: &Facts, mut open: Rename) {
    ui.add_space(GAP);
    caption(ui, "Title");
    let id = Id::unique("windows_title");
    open.drawn = true;
    let mut layouter = in_field(FontSelection::Default);
    let field = TextEdit::singleline(&mut open.text)
        .layouter(&mut layouter)
        .id(id)
        .align(Align2::LEFT_CENTER)
        .desired_width(ui.available_width());
    let r = ui.name_inputs("Title", |ui| ui.add(field));
    if std::mem::take(&mut open.is_new) {
        // Once drawn: a field without the focus keeps no selection.
        r.request_focus();
        select_all(ui.ctx(), id);
    }
    if r.changed() {
        app.here.inspector.windows.refused = None;
    }
    // Not before the button is up: what it writes shows a Save button, and the click would miss
    // what it was meant for.
    let left = r.lost_focus() || (open.leaving && !r.has_focus());
    open.leaving = left && ui.input(|i| i.pointer.any_down());
    if !left || open.leaving {
        app.here.inspector.windows.open = Some(Open::Rename(open));
        return;
    }
    let escape = take_escape(ui);
    let enter = ui.input(|i| i.key_pressed(Key::Enter));
    // What comes before the field stays where it is.
    let tab = ui.input(|i| i.key_pressed(Key::Tab) && !i.modifiers.shift);
    let by_key = escape || enter;
    if !by_key && is_refused(app) {
        app.here.inspector.windows.open = Some(Open::Rename(open));
        return;
    }
    let done = escape || open.text.trim() == facts.title || {
        let wish = Wish::Title(open.text.clone());
        change(app, &facts.key, &wish)
    };
    let state = &mut app.here.inspector.windows;
    if done {
        // With Tab egui gave it to what came after the field, which is somewhere else now.
        state.focus = (by_key || tab).then_some(Focus::Rename);
        ui.ctx().request_repaint();
        return;
    }
    // It stays to be corrected, with the reason. After Tab, which gives the focus away in this
    // frame, it takes it back in the next one.
    open.is_new = tab;
    state.open = Some(Open::Rename(open));
    if tab {
        ui.ctx().request_repaint();
    } else if by_key {
        r.request_focus();
    }
}

/// Whether Escape was pressed, which then doesn't lead out of the details as well.
fn take_escape(ui: &Ui) -> bool {
    ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
}

/// The menu and the place to move it to.
fn move_to(app: &mut App, ui: &mut Ui, facts: &Facts, mut open: Move) {
    // Escape closes a list first.
    let escape = !Popup::is_any_open(ui.ctx()) && take_escape(ui);
    let Some(root) = facts.menus.first() else {
        return;
    };
    let menu = facts.menus.iter().find(|m| m.key == open.menu);
    let menu = menu.unwrap_or(root);
    let to_reveal = std::mem::take(&mut open.reveal);
    ui.add_space(GAP);
    let top = ui.cursor().min;
    caption(ui, "Submenu");
    let mut to = None;
    let list = choice(ui, "Submenu", &menu.label, |ui| {
        for m in &facts.menus {
            if ui
                .selectable_label(m.key == menu.key, shown(ui, &m.label))
                .clicked()
            {
                to = Some(m.key.clone());
            }
        }
    });
    if std::mem::take(&mut open.is_new) {
        list.request_focus();
    }
    ui.add_space(GAP);
    caption(ui, "Place");
    let place = Place::ALL.iter().find(|(p, _)| *p == open.place);
    choice(ui, "Place", place.map_or("", |(_, name)| name), |ui| {
        for (place, name) in Place::ALL {
            // There may be nothing it could be beside.
            let can = !(place.is_beside() && menu.entries.is_empty());
            let label = Button::selectable(place == open.place, name);
            if ui.add_enabled(can, label).clicked() {
                open.reveal = true;
                open.place = place;
            }
        }
    });
    let beside = menu
        .entries
        .iter()
        .find(|e| Some(&e.key) == open.beside.as_ref());
    let beside = beside.or(menu.entries.first());
    let mut next_to = None;
    if open.place.is_beside() {
        ui.add_space(GAP);
        caption(ui, "Entry");
        choice(ui, "Entry", beside.map_or("", |e| &e.title), |ui| {
            for e in &menu.entries {
                let is_it = beside.is_some_and(|b| b.key == e.key);
                if ui.selectable_label(is_it, shown(ui, &e.title)).clicked() {
                    next_to = Some(e.key.clone());
                }
            }
        });
    }
    let asked = Asked {
        menu: menu.key.clone(),
        place: open.place,
        beside: beside.map(|e| e.key.clone()),
    };
    ui.add_space(GAP);
    let mut done = false;
    let mut cancel = escape;
    let buttons = ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let go = ui.scope(|ui| {
            style::primary(ui.style_mut());
            ui.button("Move")
        });
        if go.inner.clicked() {
            done = place_it(app, &facts.key, &asked);
        }
        cancel |= ui.add(flat("Cancel")).clicked();
    });
    if cancel {
        app.here.inspector.windows.refused = None;
    }
    if done || cancel {
        app.here.inspector.windows.focus = Some(Focus::Move);
        ui.ctx().request_repaint();
        return;
    }
    if to_reveal {
        reveal(ui, Rect::from_min_max(top, buttons.response.rect.max));
    }
    if let Some(menu) = to {
        open.menu = menu;
        if open.place.is_beside() {
            open.place = Place::First;
        }
    }
    open.beside = next_to.or(open.beside);
    app.here.inspector.windows.open = Some(Open::Move(open));
}

/// Scrolls to all of `rect`, or to its top when there isn't room for it.
fn reveal(ui: &Ui, rect: Rect) {
    // With the outlines of the buttons.
    let rect = rect.expand(2.0);
    let fits = rect.height() <= ui.clip_rect().height();
    ui.scroll_to_rect(rect, (!fits).then_some(Align::TOP));
}

/// A list named `name` that has `chosen` chosen.
fn choice(ui: &mut Ui, name: &str, chosen: &str, list: impl FnOnce(&mut Ui)) -> Response {
    let width = ui.available_width();
    ui.name_inputs(name, |ui| {
        let combo = ComboBox::from_id_salt(("windows", name))
            .width(width)
            .truncate()
            .selected_text(in_box(ui, chosen, width));
        drop_down(ui, combo, list)
    })
}

/// What the lists say.
struct Asked {
    menu: Option<RowKey>,
    place: Place,
    beside: Option<RowKey>,
}

/// Moves `key`. The slot is that of the menu as it is now.
fn place_it(app: &mut App, key: &RowKey, asked: &Asked) -> bool {
    let menus = current_menus(app, key);
    let menu = menus.iter().find(|m| m.key == asked.menu);
    let beside = menu.and_then(|m| {
        let is_it = |k: &RowKey| Some(k) == asked.beside.as_ref();
        m.entries.iter().find(|e| is_it(&e.key))
    });
    let slot = menu.and_then(|menu| match asked.place {
        Place::First => Some((&menu.path, 0)),
        Place::Last => Some((&menu.path, usize::MAX)),
        Place::Before => beside.map(|e| (&e.parent, e.index)),
        Place::After => beside.map(|e| (&e.parent, e.index + 1)),
    });
    let Some((parent, index)) = slot else {
        app.status_note = Some(FILE_CHANGED.into());
        refuse(app, Some(FILE_CHANGED.into()));
        return false;
    };
    let wish = Wish::MoveTo {
        parent: parent.clone(),
        index,
    };
    change(app, key, &wish)
}

/// Where a rule applies, and a button for each of the others it could: most think of the place they
/// look at. Its buttons keep their ids, and so the focus, when it changes.
fn rule_reach(
    app: &mut App,
    ui: &mut Ui,
    key: &RowKey,
    (i, rule): (usize, &RuleLine),
    reach: &Reach,
) {
    ui.label(format!("Applies {}", reach.now));
    let place = UiBuilder::new().scope_id(Id::unique(("windows_rule_reach", i)));
    ui.scope_builder(place, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            for (name, on) in &reach.others {
                let name = capitalised(name);
                let r = ui.button(&name);
                ui.ctx().accesskit_node_builder(r.id, |n| {
                    n.set_description(format!("Where the rule applies: {}", rule.does));
                });
                if r.clicked()
                    && let Some(rule) = app.here.inspector.windows.rule_at(i)
                {
                    let on = on.clone();
                    change(app, key, &Wish::On { rule, on });
                }
            }
        });
    });
    ui.add_space(GAP);
}

/// What a rule does; it opens the rule in the Rules tab.
fn rule_link(app: &mut App, ui: &mut Ui, (i, rule): (usize, &RuleLine)) {
    ui.add_space(2.0);
    let text = RichText::new(&rule.does);
    let link = link(ui, text).on_hover_text("Open the rule");
    ui.label(shown(ui, RichText::new(&rule.place).small().weak()));
    if link.clicked() {
        // A title that was being typed is written since.
        app.build_now();
        let rule = app.here.inspector.windows.rule_at(i);
        if let Some(rule) = rule.filter(|r| !r.range.is_empty()) {
            app.click_shown(&rule);
        }
    }
}
