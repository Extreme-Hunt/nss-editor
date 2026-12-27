//! What the window shows while no project is open: ways to open one.

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Button};

use crate::app::App;
use crate::ui::more_menu;
use crate::ui::status::shorten_path;
use crate::ui::style::subheading;

const WIDTH: f32 = 440.0;
/// Between a project's name and its path.
const GAP: f32 = 12.0;

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    let width = WIDTH.min(ui.available_width());
    let left = (ui.available_width() - width) / 2.0;
    let top = (ui.available_height() * 0.12).min(80.0);
    egui::ScrollArea::vertical()
        .id_salt("start")
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.add_space(top);
            ui.horizontal_top(|ui| {
                ui.add_space(left);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    content(app, ui);
                });
            });
        });
}

fn content(app: &mut App, ui: &mut egui::Ui) {
    ui.heading("Open a project");
    ui.label("A project is a folder with a shell.nss file.");
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        if ui.button("Open folder…").clicked() {
            more_menu::open_folder(app);
        }
        let active = Button::new("Open active project");
        if ui
            .add_enabled(app.install.is_some(), active)
            .on_hover_text("The project Shell loads now")
            .on_disabled_hover_text("No Shell install was found")
            .clicked()
        {
            more_menu::open_active(app);
        }
        if ui.button("New project…").clicked() {
            more_menu::create_project(app);
        }
    });
    if app.recent.is_empty() {
        return;
    }
    ui.add_space(20.0);
    ui.label(subheading("Recent"));
    ui.add_space(4.0);
    let mut open = None;
    for path in &app.recent {
        let name = path.file_name().unwrap_or(path.as_os_str());
        let name = name.to_string_lossy().into_owned();
        let whole = path.display().to_string();
        // One text, so what does not fit is cut off and does not widen the row. The path keeps
        // its last folders: they tell projects apart.
        let mut text = LayoutJob::default();
        let font = egui::TextStyle::Button.resolve(ui.style());
        let format = |color| TextFormat::simple(font.clone(), color);
        text.append(&name, 0.0, format(ui.visuals().strong_text_color()));
        let name_width = ui.fonts_mut(|f| f.layout_job(text.clone())).size().x;
        let room = ui.available_width() - name_width - GAP - 2.0 * ui.spacing().button_padding.x;
        let shown = shorten_path(ui, &whole, room);
        text.append(&shown, GAP, format(ui.visuals().weak_text_color()));
        let row = Button::selectable(false, text)
            .truncate()
            .min_size(egui::vec2(ui.available_width(), 28.0));
        let row = ui.add(row).on_hover_text(&whole);
        ui.ctx()
            .accesskit_node_builder(row.id, |n| n.set_label(format!("Open {name}")));
        if row.clicked() {
            open = Some(path.clone());
        }
    }
    if let Some(path) = open {
        // A failure is shown in the status bar.
        let _ = app.open_project(&path);
    }
}
