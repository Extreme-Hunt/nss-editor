//! "Add property": a page (see `ui::over`) with what a form does not show, by group or by a
//! search, and the value the chosen one is to get. The form's own code plans what is written, on a
//! copy of the text (see [`trial`]), so the page shows it before "Add" writes it.

use std::path::Path;

use eframe::egui::{self, Id, Key, Modifiers, RichText};
use nss_model::Root;
use nss_model::aliases::aliases_of;
use nss_model::edit::{EditError, TextEdit};
use nss_model::form::{
    ChoiceStyle, FieldSpec, FieldState, Literal, Widget, preferred_choice_style,
};
use nss_model::keys::KeyField;

use super::fields::{self, Mode, default_literal, expr_field, first_way, value_id};
use super::icon::IconFor;
use super::rows::{Part, Row};
use super::widgets::{self, Numbers};
use super::{FieldKey, FormCx, InMenu, collapse, keys, live_root, section_name, unapplied_text};
use crate::app::App;
use crate::document::EditKind;
use crate::ui::image_picker::IconPage;
use crate::ui::over::{self, Item, Listed, Next, Over};
use crate::ui::style::palette;

/// The widest the value's column fills.
const MAX_VALUE: f32 = 480.0;
const NO_VALUE: &str = "There is no value yet.";

/// A property or key that can be added.
struct Choice {
    /// Its canonical name.
    name: &'static str,
    label: &'static str,
    group: &'static str,
    about: &'static str,
    /// Other spellings it is found by.
    aliases: Vec<&'static str>,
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

/// The button; whether it was pressed, and its id. `offers`: whether the property of that name can
/// be added; `any`: whether one can.
pub(super) fn button(
    app: &mut App,
    ui: &mut egui::Ui,
    any: bool,
    offers: impl Fn(&str) -> bool,
) -> Option<Id> {
    let button = super::opener(ui, "add property", any, "Add property")
        .on_disabled_hover_text("Everything is set");
    // A cleared field's row is gone: the focus comes here.
    if app.here.inspector.take_gone(ui, offers) {
        button.request_focus();
        button.scroll_to_me(None);
    }
    button.clicked().then_some(button.id)
}

/// What the page adds to, with what can be added there.
pub(super) enum AddTo {
    Entry(FormCx, Vec<&'static FieldSpec>),
    Section(&'static str, Vec<(&'static KeyField, keys::Row)>),
}

/// The columns, in a narrow window one at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Groups,
    Properties,
    Value,
}

pub(crate) struct AddPage {
    to: AddTo,
    /// What it is called.
    name: String,
    choices: Vec<Choice>,
    /// Each with how many can be added.
    groups: Vec<(&'static str, usize)>,
    group: usize,
    query: String,
    /// The search field had the focus when last drawn. Esc takes it before it can be asked for.
    in_search: bool,
    chosen: Option<usize>,
    value: Value,
    /// The control of the value that had the focus when last drawn.
    editing: Option<Id>,
    /// The file was formatted: the key the value had before. It is tried again, on the new text.
    moved: Option<FieldKey>,
    step: Step,
    focus: Option<Focus>,
}

/// What gets the focus once it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Search,
    Groups,
    Properties,
    Value,
}

/// What the buttons, or Enter in the value, ask for.
enum End {
    Add,
    Cancel,
    /// An image, from the icon picker.
    Pick,
}

/// The value of the chosen property, which is not in the file.
struct Value {
    mode: Mode,
    new: FieldState,
    /// The text with it, or why it can't be written.
    tried: Result<Trial, EditError>,
}

/// What the text says once the value is in it.
pub(super) struct Trial {
    /// What is written, or the statement it is written into.
    pub written: String,
    /// The value, and how its row would show it.
    pub raw: String,
    pub state: FieldState,
}

impl Value {
    fn none() -> Value {
        Value {
            mode: Mode::Unset,
            new: FieldState::Unset,
            tried: Err(no_value()),
        }
    }
}

pub(super) fn no_value() -> EditError {
    EditError::InvalidValue("there is no value".into())
}

impl AddPage {
    pub(super) fn new(to: AddTo, name: String) -> AddPage {
        let choices: Vec<Choice> = match &to {
            AddTo::Entry(_, unset) => unset
                .iter()
                .map(|spec| Choice {
                    name: spec.name,
                    label: spec.label,
                    group: section_name(spec.section),
                    about: spec.about(),
                    aliases: aliases_of(spec.name).collect(),
                })
                .collect(),
            AddTo::Section(section, unset) => unset
                .iter()
                .map(|(field, _)| Choice {
                    name: field.key,
                    label: field.label,
                    group: field.group,
                    about: field.about(section),
                    aliases: vec![field.write_as],
                })
                .collect(),
        };
        let mut groups: Vec<(&str, usize)> = Vec::new();
        for choice in &choices {
            match groups.iter_mut().find(|(g, _)| *g == choice.group) {
                Some((_, count)) => *count += 1,
                None => groups.push((choice.group, 1)),
            }
        }
        AddPage {
            to,
            name,
            choices,
            groups,
            group: 0,
            query: String::new(),
            in_search: false,
            chosen: None,
            value: Value::none(),
            editing: None,
            moved: None,
            step: Step::Groups,
            focus: Some(Focus::Search),
        }
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn file(&self) -> &Path {
        match &self.to {
            AddTo::Entry(cx, _) => &cx.file,
            // New keys all go to one file.
            AddTo::Section(_, unset) => unset.first().map_or(Path::new(""), |(_, row)| &row.file),
        }
    }

    /// See `Over::follow`.
    pub(crate) fn follow(&mut self, root: &Root, edits: &[TextEdit]) -> bool {
        let before = self.chosen.map(|i| self.key(i));
        let found = match &mut self.to {
            AddTo::Entry(cx, _) => cx.follow(root, edits),
            AddTo::Section(section, unset) => {
                let rows: Option<Vec<_>> = unset
                    .iter()
                    .map(|(field, row)| Some((*field, row.moved(section, field, root, edits)?)))
                    .collect();
                rows.map(|rows| *unset = rows).is_some()
            }
        };
        if found && self.moved.is_none() {
            self.moved = before;
        }
        found
    }

    /// After [`Self::follow`]: the value is tried on the new text, and its control, which goes by
    /// where the entry is, keeps the focus.
    fn catch_up(&mut self, app: &mut App, ui: &egui::Ui) {
        let Some((old, i)) = self.moved.take().zip(self.chosen) else {
            return;
        };
        self.value.tried = self.trial(app, i, &self.value.new);
        app.here.inspector.refocus = None;
        let (from, to) = (value_id(&old), value_id(&self.key(i)));
        let focused = ui.memory(|m| m.focused());
        if from == to || focused.is_none() || focused != self.editing {
            return;
        }
        if focused == Some(from) {
            super::move_focus(ui.ctx(), from, to);
        } else {
            self.focus = Some(Focus::Value);
        }
    }

    /// The entry it adds to.
    pub(super) fn in_menu(&self, app: &mut App) -> InMenu {
        match &self.to {
            AddTo::Entry(cx, _) => cx.in_menu(app),
            AddTo::Section(..) => InMenu::No,
        }
    }

    /// Esc in the search field: it empties the field first.
    pub(crate) fn empty_search(&mut self) -> bool {
        let empties = self.in_search && !self.query.is_empty();
        if empties {
            self.query.clear();
            self.focus = Some(Focus::Search);
        }
        empties
    }

    pub(crate) fn back(mut self: Box<Self>, app: &mut App, narrow: bool) -> Next {
        let before = match self.step {
            _ if !narrow => None,
            Step::Groups => None,
            // What the search finds is in the first column.
            Step::Value if !self.searching() => Some(Step::Properties),
            _ => Some(Step::Groups),
        };
        let Some(step) = before else {
            self.forget(app);
            return Next::Leave;
        };
        self.go_to(step);
        Next::Open(Over::AddProperty(self))
    }

    /// Drops what was typed as its value: it was in the form's own state.
    pub(crate) fn forget(&self, app: &mut App) {
        if let Some(i) = self.chosen {
            app.here.inspector.drop_draft(&self.key(i));
        }
        app.here.inspector.focus_next = None;
    }

    fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn go_to(&mut self, step: Step) {
        self.step = step;
        self.focus = Some(match step {
            Step::Groups if self.searching() => Focus::Properties,
            Step::Groups => Focus::Groups,
            Step::Properties => Focus::Properties,
            Step::Value => Focus::Value,
        });
    }

    fn take_focus(&mut self, what: Focus) -> bool {
        self.focus.take_if(|f| *f == what).is_some()
    }

    /// The choices in the second column: those of the group, or what the search finds, the best
    /// first.
    fn listed(&self) -> Vec<usize> {
        let of = |f: &dyn Fn(&Choice) -> bool| -> Vec<usize> {
            let all = self.choices.iter().enumerate();
            all.filter(|(_, c)| f(c)).map(|(i, _)| i).collect()
        };
        if self.searching() {
            let mut found = of(&|c| c.matches(&self.query));
            found.sort_by_key(|i| self.choices[*i].rank(&self.query));
            return found;
        }
        let group = self.groups.get(self.group).map(|(g, _)| *g);
        of(&|c| Some(c.group) == group)
    }

    fn key(&self, i: usize) -> FieldKey {
        match &self.to {
            AddTo::Entry(cx, unset) => cx.key(unset[i].name),
            AddTo::Section(_, unset) => {
                let (field, row) = &unset[i];
                row.key(field)
            }
        }
    }

    /// The widget of choice `i`, and the bare word it can be written as.
    fn field(&self, i: usize) -> (Widget, Option<(Mode, &'static str)>, Numbers) {
        match &self.to {
            AddTo::Entry(_, unset) => {
                let spec = unset[i];
                let word = spec.bare.then_some((Mode::Flag, spec.name));
                (spec.widget, word, Numbers::OnRelease)
            }
            AddTo::Section(_, unset) => {
                let (field, _) = &unset[i];
                let word = field.default_word.then_some((Mode::Default, "default"));
                (field.widget, word, Numbers::Live)
            }
        }
    }

    fn choose(&mut self, app: &mut App, i: usize) {
        self.forget(app);
        self.chosen = Some(i);
        let mode = first_way(self.field(i).0).to;
        self.start(app, i, mode);
    }

    /// The value starts again as `mode` has it, or goes on in it where that can be.
    fn start(&mut self, app: &mut App, i: usize, mode: Mode) {
        let (widget, _, _) = self.field(i);
        let name = self.choices[i].name;
        let new = match (mode, &self.value.tried) {
            (Mode::Expr, Ok(t)) => FieldState::Expr(t.raw.clone()),
            (Mode::Expr, Err(_)) => FieldState::Expr(String::new()),
            (Mode::Flag, _) => FieldState::Bare,
            (Mode::Default, _) => FieldState::Literal(Literal::Default("default".into())),
            (_, Ok(t)) if self.value.mode == Mode::Expr && t.state != FieldState::Unset => {
                t.state.clone()
            }
            _ => {
                let style = || match (&self.to, live_root(app, self.file())) {
                    (AddTo::Entry(..), Some(root)) => preferred_choice_style(&root, name),
                    _ => ChoiceStyle::Ident,
                };
                default_literal(widget, style).map_or(FieldState::Unset, FieldState::Literal)
            }
        };
        app.here.inspector.drop_draft(&self.key(i));
        self.value.mode = mode;
        self.set(app, i, new);
    }

    /// The text with choice `i` as `new`.
    fn trial(&self, app: &mut App, i: usize, new: &FieldState) -> Result<Trial, EditError> {
        if matches!(new, FieldState::Literal(Literal::Text(t)) if t.is_empty()) {
            return Err(no_value());
        }
        match &self.to {
            AddTo::Entry(cx, unset) => fields::trial(app, cx, unset[i], new),
            AddTo::Section(section, unset) => {
                let (field, row) = &unset[i];
                keys::trial(app, section, field, row, new)
            }
        }
    }

    /// The value is `new` now.
    fn set(&mut self, app: &mut App, i: usize, new: FieldState) {
        let tried = self.trial(app, i, &new);
        let key = self.key(i);
        if let Some(draft) = app.here.inspector.drafts.get_mut(&key) {
            draft.unapplied = tried.as_ref().err().map(ToString::to_string);
        }
        self.value.new = new;
        self.value.tried = tried;
    }

    /// The icon picker's answer: `raw` is the image's text.
    pub(super) fn set_image(&mut self, app: &mut App, raw: String) {
        let Some(i) = self.chosen else { return };
        app.here.inspector.drop_draft(&self.key(i));
        self.set(app, i, FieldState::Expr(raw));
        self.value.mode = Mode::Expr;
        // As its row would show it.
        if let Ok(t) = &self.value.tried
            && matches!(t.state, FieldState::Literal(_))
        {
            self.value.mode = Mode::Value;
            self.value.new = t.state.clone();
        }
        self.focus_value();
    }

    pub(super) fn focus_value(&mut self) {
        self.focus = Some(Focus::Value);
    }

    /// The text `image` would have on choice `i` with the image `raw`.
    pub(super) fn try_image(&self, app: &mut App, raw: String) -> Result<Trial, EditError> {
        let i = self.chosen.ok_or_else(no_value)?;
        self.trial(app, i, &FieldState::Expr(raw))
    }

    /// The value's text as it is now; empty while it has none.
    pub(super) fn raw(&self) -> &str {
        self.value.tried.as_ref().map_or("", |t| &t.raw)
    }

    /// Writes the value, through the same code as a change on its row. The new row then has the
    /// focus.
    fn add(&self, app: &mut App, ui: &egui::Ui, i: usize) {
        self.forget(app);
        let (key, new) = (self.key(i), self.value.new.clone());
        let new = move |_: &Root| Some(new);
        match &self.to {
            AddTo::Entry(cx, unset) => {
                fields::commit(app, ui, cx, unset[i], EditKind::Other, new);
            }
            AddTo::Section(section, unset) => {
                let (field, row) = &unset[i];
                keys::commit(app, ui, section, field, row, EditKind::Other, new);
            }
        }
        if self.value.mode == Mode::Expr {
            // What is typed as ƒx stays ƒx, even when it reads back as a literal.
            app.here.inspector.expr_mode.insert(key.clone());
        }
        app.here.inspector.focus_next = Some((key, Part::Editor));
    }

    pub(crate) fn show(mut self: Box<Self>, app: &mut App, ui: &mut egui::Ui) -> Next {
        self.catch_up(app, ui);
        let width = ui.available_width();
        let widths = [
            (width * 0.2165).clamp(236.0, 280.0),
            (width * 0.266).clamp(270.0, 341.0),
        ];
        let narrow = over::is_narrow(ui.ctx());
        if !narrow && self.step == Step::Properties {
            self.step = Step::Groups;
        }
        let mut end = None;
        let step = self.step as usize;
        over::columns(ui, widths, step, |ui, column| match column {
            0 => self.groups_column(app, ui, narrow),
            1 => self.properties_column(app, ui),
            _ => end = self.value_column(app, ui),
        });
        match end {
            None => Next::Stay(Over::AddProperty(self)),
            Some(End::Add) => Next::Done,
            Some(End::Cancel) => {
                self.forget(app);
                Next::Leave
            }
            Some(End::Pick) => {
                let page = IconPage::new(app, IconFor::adding(self));
                Next::Open(Over::Icon(Box::new(page)))
            }
        }
    }

    /// The search field, and the groups; in a narrow window what the search finds is there too.
    fn groups_column(&mut self, app: &mut App, ui: &mut egui::Ui, narrow: bool) {
        // Taken before the field, which would leave the focus with Enter.
        let on = self.in_search
            && [Key::Enter, Key::ArrowDown]
                .into_iter()
                .any(|key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key)));
        ui.add_space(12.0);
        self.search_field(ui);
        ui.add_space(10.0);
        if on {
            self.focus = Some(match self.searching() {
                true => Focus::Properties,
                false => Focus::Groups,
            });
        }
        if narrow && self.searching() {
            self.properties(app, ui);
            return;
        }
        let items: Vec<Item> = self
            .groups
            .iter()
            .map(|(group, count)| Item {
                title: group,
                name: (*group).to_string(),
                description: match count {
                    1 => "1 property".into(),
                    n => format!("{n} properties"),
                },
                aside: Some(count.to_string()),
                ..Item::default()
            })
            .collect();
        let focus = self.take_focus(Focus::Groups);
        let chosen = (!self.searching()).then_some(self.group);
        let did = over::list(ui, "Groups", &items, chosen, focus);
        if let Some(group) = did.chosen {
            self.group = group;
            self.query.clear();
        }
        if did.enter || (did.click && narrow) {
            self.go_to(Step::Properties);
        }
    }

    fn search_field(&mut self, ui: &mut egui::Ui) {
        let place = ui.available_rect_before_wrap();
        let place = place.shrink2(egui::vec2(over::INSET, 0.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
            over::field_label(ui, "Find");
            let field = egui::TextEdit::singleline(&mut self.query)
                .id(Id::unique("add_property_search"))
                .hint_text("Name, or what it does")
                .desired_width(f32::INFINITY);
            let field = ui.add(field);
            // Its hint would pass for its name.
            ui.ctx()
                .accesskit_node_builder(field.id, |n| n.set_label("Search properties"));
            if self.take_focus(Focus::Search) {
                field.request_focus();
            }
            self.in_search = field.has_focus();
        });
    }

    fn properties_column(&mut self, app: &mut App, ui: &mut egui::Ui) {
        let group = self.groups.get(self.group).map_or("", |(g, _)| *g);
        let searching = self.searching();
        over::column_heading(ui, if searching { "Found" } else { group });
        self.properties(app, ui);
    }

    fn properties(&mut self, app: &mut App, ui: &mut egui::Ui) {
        let listed = self.listed();
        let searching = self.searching();
        let items: Vec<Item> = listed
            .iter()
            .map(|i| &self.choices[*i])
            .map(|c| Item {
                title: c.label,
                name: format!("{}, {}", c.label, c.group),
                description: c.about.to_string(),
                about: Some(c.about),
                aside: searching.then(|| c.group.to_string()),
                ..Item::default()
            })
            .collect();
        let focus = self.take_focus(Focus::Properties);
        let chosen = listed.iter().position(|i| Some(*i) == self.chosen);
        let did: Listed = over::list(ui, "Properties to add", &items, chosen, focus);
        if items.is_empty() {
            let place = ui.min_rect().shrink(over::INSET + 10.0);
            ui.new_child(egui::UiBuilder::new().max_rect(place))
                .weak("Nothing found.");
        }
        if let Some(row) = did.chosen.or(did.entered) {
            self.choose(app, listed[row]);
        }
        if did.enter || (did.click && over::is_narrow(ui.ctx())) {
            self.go_to(Step::Value);
        }
    }

    fn value_column(&mut self, app: &mut App, ui: &mut egui::Ui) -> Option<End> {
        let place = ui.max_rect().shrink2(egui::vec2(20.0, 16.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(place));
        let Some(i) = self.chosen else {
            let text = "Choose a property to see what it does and to set its value.";
            ui.label(RichText::new(text).color(palette(ui.visuals()).muted));
            return None;
        };
        let (enter, pick, why) = over::above_buttons(&mut ui, "add_property_value", |ui| {
            // The scroll bar has room of its own.
            ui.set_max_width((ui.available_width() - 8.0).min(MAX_VALUE));
            self.value(app, ui, i)
        });
        let (add, cancel) = over::end_buttons(&mut ui, "Add", why.as_deref());
        if add || (enter && why.is_none()) {
            self.add(app, &ui, i);
            return Some(End::Add);
        }
        match () {
            () if cancel => Some(End::Cancel),
            () if pick => Some(End::Pick),
            () => None,
        }
    }

    /// The name of choice `i`, what it does and its value: whether Enter was pressed in it, an
    /// image is to be picked for it, and why it can't be added.
    fn value(
        &mut self,
        app: &mut App,
        ui: &mut egui::Ui,
        i: usize,
    ) -> (bool, bool, Option<String>) {
        ui.heading(self.choices[i].label);
        ui.add_space(8.0);
        let about = self.choices[i].about.trim_end_matches('.');
        ui.label(format!("{about}."));
        ui.add_space(12.0);
        if self.take_focus(Focus::Value) {
            over::surrender_focus(ui.ctx());
            app.here.inspector.focus_next = Some((self.key(i), Part::Editor));
        }
        // Not when a list takes it. The value is drawn first: it may just have been typed.
        let busy = egui::Popup::is_any_open(ui.ctx()) || app.complete.is_open(ui.ctx());
        let in_value = self
            .editing
            .is_some_and(|id| ui.memory(|m| m.has_focus(id)));
        let enter =
            in_value && !busy && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let pick = self.editor(app, ui, i);
        ui.add_space(12.0);

        let key = self.key(i);
        let refused = match &self.to {
            AddTo::Entry(cx, _) => fields::refusal(app, cx),
            AddTo::Section(section, unset) => {
                let (field, row) = &unset[i];
                keys::refusal(app, section, row, field)
            }
        };
        let wrong = unapplied_text(app, &key);
        let why = match (&self.value.tried, refused, wrong) {
            (_, Some(why), _) => Some(why),
            (Err(e), None, _) if *e == no_value() => Some(NO_VALUE.into()),
            (Err(e), None, None) => Some(format!("Not valid yet: {e}")),
            (_, None, Some(why)) => Some(format!("Not valid yet: {why}")),
            (Ok(_), None, None) => None,
        };
        match (&why, &self.value.tried) {
            (None, Ok(t)) => over::source_text(ui, &t.written),
            (Some(why), _) => {
                let look = palette(ui.visuals());
                let color = if why == NO_VALUE {
                    look.muted
                } else {
                    look.danger
                };
                ui.label(RichText::new(why).color(color));
            }
            (None, Err(_)) => {}
        }
        (enter, pick, why)
    }

    /// The value as its row has it; whether an image is to be picked for it.
    fn editor(&mut self, app: &mut App, ui: &mut egui::Ui, i: usize) -> bool {
        let key = self.key(i);
        let (widget, word, numbers) = self.field(i);
        let mode = self.value.mode;
        let state = match &self.value.tried {
            Ok(t) => t.state.clone(),
            Err(_) => self.value.new.clone(),
        };
        let row = Row {
            key: &key,
            label: "Value",
            stacked: true,
            always: false,
            unwritten: true,
            alias: None,
            word,
            widget,
            numbers,
            mode,
            state: &state,
        };
        let (mut new, mut to, mut pick) = (None, None, false);
        app.here.inspector.editing = None;
        let switched = row.show(app, ui, None, |app, ui| {
            match mode {
                Mode::Flag | Mode::Default => to = row.word_menu(app, ui),
                Mode::Expr => new = self.expression(app, ui, &key, widget),
                _ => {
                    let value = &self.value.new;
                    let change =
                        widgets::value_widget(app, ui, key.name, widget, &key, value, numbers);
                    let root = live_root(app, &key.file);
                    new = change.zip(root).and_then(|(c, root)| (c.new)(&root));
                }
            }
            if widget == Widget::Image {
                pick = widgets::pick_button(ui, key.name).is_some();
            }
        });
        let one_of_many = matches!(
            widget,
            Widget::Color | Widget::ColorList(_) | Widget::TypeList | Widget::Gradient
        );
        self.editing = app.here.inspector.editing.filter(|_| !one_of_many);
        if let Some(new) = new {
            self.set(app, i, new);
        }
        if let Some(to) = switched.or(to) {
            self.start(app, i, to.to);
            if to.focus.is_some() {
                self.focus = Some(Focus::Value);
            }
        }
        pick
    }

    fn expression(
        &self,
        app: &mut App,
        ui: &mut egui::Ui,
        key: &FieldKey,
        widget: Widget,
    ) -> Option<FieldState> {
        let FieldState::Expr(text) = &self.value.new else {
            return None;
        };
        if text.contains('\n') {
            // Only a picture that was picked has several lines.
            ui.add(egui::Label::new(RichText::new(collapse(text)).monospace()).truncate());
            return None;
        }
        expr_field(app, ui, key, widget, text.clone(), None, key.name.into())
    }
}
