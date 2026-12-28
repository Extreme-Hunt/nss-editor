//! What the Text tab shows beside the text: the files with their number of problems, and the form
//! of the entry at the caret under a small picture of its menu.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Key, Layout, Modifiers, Sense, UiBuilder, vec2};
use nss_model::Entry;

use super::columns::{back_button, named};
use super::files_tab::project_files;
use super::inspector::{self, InMenu};
use super::over::{self, INSET, Item, MARGIN, Rows};
use super::preview::{Picture, PictureIcon};
use super::top_bar::flat;
use super::{find, problems, style};
use crate::app::{App, Selection};
use crate::workspace::Workspace;
use nss_model::project::relative;

const FILES: &str = "Project files";
/// The height of the picture, its largest share of the column, and the least worth showing.
const PICTURE: f32 = 190.0;
const PICTURE_SHARE: f32 = 0.32;
const MIN_PICTURE: f32 = 110.0;

/// What a window without room for it shows in the place of the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Beside {
    Files,
    Form,
}

impl Beside {
    fn name(self) -> &'static str {
        match self {
            Beside::Files => "Files",
            Beside::Form => "Form",
        }
    }

    fn about(self) -> &'static str {
        match self {
            // Not the tab.
            Beside::Files => "Files of the text",
            Beside::Form => "Form of the entry",
        }
    }
}

#[derive(Default)]
pub(crate) struct TextState {
    /// The keyboard is at a file or a problem, not at an entry.
    pub in_lists: bool,
    pub beside: Option<Beside>,
    /// Escape was pressed in the editor, where Tab indents: what is after it gets the focus.
    pub leave_editor: bool,
    /// The button that led there gets the focus.
    back_to: Option<Beside>,
    /// The file whose entry at the caret the form was last asked for; `None` until that is known.
    file: Option<PathBuf>,
    picture: Option<Picture>,
    /// It has a place above the form.
    has_picture: bool,
    /// The entry whose form was clicked, until the pointer leaves the form.
    clicked: Option<Selection>,
}

/// The active file is another one: the form is of the entry at the caret there.
pub(crate) fn follow_file(app: &mut App) {
    if app.text.file == app.active {
        return;
    }
    let of_active = |app: &App| {
        let selected = app.here.selection.as_ref();
        selected.is_some_and(|s| Some(&s.file) == app.active.as_ref())
    };
    let (Some(file), false) = (app.active.clone(), of_active(app)) else {
        app.text.file = app.active.clone();
        return;
    };
    app.here.selection = None;
    // Not known yet for this one, also when the file before is gone back to meanwhile.
    app.text.file = None;
    // The entries are those of the text before an edit until the refresh.
    if app.ws.as_ref().is_some_and(Workspace::refresh_pending) {
        return;
    }
    // The editor says where it is once it was drawn.
    if let Some(caret) = app.caret_byte() {
        app.select_at_caret(&file, caret);
        app.text.file = Some(file);
    }
}

/// The files of the project, the main one first.
pub(crate) fn files(app: &mut App, ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing.y = 0.0;
    over::column_heading(ui, Beside::Files.name());
    file_list(app, ui);
}

fn file_list(app: &mut App, ui: &mut egui::Ui) {
    let files = project_files(app);
    let Some(ws) = &app.ws else { return };
    let root = ws.root();
    let active = app.active.as_deref();
    let chosen = files.iter().position(|f| Some(f.as_path()) == active);
    let rows = Rows {
        name: FILES,
        count: files.len(),
        tall: 0,
        stop: chosen.unwrap_or(0),
        reveal: None,
        heading: None,
    };
    let did = over::rows(ui, &rows, |ui, place| {
        let file = files[place.index].as_path();
        let mut name = relative(root, file);
        let doc = ws.doc(file);
        if doc.is_some_and(|d| d.is_dirty()) {
            name.push_str(" ●");
        }
        let count = problems::count_in(app, file);
        let aside = match (doc, count) {
            (None, _) => Some("Can't be read".to_string()),
            (_, 0) => None,
            (_, n) => Some(problems::number(n)),
        };
        let used = (!ws.is_reachable(file)).then_some("Shell doesn't read it");
        let said: Vec<&str> = aside.as_deref().into_iter().chain(used).collect();
        let item = Item {
            title: &name,
            name: name.clone(),
            description: said.join(". "),
            aside: aside.clone(),
            hint: used,
            ..Item::default()
        };
        let is_chosen = chosen == Some(place.index);
        over::row(ui, &place, &item, is_chosen, Sense::CLICK)
    });
    app.text.in_lists |= did.focused;
    // The arrows only go through them: each would open a tab.
    if let Some(i) = did.chosen.filter(|_| did.click || did.enter) {
        let file = files[i].clone();
        if ws.doc(&file).is_some() {
            app.open_text();
        }
        app.open_file(&file);
    }
}

/// The form's frame: the picture has none of its margins.
pub(crate) fn form_frame(style: &egui::Style) -> egui::Frame {
    egui::Frame::new().fill(style::palette(&style.visuals).panel)
}

/// The form of the entry at the caret, under the picture of its menu.
pub(crate) fn form(app: &mut App, ui: &mut egui::Ui) {
    // A panel gets as narrow as what is in it.
    ui.set_min_width(ui.available_width());
    ui.spacing_mut().item_spacing.y = 0.0;
    follow_click(app, ui);
    picture(app, ui);
    let place = ui.available_rect_before_wrap();
    let margin = style::details_frame(ui.style()).inner_margin;
    let mut ui = ui.new_child(UiBuilder::new().max_rect(place - margin));
    ui.reset_style();
    inspector::details(app, &mut ui);
    ui.advance_cursor_after_rect(place);
}

/// Who clicked in the form is about to click again there: a type goes from included to excluded to
/// off. Nothing moves away from under the pointer until it leaves the form.
fn follow_click(app: &mut App, ui: &egui::Ui) {
    let (pressed, at) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.latest_pos()));
    // After a tap there is none, and the next one is in the same place.
    let has_left = at.is_some_and(|at| !ui.max_rect().contains(at));
    let entry = app.here.selection.as_ref();
    if pressed {
        app.text.clicked = entry.cloned();
    }
    app.text.clicked.take_if(|of| {
        let same = entry.is_some_and(|e| e.file == of.file && e.range.start() == of.range.start());
        !same || has_left
    });
}

fn picture(app: &mut App, ui: &mut egui::Ui) {
    let Some((file, entry)) = app.current_entry() else {
        app.text.has_picture = false;
        return;
    };
    let ctx = ui.ctx();
    // Something is typed in the form.
    let types = ctx.text_edit_focused() && app.cursor_byte().is_none() && !find::field_focused(ctx);
    let holds = types || app.text.clicked.is_some();
    if holds && !app.text.has_picture {
        return;
    }
    let mut picture = app.text.picture.take();
    app.text.has_picture = small_menu(app, ui, &file, &entry, holds, &mut picture);
    app.text.picture = picture;
}

/// The menu around `entry` of `file`, kept in `picture`. Only what is in the menu has one, and only
/// where there is room below it for what is said of the entry. `holds`: its place is there all the
/// same, so that what is below it stays where it is. Whether it has one.
pub(crate) fn small_menu(
    app: &mut App,
    ui: &mut egui::Ui,
    file: &Path,
    entry: &Entry,
    holds: bool,
    picture: &mut Option<Picture>,
) -> bool {
    let height = (ui.available_height() * PICTURE_SHARE).min(PICTURE);
    if height < MIN_PICTURE {
        return false;
    }
    match inspector::in_menu(app, file, entry) {
        InMenu::No => *picture = None,
        // The last one stays until then.
        InMenu::Pending => {}
        InMenu::At(entry) => Picture::update(picture, app, ui.ctx(), &entry, PictureIcon::Own),
    }
    let picture = picture.as_ref().filter(|p| p.has_entry());
    if picture.is_none() && !holds {
        return false;
    }
    let (_, area) = ui.allocate_space(vec2(ui.available_width(), height));
    match picture {
        Some(picture) => picture.paint(app, ui, area),
        None => {
            let color = style::palette(ui.visuals()).muted;
            let text = egui::RichText::new("The entry isn't in this menu now.").color(color);
            ui.put(area, egui::Label::new(text).wrap());
        }
    }
    true
}

/// The buttons that lead to what there is no room for, beside the open files.
pub(crate) fn beside_buttons(app: &mut App, ui: &mut egui::Ui, beside: &[Beside]) {
    // From the right.
    for beside in beside.iter().rev().copied() {
        let button = named(ui.add(flat(beside.name())), beside.about().into());
        if app.text.back_to.take_if(|to| *to == beside).is_some() {
            button.request_focus();
        }
        if button.clicked() {
            app.text.beside = Some(beside);
            ui.ctx().request_repaint();
        }
    }
}

/// The files or the form in the place of the text, when one was asked for. Whether it was.
pub(crate) fn show_beside(app: &mut App, ui: &mut egui::Ui) -> bool {
    let Some(shown) = app.text.beside else {
        return false;
    };
    let ctx = ui.ctx().clone();
    let free = !egui::Popup::is_any_open(&ctx) && !app.complete.is_open(&ctx) && !app.modal_open();
    let mut back = free
        && ctx.memory(|m| m.focused().is_none())
        && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    egui::CentralPanel::default()
        .frame(form_frame(ui.style()))
        .show(ui, |ui| {
            let bar = Layout::left_to_right(egui::Align::Center);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), over::HEADING), bar, |ui| {
                ui.add_space(INSET);
                back |= back_button(ui, "Text").clicked();
                ui.add_space(MARGIN);
                ui.label(style::subheading(shown.name()));
            });
            match shown {
                Beside::Files => file_list(app, ui),
                Beside::Form => form(app, ui),
            }
        });
    if back {
        app.text.beside = None;
        app.text.back_to = Some(shown);
        ctx.request_repaint();
    }
    true
}
