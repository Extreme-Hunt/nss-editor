//! One frame: the panels and dialogs, and where they go.

use std::time::Instant;

use eframe::egui::{self, ViewportCommand};

use crate::config::PreviewPos;
use crate::fonts::{FontIndex, set_shell_font};
use crate::preview_cache::FontsPending;
use crate::ui;
use crate::workspace::{REFRESH_DELAY, RETRY_DELAY, Workspace};

use super::App;
use super::watch::WATCH_RETRY;

/// The project panel's width at first; its header row needs it.
pub(super) const LEFT_WIDTH: f32 = 240.0;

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

        self.forget_settled_saves();
        ui::menu_bar::show(self, ui);
        ui::status::show(self, ui);
        if self.search.open && self.ws.is_some() {
            egui::Panel::bottom("search_panel")
                .resizable(true)
                .default_size(220.0)
                .max_size((ui.available_height() - MIN_MAIN_HEIGHT).max(60.0))
                .show(ui, |ui| ui::find::search_panel(self, ui));
        } else if self.panels.bottom {
            egui::Panel::bottom("problems_panel")
                .resizable(true)
                .max_size((ui.available_height() - MIN_MAIN_HEIGHT).max(60.0))
                .show(ui, |ui| ui::problems::show(self, ui));
        }
        // Capped, so neither what the side panels show nor a small window squeezes the preview
        // and the editor out.
        let width = ui.available_width();
        let one_column = self.panels.left && self.panels.right && width < SPLIT_WIDTH;
        if one_column {
            self.show_side_column(ui);
        }
        if self.panels.left && !one_column {
            egui::Panel::left("project_panel")
                .resizable(true)
                .default_size(LEFT_WIDTH)
                .max_size((width * MAX_LEFT_SHARE).max(LEFT_WIDTH))
                .show(ui, |ui| self.show_project_panel(ui));
        }
        if self.panels.right && !one_column {
            egui::Panel::right("inspector_panel")
                .resizable(true)
                .default_size(340.0)
                .max_size((width * MAX_RIGHT_SHARE).min(ui.available_width() - MIN_CENTER))
                .show(ui, |ui| ui::inspector::show(self, ui));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            self.preview_rect = None;
            if self.panels.preview && self.ws.is_some() {
                self.show_preview_panel(ui);
            }
            ui::tabs::show(self, ui);
            ui::editor::show(self, ui, now);
        });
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
    pub(super) fn show_side_column(&mut self, ui: &mut egui::Ui) {
        let max = (ui.available_width() - MIN_CENTER).clamp(MIN_COLUMN_WIDTH, LEFT_WIDTH * 1.5);
        egui::Panel::left("side_column")
            .resizable(true)
            .default_size(COLUMN_WIDTH)
            .size_range(MIN_COLUMN_WIDTH..=max)
            .show(ui, |ui| {
                // The same height with or without a selection, so a click in the outline does not
                // move the row clicked.
                let height = ui.available_height();
                egui::Panel::bottom("side_column_inspector")
                    .frame(egui::Frame::NONE)
                    .resizable(true)
                    .default_size(height * 0.55)
                    .size_range(height * 0.3..=height * 0.75)
                    .show(ui, |ui| {
                        ui.set_min_height(ui.available_height());
                        ui::inspector::show(self, ui);
                    });
                egui::CentralPanel::no_frame().show(ui, |ui| self.show_project_panel(ui));
            });
    }

    /// The preview, docked to the chosen side of the central area, or above the editor while the
    /// area is too narrow for both side by side. Each side has its own panel id, so egui
    /// remembers one size per orientation; so does a small area, whose sizes would otherwise
    /// stay behind when the window grows again. The editor keeps `MIN_EDITOR` along the split
    /// axis; in a window too small for that, the two share it.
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
        let small = max < default;
        let panel = |id: &'static str, side: fn(egui::Id) -> egui::Panel| {
            side(egui::Id::unique((id, small)))
                .resizable(true)
                .default_size(default.clamp(min, max))
                .size_range(min..=max)
        };
        let body = |ui: &mut egui::Ui| ui::preview::show(self, ui);
        let shown = match pos {
            PreviewPos::Top => panel("preview_panel_top", egui::Panel::top).show(ui, body),
            PreviewPos::Bottom => panel("preview_panel_bottom", egui::Panel::bottom).show(ui, body),
            PreviewPos::Left => panel("preview_panel_left", egui::Panel::left).show(ui, body),
            PreviewPos::Right => panel("preview_panel_right", egui::Panel::right).show(ui, body),
        };
        self.preview_rect = Some(shown.response.rect);
    }
}
