//! One frame: the top bar, the open tab and the dialogs, and where they go.

use std::time::Instant;

use eframe::egui::{self, Rangef, ViewportCommand};

use crate::fonts::{FontIndex, set_shell_font};
use crate::preview_cache::FontsPending;
use crate::ui;
use crate::workspace::{REFRESH_DELAY, RETRY_DELAY, Workspace};

use super::panels::{Edge, Sized};
use super::watch::WATCH_RETRY;
use super::{App, Tab};

/// The form's width at first: beside a list of entries, the preview or the text, and in Theme and
/// Settings, where the form is what the tab is about.
const DETAILS_WIDTH: f32 = 380.0;
const SECTION_FORM_WIDTH: f32 = 720.0;
/// What a form leaves for what is beside it, and its largest share of the width there is.
const MIN_BESIDE: f32 = 240.0;
const MAX_DETAILS_SHARE: f32 = 0.45;

/// The files beside the text: their width at first, and the least window width that has room
/// for them. In a narrower one the Files tab has them.
const FILES_WIDTH: f32 = 220.0;
const MIN_WIDTH_WITH_FILES: f32 = 900.0;

/// The least window width with room for columns and the details beside them. In a narrower one
/// there is one column, or the details in its place.
pub(crate) const MIN_WIDTH_WITH_COLUMNS: f32 = 900.0;

/// The least width a side panel can be dragged to.
const MIN_SIDE: f32 = 200.0;

const SEARCH_HEIGHT: f32 = 220.0;
/// What a panel at the bottom leaves of the height for everything above it. In a low window it gets
/// a share instead: enough for its heading and a few rows at 200 % zoom.
const MIN_ABOVE: f32 = 300.0;
const LOW_WINDOW_SHARE: f32 = 0.4;

impl App {
    /// Builds the preview when the text (a refresh) or the scenario changed since the last
    /// build, or when it was built before the font index was ready. With the real system the
    /// font index is warmed on a background thread first; until it is ready the build is
    /// provisional (font checks answer false) and is redone once the scan finishes.
    pub(super) fn update_preview(&mut self, ctx: &egui::Context) {
        if self.ws.is_none() {
            return;
        }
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
        self.build_preview();
    }

    /// [`Self::update_preview`] in the middle of a frame.
    pub(super) fn build_preview(&mut self) {
        let Some(ws) = self.ws.as_ref() else { return };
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
        let dialog = self.modal_open();
        if !dialog && !self.restore_focus {
            self.focus_before_dialog = ctx.memory(|m| m.focused());
        }
        // A reload since the last frame (e.g. a conflict's "Reload") before any key acts.
        self.follow_reloads();
        // Before any TextEdit is drawn, so egui's own undo never sees these keys.
        self.handle_shortcuts(&ctx, now);
        self.sync_external(&ctx, now);
        self.follow_reloads();
        ui::over::close_stale(self);
        self.handle_close_request(&ctx);
        ui::reload::tick(self, &ctx);
        self.sync_selection();
        set_shell_font(&ctx, self.shell_font.as_ref());
        self.update_preview(&ctx);
        self.sync_rows(&ctx);
        self.sync_list(&ctx);

        let title = self.window_title();
        if title != self.sent_title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.sent_title = title;
        }

        self.share_entry_blocks(&ctx);
        self.forget_settled_saves();
        ui::top_bar::show(self, ui);
        ui::status::show(self, ui);
        self.preview_rect = None;
        if self.ws.is_none() {
            // The tabs would be empty, but for what "Check shell.log" found.
            if !self.shell_log.lines.is_empty() {
                self.show_problems(ui);
            }
            egui::CentralPanel::default().show(ui, |ui| ui::start::show(self, ui));
        } else {
            self.show_page_or_tab(ui, now);
        }
        ui::inspector::write_left_title(self);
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
        if self.restore_focus && !self.modal_open() {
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
        self.show_bottom(ui, "problems", None, ui::problems::show);
    }

    fn show_bottom(
        &mut self,
        ui: &mut egui::Ui,
        name: &'static str,
        default: Option<f32>,
        body: impl FnOnce(&mut App, &mut egui::Ui),
    ) {
        let height = ui.available_height();
        let max = (height - MIN_ABOVE).max(height * LOW_WINDOW_SHARE);
        let panel = Sized {
            name,
            edge: Edge::Bottom,
            default,
            range: Rangef::new(20.0, max),
            frame: None,
        };
        self.show_sized(ui, panel, body);
    }

    /// The page over the tab when one is open, which then is not drawn.
    fn show_page_or_tab(&mut self, ui: &mut egui::Ui, now: Instant) {
        if !self.modal_open() {
            ui::over::escape(self, ui.ctx());
        }
        if self.over.is_some() {
            ui::over::show(self, ui);
        } else {
            self.show_tab(ui, now);
        }
    }

    /// The open tab, over the project search while that is open.
    fn show_tab(&mut self, ui: &mut egui::Ui, now: Instant) {
        if self.search.open {
            self.show_bottom(ui, "search", Some(SEARCH_HEIGHT), ui::find::search_panel);
        }
        if self.tab != Tab::Text {
            self.follow_hidden_caret();
        }
        match self.tab {
            Tab::Menu => self.show_beside_details(ui, ui::columns::show),
            Tab::Preview => self.show_beside_details(ui, ui::preview::show),
            Tab::Rules => self.show_beside_details(ui, ui::rules::show),
            Tab::Theme | Tab::Settings => {
                let max = ui.available_width() - MIN_BESIDE;
                self.show_form(ui, "section_form", SECTION_FORM_WIDTH, max);
                egui::CentralPanel::default()
                    .frame(egui::Frame::new())
                    .show(ui, |ui| ui::rules::show_list(self, ui));
            }
            Tab::Files => {
                egui::CentralPanel::default().show(ui, |ui| ui::file_tree::show(self, ui));
            }
            Tab::Text => self.show_text(ui, now),
        }
    }

    /// The columns, the lists or the menu in the preview (`body`), with the details beside it, or
    /// one of the two in a narrow window.
    fn show_beside_details(&mut self, ui: &mut egui::Ui, body: fn(&mut App, &mut egui::Ui)) {
        let ctx = ui.ctx().clone();
        let all = ui.available_rect_before_wrap();
        self.columns.narrow = ctx.content_rect().width() < MIN_WIDTH_WITH_COLUMNS;
        let mut details = egui::Rect::NOTHING;
        if !self.columns.narrow {
            self.columns.details = false;
            if self.tab == Tab::Menu {
                self.open_selected_menu();
            }
            // Drawn before the details, which come after them for the Tab key. Those say how much
            // room there is: when that changed, this pass is done again.
            let beside = self.columns.details_width.unwrap_or(DETAILS_WIDTH);
            let width = (all.width() - beside).max(0.0);
            let place = egui::Rect::from_min_size(all.min, egui::vec2(width, all.height()));
            let place = egui::UiBuilder::new().id_salt("columns").max_rect(place);
            body(self, &mut ui.new_child(place));
            self.show_details(ui);
            details = all;
            details.min.x = ui.available_rect_before_wrap().max.x;
            let now = details.min.x - all.min.x;
            // Sums of fractions are not exact.
            if (width - now).abs() > 0.5 {
                ctx.request_discard("the width of the details");
            }
            self.columns.details_width = Some(all.width() - now);
        } else if self.columns.details {
            details = all;
            egui::CentralPanel::default()
                .frame(ui::style::details_frame(ui.style()))
                .show(ui, |ui| ui::columns::show_details(self, ui));
        } else {
            egui::CentralPanel::default()
                .frame(egui::Frame::new())
                .show(ui, |ui| body(self, ui));
        }
        self.escape_to_row(&ctx, details);
    }

    /// The files, the editor with the problems under it, and the form.
    fn show_text(&mut self, ui: &mut egui::Ui, now: Instant) {
        let width = ui.available_width();
        if width >= MIN_WIDTH_WITH_FILES {
            let panel = Sized {
                name: "files",
                edge: Edge::Left,
                default: Some(FILES_WIDTH),
                range: Rangef::new(MIN_SIDE, width * 0.3),
                frame: Some(ui::style::side_frame(ui.style())),
            };
            self.show_sized(ui, panel, ui::file_tree::show);
        }
        self.show_details(ui);
        // The search is in their place.
        if !self.search.open {
            self.show_problems(ui);
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui::tabs::show(self, ui);
            ui::editor::show(self, ui, now);
        });
    }

    /// The form of the selected entry, on the right.
    fn show_details(&mut self, ui: &mut egui::Ui) {
        let max = ui.available_width() * MAX_DETAILS_SHARE;
        self.show_form(ui, "details", DETAILS_WIDTH, max);
    }

    fn show_form(&mut self, ui: &mut egui::Ui, name: &'static str, width: f32, max: f32) {
        let panel = Sized {
            name,
            edge: Edge::Right,
            default: Some(width),
            range: Rangef::new(MIN_SIDE.min(max), max),
            frame: Some(ui::style::details_frame(ui.style())),
        };
        self.show_sized(ui, panel, ui::inspector::details);
    }

    /// At the end of the frame `to` gets the focus, when nothing else has it.
    pub(crate) fn return_focus(&mut self, to: Option<egui::Id>) {
        self.focus_before_dialog = to;
        self.restore_focus = true;
        self.focus_is_gone = true;
    }

    /// After a dialog: the focus goes back to what had it. egui keeps everything behind a dialog
    /// from having the focus until the frame after next.
    pub(super) fn give_focus_back(&mut self, ctx: &egui::Context) {
        if ctx.memory(|m| m.top_modal_layer().is_some()) {
            ctx.request_repaint();
            return;
        }
        self.restore_focus = false;
        if std::mem::take(&mut self.focus_is_gone) {
            ui::over::surrender_focus(ctx);
        }
        if let Some(id) = self.focus_before_dialog.take()
            && ctx.memory(|m| m.focused().is_none())
        {
            ctx.memory_mut(|m| m.request_focus(id));
        }
    }
}
