//! The top bar: the project, the tabs, the simulated right-click, and what is done most. What a
//! narrow window has no room for moves into More.

use eframe::egui::containers::menu::MenuButton;
use eframe::egui::{
    self, Button, Label, Margin, Response, RichText, Sense, TextStyle, TextWrapMode, UiBuilder,
    WidgetText, accesskit::Role,
};

use crate::app::{App, Tab};
use crate::config::Look;
use crate::install::Live;
use crate::ui::style::{self, subheading};
use crate::ui::{apply, file_name, more_menu, problems, scenario_bar, shown_path};

const GAP: f32 = 4.0;
/// The most and the least the project's name and the situation take: they are cut off there, and
/// their tooltips have the whole.
const NAME: (f32, f32) = (180.0, 90.0);
const SITUATION: (f32, f32) = (240.0, 120.0);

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
    /// Between the tabs and the rest.
    space: f32,
}

/// Fits the bar into `room` points. `fixed` is the width of what always shows, its gaps included.
fn plan(room: f32, name: f32, situation: f32, fixed: f32, movable: &[(Part, f32)]) -> Plan {
    let mut out = Plan {
        name: name.min(NAME.0),
        situation: situation.min(SITUATION.0),
        moved: Vec::new(),
        space: 0.0,
    };
    let parts: f32 = movable.iter().map(|(_, w)| w + GAP).sum();
    let mut over = fixed + out.name + out.situation + parts - room;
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
    shrink(&mut out.situation, SITUATION.1, &mut over);
    out.space = (-over).max(0.0);
    out
}

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(Margin::same(8));
    egui::Panel::top("top_bar").frame(frame).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        ui.scope_builder(UiBuilder::new().accessibility_label("Top bar"), |ui| {
            ui.horizontal(|ui| parts(app, ui));
        });
    });
}

fn parts(app: &mut App, ui: &mut egui::Ui) {
    let name = match &app.ws {
        Some(ws) => file_name(ws.root()),
        None => "No project".into(),
    };
    let situation = format!("Right-click on: {}", app.preview.scenario_title());
    let live = live_text(app.live());
    let unsaved = app.dirty_count();
    let save = format!("Save ({unsaved})");

    let mut fixed = button_width(ui, "Apply") + button_width(ui, "More") + 3.0 * GAP;
    if let Some((short, _)) = &live {
        fixed += button_width(ui, short) + GAP;
    }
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
        button_width(ui, subheading(&name)),
        button_width(ui, &situation),
        fixed,
        &movable,
    );

    at_most(ui, plan.name, |ui| project_button(app, ui, &name));
    for tab in Tab::ALL {
        let part = Part::Tab(tab);
        if !plan.moved.contains(&part) {
            part.button(app, ui);
        }
    }
    ui.add_space(plan.space);
    at_most(ui, plan.situation, |ui| {
        situation_button(app, ui, &situation)
    });
    for part in [Part::Find, Part::Look] {
        if !plan.moved.contains(&part) {
            part.button(app, ui);
        }
    }
    if let Some((short, sentence)) = &live {
        live_label(ui, short, sentence);
    }
    if unsaved > 0 {
        save_button(app, ui, save, unsaved);
    }
    apply_button(app, ui);
    // In More they read as in the bar, whichever went first.
    let tabs = Tab::ALL.map(Part::Tab);
    let mut moved: Vec<Part> = [Part::Find, Part::Look].into_iter().chain(tabs).collect();
    moved.retain(|part| plan.moved.contains(part));
    more_button(app, ui, &moved);
}

/// A part that is cut off at `width`.
fn at_most(ui: &mut egui::Ui, width: f32, part: impl FnOnce(&mut egui::Ui)) {
    ui.scope(|ui| {
        ui.set_max_width(width);
        part(ui);
    });
}

fn project_button(app: &mut App, ui: &mut egui::Ui, name: &str) {
    let button = flat(subheading(name)).truncate();
    let mut pick = None;
    let menu = MenuButton::from_button(button).config(style::menu_config());
    let (response, _) = menu.ui(ui, |ui| {
        more_menu::entries(ui, |ui| {
            pick = more_menu::recent_items(app, ui);
            if !app.recent.is_empty() {
                ui.separator();
            }
            if ui.button("Open folder…").clicked() {
                ui.close();
                more_menu::open_folder(app);
            }
            if ui.button("New project…").clicked() {
                ui.close();
                more_menu::create_project(app);
            }
        });
    });
    if let Some(ws) = &app.ws {
        let label = format!("Project {name}");
        ui.ctx()
            .accesskit_node_builder(response.id, |n| n.set_label(label));
        response.on_hover_text(shown_path(ws.root()));
    }
    if let Some(path) = pick {
        // A failure is shown in the status bar.
        let _ = app.open_project(&path);
    }
}

/// The scenarios to choose from; the Preview tab has the settings of the current one.
fn situation_button(app: &mut App, ui: &mut egui::Ui, text: &str) {
    ui.add_enabled_ui(app.ws.is_some(), |ui| {
        let button = Button::new(text).truncate();
        let menu = MenuButton::from_button(button).config(style::menu_config());
        let (response, _) = menu.ui(ui, |ui| {
            more_menu::entries(ui, |ui| {
                let p = &mut app.preview;
                let copy = p.is_unsaved();
                let mut chosen = None;
                ui.scope(|ui| {
                    style::outline_marks(ui.style_mut());
                    if copy && ui.radio(true, p.scenario_title()).clicked() {
                        ui.close();
                    }
                    for (i, s) in p.scenarios.iter().enumerate() {
                        if ui.radio(!copy && i == p.current, &s.name).clicked() {
                            chosen = Some(i);
                            ui.close();
                        }
                    }
                });
                if let Some(i) = chosen {
                    p.select_scenario(i);
                }
                ui.separator();
                if ui.button("Other settings…").clicked() {
                    ui.close();
                    let shown = app.tab() == Tab::Preview && !app.columns.details;
                    app.set_tab(Tab::Preview);
                    app.columns.details = false;
                    scenario_bar::unfold(app, !(shown && app.preview.scenario_open));
                }
            });
        });
        response.on_hover_text(format!("{text}\nWhat the menu is shown for"));
    });
}

fn live_label(ui: &mut egui::Ui, short: &str, sentence: &str) {
    let pad = ui.spacing().button_padding.x;
    ui.spacing_mut().item_spacing.x = 0.0;
    ui.add_space(pad);
    let label = ui.add(Label::new(RichText::new(short).weak()).sense(Sense::hover()));
    // The text of a label is its value.
    ui.ctx()
        .accesskit_node_builder(label.id, |n| n.set_value(sentence));
    label.on_hover_text(format!("{sentence}\n{RELOADS}"));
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

fn apply_button(app: &mut App, ui: &mut egui::Ui) {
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
    // It asks before it does something.
    ui.ctx()
        .accesskit_node_builder(apply.id, |n| n.set_label("Apply…"));
    if apply.clicked() {
        app.refresh_install_state();
        apply::open(app);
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
        let moved = |room: f32| plan(room, 90.0, 120.0, 200.0, &movable).moved;
        let whole = 200.0 + 90.0 + 120.0 + 8.0 * 64.0;
        assert_eq!(moved(whole), []);
        assert_eq!(moved(whole - 1.0), [Part::Find]);
        assert_eq!(moved(whole - 65.0), [Part::Find, Part::Look]);
        let tabs = [Part::Tab(Tab::Text), Part::Tab(Tab::Settings)];
        assert_eq!(moved(whole - 200.0)[2..], tabs);
        assert!(!moved(0.0).contains(&Part::Tab(Tab::Files)));
    }
}
