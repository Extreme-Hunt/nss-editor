//! The top bar: the project, the tabs, the simulated right-click, and what is done most. What a
//! narrow window has no room for moves into More.

use std::fmt::Debug;
use std::hash::Hash;

use eframe::egui::containers::menu::MenuButton;
use eframe::egui::{
    self, Button, Id, Label, Margin, Response, RichText, Sense, TextStyle, TextWrapMode, UiBuilder,
    WidgetText, accesskit::Role,
};

use crate::app::{App, Tab};
use crate::config::Look;
use crate::install::Live;
use crate::preview_state::NOT_SAVED;
use crate::ui::direction::{short, shown};
use crate::ui::style::{self, subheading};
use crate::ui::{apply, file_name, more_menu, problems, shown_path};

const GAP: f32 = 4.0;
/// The most and the least the project's name and the situation take: their names are cut off there,
/// and their tooltips have the whole.
const NAME: (f32, f32) = (180.0, 90.0);
const SITUATION: (f32, f32) = (240.0, 120.0);

/// What is left of the project's name when the tabs have moved and the situation is cut off.
const LEAST_NAME: f32 = 32.0;

const RIGHT_CLICK: &str = "Right-click on: ";

/// A part of the bar that moves into More when there is no room for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Find,
    Look,
    Tab(Tab),
}

impl Part {
    /// All of them, the first to move first. The open tab stays.
    fn movable(open: Tab) -> impl Iterator<Item = Part> {
        let tabs = Tab::ALL.into_iter().rev().filter(move |t| *t != open);
        [Part::Find, Part::Look]
            .into_iter()
            .chain(tabs.map(Part::Tab))
    }

    fn text(self, app: &App, ui: &egui::Ui) -> String {
        match self {
            Part::Find => "Find".into(),
            Part::Look => other_look(ui).0.into(),
            Part::Tab(Tab::Text) => match problems::count(app) {
                0 => Tab::Text.name().into(),
                n => format!("{} ({n})", Tab::Text.name()),
            },
            Part::Tab(tab) => tab.name().into(),
        }
    }

    fn enabled(self, app: &App) -> bool {
        self == Part::Look || app.ws.is_some()
    }

    fn run(self, app: &mut App, ui: &egui::Ui) {
        match self {
            Part::Find => app.open_project_search(ui.ctx()),
            Part::Look => {
                let (_, now) = other_look(ui);
                app.set_look(match now {
                    Look::Dark => Look::Light,
                    _ => Look::Dark,
                });
            }
            Part::Tab(tab) => app.set_tab(tab),
        }
    }

    /// The button in the bar.
    fn button(self, app: &mut App, ui: &mut egui::Ui) {
        let text = self.text(app, ui);
        let enabled = self.enabled(app);
        let response = match self {
            Part::Tab(tab) => {
                let open = tab == app.tab() && enabled;
                let button = ui.add_enabled(enabled, Button::selectable(open, text));
                tab_name(app, ui, tab, open, &button);
                if open && std::mem::take(&mut app.focus_tab) {
                    button.request_focus();
                }
                button
            }
            Part::Find if app.is_finding() => {
                ui.add_enabled(enabled, Button::selectable(true, text))
            }
            _ => ui.add_enabled(enabled, flat(text)),
        };
        let response = match self.shortcut() {
            Some(keys) => response.on_hover_text(keys),
            None => response,
        };
        if response.clicked() {
            self.run(app, ui);
        }
    }

    /// The entry in More.
    pub(crate) fn menu_entry(self, app: &mut App, ui: &mut egui::Ui) {
        let mut button = Button::new(self.text(app, ui));
        if let Some(keys) = self.shortcut() {
            button = button.shortcut_text(keys);
        }
        if ui.add_enabled(self.enabled(app), button).clicked() {
            ui.close();
            self.run(app, ui);
        }
    }

    fn shortcut(self) -> Option<String> {
        match self {
            Part::Find => Some("Ctrl+Shift+F".into()),
            Part::Look => None,
            Part::Tab(tab) => {
                let at = Tab::ALL.iter().position(|t| *t == tab).unwrap_or_default();
                Some(format!("Ctrl+{}", at + 1))
            }
        }
    }
}

/// What the button for the look says, and the look that shows now.
pub(crate) fn other_look(ui: &egui::Ui) -> (&'static str, Look) {
    if ui.visuals().dark_mode {
        ("Light mode", Look::Dark)
    } else {
        ("Dark mode", Look::Light)
    }
}

/// Tells assistive technology that `button` is a tab, and what the number on Text counts.
fn tab_name(app: &App, ui: &egui::Ui, tab: Tab, open: bool, button: &Response) {
    let name = match (tab, problems::count(app)) {
        (Tab::Text, 1) => "Text, 1 problem".to_string(),
        (Tab::Text, n) if n > 0 => format!("Text, {n} problems"),
        _ => tab.name().to_string(),
    };
    ui.ctx().accesskit_node_builder(button.id, |n| {
        n.set_role(Role::Tab);
        n.set_label(name);
        n.clear_toggled();
        n.set_selected(open);
    });
}

/// A button without a frame until it is pointed at.
pub(crate) fn flat(text: impl Into<WidgetText>) -> Button<'static> {
    Button::new(text.into()).frame_when_inactive(false)
}

/// The width of a button with `text`.
pub(crate) fn button_width(ui: &egui::Ui, text: impl Into<WidgetText>) -> f32 {
    let galley = text.into().into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Button,
    );
    let spacing = ui.spacing();
    // Rounded up, so that a text never misses a fraction of a point.
    (galley.size().x + 2.0 * spacing.button_padding.x)
        .max(spacing.interact_size.x)
        .ceil()
}

/// What the bar has room for.
struct Plan {
    name: f32,
    situation: f32,
    moved: Vec<Part>,
    /// Whether the project is live has a text of its own.
    says_live: bool,
    /// Between the tabs and the rest.
    space: f32,
}

/// The least width of the situation, with and without "Right-click on".
struct Least(f32, f32);

/// Fits the bar into `room` points. `fixed` is the width of what always shows, its gaps included;
/// `live` is that of the live text.
fn plan(
    room: f32,
    name: f32,
    (situation, least): (f32, Least),
    (fixed, live): (f32, f32),
    movable: &[(Part, f32)],
) -> Plan {
    let mut out = Plan {
        name: name.min(NAME.0),
        situation: situation.min(SITUATION.0),
        moved: Vec::new(),
        says_live: live > 0.0,
        space: 0.0,
    };
    let parts: f32 = movable.iter().map(|(_, w)| w + GAP).sum();
    let mut over = fixed + live + out.name + out.situation + parts - room;
    let shrink = |width: &mut f32, least: f32, over: &mut f32| {
        let by = over.clamp(0.0, (*width - least).max(0.0));
        *width -= by;
        *over -= by;
    };
    shrink(&mut out.name, NAME.1, &mut over);
    for (part, width) in movable {
        if over <= 0.0 {
            break;
        }
        out.moved.push(*part);
        over -= width + GAP;
    }
    shrink(&mut out.situation, least.0, &mut over);
    shrink(&mut out.name, LEAST_NAME, &mut over);
    // The situation can do without "Right-click on" before that goes.
    if over > least.0 - least.1 && out.says_live {
        out.says_live = false;
        over -= live;
    }
    shrink(&mut out.situation, least.1, &mut over);
    out.space = (-over).max(0.0);
    out
}

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(Margin::same(8));
    egui::Panel::top("top_bar").frame(frame).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        ui.scope_builder(UiBuilder::new().accessibility_label("Top bar"), |ui| {
            // While Apply runs, nothing leaves its page or saves.
            let can = !app.is_applying();
            ui.add_enabled_ui(can, |ui| ui.horizontal(|ui| parts(app, ui)));
        });
    });
}

fn parts(app: &mut App, ui: &mut egui::Ui) {
    let name = match &app.ws {
        Some(ws) => file_name(ws.root()),
        None => "No project".into(),
    };
    let situation = app.preview.scenario().name.clone();
    let suffix = match app.preview.is_unsaved() {
        true => NOT_SAVED,
        false => "",
    };
    // That it isn't saved is never cut off, and some of the name is there.
    let first: String = situation.chars().take(1).collect();
    let least = match suffix {
        "" => Least(SITUATION.1, SITUATION.1),
        _ => Least(
            button_width(ui, format!("{RIGHT_CLICK}{first}…{suffix}")).max(SITUATION.1),
            button_width(ui, format!("{first}…{suffix}")),
        ),
    };
    let live = live_text(app.live());
    let unsaved = app.dirty_count();
    let save = format!("Save ({unsaved})");

    let mut fixed = button_width(ui, "Apply") + button_width(ui, "More") + 3.0 * GAP;
    let live_width = live
        .as_ref()
        .map_or(0.0, |(short, _)| button_width(ui, short) + GAP);
    if unsaved > 0 {
        fixed += button_width(ui, &save) + GAP;
    }
    let open = Part::Tab(app.tab());
    fixed += button_width(ui, open.text(app, ui)) + GAP;
    let movable: Vec<(Part, f32)> = Part::movable(app.tab())
        .map(|part| (part, button_width(ui, part.text(app, ui))))
        .collect();
    let plan = plan(
        ui.available_width(),
        button_width(ui, shown(ui, subheading(&name))),
        (
            button_width(ui, shown(ui, format!("{RIGHT_CLICK}{situation}{suffix}"))),
            least,
        ),
        (fixed, live_width),
        &movable,
    );

    at_most(ui, "project", plan.name, |ui| {
        project_button(app, ui, &name)
    });
    for tab in Tab::ALL {
        let part = Part::Tab(tab);
        if !plan.moved.contains(&part) {
            by_name(ui, tab.name(), |ui| part.button(app, ui));
        }
    }
    ui.add_space(plan.space);
    at_most(ui, "situation", plan.situation, |ui| {
        situation_button(app, ui, &situation, suffix)
    });
    for (part, name) in [(Part::Find, "find"), (Part::Look, "look")] {
        if !plan.moved.contains(&part) {
            by_name(ui, name, |ui| part.button(app, ui));
        }
    }
    if let Some((short, sentence)) = live.as_ref().filter(|_| plan.says_live) {
        live_label(ui, short, sentence);
    }
    if unsaved > 0 {
        by_name(ui, "save", |ui| save_button(app, ui, save, unsaved));
    }
    let unsaid = live.filter(|_| !plan.says_live);
    let unsaid = unsaid.map(|(_, sentence)| sentence);
    by_name(ui, "apply", |ui| apply_button(app, ui, unsaid));
    // In More they read as in the bar, whichever went first.
    let tabs = Tab::ALL.map(Part::Tab);
    let mut moved: Vec<Part> = [Part::Find, Part::Look].into_iter().chain(tabs).collect();
    moved.retain(|part| plan.moved.contains(part));
    by_name(ui, "more", |ui| more_button(app, ui, &moved));
}

/// A part that is cut off at `width`.
fn at_most(ui: &mut egui::Ui, name: &str, width: f32, part: impl FnOnce(&mut egui::Ui)) {
    by_name(ui, name, |ui| {
        ui.set_max_width(width);
        part(ui);
    });
}

/// A part with an id of its own: by its place it would have that of another one when something
/// before it goes to More, and give it the focus.
fn by_name(ui: &mut egui::Ui, name: impl Hash + Debug, part: impl FnOnce(&mut egui::Ui)) {
    let place = UiBuilder::new().scope_id(Id::unique(("top_bar", name)));
    ui.scope_builder(place, part);
}

/// The project's name, which opens the page to open another one from, or closes it. Without a
/// project that is what the window shows.
fn project_button(app: &mut App, ui: &mut egui::Ui, name: &str) {
    let room = ui.available_width() - 2.0 * ui.spacing().button_padding.x;
    let mut button = flat(short(ui, subheading(name), room)).truncate();
    if app.ws.is_some() {
        button = button.selected(app.shows_start());
    }
    let mut button = ui.add(button);
    if let Some(ws) = &app.ws {
        let label = format!("Project {name}");
        ui.ctx()
            .accesskit_node_builder(button.id, |n| n.set_label(label));
        button = button.on_hover_text(shown(ui, shown_path(ws.root())));
    }
    if button.clicked() {
        app.toggle_start(button.id);
    }
}

/// What the situation's button says, with as much of `name` as there is room for. Without any for
/// that, what the name is of goes instead.
fn shortened(ui: &egui::Ui, name: &str, suffix: &str) -> String {
    let room = ui.available_width();
    let fits = |text: &String| button_width(ui, shown(ui, text)) <= room;
    let whole = format!("{RIGHT_CLICK}{name}{suffix}");
    if fits(&whole) {
        return whole;
    }
    let ends: Vec<usize> = name.char_indices().map(|(i, _)| i).collect();
    let first = ends.get(1).copied().unwrap_or(name.len());
    let prefix = match fits(&format!("{RIGHT_CLICK}{}…{suffix}", &name[..first])) {
        true => RIGHT_CLICK,
        false => "",
    };
    let bare = format!("{prefix}{name}{suffix}");
    if fits(&bare) {
        return bare;
    }
    let cut = |end: &usize| format!("{prefix}{}…{suffix}", name[..*end].trim_end());
    let n = ends.partition_point(|end| fits(&cut(end)));
    cut(&ends.get(n.saturating_sub(1)).copied().unwrap_or(0))
}

/// Opens the page with the settings of the simulated right-click, or closes it.
fn situation_button(app: &mut App, ui: &mut egui::Ui, name: &str, suffix: &str) {
    let text = format!("{RIGHT_CLICK}{name}{suffix}");
    let button = Button::new(shown(ui, shortened(ui, name, suffix))).truncate();
    let button = button.selected(app.shows_situation());
    let button = ui.add_enabled(app.ws.is_some(), button);
    ui.ctx()
        .accesskit_node_builder(button.id, |n| n.set_label(text.as_str()));
    let button = button.on_hover_text(shown(ui, format!("{text}\nWhat the menu is shown for")));
    if button.clicked() {
        app.toggle_situation(button.id);
    }
}

fn live_label(ui: &mut egui::Ui, short: &str, sentence: &str) {
    let pad = ui.spacing().button_padding.x;
    ui.spacing_mut().item_spacing.x = 0.0;
    ui.add_space(pad);
    let label = ui.add(Label::new(RichText::new(short).weak()).sense(Sense::hover()));
    // The text of a label is its value.
    ui.ctx()
        .accesskit_node_builder(label.id, |n| n.set_value(sentence));
    label.on_hover_text(shown(ui, format!("{sentence}\n{RELOADS}")));
    ui.add_space(pad);
    ui.spacing_mut().item_spacing.x = GAP;
    ui.add_space(GAP);
}

fn save_button(app: &mut App, ui: &mut egui::Ui, text: String, unsaved: usize) {
    let button = ui.button(text).on_hover_text("Ctrl+Shift+S");
    let files = if unsaved == 1 { "file" } else { "files" };
    ui.ctx().accesskit_node_builder(button.id, |n| {
        n.set_label(format!("Save {unsaved} unsaved {files}"));
    });
    if button.clicked() {
        app.user_save(true);
    }
}

/// `live`: whether the project is, when the bar had no room to say it.
fn apply_button(app: &mut App, ui: &mut egui::Ui, live: Option<String>) {
    let why_not = if app.install.is_some() && !app.install_is_detected() {
        apply::NOT_DETECTED
    } else {
        "Needs a Shell install and an open project"
    };
    let apply = ui
        .scope(|ui| {
            let can = apply::can_apply(app);
            if can {
                style::primary(ui.style_mut());
            }
            ui.add_enabled(can, Button::new("Apply"))
        })
        .inner
        .on_disabled_hover_text(why_not);
    let apply = match live {
        Some(live) => {
            let node = |n: &mut egui::accesskit::Node| n.set_description(live.as_str());
            ui.ctx().accesskit_node_builder(apply.id, node);
            apply.on_hover_text(shown(ui, live))
        }
        None => apply,
    };
    // It asks before it does something.
    ui.ctx()
        .accesskit_node_builder(apply.id, |n| n.set_label("Apply…"));
    if apply.clicked() {
        apply::toggle(app, apply.id);
    }
}

fn more_button(app: &mut App, ui: &mut egui::Ui, moved: &[Part]) {
    let menu = MenuButton::from_button(flat("More")).config(style::menu_config());
    let (_, shown) = menu.ui(ui, |ui| {
        // Shell or another program may have changed the links or the registry since: read them
        // again as the menu opens, not every frame it stays open.
        if !app.more_open {
            app.more_open = true;
            app.refresh_install_state();
        }
        more_menu::show(app, ui, moved);
    });
    if shown.is_none() {
        app.more_open = false;
    }
}

const RELOADS: &str = "Shell loads saved changes at its next reload: Ctrl+right-click the desktop";

/// How the project relates to what Shell loads, in short and as a sentence; nothing when no install
/// is known.
fn live_text(live: &Live) -> Option<(String, String)> {
    let sentence = live_sentence(live)?;
    let short = match live {
        Live::Yes { unlinked } if unlinked.is_empty() => "Live".to_string(),
        Live::Yes { unlinked } => format!("Live, except {}", unlinked.len()),
        _ => "Not live".to_string(),
    };
    Some((short, sentence))
}

fn live_sentence(live: &Live) -> Option<String> {
    let unlinked = match live {
        Live::Unknown => return None,
        Live::No => return Some("Not live: Apply to use it".into()),
        Live::Yes { unlinked } => unlinked,
    };
    let names = match unlinked.as_slice() {
        [] => return Some("Live: saving is enough".into()),
        [names @ .., last] if (1..3).contains(&names.len()) => {
            format!("{} and {last}", names.join(", "))
        }
        [name] => name.clone(),
        [first @ .., _] => format!("{} and {} more", first[..3].join(", "), unlinked.len() - 3),
    };
    let them = if unlinked.len() == 1 { "it" } else { "them" };
    Some(format!("Live, except {names}: Apply links {them}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_live_text_names_what_apply_would_link() {
        let text = |names: &[&str]| {
            let unlinked = names.iter().map(|s| s.to_string()).collect();
            live_text(&Live::Yes { unlinked }).unwrap().1
        };
        assert_eq!(text(&[]), "Live: saving is enough");
        assert_eq!(text(&["a"]), "Live, except a: Apply links it");
        assert_eq!(text(&["a", "b"]), "Live, except a and b: Apply links them");
        assert_eq!(
            text(&["a", "b", "c"]),
            "Live, except a, b and c: Apply links them"
        );
        assert_eq!(
            text(&["a", "b", "c", "d"]),
            "Live, except a, b, c and 1 more: Apply links them"
        );
        assert_eq!(live_text(&Live::Unknown), None);
    }

    #[test]
    fn the_short_live_text_has_the_number() {
        let short = |live: Live| live_text(&live).unwrap().0;
        let yes = |n: usize| Live::Yes {
            unlinked: vec!["a".into(); n],
        };
        assert_eq!(short(Live::No), "Not live");
        assert_eq!(short(yes(0)), "Live");
        assert_eq!(short(yes(1)), "Live, except 1");
        assert_eq!(short(yes(4)), "Live, except 4");
    }

    #[test]
    fn the_least_used_parts_move_first() {
        let movable: Vec<_> = Part::movable(Tab::Files).map(|p| (p, 60.0)).collect();
        let moved = |room: f32| {
            plan(
                room,
                90.0,
                (120.0, Least(120.0, 120.0)),
                (200.0, 0.0),
                &movable,
            )
            .moved
        };
        let whole = 200.0 + 90.0 + 120.0 + 8.0 * 64.0;
        assert_eq!(moved(whole), []);
        assert_eq!(moved(whole - 1.0), [Part::Find]);
        assert_eq!(moved(whole - 65.0), [Part::Find, Part::Look]);
        let tabs = [Part::Tab(Tab::Text), Part::Tab(Tab::Settings)];
        assert_eq!(moved(whole - 200.0)[2..], tabs);
        assert!(!moved(0.0).contains(&Part::Tab(Tab::Files)));
    }
}
