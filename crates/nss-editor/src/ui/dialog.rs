//! The frame of every dialog: a card on a veil over the window, with a heading that is its name for
//! assistive technology, a body that scrolls ([`scroll`]) and a row of buttons that stays in sight
//! ([`footer`]). The width is capped to the window.
//!
//! No shortcut acts on what is behind it while `App::modal_open` says it is open, and the focus
//! returns to what had it (`App::give_focus_back`).

use eframe::egui::accesskit::{self, Role};
use eframe::egui::{self, Frame, Modal, UiBuilder, Vec2};

use crate::ui::direction::shown;
use crate::ui::style::palette;
use crate::ui::top_bar::flat;

/// The room kept between a dialog and the window's edges.
const MARGIN: f32 = 8.0;
/// Around what the card holds, its line included.
const PADDING: f32 = 21.0;
/// Between the body and the buttons.
const SPACE: f32 = 16.0;
/// The footer's height in a dialog's first frame, before it was measured.
const FOOTER_GUESS: f32 = 60.0;
/// How much of what is behind it the veil hides.
const VEIL: f32 = 0.8;

/// Shows the dialog `id` with `heading`, `width` points wide at most. The second value: Esc was
/// pressed or the veil clicked, which is to be the choice that changes nothing.
pub(crate) fn show<R>(
    ctx: &egui::Context,
    id: &str,
    heading: &str,
    width: f32,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> (R, bool) {
    let style = ctx.global_style();
    let look = palette(&style.visuals);
    let id = egui::Id::unique(id);
    let card = Frame::new()
        .fill(look.panel)
        .stroke(style.visuals.window_stroke)
        .corner_radius(style.visuals.window_corner_radius)
        .inner_margin(PADDING - style.visuals.window_stroke.width);
    let modal = Modal::new(id)
        // The dialog is what is in the card, not all of its layer.
        .area(Modal::default_area(id).role(Role::GenericContainer))
        .backdrop_color(look.behind_dialogs.gamma_multiply(VEIL))
        .frame(card);
    let content = |ui: &mut egui::Ui| {
        let room = ctx.content_rect().size() - Vec2::splat(2.0 * (MARGIN + PADDING));
        ui.set_max_width(width.min(room.x));
        // Else only the room below its last position counts, and it grows over several frames.
        ui.set_max_height(room.y);
        ui.spacing_mut().item_spacing = Vec2::splat(8.0);
        let name = ui
            .label(shown(ui, egui::RichText::new(heading).heading()))
            .id;
        ui.add_space(4.0);
        let inner = content(ui);
        let (id, r) = (ui.unique_id(), ui.min_rect());
        ctx.accesskit_node_builder(id, |n| {
            n.set_modal();
            n.push_labelled_by(name.accesskit_id());
            n.set_bounds(accesskit::Rect {
                x0: r.min.x.into(),
                y0: r.min.y.into(),
                x1: r.max.x.into(),
                y1: r.max.y.into(),
            });
        });
        inner
    };
    let dialog = UiBuilder::new().accessibility_role(Role::Dialog);
    let shown = modal.show(ctx, |ui| ui.scope_builder(dialog, content).inner);
    let dismissed = shown.should_close();
    (shown.inner, dismissed)
}

/// The dialog's body: scrolls when the window is too low for it, the heading above it and the
/// [`footer`] below.
pub(crate) fn scroll<R>(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let id = sizes_id(ui);
    let footer = ui
        .data(|d| d.get_temp::<Sizes>(id))
        .map_or(FOOTER_GUESS, |s| s.footer);
    let above = ui.cursor().top() - ui.min_rect().top();
    let window = ui.ctx().content_rect().height();
    let room = window - 2.0 * (MARGIN + PADDING) - above - footer;
    egui::ScrollArea::vertical()
        .id_salt("dialog_body")
        .max_height(room.max(40.0))
        .show(ui, body)
        .inner
}

/// The dialog's buttons; they wrap when the window is narrow.
pub(crate) fn footer<R>(ui: &mut egui::Ui, buttons: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let top = ui.cursor().top();
    ui.add_space(SPACE - ui.spacing().item_spacing.y);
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

/// A button for what can't be undone. It is never the one that has the focus at first.
pub(crate) fn danger(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let color = palette(ui.visuals()).danger;
    ui.add(flat(egui::RichText::new(text).color(color)))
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

/// Gives `button`, a choice that loses nothing, the keyboard focus when the dialog opens,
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
