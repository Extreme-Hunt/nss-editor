//! Finding a property or key by its names or by what it does: the field to type in, and what
//! matches. "Add property" and the Theme and Settings tabs share it.

use eframe::egui::{self, Id, Key, Modifiers};
use nss_model::aliases::aliases_of;
use nss_model::form::FieldSpec;
use nss_model::keys::KeyField;

use super::over;

/// A property or key, as it is found.
pub(crate) struct Choice {
    /// Its canonical name.
    pub name: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    pub about: &'static str,
    /// Other spellings it is found by.
    aliases: Vec<&'static str>,
}

impl Choice {
    /// `label` is what the entry's form calls it.
    pub fn property(spec: &'static FieldSpec, label: &'static str, group: &'static str) -> Choice {
        Choice {
            name: spec.name,
            label,
            group,
            about: spec.about(),
            aliases: aliases_of(spec.name).collect(),
        }
    }

    pub fn key(field: &'static KeyField, about: &'static str) -> Choice {
        Choice {
            name: field.key,
            label: field.label,
            group: field.group,
            about,
            aliases: vec![field.write_as],
        }
    }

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

/// What is searched for.
#[derive(Default)]
pub(crate) struct Search {
    query: String,
    /// The field had the focus when last drawn. Esc takes it before it can be asked for.
    in_field: bool,
}

impl Search {
    pub fn is_on(&self) -> bool {
        !self.query.trim().is_empty()
    }

    pub fn clear(&mut self) {
        self.query.clear();
    }

    /// Esc in the field: whether it emptied it.
    pub fn escape(&mut self) -> bool {
        let empties = self.in_field && !self.query.is_empty();
        if empties {
            self.query.clear();
        }
        empties
    }

    /// The numbers of the `choices` that match, the best first.
    pub fn found<'a>(&self, choices: impl Iterator<Item = &'a Choice>) -> Vec<usize> {
        let matches = choices.enumerate().filter(|(_, c)| c.matches(&self.query));
        let mut found: Vec<_> = matches.map(|(i, c)| (c.rank(&self.query), i)).collect();
        found.sort_unstable();
        found.into_iter().map(|(_, i)| i).collect()
    }

    /// The field, with the widget id `id`; `focus`: it gets the focus. Whether Enter or the down
    /// arrow goes on to what was found.
    pub fn show(&mut self, ui: &mut egui::Ui, id: &str, focus: bool) -> bool {
        // Taken before the field, which would leave the focus with Enter.
        let on = self.in_field
            && [Key::Enter, Key::ArrowDown]
                .into_iter()
                .any(|key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key)));
        ui.add_space(12.0);
        let place = ui.available_rect_before_wrap();
        let place = place.shrink2(egui::vec2(over::INSET, 0.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
            over::field_label(ui, "Find");
            let field = egui::TextEdit::singleline(&mut self.query)
                .id(Id::unique(id))
                .hint_text("Name, or what it does")
                .desired_width(f32::INFINITY);
            let field = ui.add(field);
            // Its hint would pass for its name.
            ui.ctx()
                .accesskit_node_builder(field.id, |n| n.set_label("Search properties"));
            if focus {
                field.request_focus();
            }
            self.in_field = field.has_focus();
        });
        ui.add_space(10.0);
        on
    }
}
