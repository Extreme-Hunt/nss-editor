//! What the Text tab shows beside the text: the files with their number of problems, and the form
//! of the entry at the caret under a small picture of its menu.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Key, Layout, Modifiers, Sense, UiBuilder, vec2};
use nss_model::Entry;

use super::columns::{back_button, named};
use super::inspector::{self, InMenu, relative};
use super::over::{self, INSET, Item, MARGIN, Rows};
use super::preview::{Picture, PictureIcon};
use super::top_bar::flat;
use super::{problems, style};
use crate::app::{App, Tab};
use crate::workspace::norm;

const FILES: &str = "Project files";
/// The height of the picture, its largest share of the column, and the least worth showing.
const PICTURE: f32 = 190.0;
const PICTURE_SHARE: f32 = 0.32;
const MIN_PICTURE: f32 = 110.0;

/// What a narrow window shows in the place of the text.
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
    /// The button that led there gets the focus.
    back_to: Option<Beside>,
    /// The file whose entry at the caret the form was last asked for.
    file: Option<PathBuf>,
    picture: Option<Picture>,
}

/// Whether the keyboard is at a file or a problem, so that no key acts on the entry at the caret.
pub(crate) fn is_in_lists(app: &App) -> bool {
    app.tab() == Tab::Text && app.text.in_lists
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
    let Some(ws) = &app.ws else { return };
    let root = ws.root();
    let is_nss = |f: &Path| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("nss"));
    let unopened = ws.unreadable().keys().map(PathBuf::as_path);
    let unopened = unopened.filter(|f| ws.doc(f).is_none() && is_nss(f));
    let mut files: Vec<&Path> = ws.files().chain(unopened).collect();
    let main = norm(&root.join("shell.nss"));
    files.sort_by_cached_key(|f| {
        let key = norm(f);
        (key != main, key)
    });
    let active = app.active.as_deref();
    let chosen = files.iter().position(|f| Some(*f) == active);
    let rows = Rows {
        name: FILES,
        count: files.len(),
        tall: 0,
        stop: chosen.unwrap_or(0),
        reveal: None,
    };
    let did = over::rows(ui, &rows, |ui, place| {
        let file = files[place.index];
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
        let file = files[i].to_path_buf();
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
    picture(app, ui);
    let place = ui.available_rect_before_wrap();
    let margin = style::details_frame(ui.style()).inner_margin;
    let mut ui = ui.new_child(UiBuilder::new().max_rect(place - margin));
    ui.reset_style();
    inspector::details(app, &mut ui);
    ui.advance_cursor_after_rect(place);
}

fn picture(app: &mut App, ui: &mut egui::Ui) {
    let Some((file, entry)) = app.current_entry() else {
        return;
    };
    let mut picture = app.text.picture.take();
    small_menu(app, ui, &file, &entry, &mut picture);
    app.text.picture = picture;
}

/// The menu around `entry` of `file`, kept in `picture`. Only what is in the menu has one, and only
/// where there is room below it for what is said of the entry.
pub(crate) fn small_menu(
    app: &mut App,
    ui: &mut egui::Ui,
    file: &Path,
    entry: &Entry,
    picture: &mut Option<Picture>,
) {
    let height = (ui.available_height() * PICTURE_SHARE).min(PICTURE);
    if height < MIN_PICTURE {
        return;
    }
    match inspector::in_menu(app, file, entry) {
        InMenu::No => return,
        // While something is typed the last one stays, and what is below it where it is.
        InMenu::Pending => {}
        InMenu::At(entry) => Picture::update(picture, app, ui.ctx(), &entry, PictureIcon::Own),
    }
    if let Some(picture) = picture.as_ref().filter(|p| p.has_entry()) {
        let (_, area) = ui.allocate_space(vec2(ui.available_width(), height));
        picture.paint(app, ui, area);
    }
}

/// The buttons that lead to the files and the form, which a narrow window has beside the open files.
pub(crate) fn beside_buttons(app: &mut App, ui: &mut egui::Ui) {
    // From the right.
    for beside in [Beside::Form, Beside::Files] {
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

/// In a narrow window: the files or the form in the place of the text, when one was asked for.
/// Whether it was.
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
