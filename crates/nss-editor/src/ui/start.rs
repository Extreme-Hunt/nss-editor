//! The ways to open a project: the ones opened before, the one Shell loads, a folder, a new one. It
//! is what the window shows while no project is open, and a page when one is.
//!
//! Choosing a project only looks at it: the picture of its menu is read in the background (see
//! [`ProjectPicture`]). Nothing is opened or written before "Open".

use std::path::{Path, PathBuf};

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{
    self, Align, Button, Key, Label, Layout, Margin, Modifiers, Response, RichText, ScrollArea,
    TextStyle, UiBuilder, vec2,
};

use crate::app::App;
use crate::app::busy::{Ask, Then};
use crate::config::remove_recent;
use crate::ui::direction::shown;
use crate::ui::more_menu::{NO_INSTALL, START_FROM_SHELL};
use crate::ui::over::{self, INSET, Item, MARGIN, Next, Over, TALL_ROW};
use crate::ui::project_picture::{ProjectMenu, ProjectPicture};
use crate::ui::status::shorten_path;
use crate::ui::style::{self, palette};
use crate::ui::top_bar::{button_width, flat};
use crate::ui::{file_name, preview, shown_path};

pub(crate) const PAGE: &str = "Projects";
const WAYS: &str = "Open a project";
const RECENT: &str = "Recent";
const ACTIVE: &str = "Active project";
const OWN_FILES: &str = "Shell uses its own files now. Start from its current menu to edit a copy of \
                         them. Shell keeps its own until you choose Apply.";

/// The picture's share of the last column, its most, and the least that is worth drawing.
const PICTURE_SHARE: f32 = 0.55;
const PICTURE: f32 = 420.0;
const MIN_PICTURE: f32 = 60.0;
/// The room of what is below it.
const BELOW_PICTURE: f32 = 144.0;

/// Where the projects to choose from are from.
#[derive(Clone, Copy, PartialEq)]
enum From {
    Recent,
    Active,
}

/// The column a narrow window shows.
#[derive(Default, Clone, Copy, PartialEq)]
enum Step {
    #[default]
    Ways,
    Projects,
    Project,
}

/// What is chosen here, and what is known of it.
#[derive(Default)]
pub(crate) struct StartState {
    /// What was chosen; at first the recent ones, if there are any.
    from: Option<From>,
    /// The chosen one of the recent projects; the first, when it isn't one of them.
    project: Option<PathBuf>,
    step: Step,
    /// The chosen row of the step's column gets the keyboard focus.
    focus: bool,
    picture: ProjectPicture,
}

impl StartState {
    fn from(&self, app: &App) -> From {
        self.from.unwrap_or(match app.recent.is_empty() {
            true => From::Active,
            false => From::Recent,
        })
    }

    /// The row of the chosen recent project.
    fn row(&self, app: &App) -> usize {
        let is_it = |p: &PathBuf| Some(p) == self.project.as_ref();
        app.recent.iter().position(is_it).unwrap_or(0)
    }

    fn chosen(&self, app: &App) -> Option<PathBuf> {
        match self.from(app) {
            From::Recent => app.recent.get(self.row(app)).cloned(),
            From::Active => app.active_project.clone(),
        }
    }

    fn go_to(&mut self, step: Step) {
        (self.step, self.focus) = (step, true);
    }

    /// What had the focus here is gone: what is chosen gets it.
    pub(crate) fn ask_for_focus(&mut self) {
        self.focus = true;
    }

    fn back(&mut self) -> bool {
        match self.step {
            Step::Ways => return false,
            Step::Projects => self.go_to(Step::Ways),
            Step::Project => self.go_to(Step::Projects),
        }
        true
    }
}

impl App {
    /// Opens the page, or closes it when it is open. `opener` gets the focus back. Without a
    /// project it is there: its list gets the focus.
    pub(crate) fn toggle_start(&mut self, opener: impl Into<Option<egui::Id>>) {
        if self.ws.is_none() {
            return self.start.go_to(Step::Ways);
        }
        if self.shows_start() {
            self.close_over();
            return;
        }
        self.drop_over();
        self.refresh_active();
        self.start = StartState {
            focus: true,
            ..StartState::default()
        };
        self.open_over(Over::Start, opener);
    }

    pub(crate) fn shows_start(&self) -> bool {
        matches!(self.over, Some(Over::Start))
    }
}

/// The window without a project.
pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    let steps_back = over::is_narrow(ui.ctx()) && app.start.step != Step::Ways;
    if steps_back {
        let escape = |i: &mut egui::InputState| i.consume_key(Modifiers::NONE, Key::Escape);
        let free = !app.modal_open() && !egui::Popup::is_any_open(ui.ctx());
        if free && ui.input_mut(escape) {
            app.start.back();
            ui.ctx().request_repaint();
        }
    }
    ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
    let mut rest = ui.available_rect_before_wrap();
    if steps_back {
        let top;
        (top, rest) = rest.split_top_bottom_at_y(rest.top() + over::HEADING);
        if over::heading(ui, top, PAGE, true) {
            app.start.back();
            ui.ctx().request_repaint();
        }
    }
    let mut ui = ui.new_child(UiBuilder::new().id_salt("start").max_rect(rest));
    body(app, &mut ui);
}

/// The page over a tab.
pub(crate) fn page(app: &mut App, ui: &mut egui::Ui) -> Next {
    // It goes once a project was opened.
    body(app, ui);
    Next::Stay(Over::Start)
}

/// One step back in the page: the column before in a narrow window, else out of it.
pub(crate) fn back(app: &mut App, narrow: bool) -> Next {
    match narrow && app.start.back() {
        true => Next::Stay(Over::Start),
        false => Next::Leave,
    }
}

fn body(app: &mut App, ui: &mut egui::Ui) {
    app.warm_fonts(ui.ctx());
    // Another program may have changed the projects, or which one Shell loads.
    if ui.input(|i| i.events.contains(&egui::Event::WindowFocused(true))) {
        app.start.picture.forget();
        app.refresh_active();
    }
    if app.recent.is_empty() && app.active_project.is_none() {
        return welcome(app, ui);
    }
    let mut state = std::mem::take(&mut app.start);
    let width = ui.available_width();
    let widths = [
        (width * 0.275).clamp(240.0, 352.0),
        (width * 0.323).clamp(280.0, 414.0),
    ];
    let mut open = None;
    over::columns(ui, &widths, state.step as usize, |ui, i| match i {
        0 => ways(&mut state, app, ui),
        1 => projects(&mut state, app, ui, &mut open),
        _ => project(&mut state, app, ui, &mut open),
    });
    app.start = state;
    if let Some(path) = open {
        app.open_and(
            &path,
            Then {
                unless_open: true,
                ..Then::default()
            },
        );
    }
}

/// The first start: nothing to choose from yet.
fn welcome(app: &mut App, ui: &mut egui::Ui) {
    let width = ui.available_width().min(500.0);
    let place = ui.available_rect_before_wrap();
    let left = place.center().x - width / 2.0;
    let top = place.top() + (place.height() * 0.2).min(140.0);
    let place = egui::Rect::from_min_max(egui::pos2(left, top), place.max);
    let place = place.with_max_x(left + width);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(place));
    let margin = Margin::symmetric(20, 0);
    ScrollArea::vertical()
        .auto_shrink(false)
        .content_margin(margin)
        .show(&mut ui, |ui| welcome_text(app, ui));
}

fn welcome_text(app: &mut App, ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing = vec2(INSET, 6.0);
    ui.heading(WAYS);
    ui.add(Label::new("A project is a folder with a shell.nss file.").wrap());
    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        let shell = app
            .install
            .is_some()
            .then_some((START_FROM_SHELL, Ask::ShellConfig));
        let others = [
            ("Open folder…", Ask::OpenFolder),
            ("New project…", Ask::NewProject),
        ];
        for (i, (name, ask)) in shell.into_iter().chain(others).enumerate() {
            // A row breaks between buttons, not in one.
            if ui.available_size_before_wrap().x < button_width(ui, name) {
                ui.end_row();
            }
            let button = ui.scope(|ui| {
                if i == 0 {
                    style::primary(ui.style_mut());
                }
                ui.button(name)
            });
            let step = app.start.step;
            if i == 0 && takes_focus(&mut app.start, ui, step, false) {
                button.inner.request_focus();
            }
            in_sight(&button.inner);
            if button.inner.clicked() {
                app.ask(ask);
            }
        }
    });
    ui.add_space(12.0);
    let muted = palette(ui.visuals()).muted;
    let why = no_active(app);
    ui.add(Label::new(RichText::new(why).color(muted)).wrap());
}

/// Why there is no active project.
fn no_active(app: &App) -> &'static str {
    match app.install {
        Some(_) => OWN_FILES,
        None => NO_INSTALL,
    }
}

/// Where a project can come from.
fn ways(state: &mut StartState, app: &mut App, ui: &mut egui::Ui) {
    over::column_heading(ui, WAYS);
    ScrollArea::vertical()
        .id_salt("all ways")
        .auto_shrink(false)
        .show(ui, |ui| every_way(state, app, ui));
}

fn every_way(state: &mut StartState, app: &mut App, ui: &mut egui::Ui) {
    let about_active = match app.active_project {
        Some(_) => "The project Shell loads now",
        None if app.install.is_some() => "Shell loads its own files now",
        None => "No Shell install was found",
    };
    let rows = [
        (From::Recent, RECENT, "Projects you opened before"),
        (From::Active, ACTIVE, about_active),
    ];
    let items = rows.map(|(_, title, about)| Item {
        title,
        name: title.into(),
        description: about.into(),
        about: Some(about),
        ..Item::default()
    });
    let from = state.from(app);
    let chosen = rows.iter().position(|(f, ..)| *f == from);
    let height = rows.len() as f32 * TALL_ROW + INSET;
    let (_, top) = ui.allocate_space(vec2(ui.available_width(), height));
    let has_projects = from == From::Active && app.active_project.is_some()
        || from == From::Recent && !app.recent.is_empty();
    let wide_skips = has_projects && !over::is_narrow(ui.ctx());
    let focus = takes_focus(state, ui, Step::Ways, wide_skips);
    let mut list = ui.new_child(UiBuilder::new().id_salt("ways").max_rect(top));
    let did = over::list(&mut list, WAYS, &items, chosen, focus);
    if let Some((from, ..)) = did.chosen.and_then(|i| rows.get(i)) {
        state.from = Some(*from);
        ui.ctx().request_repaint();
    }
    if (did.click || did.enter) && over::is_narrow(ui.ctx()) {
        state.go_to(Step::Projects);
        ui.ctx().request_repaint();
    }

    egui::Frame::new()
        .inner_margin(Margin::symmetric(INSET as i8, 0))
        .show(ui, |ui| {
            if app.install.is_some()
                && app.active_project.is_none()
                && way(ui, START_FROM_SHELL, "A copy of it, in a new folder")
            {
                app.ask(Ask::ShellConfig);
            }
            if way(ui, "Open folder…", "A folder with a shell.nss file") {
                app.ask(Ask::OpenFolder);
            }
            if way(ui, "New project…", "An empty folder to start in") {
                app.ask(Ask::NewProject);
            }
        });
}

/// Scrolls to `button` when the keyboard gets to it.
fn in_sight(button: &Response) {
    if button.gained_focus() {
        button.scroll_to_me(None);
    }
}

/// Whether the keyboard focus goes to the list of `step` now. In a wide window (`wide_skips`) the
/// first list leaves it to the projects. Not in the frame of a click, which takes it away again.
fn takes_focus(state: &mut StartState, ui: &egui::Ui, step: Step, wide_skips: bool) -> bool {
    let narrow = over::is_narrow(ui.ctx());
    if !state.focus || wide_skips || (narrow && state.step != step) {
        return false;
    }
    if ui.input(|i| i.pointer.any_click()) {
        ui.ctx().request_repaint();
        return false;
    }
    state.focus = false;
    true
}

/// A button that looks like the rows above it; whether it was pressed.
fn way(ui: &mut egui::Ui, title: &str, about: &str) -> bool {
    let look = palette(ui.visuals());
    let mut text = LayoutJob::default();
    for (line, style, color) in [
        (title, TextStyle::Body, look.text),
        ("\n", TextStyle::Small, look.muted),
        (about, TextStyle::Small, look.muted),
    ] {
        text.append(
            line,
            0.0,
            TextFormat::simple(style.resolve(ui.style()), color),
        );
    }
    ui.spacing_mut().button_padding.x = MARGIN;
    let size = vec2(ui.available_width(), TALL_ROW);
    let button = Button::new(text).frame_when_inactive(false).min_size(size);
    let button = ui
        .with_layout(Layout::top_down_justified(Align::Min), |ui| ui.add(button))
        .inner;
    ui.ctx().accesskit_node_builder(button.id, |n| {
        n.set_label(title);
        n.set_description(about);
    });
    in_sight(&button);
    button.clicked()
}

/// The projects from there.
fn projects(state: &mut StartState, app: &mut App, ui: &mut egui::Ui, open: &mut Option<PathBuf>) {
    let from = state.from(app);
    let (name, projects, chosen) = match from {
        From::Recent => (RECENT, app.recent.clone(), state.row(app)),
        From::Active => (ACTIVE, app.active_project.iter().cloned().collect(), 0),
    };
    over::column_heading(ui, name);
    let focus = takes_focus(state, ui, Step::Projects, false);
    if projects.is_empty() {
        let why = match from {
            From::Recent => "No project was opened yet",
            From::Active => no_active(app),
        };
        let muted = palette(ui.visuals()).muted;
        let place = ui.available_rect_before_wrap();
        let place = place.shrink2(vec2(INSET + MARGIN, 0.0));
        ui.new_child(UiBuilder::new().max_rect(place))
            .add(Label::new(RichText::new(why).color(muted)).wrap());
        return;
    }
    // The end of a path says more than its start.
    let room = ui.available_width() - 2.0 * (INSET + MARGIN) - 4.0;
    let text = |path: &PathBuf| {
        let whole = shown_path(path);
        (file_name(path), shorten_path(ui, &whole, room), whole)
    };
    let texts: Vec<_> = projects.iter().map(text).collect();
    let items: Vec<Item> = texts
        .iter()
        .map(|(title, short, whole)| Item {
            title,
            name: title.clone(),
            description: whole.clone(),
            about: Some(short),
            hint: (short != whole).then_some(whole.as_str()),
            ..Item::default()
        })
        .collect();
    let did = over::list(ui, name, &items, Some(chosen), focus);
    if let Some(path) = did.chosen.and_then(|i| projects.get(i)) {
        state.project = Some(path.clone());
        ui.ctx().request_repaint();
    }
    if did.enter {
        *open = projects.get(did.chosen.unwrap_or(chosen)).cloned();
    } else if did.click && over::is_narrow(ui.ctx()) {
        state.go_to(Step::Project);
        ui.ctx().request_repaint();
    }
}

/// The chosen project: its menu, where it is, and what can be done with it.
fn project(state: &mut StartState, app: &mut App, ui: &mut egui::Ui, open: &mut Option<PathBuf>) {
    let Some(path) = state.chosen(app) else {
        return;
    };
    let look = palette(ui.visuals());
    let budget = app.preview.build_budget();
    let root = app.ws.as_ref().map(|ws| ws.root().to_path_buf());
    let menu = state.picture.of(&path, root.as_deref(), budget, ui.ctx());
    let all = ui.available_height();
    let height = (all * PICTURE_SHARE).min(PICTURE).min(all - BELOW_PICTURE);
    let mut note = None;
    let is_open = matches!(menu, Some(Ok(ProjectMenu { is_open: true, .. })));
    match menu {
        Some(Ok(menu)) if height >= MIN_PICTURE => {
            let (_, area) = ui.allocate_space(vec2(ui.available_width(), height));
            preview::paint_project(app, ui, area, menu, &path);
            note = menu.note.as_deref();
        }
        Some(Ok(_)) => {}
        // In the place of the picture.
        Some(Err(text)) => sentence(ui, height, RichText::new(text).color(look.text)),
        None => {
            let text = RichText::new("The menu is being read…").color(look.muted);
            sentence(ui, height, text);
        }
    }

    let place = ui.available_rect_before_wrap().shrink2(vec2(20.0, 14.0));
    let mut ui = ui.new_child(UiBuilder::new().max_rect(place));
    ui.spacing_mut().item_spacing = vec2(INSET, 4.0);
    over::above_buttons(&mut ui, "start_project", |ui| {
        ui.set_max_width(ui.available_width() - 8.0);
        let name = shown(ui, RichText::new(file_name(&path)).heading());
        ui.add(Label::new(name).wrap());
        let muted = |ui: &mut egui::Ui, text: &str| {
            let text = shown(ui, RichText::new(text).color(look.muted));
            ui.add(Label::new(text).wrap());
        };
        muted(ui, &shown_path(&path));
        if is_open {
            muted(ui, "This project is open");
        }
        if let Some(note) = note {
            muted(ui, note);
        }
    });
    let why_not = state.picture.unreadable().map(String::from);
    let why_not = why_not.as_deref();
    // They keep their ids, and so the focus, when the note above them comes.
    let place = UiBuilder::new().scope_id(egui::Id::unique("start_buttons"));
    let buttons = |ui: &mut egui::Ui| {
        let button = ui.scope(|ui| {
            if why_not.is_none() {
                style::primary(ui.style_mut());
            }
            ui.add_enabled(why_not.is_none(), Button::new("Open"))
        });
        let button = button.inner;
        if let Some(why) = why_not {
            ui.ctx()
                .accesskit_node_builder(button.id, |n| n.set_description(why));
        }
        let button = button.on_disabled_hover_text(shown(ui, why_not.unwrap_or_default()));
        if button.clicked() {
            *open = Some(path.clone());
        }
        let is_recent = state.from(app) == From::Recent;
        let off_list = is_recent.then(|| ui.add(flat("Remove from the list")));
        // In a wide window the list of projects has it.
        if takes_focus(state, ui, Step::Project, !over::is_narrow(ui.ctx())) {
            let first = Some(&button).filter(|b| b.enabled()).or(off_list.as_ref());
            first.inspect(|b| b.request_focus());
        }
        if off_list.is_some_and(|b| b.clicked()) {
            remove(state, app, &path);
            ui.ctx().request_repaint();
        }
    };
    ui.scope_builder(place, |ui| ui.horizontal(buttons));
}

fn sentence(ui: &mut egui::Ui, height: f32, text: RichText) {
    let height = height.max(MIN_PICTURE);
    let (_, area) = ui.allocate_space(vec2(ui.available_width(), height));
    let line = egui::Stroke::new(1.0, palette(ui.visuals()).hairline);
    ui.painter()
        .hline(area.x_range(), area.bottom() - 0.5, line);
    let place = area.shrink2(vec2(20.0, 14.0));
    ui.new_child(UiBuilder::new().max_rect(place))
        .add(Label::new(shown(ui, text)).wrap());
}

/// Takes `path` off the list of recent projects; the project itself stays as it is.
fn remove(state: &mut StartState, app: &mut App, path: &Path) {
    let row = state.row(app);
    let list = match &app.config_dir {
        Some(dir) => remove_recent(dir, path),
        None => Ok(app.recent.iter().filter(|p| *p != path).cloned().collect()),
    };
    match list {
        Ok(list) => {
            app.succeeded();
            state.project = list.get(row).or(list.last()).cloned();
            state.go_to(Step::Projects);
            if list.is_empty() {
                *state = StartState::default();
            }
            app.recent = list;
        }
        Err(e) => app.status_error = Some(format!("Could not save the recent list: {e}")),
    }
}
