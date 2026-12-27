//! The resizable panels: each has the size the user last dragged it to, saved in `settings.json`.

use eframe::egui::accesskit::{Action, ActionRequest, TreeId};
use eframe::egui::{self, EventFilter, Id, Key, Rangef};

use super::App;
use crate::ui::focus_ring;
use crate::ui::over::take_key;

/// Sizes below this are not from a drag (a damaged `settings.json`).
const SMALLEST: f32 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Edge {
    Left,
    Right,
    Bottom,
}

/// A resizable panel. Sizes are in points.
pub(super) struct Sized {
    /// Its name in `settings.json`.
    pub(super) name: &'static str,
    pub(super) edge: Edge,
    /// `None`: as high as its content at first.
    pub(super) default: Option<f32>,
    pub(super) range: Rangef,
    pub(super) frame: Option<egui::Frame>,
}

impl App {
    /// Shows `panel` at its saved size and saves it again after a change, by a drag or by keys. A
    /// size the window has no room for is capped, not forgotten: it is back once there is room.
    pub(super) fn show_sized(
        &mut self,
        ui: &mut egui::Ui,
        panel: Sized,
        body: impl FnOnce(&mut App, &mut egui::Ui),
    ) {
        let saved = self.panel_sizes.get(panel.name).copied();
        let wanted = saved.filter(|s| *s >= SMALLEST).or(panel.default);
        // egui remembers a panel's size by its id. The capped one has its own, so it does not
        // stay behind when the window grows.
        let capped = wanted.is_some_and(|w| w > panel.range.max);
        let salt = |capped: bool| egui::Id::unique((panel.name, capped));
        let id = |capped: bool| ui.scope_id().with(salt(capped));
        let (handle, uncapped) = (id(capped).with("__resize"), id(false));
        let salt = salt(capped);
        let mut shown = match panel.edge {
            Edge::Left => egui::Panel::left(salt),
            Edge::Right => egui::Panel::right(salt),
            Edge::Bottom => egui::Panel::bottom(salt),
        }
        .resizable(true);
        if let Some(wanted) = wanted {
            shown = shown.default_size(panel.range.clamp(wanted));
        }
        if let Some(frame) = panel.frame {
            shown = shown.frame(frame);
        }
        let by_key = drag_by_key(ui, handle, panel.edge);
        let rect = shown
            .size_range(panel.range)
            .show(ui, |ui| body(self, ui))
            .response
            .rect;
        let line = ui.read_response(handle);
        if let Some(line) = &line {
            focus_ring(ui, line);
        }
        if by_key || line.is_some_and(|r| r.drag_stopped()) {
            let size = match panel.edge {
                Edge::Left | Edge::Right => rect.width(),
                Edge::Bottom => rect.height(),
            };
            if capped {
                // What it was before it was capped no longer counts.
                ui.data_mut(|d| d.remove::<egui::containers::panel::PanelState>(uncapped));
            }
            self.panel_sizes.insert(panel.name.into(), size);
            self.save_setting(|s| {
                s.panel_sizes.insert(panel.name.into(), size);
            });
        }
    }
}

/// The arrow keys move the edge of a panel while it has the focus. egui knows this only from
/// assistive technology, so the key becomes what that asks for. Whether one was pressed.
fn drag_by_key(ui: &egui::Ui, handle: Id, edge: Edge) -> bool {
    if !ui.memory(|m| m.has_focus(handle)) {
        return false;
    }
    let ours = EventFilter {
        horizontal_arrows: true,
        vertical_arrows: true,
        ..EventFilter::default()
    };
    let (grow, shrink) = match edge {
        Edge::Left => (Key::ArrowRight, Key::ArrowLeft),
        Edge::Right => (Key::ArrowLeft, Key::ArrowRight),
        Edge::Bottom => (Key::ArrowUp, Key::ArrowDown),
    };
    let Some(key) = take_key(ui, handle, ours, &[grow, shrink]) else {
        return false;
    };
    let action = match key == grow {
        true => Action::Increment,
        false => Action::Decrement,
    };
    let request = ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: handle.accesskit_id(),
        data: None,
    };
    ui.input_mut(|i| i.events.push(egui::Event::AccessKitActionRequest(request)));
    true
}
