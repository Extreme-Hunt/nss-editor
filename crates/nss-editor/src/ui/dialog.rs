//! What the install dialogs share, so they fit any window: a width capped to it, a body that
//! scrolls, and a button row that stays in view. Each is called inside an `egui::Modal`.

use eframe::egui;

/// The room kept between a dialog and the window's edges, its own frame included.
const MARGIN: f32 = 32.0;
/// The footer's height in a dialog's first frame, before it was measured.
const FOOTER_GUESS: f32 = 40.0;

/// Limits the dialog to `width`, and to the window when that is smaller.
pub(crate) fn fit(ui: &mut egui::Ui, width: f32) {
    let window = ui.ctx().content_rect().size() - egui::Vec2::splat(MARGIN);
    ui.set_max_width(width.min(window.x));
    // Else only the room below its last position counts, and it grows over several frames.
    ui.set_max_height(window.y);
}

/// The dialog's body: scrolls when the window is too low for it, the heading above it and the
/// [`footer`] below.
pub(crate) fn scroll(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    let id = sizes_id(ui);
    let footer = ui
        .data(|d| d.get_temp::<Sizes>(id))
        .map_or(FOOTER_GUESS, |s| s.footer);
    let above = ui.cursor().top() - ui.min_rect().top();
    let room = ui.ctx().content_rect().height() - MARGIN - above - footer;
    egui::ScrollArea::vertical()
        .id_salt("dialog_body")
        .max_height(room.max(40.0))
        .show(ui, body);
}

/// The dialog's buttons, under a line; they wrap when the window is narrow.
pub(crate) fn footer<R>(ui: &mut egui::Ui, buttons: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let top = ui.cursor().top();
    ui.separator();
    let inner = ui.horizontal_wrapped(buttons).inner;
    let sizes = Sizes {
        footer: ui.min_rect().bottom() - top + ui.spacing().item_spacing.y,
        dialog: ui.min_rect().size(),
    };
    let id = sizes_id(ui);
    if ui.data(|d| d.get_temp(id)) != Some(sizes) {
        // The next frame lays the body out for this footer, and centres a dialog of this size.
        ui.data_mut(|d| d.insert_temp(id, sizes));
        ui.ctx().request_repaint();
    }
    inner
}

/// What a dialog's last frame measured.
#[derive(Clone, Copy, PartialEq)]
struct Sizes {
    footer: f32,
    dialog: egui::Vec2,
}

fn sizes_id(ui: &egui::Ui) -> egui::Id {
    ui.layer_id().id.with("dialog_sizes")
}

/// Gives `button`, the choice that changes nothing, the keyboard focus when the dialog opens,
/// when it is another button than before (the dialog's next phase), and whenever nothing else
/// has the focus.
pub(crate) fn focus_safe(ui: &egui::Ui, button: &egui::Response) {
    let id = ui.layer_id().id.with("last_pass");
    let pass = ui.ctx().cumulative_pass_nr();
    let last: Option<(u64, egui::Id)> = ui.data(|d| d.get_temp(id));
    ui.data_mut(|d| d.insert_temp(id, (pass, button.id)));
    let new = last.is_none_or(|(last, before)| last + 1 < pass || before != button.id);
    if new || ui.memory(|m| m.focused().is_none()) {
        button.request_focus();
    }
}
