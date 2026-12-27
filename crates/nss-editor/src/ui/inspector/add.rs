//! "Add property": a searchable list of what a form does not show, each with what it does.

use eframe::egui::{
    self, Button, EventFilter, FontId, Id, Key, Modifiers, Popup, PopupCloseBehavior, TextEdit,
    TextFormat, TextStyle, text::LayoutJob,
};

use crate::app::App;
use crate::ui::focus_ring;

const WIDTH: f32 = 360.0;
const HEIGHT: f32 = 380.0;

/// A property or key that can be added.
pub(super) struct Choice {
    /// Its canonical name.
    pub name: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub about: &'static str,
    /// Other spellings it is found by.
    pub aliases: Vec<&'static str>,
}

/// The list, while open.
#[derive(Default)]
pub(super) struct AddList {
    query: String,
    open: bool,
    /// The row with the focus when last drawn.
    row: Option<usize>,
}

impl Choice {
    /// Whether every word of `query` is in the label, a spelling, the group or the explanation.
    fn matches(&self, query: &str) -> bool {
        let mut text = [self.label, self.name, self.group, self.about].join("\n");
        for alias in &self.aliases {
            text.push('\n');
            text.push_str(alias);
        }
        let text = text.to_lowercase();
        query
            .to_lowercase()
            .split_whitespace()
            .all(|w| text.contains(w))
    }

    /// How well its names fit `query`; the lowest is first.
    fn rank(&self, query: &str) -> u8 {
        let query = query.trim().to_lowercase();
        let names = || [self.label, self.name].into_iter().map(str::to_lowercase);
        if names().any(|n| n.starts_with(&query)) {
            0
        } else if names().any(|n| n.contains(&query)) || self.aliases.contains(&query.as_str()) {
            1
        } else {
            2
        }
    }
}

/// The choices `query` finds, the best first.
fn found<'a>(choices: &'a [Choice], query: &str) -> Vec<(usize, &'a Choice)> {
    let mut found: Vec<_> = choices
        .iter()
        .enumerate()
        .filter(|(_, c)| c.matches(query))
        .collect();
    if !query.trim().is_empty() {
        found.sort_by_key(|(_, c)| c.rank(query));
    }
    found
}

/// The button and its list; the index of the choice picked.
pub(super) fn show(app: &mut App, ui: &mut egui::Ui, choices: &[Choice]) -> Option<usize> {
    let button = ui
        .add_enabled(!choices.is_empty(), Button::new("+ Add property"))
        .on_disabled_hover_text("Everything is set");
    let ctx = ui.ctx().clone();
    ctx.accesskit_node_builder(button.id, |n| n.set_label("Add property"));
    // A cleared field's row is gone: the focus comes here.
    if app
        .here
        .inspector
        .take_gone(ui, |name| choices.iter().any(|c| c.name == name))
    {
        button.request_focus();
        button.scroll_to_me(None);
    }
    let mut list = std::mem::take(&mut app.here.inspector.add);
    let popup = Popup::from_toggle_button_response(&button)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let id = popup.get_id();
    let window = ctx.content_rect().size();
    let mut picked = None;
    popup.show(|ui| {
        let opening = !list.open;
        if opening {
            list = AddList::default();
        }
        ui.set_width(WIDTH.min(window.x - 40.0));
        picked = list.show(ui, choices, opening, HEIGHT.min(window.y * 0.6));
        if picked.is_some() {
            ui.close();
        }
    });
    let open = Popup::is_id_open(&ctx, id);
    if list.open && !open && picked.is_none() && ctx.memory(|m| m.focused().is_none()) {
        // Closed with Esc.
        button.request_focus();
    }
    list.open = open;
    app.here.inspector.add = list;
    picked
}

impl AddList {
    fn show(
        &mut self,
        ui: &mut egui::Ui,
        choices: &[Choice],
        opening: bool,
        height: f32,
    ) -> Option<usize> {
        let field = Id::unique("inspector_add_search");
        let key = |ui: &egui::Ui, key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        let in_field = ui.memory(|m| m.has_focus(field));
        let enter = in_field && key(ui, Key::Enter);
        let mut back = opening;
        let mut target = None;
        if in_field {
            target = key(ui, Key::ArrowDown).then_some(0);
        } else if let Some(row) = self.row {
            if key(ui, Key::ArrowDown) {
                target = Some(row + 1);
            } else if key(ui, Key::ArrowUp) {
                back = row == 0;
                target = row.checked_sub(1);
            }
        }
        let search = ui.add(
            TextEdit::singleline(&mut self.query)
                .id(field)
                .hint_text("Search by name or by what it does")
                .desired_width(f32::INFINITY),
        );
        ui.ctx()
            .accesskit_node_builder(field, |n| n.set_label("Search properties"));
        if back {
            search.request_focus();
        }
        let found = found(choices, &self.query);
        if found.is_empty() {
            ui.weak("Nothing found.");
        }
        if enter {
            return found.first().map(|(i, _)| *i);
        }
        let target = target.map(|t| t.min(found.len().saturating_sub(1)));
        let searching = !self.query.trim().is_empty();
        let mut picked = None;
        self.row = None;
        let builder = egui::UiBuilder::new().accessibility_label("Properties to add");
        ui.scope_builder(builder, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("inspector_add_list")
                .max_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let mut group = "";
                    for (n, (i, choice)) in found.iter().enumerate() {
                        if !searching && group != choice.group {
                            group = choice.group;
                            ui.add_space(4.0);
                            ui.weak(group);
                        }
                        let text = choice_job(ui, choice, searching);
                        let r = ui.add(
                            Button::selectable(false, text)
                                .wrap()
                                .min_size(egui::vec2(ui.available_width(), 0.0)),
                        );
                        ui.ctx().accesskit_node_builder(r.id, |n| {
                            n.set_label(format!("{}, {}", choice.label, choice.group));
                            n.set_description(choice.about);
                        });
                        if target == Some(n) {
                            r.request_focus();
                            r.scroll_to_me(None);
                        }
                        focus_ring(ui, &r);
                        if r.has_focus() {
                            self.row = Some(n);
                            // Up and Down are handled above.
                            let filter = EventFilter {
                                vertical_arrows: true,
                                ..Default::default()
                            };
                            ui.memory_mut(|m| m.set_focus_lock_filter(r.id, filter));
                        }
                        if r.clicked() {
                            picked = Some(*i);
                        }
                    }
                });
        });
        picked
    }
}

/// The label, with its group while the list is not grouped, and what it does below.
fn choice_job(ui: &egui::Ui, choice: &Choice, with_group: bool) -> LayoutJob {
    let body = TextStyle::Body.resolve(ui.style());
    let small = FontId::new(body.size * 0.88, body.family.clone());
    let weak = ui.visuals().weak_text_color();
    let mut job = LayoutJob::default();
    let label = TextFormat::simple(body, ui.visuals().text_color());
    job.append(choice.label, 0.0, label);
    if with_group {
        let format = TextFormat::simple(small.clone(), weak);
        job.append(choice.group, 8.0, format);
    }
    job.append("\n", 0.0, TextFormat::simple(small.clone(), weak));
    job.append(choice.about, 0.0, TextFormat::simple(small, weak));
    job
}
