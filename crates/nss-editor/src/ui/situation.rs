//! The page with all of the simulated right-click: what is right-clicked, every setting of it, and
//! the whole menu, which follows each change at once.
//!
//! As the bar above the preview it changes a copy of the current situation (see
//! [`scenario_bar`]); a saved one only changes by "Save as…" under its name.

use std::path::Path;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Button, ComboBox, Id, Label, Layout, RichText, TextEdit, UiBuilder, vec2,
};
use nss_eval::{Named, Scenario, builtin_scenarios, scenario_named};

use crate::app::App;
use crate::preview_state::{PreviewState, set_path};
use crate::ui::direction::{cut, in_field, short, shown};
use crate::ui::inspector::finish_title;
use crate::ui::number::NumberField;
use crate::ui::over::{self, COLUMN_HEADING, INSET, Item, MARGIN, Next, Over, TALL_ROW};
use crate::ui::preview;
use crate::ui::scenario_bar::{
    self, Press, TARGETS, WINDOWS_10, WINDOWS_11, no_several, resize, target_name, windows_name,
};
use crate::ui::style::{palette, subheading};
use crate::ui::top_bar::flat;
use crate::workspace::REFRESH_DELAY;

pub(crate) const PAGE: &str = "Situation";
const PLACES: &str = "Right-click on";
const SAVED: &str = "Saved";

/// The largest share of the first column that the saved ones take.
const SAVED_SHARE: f32 = 0.4;
/// Between two settings.
const GAP: f32 = 12.0;
/// How many things can be selected.
const MOST: usize = 64;

/// The column a narrow window shows.
#[derive(Default, Clone, Copy, PartialEq)]
enum Step {
    #[default]
    Place,
    Settings,
    Menu,
}

/// What gets the keyboard focus next.
#[derive(Clone, Copy, PartialEq)]
enum Focus {
    /// The chosen place, or the chosen one of the saved.
    Chosen,
    ToMenu,
    SaveAs,
}

/// The prompt for the name to save under.
struct Saving {
    name: String,
    /// The field gets the focus, with the name selected.
    fresh: bool,
    /// Save was pressed, and this has the name.
    replaces: Option<Named>,
}

pub(crate) struct SituationPage {
    step: Step,
    focus: Option<Focus>,
    saving: Option<Saving>,
    /// The number of selected things while it is being typed: on the way there it can be a smaller
    /// one, which would cut off paths.
    typed_count: Option<usize>,
}

impl App {
    /// Opens the page, or closes it when it is open. `opener` gets the focus back.
    pub(crate) fn toggle_situation(&mut self, opener: Id) {
        if self.shows_situation() {
            self.close_over();
            return;
        }
        self.drop_over();
        // It is for an entry that the next menu may not have.
        finish_title(self);
        let page = SituationPage {
            step: Step::Place,
            focus: Some(Focus::Chosen),
            saving: None,
            typed_count: None,
        };
        self.open_over(Over::Situation(Box::new(page)), opener);
    }

    pub(crate) fn shows_situation(&self) -> bool {
        matches!(self.over, Some(Over::Situation(_)))
    }
}

impl SituationPage {
    pub(crate) fn show(mut self: Box<Self>, app: &mut App, ui: &mut egui::Ui) -> Next {
        let width = ui.available_width();
        let widths = [
            (width * 0.244).clamp(200.0, 312.0),
            (width * 0.316).clamp(284.0, 404.0),
        ];
        over::columns(ui, &widths, self.step as usize, |ui, i| match i {
            0 => self.places(app, ui),
            1 => self.settings(app, ui),
            _ => preview::menu(app, ui, true),
        });
        Next::Stay(Over::Situation(self))
    }

    /// One step back: out of the prompt, to the column before, or out of the page.
    pub(crate) fn back(mut self: Box<Self>, app: &mut App, narrow: bool) -> Next {
        if self.stop_saving() {
            return Next::Stay(Over::Situation(self));
        }
        let (to, focus) = match self.step {
            Step::Menu if narrow => (Step::Settings, Focus::ToMenu),
            Step::Settings if narrow => (Step::Place, Focus::Chosen),
            _ => {
                self.forget(app);
                return Next::Leave;
            }
        };
        (self.step, self.focus) = (to, Some(focus));
        Next::Stay(Over::Situation(self))
    }

    /// Closes the prompt for a name; whether there was one.
    pub(crate) fn stop_saving(&mut self) -> bool {
        let was = self.saving.take().is_some();
        if was {
            self.focus = Some(Focus::SaveAs);
        }
        was
    }

    /// Whether `focus` is next to get the keyboard focus. Not in the frame of a click on something
    /// else, which would take it away again, nor in that of the key that opened the page, which
    /// would go to what gets it.
    fn takes_focus(&mut self, ui: &egui::Ui, focus: Focus) -> bool {
        if self.focus != Some(focus) {
            return false;
        }
        if ui.input(|i| i.pointer.any_click() || i.key_pressed(egui::Key::Enter)) {
            ui.ctx().request_repaint();
            return false;
        }
        self.focus = None;
        true
    }

    fn finish_count(&mut self, app: &mut App) {
        if let Some(count) = self.typed_count.take() {
            let mut sc = app.preview.scenario().clone();
            resize(&mut app.preview.cut, &mut sc, count);
            app.preview.edit_scenario(sc);
        }
    }

    /// The page closes: what is being typed counts.
    pub(crate) fn forget(&mut self, app: &mut App) {
        self.finish_count(app);
        app.preview.finish_path();
    }

    fn places(&mut self, app: &mut App, ui: &mut egui::Ui) {
        let p = &app.preview;
        let saved: Vec<usize> = (0..p.scenarios.len()).filter(|i| is_saved(p, *i)).collect();
        let current = saved.iter().position(|i| *i == p.current);
        let current = current.filter(|_| !p.is_unsaved());
        let target = p.scenario().target;
        let place = TARGETS.iter().position(|(t, _)| *t == target);
        let place = place.filter(|_| current.is_none());
        let focus = self.takes_focus(ui, Focus::Chosen);

        let all = ui.available_rect_before_wrap();
        let mut below = 0.0;
        if !saved.is_empty() {
            let rows = saved.len() as f32 * TALL_ROW + INSET;
            below = (COLUMN_HEADING + rows).min((all.height() * SAVED_SHARE).round());
        }
        let (top, bottom) = all.split_top_bottom_at_y(all.bottom() - below);

        let mut go_on = false;
        let mut top = ui.new_child(UiBuilder::new().id_salt("places").max_rect(top));
        over::column_heading(&mut top, PLACES);
        let items: Vec<Item> = TARGETS.iter().map(|(_, name)| item(name)).collect();
        let did = over::list(&mut top, PLACES, &items, place, focus && current.is_none());
        go_on |= did.click || did.enter;
        if let Some((target, _)) = did.chosen.and_then(|i| TARGETS.get(i)) {
            self.finish_count(app);
            scenario_bar::change(app, Press::Place(*target));
            ui.ctx().request_repaint();
        }
        if saved.is_empty() {
            return self.go_on(ui, go_on);
        }

        let line = egui::Stroke::new(1.0, palette(ui.visuals()).hairline);
        ui.painter().hline(bottom.x_range(), bottom.top(), line);
        let mut ui = ui.new_child(UiBuilder::new().id_salt("saved").max_rect(bottom));
        over::column_heading(&mut ui, SAVED);
        let of = |i: &usize| app.preview.scenarios.get(*i);
        let items: Vec<Item> = saved.iter().filter_map(of).map(saved_item).collect();
        let did = over::list(&mut ui, SAVED, &items, current, focus && current.is_some());
        go_on |= did.click || did.enter;
        if let Some(i) = did.chosen.and_then(|i| saved.get(i)) {
            finish_title(app);
            self.typed_count = None;
            app.preview.select_scenario(*i);
            ui.ctx().request_repaint();
        }
        self.go_on(&ui, go_on);
    }

    /// To the settings, in a narrow window.
    fn go_on(&mut self, ui: &egui::Ui, go_on: bool) {
        if go_on && over::is_narrow(ui.ctx()) {
            (self.step, self.focus) = (Step::Settings, Some(Focus::ToMenu));
            ui.ctx().request_repaint();
        }
    }

    fn settings(&mut self, app: &mut App, ui: &mut egui::Ui) {
        if self.saving.is_some() {
            self.finish_count(app);
            over::column_heading(ui, "Save as");
            return self.save_as(app, &mut inside(ui));
        }
        self.settings_heading(app, ui);
        let mut ui = inside(ui);
        over::above_buttons(&mut ui, "situation_settings", |ui| {
            // The scroll bar has room of its own.
            ui.set_max_width(ui.available_width() - 8.0);
            controls(&mut self.typed_count, app, ui);
        });
        self.buttons(app, &mut ui);
    }

    /// What the situation is called, and the way to the menu in a narrow window.
    fn settings_heading(&mut self, app: &mut App, ui: &mut egui::Ui) {
        let title = app.preview.scenario_title();
        if !over::is_narrow(ui.ctx()) {
            return over::column_heading(ui, &title);
        }
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), COLUMN_HEADING));
        let place = UiBuilder::new()
            .max_rect(rect.shrink2(vec2(INSET, 0.0)))
            .layout(Layout::right_to_left(Align::Center));
        let mut ui = ui.new_child(place);
        let on = ui.add(flat("See the menu"));
        if self.takes_focus(&ui, Focus::ToMenu) {
            on.request_focus();
        }
        if on.clicked() {
            self.finish_count(app);
            self.step = Step::Menu;
            ui.ctx().request_repaint();
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add_space(MARGIN);
            cut(ui, subheading(title));
        });
    }

    /// "Save as…", and what there is for a saved one: the way back to it, or "Delete".
    fn buttons(&mut self, app: &mut App, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let p = &app.preview;
            ui.spacing_mut().item_spacing.x = INSET;
            let save = ui.button("Save as…");
            if self.takes_focus(ui, Focus::SaveAs) {
                save.request_focus();
            }
            if save.clicked() {
                let name = &p.scenario().name;
                let root = app.ws.as_ref().map(|ws| ws.root());
                self.saving = Some(Saving {
                    name: root.map_or_else(|| name.clone(), |root| own_name(root, name)),
                    fresh: true,
                    replaces: None,
                });
                ui.ctx().request_repaint();
            }
            if p.is_unsaved() {
                let name = &p.scenarios[p.current].name;
                let room = ui.available_width() - 2.0 * ui.spacing().button_padding.x;
                let back = short(ui, format!("Return to '{name}'"), room);
                let back = Button::new(back).truncate();
                if ui.add(back).clicked() {
                    self.typed_count = None;
                    app.preview.select_scenario(app.preview.current);
                    self.focus = Some(Focus::SaveAs);
                    ui.ctx().request_repaint();
                }
            } else if is_saved(p, p.current) && ui.button("Delete").clicked() {
                self.focus = Some(Focus::SaveAs);
                delete(app);
                ui.ctx().request_repaint();
            }
        });
    }

    fn save_as(&mut self, app: &mut App, ui: &mut egui::Ui) {
        let Some(saving) = &mut self.saving else {
            return;
        };
        let enter = over::above_buttons(ui, "save_as", |ui| {
            let label = over::field_label(ui, "Name");
            let mut layouter = in_field(egui::FontSelection::Default);
            let edit = TextEdit::singleline(&mut saving.name)
                .layouter(&mut layouter)
                .desired_width(f32::INFINITY);
            let mut field = edit.show(ui);
            let response = field.response.response.labelled_by(label);
            if std::mem::take(&mut saving.fresh) {
                response.request_focus();
                let all = egui::text::CCursorRange::select_all(&field.galley);
                field.state.cursor.set_char_range(Some(all));
                field.state.store(ui.ctx(), response.id);
            }
            if response.changed() {
                saving.replaces = None;
            }
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if let Some(there) = &saving.replaces {
                ui.add_space(GAP);
                let what = match there {
                    Named::Saved(name) => format!("'{name}' exists already."),
                    Named::Unreadable(name) => {
                        format!("'{name}' is saved, but can't be read by this version.")
                    }
                    Named::Builtin(name) => format!("'{name}' is one of the app's own."),
                };
                let text = format!("{what} Replace it with these settings?");
                ui.add(Label::new(shown(ui, text)).wrap());
            }
            enter
        });
        let name = saving.name.trim().to_string();
        let why_not = name.is_empty().then_some("It needs a name");
        let text = match saving.replaces {
            Some(_) => "Replace",
            None => "Save",
        };
        let (save, cancel) = over::end_buttons(ui, text, why_not);
        if cancel {
            self.stop_saving();
            ui.ctx().request_repaint();
        } else if (save || enter) && why_not.is_none() {
            self.save(app, &name);
            ui.ctx().request_repaint();
        }
    }

    /// Saves under `name`, or asks first when that replaces something other than was asked about.
    fn save(&mut self, app: &mut App, name: &str) {
        let (Some(root), Some(saving)) = (app.ws.as_ref().map(|ws| ws.root()), &mut self.saving)
        else {
            return;
        };
        let root = root.to_path_buf();
        // Another program can have changed the file since it was loaded.
        let saved = match scenario_named(&root, name) {
            Ok(Some(there)) if saving.replaces.as_ref() != Some(&there) => {
                saving.replaces = Some(there);
                return;
            }
            Ok(_) => app.preview.save_as(&root, name),
            Err(e) => Err(format!("situation not saved: {e}")),
        };
        match saved {
            Ok(()) => {
                app.succeeded();
                self.stop_saving();
            }
            Err(e) => app.status_error = Some(e),
        }
    }
}

/// Whether number `i` is the user's: the app's own are not in the file.
fn is_saved(p: &PreviewState, i: usize) -> bool {
    let Some(s) = p.scenarios.get(i) else {
        return false;
    };
    !builtin_scenarios().contains(s)
}

/// The name to offer for saving: `name`, but not that of one of the app's own.
fn own_name(root: &Path, name: &str) -> String {
    let there = |name: &str| scenario_named(root, name).ok().flatten();
    let Some(Named::Builtin(name)) = there(name) else {
        return name.to_string();
    };
    let mut names = (2..).map(|n| format!("{name} {n}"));
    names.find(|n| there(n).is_none()).unwrap_or(name)
}

/// Its settings stay as a copy that isn't saved, so "Save as…" has it back.
fn delete(app: &mut App) {
    let Some(root) = app.ws.as_ref().map(|ws| ws.root().to_path_buf()) else {
        return;
    };
    finish_title(app);
    let name = app.preview.scenario().name.clone();
    match app.preview.delete_saved(&root) {
        Ok(()) => {
            app.succeeded();
            app.status_note = Some(format!("Deleted the situation '{name}'"));
        }
        Err(e) => app.status_error = Some(e),
    }
}

fn item(name: &str) -> Item<'_> {
    Item {
        title: name,
        name: name.into(),
        ..Item::default()
    }
}

fn saved_item(s: &Scenario) -> Item<'_> {
    let about = target_name(s.target);
    Item {
        description: about.into(),
        about: Some(about),
        ..item(&s.name)
    }
}

/// The room of a column's fields.
fn inside(ui: &mut egui::Ui) -> egui::Ui {
    let mut place = ui.available_rect_before_wrap();
    place = place.shrink2(vec2(INSET + MARGIN, 0.0));
    place.max.y -= 16.0;
    let mut ui = ui.new_child(UiBuilder::new().id_salt("inside").max_rect(place));
    ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
    ui
}

/// Every setting of the situation; a change counts at once.
fn controls(typed: &mut Option<usize>, app: &mut App, ui: &mut egui::Ui) {
    let before = app.preview.scenario().clone();
    let mut sc = before.clone();
    count(typed, &mut app.preview, ui, &mut sc);
    let delay = app
        .ws
        .as_ref()
        .map_or(REFRESH_DELAY, |ws| ws.refresh_delay());
    paths(&mut app.preview, ui, &mut sc, delay);
    windows(ui, &mut sc);
    over::field_label(ui, "Held down");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        ui.checkbox(&mut sc.keys.shift, "Shift");
        ui.checkbox(&mut sc.keys.ctrl, "Ctrl");
        ui.checkbox(&mut sc.keys.alt, "Alt");
        ui.checkbox(&mut sc.keys.win, "Win");
        ui.checkbox(&mut sc.keys.lbutton, "Left button");
        ui.checkbox(&mut sc.keys.rbutton, "Right button");
    });
    ui.add_space(GAP);
    let mut light = !sc.dark;
    ui.checkbox(&mut light, "Light theme");
    sc.dark = !light;
    if sc != before {
        finish_title(app);
        // A path that is still being typed counts, too.
        if let Some((i, path, _)) = app.preview.path_draft.take() {
            set_path(&mut sc, i, path);
        }
        app.preview.edit_scenario(sc);
        // The build happens at the start of the next frame.
        ui.ctx().request_repaint();
    }
    ui.add_space(GAP);
    let label = over::field_label(ui, "Behind the menu");
    scenario_bar::backdrop_setting(app, ui, label);
}

/// A number that is being typed goes to `typed`, and counts once the field loses the focus. Not
/// before a click is over: other fields would push away what is being clicked. A step counts at
/// once.
fn count(typed: &mut Option<usize>, p: &mut PreviewState, ui: &mut egui::Ui, sc: &mut Scenario) {
    let label = over::field_label(ui, "How many are selected");
    let why = no_several(sc.target);
    let has = sc.paths.len();
    let mut count = typed.unwrap_or(has);
    let is_none = scenario_bar::selects_nothing(sc.target);
    // The field takes its keys out of the events.
    let (clicking, stepped) = ui.input(|i| {
        let clicking = i.pointer.any_down() || i.pointer.any_released();
        (clicking, i.events.iter().any(is_step))
    });
    // What a saved one has stays when it is only looked at.
    let field = NumberField::new(&mut count, 1.0)
        .range(has.min(1) as f64..=has.max(MOST) as f64)
        .with(|f| {
            f.custom_formatter(move |n, _| match is_none {
                true => "None".into(),
                false => n.to_string(),
            })
        });
    let field = |ui: &mut egui::Ui| {
        let size = vec2(96.0, ui.spacing().interact_size.y);
        ui.add_sized(size, field)
    };
    let field = ui.add_enabled_ui(why.is_none(), field).inner;
    let field = field.labelled_by(label);
    if let Some(why) = why {
        ui.ctx()
            .accesskit_node_builder(field.id, |n| n.set_description(why));
        let muted = palette(ui.visuals()).muted;
        ui.add(Label::new(RichText::new(why).small().color(muted)).wrap());
        return ui.add_space(GAP);
    }
    let waits = (field.has_focus() && !stepped) || (clicking && !field.dragged());
    *typed = (waits && count != has).then_some(count);
    if typed.is_some() && clicking {
        ui.ctx().request_repaint();
    } else if !waits {
        resize(&mut p.cut, sc, count);
    }
    ui.add_space(GAP);
}

/// Whether `event` changes a number by a step.
fn is_step(event: &egui::Event) -> bool {
    use egui::{Event, Key};
    match event {
        Event::Key { key, pressed, .. } => *pressed && matches!(key, Key::ArrowUp | Key::ArrowDown),
        Event::AccessKitActionRequest(_) => true,
        _ => false,
    }
}

/// A field for each path. Typing fills a draft; the situation (and so the menu) takes it once
/// typing has paused for `delay` (that of a refresh), or the field loses the focus.
fn paths(p: &mut PreviewState, ui: &mut egui::Ui, sc: &mut Scenario, delay: Duration) {
    let has_path = !scenario_bar::has_no_path(sc.target);
    let label = over::field_label(ui, if sc.paths.len() > 1 { "Paths" } else { "Path" });
    let mut typing = false;
    for i in 0..sc.paths.len().max(1) {
        let mut text = match &p.path_draft {
            Some((at, draft, _)) if *at == i => draft.clone(),
            _ => sc.paths.get(i).cloned().unwrap_or_default(),
        };
        let mut layouter = in_field(egui::FontSelection::Default);
        let edit = TextEdit::singleline(&mut text)
            .layouter(&mut layouter)
            .id_salt(("path", i))
            .desired_width(f32::INFINITY);
        let edit = ui.add_enabled(has_path, edit).labelled_by(label);
        let name = match i {
            0 => "Path".to_string(),
            i => format!("Path {}", i + 1),
        };
        ui.ctx()
            .accesskit_node_builder(edit.id, |n| n.set_label(name));
        if edit.changed() {
            if let Some((at, draft, _)) = p.path_draft.take()
                && at != i
            {
                set_path(sc, at, draft);
            }
            p.path_draft = Some((i, text, Instant::now()));
        }
        typing |= edit.has_focus() && p.path_draft.as_ref().is_some_and(|(at, ..)| *at == i);
    }
    if let Some((i, draft, since)) = p.path_draft.take() {
        let quiet = since.elapsed();
        if typing && quiet < delay {
            p.path_draft = Some((i, draft, since));
            ui.ctx().request_repaint_after(delay - quiet);
        } else {
            set_path(sc, i, draft);
        }
    }
    let on_disk = egui::Checkbox::new(&mut sc.use_real_paths, "Check on disk");
    ui.add_enabled(has_path, on_disk)
        .on_hover_text("Answer path checks for the selection from the real disk");
    ui.add_space(GAP);
}

fn windows(ui: &mut egui::Ui, sc: &mut Scenario) {
    let label = over::field_label(ui, "Windows");
    ComboBox::from_id_salt("nss_situation_windows")
        .width(ui.available_width())
        .selected_text(windows_name(sc.windows_build))
        .show_ui(ui, |ui| {
            // A saved one may have another build: keep it selectable.
            let mut builds = vec![WINDOWS_10, WINDOWS_11];
            if !builds.contains(&sc.windows_build) {
                builds.push(sc.windows_build);
            }
            for b in builds {
                ui.selectable_value(&mut sc.windows_build, b, windows_name(b));
            }
        })
        .response
        .labelled_by(label);
    ui.add_space(GAP);
}
