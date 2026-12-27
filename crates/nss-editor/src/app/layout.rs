//! One frame: the panels and dialogs, and where they go.

use std::time::Instant;

use eframe::egui::{self, Rangef, ViewportCommand};

use crate::config::PreviewPos;
use crate::fonts::{FontIndex, set_shell_font};
use crate::preview_cache::FontsPending;
use crate::ui;
use crate::workspace::{REFRESH_DELAY, RETRY_DELAY, Workspace};

use super::App;
use super::panels::{Edge, Sized};
use super::watch::WATCH_RETRY;

/// The project panel's width at first; its header row needs it.
pub(super) const LEFT_WIDTH: f32 = 240.0;

/// The least width a side panel can be dragged to.
pub(super) const MIN_SIDE: f32 = 200.0;
/// The inspector's width at first.
pub(super) const SEARCH_HEIGHT: f32 = 220.0;
const INSPECTOR_WIDTH: f32 = 340.0;
/// The largest share of the window's width each side panel takes.
pub(super) const MAX_LEFT_SHARE: f32 = 0.3;

pub(super) const MAX_RIGHT_SHARE: f32 = 0.4;

/// What the side panels leave for the preview and the editor.
pub(super) const MIN_CENTER: f32 = 340.0;

/// In a narrower window the project panel and the inspector share one column, the inspector
/// below: beside each other they would leave too little for the preview and the code.
pub(super) const SPLIT_WIDTH: f32 = 960.0;

/// That column's width, at first and at least.
pub(super) const COLUMN_WIDTH: f32 = 280.0;

pub(super) const MIN_COLUMN_WIDTH: f32 = 240.0;

/// What the problems panel leaves of the height for everything above it.
pub(super) const MIN_MAIN_HEIGHT: f32 = 300.0;

/// The preview's smallest size along the split, its size at first, and what the editor keeps.
pub(super) const MIN_PREVIEW_WIDTH: f32 = 240.0;

pub(super) const MIN_PREVIEW_HEIGHT: f32 = 120.0;

pub(super) const PREVIEW_WIDTH: f32 = 420.0;

pub(super) const PREVIEW_HEIGHT: f32 = 380.0;

pub(super) const MIN_EDITOR: f32 = 240.0;

impl App {
    /// Builds the preview when the text (a refresh) or the scenario changed since the last
    /// build, or when it was built before the font index was ready. With the real system the
    /// font index is warmed on a background thread first; until it is ready the build is
    /// provisional (font checks answer false) and is redone once the scan finishes.
    pub(super) fn update_preview(&mut self, ctx: &egui::Context) {
        // The inspector says again this frame whether it shows a form (it may be hidden now).
        let key_form = std::mem::take(&mut self.key_form_shown);
        if !self.panels.preview && !key_form {
            return;
        }
        let Some(ws) = self.ws.as_ref() else { return };
        // Back from another program, which may have saved an icon file.
        if ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true))) {
            self.icons.recheck_files();
        }
        self.preview
            .set_install_dir(self.install.as_ref().map(|i| i.dir.as_path()));
        if self.real_system {
            let wake = ctx.clone();
            FontIndex::warm_in_background(move || wake.request_repaint());
        }
        let fonts_pending = self.real_system && FontIndex::ready().is_none();
        let fonts_arrived = self.preview.is_provisional() && !fonts_pending;
        if !self.preview.needs_rebuild(ws) && !fonts_arrived {
            return;
        }
        if fonts_pending {
            self.preview
                .rebuild(ws, &FontsPending(self.system.as_ref()));
        } else {
            self.preview.rebuild(ws, self.system.as_ref());
        }
        self.preview.set_provisional(fonts_pending);
        if fonts_pending {
            self.preview.note_fonts_pending();
        } else if self.real_system && FontIndex::scan_failed() {
            self.preview
                .add_note("the font scan failed; font checks answer false".into());
        }
        self.icons.next_build();
        if let Some(theme) = &self.preview.theme {
            self.icons.set_image_colors(theme.image_colors);
        }
    }

    /// The whole UI, one frame.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        if !self.styled {
            self.styled = true;
            ui::style::apply(&ctx);
            ctx.set_zoom_factor(self.zoom);
        } else if ctx.zoom_factor() != self.zoom {
            self.zoom = ctx.zoom_factor();
            self.save_setting(|s| s.zoom = Some(ctx.zoom_factor()));
        }
        ctx.set_theme(ui::style::theme(self.look));
        // `ui` was made before that, with the style of the last frame.
        ui.set_style(ctx.global_style());
        if ctx.content_rect().width() < SPLIT_WIDTH {
            ui::style::compact(ui.style_mut());
        }
        let dialog = self.modal_open() || self.inspector.picker_open();
        if !dialog && !self.restore_focus {
            self.focus_before_dialog = ctx.memory(|m| m.focused());
        }
        // A reload since the last frame (e.g. a conflict's "Reload") before any key acts.
        self.follow_reloads();
        // Before any TextEdit is drawn, so egui's own undo never sees these keys.
        self.handle_shortcuts(&ctx, now);
        self.sync_external(&ctx, now);
        self.follow_reloads();
        ui::inspector::close_stale_picker(self);
        self.handle_close_request(&ctx);
        ui::reload::tick(self, &ctx);
        self.sync_selection();
        set_shell_font(&ctx, self.shell_font.as_ref());
        self.update_preview(&ctx);
        self.preview.sync_selection(self.selection.as_ref());

        let title = self.window_title();
        if title != self.sent_title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.sent_title = title;
        }

        self.share_entry_blocks(&ctx);
        self.forget_settled_saves();
        ui::menu_bar::show(self, ui);
        ui::status::show(self, ui);
        if self.ws.is_none() {
            // The panels would be empty, but for what "Check shell.log" found.
            if !self.shell_log.lines.is_empty() {
                self.show_problems(ui);
            }
            egui::CentralPanel::default().show(ui, |ui| ui::start::show(self, ui));
        } else {
            self.show_panels(ui, now);
        }
        self.inspector.close_lost_picker();
        // One modal at a time; a queued conflict waits for the unsaved prompt.
        if self.dialogs.unsaved.is_some() {
            ui::unsaved_prompt(self, &ctx);
        } else if self.dialogs.recover.is_some() {
            ui::recover::show(self, &ctx);
        } else if self.dialogs.apply.is_some() {
            ui::apply::show(self, &ctx);
        } else if self.dialogs.switch_back.is_some() {
            ui::switch_back::show(self, &ctx);
        } else if self.dialogs.reload {
            ui::reload::show(self, &ctx);
        } else if self.dialogs.install_folder.is_some() {
            ui::install_folder::show(self, &ctx);
        } else {
            ui::conflict::show(self, &ctx);
        }
        self.restore_focus |= dialog;
        if self.restore_focus && !self.modal_open() && !self.inspector.picker_open() {
            self.give_focus_back(&ctx);
        }

        self.keep_unsaved(&ctx, now);
        if self.ws.as_ref().is_some_and(Workspace::refresh_pending) {
            ctx.request_repaint_after(REFRESH_DELAY);
        }
        if self.ws.as_ref().is_some_and(Workspace::retry_pending) {
            ctx.request_repaint_after(RETRY_DELAY);
        }
        if self.watch_retry.is_some() {
            ctx.request_repaint_after(WATCH_RETRY);
        }
    }

    fn show_problems(&mut self, ui: &mut egui::Ui) {
        if self.panels.bottom {
            self.show_bottom(ui, "problems", None, ui::problems::show);
        }
    }

    fn show_bottom(
        &mut self,
        ui: &mut egui::Ui,
        name: &'static str,
        default: Option<f32>,
        body: impl FnOnce(&mut App, &mut egui::Ui),
    ) {
        let max = (ui.available_height() - MIN_MAIN_HEIGHT).max(60.0);
        let panel = Sized {
            name,
            edge: Edge::Bottom,
            default,
            range: Rangef::new(20.0, max),
            whole: None,
            frame: None,
        };
        self.show_sized(ui, panel, body);
    }

    fn show_panels(&mut self, ui: &mut egui::Ui, now: Instant) {
        if self.search.open {
            self.show_bottom(ui, "search", Some(SEARCH_HEIGHT), ui::find::search_panel);
        } else {
            self.show_problems(ui);
        }
        // Capped, so neither what the side panels show nor a small window squeezes the preview
        // and the editor out.
        let width = ui.available_width();
        let one_column = self.panels.left && self.panels.right && width < SPLIT_WIDTH;
        if one_column {
            self.show_side_column(ui);
        }
        if self.panels.left && !one_column {
            let panel = Sized {
                name: "project",
                edge: Edge::Left,
                default: Some(LEFT_WIDTH),
                range: Rangef::new(MIN_SIDE, (width * MAX_LEFT_SHARE).max(LEFT_WIDTH)),
                whole: None,
                frame: None,
            };
            self.show_sized(ui, panel, App::show_project_panel);
        }
        if self.panels.right && !one_column {
            let max = (width * MAX_RIGHT_SHARE).min(ui.available_width() - MIN_CENTER);
            let panel = Sized {
                name: "inspector",
                edge: Edge::Right,
                default: Some(INSPECTOR_WIDTH),
                range: Rangef::new(MIN_SIDE.min(max), max),
                whole: None,
                frame: Some(ui::style::details_frame(ui.style())),
            };
            self.show_sized(ui, panel, ui::inspector::show);
        }
        egui::CentralPanel::default().show(ui, |ui| {
            self.preview_rect = None;
            if !self.text_shown() {
                self.preview_stacked = false;
                self.leave_text();
                self.follow_hidden_caret();
                self.preview_rect = Some(ui.max_rect());
                ui::preview::show(self, ui);
                return;
            }
            if self.panels.preview {
                self.show_preview_panel(ui);
            }
            ui::tabs::show(self, ui);
            ui::editor::show(self, ui, now);
        });
    }

    /// After a dialog: the focus goes back to what had it. egui keeps everything behind a dialog
    /// from having the focus until the frame after next.
    pub(super) fn give_focus_back(&mut self, ctx: &egui::Context) {
        if ctx.memory(|m| m.top_modal_layer().is_some()) {
            ctx.request_repaint();
            return;
        }
        self.restore_focus = false;
        if let Some(id) = self.focus_before_dialog.take()
            && ctx.memory(|m| m.focused().is_none())
        {
            ctx.memory_mut(|m| m.request_focus(id));
        }
    }

    pub(super) fn show_project_panel(&mut self, ui: &mut egui::Ui) {
        ui::file_tree::show(self, ui);
        ui.separator();
        ui::outline::show(self, ui);
    }

    /// The project panel with the inspector below it, for a narrow window.
    fn show_side_column(&mut self, ui: &mut egui::Ui) {
        let max = (ui.available_width() - MIN_CENTER).clamp(MIN_COLUMN_WIDTH, LEFT_WIDTH * 1.5);
        let column = Sized {
            name: "side_column",
            edge: Edge::Left,
            default: Some(COLUMN_WIDTH),
            range: Rangef::new(MIN_COLUMN_WIDTH, max),
            whole: None,
            frame: None,
        };
        self.show_sized(ui, column, |app, ui| {
            // The same height with or without a selection, so a click in the outline does not
            // move the row clicked.
            let height = ui.available_height();
            let inspector = Sized {
                name: "side_column_inspector",
                edge: Edge::Bottom,
                default: Some(height * 0.55),
                range: Rangef::new(height * 0.3, height * 0.75),
                whole: Some(height),
                frame: Some(egui::Frame::NONE),
            };
            app.show_sized(ui, inspector, |app, ui| {
                ui.set_min_height(ui.available_height());
                ui::inspector::show(app, ui);
            });
            egui::CentralPanel::no_frame().show(ui, |ui| app.show_project_panel(ui));
        });
    }

    /// The preview, docked to the chosen side of the central area, or above the editor while the
    /// area is too narrow for both side by side. Each side has its own size. The editor keeps
    /// `MIN_EDITOR` along the split axis; in a window too small for that, the two share it.
    pub(super) fn show_preview_panel(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_size();
        let chosen = self.panels.preview_pos;
        self.preview_stacked = matches!(chosen, PreviewPos::Left | PreviewPos::Right)
            && area.x < MIN_PREVIEW_WIDTH + MIN_EDITOR;
        let pos = if self.preview_stacked {
            PreviewPos::Top
        } else {
            chosen
        };
        let (min, default, along) = match pos {
            PreviewPos::Top | PreviewPos::Bottom => (MIN_PREVIEW_HEIGHT, PREVIEW_HEIGHT, area.y),
            PreviewPos::Left | PreviewPos::Right => (MIN_PREVIEW_WIDTH, PREVIEW_WIDTH, area.x),
        };
        let max = (along - MIN_EDITOR).max(along / 2.0).max(min);
        let (name, edge) = match pos {
            PreviewPos::Top => ("preview_top", Edge::Top),
            PreviewPos::Bottom => ("preview_bottom", Edge::Bottom),
            PreviewPos::Left => ("preview_left", Edge::Left),
            PreviewPos::Right => ("preview_right", Edge::Right),
        };
        let panel = Sized {
            name,
            edge,
            default: Some(default),
            range: Rangef::new(min, max),
            whole: None,
            frame: None,
        };
        let rect = self.show_sized(ui, panel, ui::preview::show);
        self.preview_rect = Some(rect);
    }
}
