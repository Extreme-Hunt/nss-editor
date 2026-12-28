//! What the keyboard gets to is brought into view, here for all of the window: egui gives the focus
//! to the next widget wherever that is, and no scroll area follows it.

use eframe::egui::accesskit::{Action, ActionRequest, TreeId};
use eframe::egui::{self, Event, Id};

/// As much of a widget in sight is enough: the ring of a large one, such as the text, needn't be.
const ENOUGH: f32 = 40.0;
/// So much of a larger one is, from its top: a list can have room for no more, and egui would show
/// the middle.
const TOP: f32 = 24.0;

#[derive(Default)]
pub(super) struct FocusInView {
    /// What had the focus when last looked at.
    seen: Option<Id>,
    /// What to scroll to in the next frame.
    wanted: Option<Id>,
}

impl FocusInView {
    /// Call before anything is drawn. egui scrolls to a widget when assistive technology asks for
    /// it, whatever area that is in, so that is what is asked.
    pub(super) fn ask(&mut self, ctx: &egui::Context) {
        let Some(id) = self.wanted.take() else { return };
        let request = ActionRequest {
            action: Action::ScrollIntoView,
            target_tree: TreeId::ROOT,
            target_node: id.accesskit_id(),
            data: None,
        };
        ctx.input_mut(|i| i.events.push(Event::AccessKitActionRequest(request)));
    }

    /// Call once everything is drawn. Nothing moves for what is pressed with the pointer, which is
    /// on it, or while the same widget keeps the focus.
    pub(super) fn follow(&mut self, ctx: &egui::Context) {
        let focused = ctx.memory(|m| m.focused());
        if focused == self.seen {
            return;
        }
        let place = focused.and_then(|id| ctx.viewport(|v| v.this_pass.widgets.get(id).copied()));
        if focused.is_some() && place.is_none() {
            // It is drawn in the next frame, or gone.
            return;
        }
        self.seen = focused;
        let Some(place) = place else { return };
        let (all, seen) = (place.rect, place.interact_rect);
        let has_top = all.height() > ENOUGH && seen.top() <= all.top();
        let height = if has_top { TOP } else { ENOUGH };
        let is_seen = seen.width() >= all.width().min(ENOUGH) - 1.0
            && seen.height() >= all.height().min(height) - 1.0;
        let is_pressed = ctx.input(|i| {
            let p = &i.pointer;
            let on_it = p.interact_pos().is_some_and(|at| place.rect.contains(at));
            on_it && (p.any_down() || p.any_released())
        });
        if !is_seen && !is_pressed {
            self.wanted = focused;
            ctx.request_repaint();
        }
    }
}
