//! One frame: the top bar, the open tab and the dialogs, and where they go.

use std::time::Instant;

use eframe::egui::{self, Key, Rangef, ViewportCommand};

use crate::fonts::{FontIndex, set_shell_font};
use crate::preview_cache::FontsPending;
use crate::ui;
use crate::ui::text_tab::Beside;
use crate::workspace::{REFRESH_DELAY, RETRY_DELAY, Workspace};

use super::panels::{Edge, Sized};
use super::watch::WATCH_RETRY;
use super::{App, Tab};

/// The form's width at first, and its largest share of the width there is.
const DETAILS_WIDTH: f32 = 380.0;
const MAX_DETAILS_SHARE: f32 = 0.45;

/// The width of the files beside the text at first.
const FILES_WIDTH: f32 = 284.0;
/// What the files and the form leave of the width for the text between them.
const LEAST_TEXT: f32 = 540.0;

/// The least window width with room for columns and the details beside them, or for the text with
/// the form beside it. In a narrower one there is one of them.
pub(crate) const MIN_WIDTH_WITH_COLUMNS: f32 = 900.0;

/// The least width a side panel can be dragged to.
const MIN_SIDE: f32 = 200.0;

/// The least width with room for the files, the text and the form. With less the files are behind a
/// button.
const MIN_WIDTH_WITH_FILES: f32 = MIN_SIDE + LEAST_TEXT + DETAILS_WIDTH;

/// What the problems leave of the height for the text above them, and what they can have in a low
/// window all the same: their heading and two rows, but in the lowest not what the text needs.
const MIN_ABOVE: f32 = 300.0;
const LEAST_PROBLEMS: f32 = ui::problems::HEIGHT_OF_TWO;
const LEAST_ABOVE: f32 = 114.0;

/// Where the keyboard was, to go back to (`App::keep_focus`).
#[derive(Default)]
pub(super) struct KeptFocus {
    /// The widget it was last at, not counting those of an open menu.
    last: Option<egui::Id>,
    /// The tab it is in.
    tab: Option<Tab>,
    /// Escape was pressed or a menu was open since.
    by_key: bool,
    /// Nothing had the focus in the last frame.
    is_lost: bool,
    /// It was given to the rows, and nothing has it since.
    is_sent: bool,
    /// A click took it away, and nothing has had it since.
    by_click: bool,
}

/// A press of a button. What the window shows is not read or built anew until it is known what
/// comes of it: egui gives the click or the drag to the widget at the place that was pressed, and
/// another row could be there by then.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Press {
    #[default]
    No,
    /// It may become a click; since when.
    New(f64),
    /// It is none any more: if it is a drag, that begins in this frame.
    Known,
}

impl Press {
    /// Call once at the start of a frame.
    fn follow(&mut self, ctx: &egui::Context) {
        let most = ctx.options(|o| o.input_options.max_click_duration);
        let (pressed, can_click, now) = ctx.input(|i| {
            let p = &i.pointer;
            (p.any_pressed(), p.could_any_button_be_click(), i.time)
        });
        *self = match *self {
            _ if pressed => Press::New(now),
            Press::New(at) if can_click && now - at <= most => *self,
            Press::New(_) => {
                if can_click {
                    // To egui it still is one, as another button was let go of since. It would be
                    // for another row once there is one, so it is for none.
                    ctx.input_mut(|i| i.pointer = egui::PointerState::default());
                }
                Press::Known
            }
            _ => Press::No,
        };
        if self.is_on() {
            ctx.request_repaint();
        }
    }

    pub(super) fn is_on(self) -> bool {
        self != Press::No
    }
}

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
        self.warm_fonts(ctx);
        if !self.press.is_on() {
            self.build_preview();
        }
    }

    /// Has the fonts of the machine listed in the background, once.
    pub(crate) fn warm_fonts(&self, ctx: &egui::Context) {
        if self.real_system {
            let wake = ctx.clone();
            FontIndex::warm_in_background(move || wake.request_repaint());
        }
    }

    /// [`Self::update_preview`] in the middle of a frame.
    pub(crate) fn build_preview(&mut self) {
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
        ui::style::fit_tooltips(&ctx);
        // `ui` was made before that, with the style of the last frame.
        ui.set_style(ctx.global_style());
        let dialog = self.modal_open();
        if !dialog && !self.restore_focus {
            self.focus_before_dialog = ctx.memory(|m| m.focused());
        }
        self.press.follow(&ctx);
        self.focus_in_view.ask(&ctx);
        // A reload since the last frame (e.g. a conflict's "Reload") before any key acts.
        self.follow_reloads();
        // Before any TextEdit is drawn, so egui's own undo never sees these keys.
        self.handle_shortcuts(&ctx, now);
        self.sync_external(&ctx, now);
        self.follow_reloads();
        ui::over::close_stale(self);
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
        // Without a button to give the focus to, not later either.
        self.focus_tab = false;
        ui::status::show(self, ui);
        self.preview_rect = None;
        if self.ws.is_none() && self.over.is_none() {
            // The tabs would be empty, but for what "Check shell.log" found.
            if !self.shell_log.lines.is_empty() {
                self.show_problems(ui);
            }
            egui::CentralPanel::default()
                .frame(egui::Frame::new())
                .show(ui, |ui| ui::start::show(self, ui));
        } else {
            self.show_page_or_tab(ui, now);
        }
        ui::inspector::write_left_title(self);
        if !dialog && self.is_busy() {
            // The click that started it may have focused something.
            let focused = ctx.memory(|m| m.focused());
            self.focus_before_dialog = focused.or(self.focus_before_dialog);
        }
        // One modal at a time; a queued conflict waits for the others, and for a running Apply.
        if self.is_busy() {
            ui::busy::show(self, &ctx);
        } else if self.dialogs.unsaved.is_some() {
            ui::unsaved::show(self, &ctx);
        } else if !self.dialogs.recover.is_empty() {
            ui::recover::show(self, &ctx);
        } else if self.dialogs.switch_back.is_some() {
            ui::switch_back::show(self, &ctx);
        } else if self.dialogs.reload {
            ui::reload::show(self, &ctx);
        } else if self.dialogs.install_folder.is_some() {
            ui::install_folder::show(self, &ctx);
        } else if !self.is_applying() {
            ui::conflict::show(self, &ctx);
        }
        self.restore_focus |= dialog;
        if self.restore_focus && !self.modal_open() {
            self.give_focus_back(&ctx);
        }
        self.keep_focus(&ctx);
        self.focus_in_view.follow(&ctx);

        // What was typed in the same frame as Alt+F4 is asked about, too.
        self.handle_close_request(&ctx);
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
        let height = ui.available_height();
        let least = 20.0;
        let max = (height - MIN_ABOVE)
            .max(LEAST_PROBLEMS.min(height - LEAST_ABOVE))
            .max(least);
        let panel = Sized {
            name: "problems",
            edge: Edge::Bottom,
            default: None,
            range: Rangef::new(least, max),
            frame: Some(egui::Frame::new()),
        };
        self.show_sized(ui, panel, ui::problems::show);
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

    /// The open tab, below what is wrong with a file it shows.
    fn show_tab(&mut self, ui: &mut egui::Ui, now: Instant) {
        self.columns.narrow = ui::over::is_narrow(ui.ctx());
        ui::problems::notice(self, ui);
        if self.tab != Tab::Text {
            self.follow_hidden_caret();
        }
        match self.tab {
            Tab::Menu => self.show_beside_details(ui, ui::columns::show),
            Tab::Preview => self.show_beside_details(ui, ui::preview::show),
            Tab::Rules => self.show_beside_details(ui, ui::rules::show),
            Tab::Theme | Tab::Settings | Tab::Files => {
                let body = match self.tab {
                    Tab::Files => ui::files_tab::show,
                    _ => ui::keys_tab::show,
                };
                egui::CentralPanel::default()
                    .frame(egui::Frame::new())
                    .show(ui, |ui| body(self, ui));
            }
            Tab::Text => self.show_text(ui, now),
        }
    }

    /// The columns, the lists or the menu in the preview (`body`), with the details beside it, or
    /// one of the two in a narrow window.
    fn show_beside_details(&mut self, ui: &mut egui::Ui, body: fn(&mut App, &mut egui::Ui)) {
        let ctx = ui.ctx().clone();
        let all = ui.available_rect_before_wrap();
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

    /// The files, the editor with the problems under it, and the form. What there is no room for,
    /// first the files, is behind a button and takes the place of the editor.
    fn show_text(&mut self, ui: &mut egui::Ui, now: Instant) {
        ui::text_tab::follow_file(self);
        self.text.in_lists = false;
        let width = ui.available_width();
        let narrow = self.columns.narrow;
        let has_files = width >= MIN_WIDTH_WITH_FILES;
        // What is there anyway is not asked for.
        let is_there = |beside: &mut Beside| match beside {
            Beside::Files => has_files,
            Beside::Form => !narrow,
        };
        self.text.beside.take_if(is_there);
        if has_files {
            let panel = Sized {
                name: "files",
                edge: Edge::Left,
                default: Some(FILES_WIDTH),
                range: Rangef::new(MIN_SIDE, width - LEAST_TEXT - DETAILS_WIDTH),
                frame: Some(egui::Frame::new()),
            };
            self.show_sized(ui, panel, ui::text_tab::files);
        }
        if !narrow {
            self.show_details(ui);
        }
        if ui::text_tab::show_beside(self, ui) {
            return;
        }
        self.show_problems(ui);
        egui::CentralPanel::default().show(ui, |ui| {
            let beside: &[Beside] = match () {
                () if has_files => &[],
                () if narrow => &[Beside::Files, Beside::Form],
                () => &[Beside::Files],
            };
            ui::tabs::show(self, ui, beside);
            ui::editor::show(self, ui, now);
        });
    }

    /// The form of the selected entry, on the right.
    fn show_details(&mut self, ui: &mut egui::Ui) {
        let width = ui.available_width();
        let mut max = width * MAX_DETAILS_SHARE;
        if self.tab == Tab::Text {
            max = max.min(width - LEAST_TEXT);
        }
        let panel = Sized {
            name: "details",
            edge: Edge::Right,
            default: Some(DETAILS_WIDTH),
            range: Rangef::new(MIN_SIDE.min(max), max),
            frame: Some(match self.tab {
                Tab::Text => ui::text_tab::form_frame(ui.style()),
                _ => ui::style::details_frame(ui.style()),
            }),
        };
        let body = match self.tab {
            Tab::Text => ui::text_tab::form,
            _ => ui::inspector::details,
        };
        self.show_sized(ui, panel, body);
    }

    /// At the end of the frame `to` gets the focus, when nothing else has it.
    pub(crate) fn return_focus(&mut self, to: Option<egui::Id>) {
        self.focus_before_dialog = to;
        self.restore_focus = true;
        self.focus_is_gone = true;
    }

    /// What had the focus before the dialog that is open, which then doesn't get it back: it goes to
    /// what opens now.
    pub(crate) fn take_focus_before_dialog(&mut self) -> Option<egui::Id> {
        self.focus_before_dialog.take()
    }

    /// Whether something is about to get the focus back that it had before.
    pub(crate) fn focus_is_coming_back(&self) -> bool {
        self.restore_focus
    }

    /// Whether a refresh or a build of the menu is still to come.
    fn is_out_of_date(&self) -> bool {
        let ws = self.ws.as_ref();
        ws.is_some_and(|ws| ws.refresh_pending() || self.preview.needs_rebuild(ws))
    }

    /// Who works by keyboard never has to look for the focus: Escape leaves it where it was, or was
    /// before a menu opened, and when what had it is gone (a key opened another tab, say), the
    /// button of the open tab gets it, on Start what is chosen there. In the same tab it stays at the
    /// rows: one can go with what a key did. A click takes it away for good.
    fn keep_focus(&mut self, ctx: &egui::Context) {
        let clicked = ctx.input(|i| i.pointer.any_down() || i.pointer.any_released());
        if clicked || self.modal_open() || self.restore_focus {
            self.kept_focus = KeptFocus {
                by_click: clicked || self.kept_focus.by_click,
                ..KeptFocus::default()
            };
            self.focus_tab = false;
            return;
        }
        // What comes with a build can ask for the focus.
        let to_come = self.is_out_of_date();
        let kept = &mut self.kept_focus;
        if egui::Popup::is_any_open(ctx) {
            kept.by_key = true;
            return;
        }
        if !to_come && std::mem::take(&mut self.columns.to_row) {
            match self.tab {
                Tab::Files => ui::files_tab::focus_entry(self),
                _ => _ = self.focus_rows(ctx),
            }
            return;
        }
        // Another widget can have its id by now.
        let is_there = |id| {
            ctx.viewport(|v| v.this_pass.widgets.get(id).copied())
                .is_some_and(|w| w.enabled && w.sense.is_focusable())
        };
        if let Some(id) = ctx.memory(|m| m.focused()) {
            if is_there(id) {
                *kept = KeptFocus {
                    last: Some(id),
                    tab: Some(self.tab),
                    ..KeptFocus::default()
                };
            } else {
                // It is about to lose it. Also what had it before a dialog, and went with that.
                if kept.last.is_none() && !kept.by_click {
                    (kept.last, kept.tab) = (Some(id), Some(self.tab));
                }
                ctx.request_repaint();
            }
            return;
        }
        let Some(id) = kept.last else { return };
        // Both leave a field of one line.
        kept.by_key |= ctx.input(|i| i.key_pressed(Key::Escape) || i.key_pressed(Key::Enter));
        // With Tab egui gives it to the next widget, which can take a frame.
        if to_come || ctx.input(|i| i.key_pressed(Key::Tab)) {
            kept.is_lost = false;
            return;
        }
        ctx.request_repaint();
        // What it was at can go with the same key, which the next frame shows.
        if !std::mem::replace(&mut kept.is_lost, true) {
            return;
        }
        let (by_key, tab, is_sent) = (kept.by_key, kept.tab, kept.is_sent);
        *kept = KeptFocus::default();
        if !is_there(id) {
            if self.ws.is_none() || self.shows_start() {
                self.start.ask_for_focus();
            } else if !is_sent && tab == Some(self.tab) && self.focus_rows(ctx) {
                self.kept_focus = KeptFocus {
                    last: Some(id),
                    tab,
                    is_sent: true,
                    ..KeptFocus::default()
                };
            } else {
                self.focus_tab = true;
            }
        } else if by_key {
            ctx.memory_mut(|m| m.request_focus(id));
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
