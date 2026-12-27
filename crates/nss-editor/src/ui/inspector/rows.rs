//! The row a field or key is drawn as. Set, it is the label, what it evaluates to, the other
//! ways to write it, "ƒx" (value or expression) and "×" (clear). Unset, which only the fields
//! that always show are, it is one quiet line: the label and "Set". The editor follows on the
//! same line when it is small and fits, else below.
//!
//! The controls have ids of their own, so that they keep the focus while the row changes around
//! them, and tab in the order they are read.

use eframe::egui::{
    self, Align, Button, Color32, Label, Layout, Pos2, Rect, Response, RichText, TextStyle,
    TextWrapMode, UiBuilder, WidgetText, vec2,
};
use nss_model::form::{FieldState, Literal, Widget};
use nss_preview::FieldValue;

use super::fields::{Mode, Shown, shown_text, value_id};
use super::widgets::Numbers;
use super::{FieldKey, InspectorState};
use crate::app::App;
use crate::ui::style;

/// The widths of the controls at the right end; both pairs are equally wide.
const FX: f32 = 24.0;
const CLEAR: f32 = 22.0;
const SET: f32 = 28.0;
const MORE: f32 = 18.0;
const TAIL_GAP: f32 = 2.0;
/// The height of the line a label has for itself.
pub(super) const LABEL_LINE: f32 = 24.0;
const TAIL: f32 = FX + TAIL_GAP + CLEAR;

/// The part of a row that gets the focus once it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    /// Its editor.
    Editor,
    /// "Set", or "×" when it is still set.
    Head,
}

/// What a row shows.
pub(super) struct Row<'a> {
    pub key: &'a FieldKey,
    pub label: &'a str,
    /// The look of a menu entry's details: a small label, and the editor always below it.
    pub stacked: bool,
    /// Its empty editor shows while it is not set.
    pub always: bool,
    /// Its value is not in the file yet ("Add property"), so there is nothing to clear.
    pub unwritten: bool,
    /// The name it is written with, when that is another one.
    pub alias: Option<&'a str>,
    /// The bare word it can be written as: `Flag` or `Default`, and the word.
    pub word: Option<(Mode, &'a str)>,
    pub widget: Widget,
    pub numbers: Numbers,
    pub mode: Mode,
    pub state: &'a FieldState,
}

/// The mode a row's controls ask for, and where the focus goes then (`None`: it stays).
#[derive(Clone, Copy)]
pub(super) struct Switch {
    pub to: Mode,
    pub focus: Option<Part>,
}

impl Row<'_> {
    /// Whether `shown` says no more than the value's editor does. Text can hold expressions
    /// (`'@sel.name'`), and then it differs. A colour's code is only in `shown`.
    fn repeats(&self, shown: &Shown) -> bool {
        let (Mode::Value, FieldState::Literal(literal)) = (self.mode, self.state) else {
            return false;
        };
        let text = match shown {
            Shown::Value(FieldValue::Text(t)) => t,
            Shown::Pending => return !matches!(literal, Literal::Color(_)),
            _ => return false,
        };
        match literal {
            Literal::Text(s) => s == text,
            Literal::Choice(s, _) | Literal::Default(s) => s.eq_ignore_ascii_case(text),
            Literal::Number(n) => text.parse() == Ok(*n),
            Literal::Glyph(c) => text.chars().eq([*c]),
            _ => false,
        }
    }

    /// Draws the row; `editor` draws the value's editor (or a block, which has no controls).
    pub(super) fn show(
        &self,
        app: &mut App,
        ui: &mut egui::Ui,
        shown: Option<Shown>,
        editor: impl FnOnce(&mut App, &mut egui::Ui),
    ) -> Option<Switch> {
        let shown = shown.filter(|s| !self.repeats(s));
        let has_tail = self.mode != Mode::Block;
        let gap = ui.spacing().item_spacing.x;
        let full = ui.available_width();
        // A field that can be a bare word has a menu for it; as the word, its editor is that menu.
        let has_more = self.word.is_some() && matches!(self.mode, Mode::Value | Mode::Expr);
        let tail_width = TAIL + if has_more { MORE + TAIL_GAP } else { 0.0 };
        // Where the label, the value and a small editor go.
        let room = (full - if has_tail { tail_width + gap } else { 0.0 }).max(0.0);
        let label_width = text_width(ui, self.label);
        let alias_width = self.alias.map_or(0.0, |a| text_width(ui, a) + gap);
        // A colour button does not say its code, so that needs room as well.
        let code_width = match self.state {
            FieldState::Literal(Literal::Color(c)) => text_width(ui, &c.to_uppercase()) + gap,
            _ => 0.0,
        };
        let small = self
            .small_editor(ui)
            .filter(|_| !self.stacked)
            .filter(|w| label_width + alias_width + gap + w + code_width <= room);

        let label = RichText::new(self.label);
        let label = Label::new(match self.mode {
            _ if self.stacked => label.small().weak(),
            Mode::Unset => label.weak(),
            _ => label,
        })
        .wrap();
        let line = ui
            .spacing()
            .interact_size
            .y
            .max(ui.text_style_height(&TextStyle::Body));
        let height = WidgetText::from(self.label)
            .into_galley(ui, Some(TextWrapMode::Wrap), room, TextStyle::Body)
            .size()
            .y
            .max(if self.stacked { LABEL_LINE } else { line });
        let (_, rect) = ui.allocate_space(vec2(full, height));
        let slot = |from: f32, to: f32| {
            Rect::from_min_max(
                Pos2::new(rect.min.x + from, rect.min.y),
                Pos2::new(rect.min.x + to.max(from), rect.max.y),
            )
        };

        let names = ui
            .new_child(
                UiBuilder::new()
                    .id_salt("names")
                    .max_rect(slot(0.0, room))
                    .layout(Layout::left_to_right(Align::Center)),
            )
            .scope(|ui| {
                ui.add(label);
                if let Some(alias) = self.alias {
                    let alias = RichText::new(alias).weak();
                    let alias = if self.stacked { alias.small() } else { alias };
                    ui.add(Label::new(alias).truncate());
                }
            })
            .response
            .rect;
        let value_from = names.max.x - rect.min.x + gap;
        let value_to = small.map_or(room, |w| room - w - gap);
        if let Some(shown) = shown {
            let (text, hover) = shown_text(ui.visuals(), shown);
            let text = if self.stacked { text.small() } else { text };
            let width = WidgetText::from(text.clone())
                .into_galley(
                    ui,
                    Some(TextWrapMode::Extend),
                    f32::INFINITY,
                    TextStyle::Body,
                )
                .size()
                .x;
            // Beside a small editor, which says the same, it is left out rather than cut.
            if small.is_none() || width <= value_to - value_from {
                let r = ui
                    .new_child(
                        UiBuilder::new()
                            .id_salt("shown")
                            .max_rect(slot(value_from, value_to))
                            .layout(Layout::right_to_left(Align::Center)),
                    )
                    .add(Label::new(text).truncate());
                if let Some(hover) = hover {
                    r.on_hover_text(hover);
                }
            }
        }

        // The same id on either line: the editor keeps the focus when it moves to the other.
        let editor_ui = UiBuilder::new().scope_id(value_id(self.key).with("editor"));
        let mut editor = Some(editor);
        if let Some(width) = small
            && let Some(editor) = editor.take()
        {
            let mut ui = ui.new_child(
                editor_ui
                    .clone()
                    .max_rect(slot(room - width, room))
                    .layout(Layout::right_to_left(Align::Center)),
            );
            editor(app, &mut ui);
        }
        let tail = slot(full - tail_width, full);
        let switch = match self.mode {
            Mode::Unset => return self.unset_tail(app, ui, tail),
            Mode::Block => None,
            _ => self.set_tail(app, ui, tail, has_more),
        };
        if switch.is_none()
            && let Some(editor) = editor
        {
            let below = Rect::from_min_size(ui.cursor().min, vec2(full, line));
            ui.scope_builder(
                editor_ui
                    .max_rect(below)
                    .layout(Layout::left_to_right(Align::Center).with_main_wrap(true)),
                |ui| editor(app, ui),
            );
        }
        switch
    }

    /// "Set", and a menu with every way to write the field when there are several.
    fn unset_tail(&self, app: &mut App, ui: &mut egui::Ui, tail: Rect) -> Option<Switch> {
        let ways = self.ways();
        let (main, _) = ways.first()?;
        let (set, more) = tail.split_left_right_at_x(tail.min.x + SET);
        let r = self.control(ui, set, "set", quiet("Set"), None);
        name(&r, format!("Set {}", self.label));
        // An editor that was asked for and could not be opened leaves the focus here.
        if app.here.inspector.take_focus(ui, self.key, None) {
            r.request_focus();
            r.scroll_to_me(None);
        }
        let mut to = r.clicked().then_some(*main);
        if ways.len() > 1 {
            let more = Rect::from_min_max(Pos2::new(more.max.x - MORE, more.min.y), more.max);
            let r = self.control(ui, more, "more", quiet("▾"), None);
            name(&r, format!("Other ways to set {}", self.label));
            to = ways_menu(ui, &r, &ways, self.mode).or(to);
        }
        to.map(|to| Switch {
            to,
            focus: Some(Part::Editor),
        })
    }

    /// The other ways to write the field (`has_more`), "ƒx" and "×".
    fn set_tail(
        &self,
        app: &mut App,
        ui: &mut egui::Ui,
        tail: Rect,
        has_more: bool,
    ) -> Option<Switch> {
        let (more, tail) = tail.split_left_right_at_x(tail.max.x - TAIL);
        let mut other = None;
        if has_more {
            let more = more.with_max_x(more.min.x + MORE);
            let r = self.control(ui, more, "more", quiet("▾"), None);
            name(&r, format!("Other ways to write {}", self.label));
            let mut ways = self.ways();
            // Its value can't be read from an expression, and would start from nothing.
            ways.retain(|(m, _)| *m != Mode::Value || !matches!(self.state, FieldState::Expr(_)));
            other = ways_menu(ui, &r, &ways, self.mode).filter(|to| *to != self.mode);
        }
        let on = self.mode == Mode::Expr;
        // An expression becomes a value only when it is a literal the widget shows exactly.
        let why_not = match self.state {
            _ if !on => None,
            _ if self.widget == Widget::ExprOnly => Some("this is always an expression"),
            FieldState::Expr(_) => Some("this expression can't be shown as a value"),
            _ => None,
        };
        let (fx, clear) = tail.split_left_right_at_x(tail.min.x + FX);
        let clear = Rect::from_min_max(Pos2::new(clear.max.x - CLEAR, clear.min.y), clear.max);
        let mut toggled = false;
        // The details have no button for what can't be anything else.
        if !self.stacked || self.widget != Widget::ExprOnly {
            let toggle = Button::selectable(on, "ƒx");
            let r = self.control(ui, fx, "fx", toggle, why_not);
            name(&r, format!("{} as expression", self.label));
            toggled = r.clicked();
        }
        let mut to = None;
        if toggled {
            to = Some(match self.state {
                _ if !on => Mode::Expr,
                FieldState::Bare => Mode::Flag,
                FieldState::Literal(Literal::Default(_)) => Mode::Default,
                _ => Mode::Value,
            });
        }
        let other = other.map(|to| Switch {
            to,
            focus: Some(Part::Editor),
        });
        let mut switch = to.map(|to| Switch { to, focus: None }).or(other);
        if self.unwritten || (self.always && *self.state == FieldState::Unset) {
            return switch;
        }
        let r = self.control(ui, clear, "clear", quiet("×"), None);
        name(&r, format!("Clear {}", self.label));
        if app
            .here
            .inspector
            .take_focus(ui, self.key, Some(Part::Head))
        {
            r.request_focus();
            r.scroll_to_me(None);
        }
        if r.clicked() {
            switch = Some(Switch {
                to: Mode::Unset,
                focus: Some(match self.always {
                    true => Part::Editor,
                    false => Part::Head,
                }),
            });
        }
        switch
    }

    /// A button filling `rect`, disabled when there is a reason.
    fn control(
        &self,
        ui: &mut egui::Ui,
        rect: Rect,
        id: &str,
        button: Button<'_>,
        why_not: Option<&str>,
    ) -> Response {
        let mut ui = ui.new_child(
            UiBuilder::new()
                .scope_id(value_id(self.key).with(id))
                .max_rect(rect)
                .layout(Layout::centered_and_justified(egui::Direction::TopDown)),
        );
        // Faint until pointed at or focused.
        let weak = ui.visuals().weak_text_color();
        ui.visuals_mut().widgets.inactive.fg_stroke.color = weak;
        ui.spacing_mut().button_padding.x = 1.0;
        if self.stacked {
            ui.spacing_mut().button_padding.y = 0.0;
            ui.spacing_mut().interact_size.y = LABEL_LINE;
        }
        let r = ui.add_enabled(why_not.is_none(), button);
        let Some(why) = why_not else { return r };
        ui.ctx()
            .accesskit_node_builder(r.id, |n| n.set_description(why));
        r.on_disabled_hover_text(why)
    }

    /// The ways to write the field, the one "Set" takes first.
    fn ways(&self) -> Vec<(Mode, String)> {
        let mut ways = Vec::new();
        if self.widget != Widget::ExprOnly {
            ways.push((Mode::Value, "Value".to_string()));
        }
        if let Some((mode, word)) = self.word {
            ways.push((mode, format!("The word {word}")));
        }
        ways.push((Mode::Expr, "Expression (ƒx)".to_string()));
        ways
    }

    /// The editor of a field written as a bare word: the word, which opens the other ways.
    pub(super) fn word_menu(&self, app: &mut App, ui: &mut egui::Ui) -> Option<Switch> {
        let r = ui.button(self.word_text());
        name(&r, format!("{} value", self.key.name));
        ui.ctx()
            .accesskit_node_builder(r.id, |n| n.set_value(self.word()));
        focus_editor(app, ui, self.key, &r);
        let to = ways_menu(ui, &r, &self.ways(), self.mode)?;
        (to != self.mode).then_some(Switch {
            to,
            focus: Some(Part::Editor),
        })
    }

    fn word_text(&self) -> String {
        format!("{} ▾", self.word())
    }

    /// The word as written.
    fn word(&self) -> &str {
        match self.state {
            FieldState::Literal(Literal::Default(word)) => word,
            _ => self.alias.or(self.word.map(|w| w.1)).unwrap_or_default(),
        }
    }

    /// The width of an editor small enough to share the line; `None` for the others.
    fn small_editor(&self, ui: &egui::Ui) -> Option<f32> {
        let s = ui.spacing();
        let padding = 2.0 * s.button_padding.x;
        match (self.mode, self.widget, self.state) {
            // The image picker and the icon come after the word.
            (Mode::Flag | Mode::Default, Widget::Image, _) => None,
            (Mode::Flag | Mode::Default, ..) => Some(text_width(ui, &self.word_text()) + padding),
            (Mode::Value, Widget::Bool, FieldState::Literal(Literal::Bool(..))) => {
                Some(s.interact_size.y)
            }
            (
                Mode::Value,
                Widget::Number { min, max, .. },
                FieldState::Literal(Literal::Number(n)),
            ) => {
                let slider = self.numbers == Numbers::Live && min.is_some() && max.is_some();
                let width = text_width(ui, &n.to_string()) + padding;
                (!slider).then_some(width.max(s.interact_size.x))
            }
            (
                Mode::Value,
                Widget::Choice(_) | Widget::ChoiceOrInt(_),
                FieldState::Literal(Literal::Choice(text, _)),
            ) => {
                let width = text_width(ui, text) + s.icon_spacing + s.icon_width + padding;
                Some(width.max(s.combo_width))
            }
            (Mode::Value, Widget::Color, FieldState::Literal(Literal::Color(_))) => {
                Some(s.interact_size.x)
            }
            _ => None,
        }
    }
}

/// The menu of `ways` under `button`; the one picked. Opened with the keyboard, its first entry
/// has the focus, and the button gets it back when nothing is picked.
fn ways_menu(
    ui: &egui::Ui,
    button: &Response,
    ways: &[(Mode, String)],
    current: Mode,
) -> Option<Mode> {
    let ctx = ui.ctx();
    let popup = egui::Popup::default_response_id(button);
    let by_keyboard = popup.with("by_keyboard");
    let opening = button.clicked() && button.has_focus() && !egui::Popup::is_id_open(ctx, popup);
    if opening {
        ctx.data_mut(|d| d.insert_temp(by_keyboard, true));
    }
    let mut picked = None;
    egui::Popup::menu(button).style(style::menu).show(|ui| {
        style::outline_marks(ui.style_mut());
        for (i, (mode, text)) in ways.iter().enumerate() {
            let r = ui.add(Button::selectable(*mode == current, text));
            if i == 0 && opening {
                r.request_focus();
            }
            if r.clicked() {
                ui.close();
                picked = Some(*mode);
            }
        }
    });
    let keyboard = ctx.data(|d| d.get_temp(by_keyboard)).unwrap_or(false);
    if keyboard && !egui::Popup::is_id_open(ctx, popup) {
        ctx.data_mut(|d| d.remove::<bool>(by_keyboard));
        button.request_focus();
    }
    picked
}

/// Gives `editor`, the first control of `key`'s editor, the focus if the row was just opened.
pub(super) fn focus_editor(app: &mut App, ui: &egui::Ui, key: &FieldKey, editor: &Response) {
    if editor.has_focus() {
        app.here.inspector.editing = Some(editor.id);
    }
    if app.here.inspector.take_focus(ui, key, Some(Part::Editor)) {
        editor.request_focus();
        editor.scroll_to_me(None);
    }
}

impl InspectorState {
    /// Whether `key` is shown as an expression, or with its editor open while it is unset.
    pub(super) fn mode_of(&self, key: &FieldKey, state: &FieldState) -> Mode {
        if let Some(draft) = self.drafts.get(key) {
            return draft.mode;
        }
        match state {
            FieldState::Block(_) => Mode::Block,
            FieldState::Expr(_) => Mode::Expr,
            _ if self.expr_mode.contains(key) => Mode::Expr,
            FieldState::Unset if self.opened.contains(key) => Mode::Value,
            FieldState::Unset => Mode::Unset,
            FieldState::Bare => Mode::Flag,
            FieldState::Literal(Literal::Default(_)) => Mode::Default,
            FieldState::Literal(_) => Mode::Value,
        }
    }

    /// Remembers what `switch` means for how `key` is shown. True when it is to be written too:
    /// not for an expression or a text, which wait for what is typed, nor when it is written so
    /// already.
    pub(super) fn switch(
        &mut self,
        ui: &egui::Ui,
        key: &FieldKey,
        widget: Widget,
        state: &FieldState,
        switch: Switch,
    ) -> bool {
        self.drafts.remove(key);
        self.expr_mode.remove(key);
        self.opened.remove(key);
        if let Some(part) = switch.focus {
            // The control used goes with the change.
            ui.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
            self.focus_next = Some((key.clone(), part));
            ui.ctx().request_repaint();
        }
        match switch.to {
            Mode::Expr => {
                self.expr_mode.insert(key.clone());
                false
            }
            Mode::Value if matches!(widget, Widget::Text | Widget::Image) => {
                let unset = *state == FieldState::Unset;
                if unset {
                    self.opened.insert(key.clone());
                }
                !unset && self.mode_of(key, state) != Mode::Value
            }
            to => self.mode_of(key, state) != to,
        }
    }

    /// Whether `key` shows a row though it is unset: its editor is open, or holds text that is
    /// not written.
    pub(super) fn in_use(&self, key: &FieldKey) -> bool {
        self.drafts.contains_key(key) || self.opened.contains(key) || self.expr_mode.contains(key)
    }

    /// Whether the editor of `key` is waiting to get the focus.
    pub(super) fn opens(&self, key: &FieldKey) -> bool {
        self.focus_next
            .as_ref()
            .is_some_and(|(k, p)| k.name == key.name && *p == Part::Editor)
    }

    /// Whether the row that was to get the focus is gone: its field is `offered` again. Asked
    /// once, as `take_focus`.
    pub(super) fn take_gone(&mut self, ui: &egui::Ui, offered: impl Fn(&str) -> bool) -> bool {
        let gone = self.focus_next.take_if(|(k, _)| offered(k.name));
        gone.is_some() && ui.memory(|m| m.focused().is_none())
    }

    /// Whether `part` of `key`'s row (`None`: any) is to get the focus now; asked once. Not when
    /// something else has got it meanwhile. The file is not compared: a key cleared in one file
    /// can go on in another.
    fn take_focus(&mut self, ui: &egui::Ui, key: &FieldKey, part: Option<Part>) -> bool {
        let next = self.focus_next.take_if(|(k, p)| {
            k.start == key.start && k.name == key.name && part.is_none_or(|part| part == *p)
        });
        next.is_some() && ui.memory(|m| m.focused().is_none())
    }
}

/// A group of rows under a header, which says while closed how many of them are set.
/// `open`: opens it now.
pub(super) fn group(
    ui: &mut egui::Ui,
    id: egui::Id,
    title: &str,
    set: usize,
    default_open: bool,
    open: bool,
    rows: impl FnOnce(&mut egui::Ui),
) {
    let was_open = id.with("open");
    let closed = !ui
        .data(|d| d.get_temp::<bool>(was_open))
        .unwrap_or(default_open);
    let mut text = egui::text::LayoutJob::default();
    let font = TextStyle::Button.resolve(ui.style());
    let format = |color| egui::TextFormat::simple(font.clone(), color);
    text.append(title, 0.0, format(Color32::PLACEHOLDER));
    if closed && set > 0 {
        let weak = ui.visuals().weak_text_color();
        text.append(&format!(" · {set} set"), 0.0, format(weak));
    }
    let r = egui::CollapsingHeader::new(text)
        .id_salt(id)
        .default_open(default_open)
        .open(open.then_some(true))
        .show(ui, rows);
    let now_closed = r.fully_closed();
    if now_closed != closed {
        ui.data_mut(|d| d.insert_temp(was_open, !now_closed));
        ui.ctx().request_repaint();
    }
}

fn quiet(text: &str) -> Button<'_> {
    Button::new(text).frame_when_inactive(false)
}

fn name(r: &Response, name: String) {
    r.ctx
        .accesskit_node_builder(r.id, |node| node.set_label(name));
}

pub(super) fn text_width(ui: &egui::Ui, text: &str) -> f32 {
    WidgetText::from(text)
        .into_galley(
            ui,
            Some(TextWrapMode::Extend),
            f32::INFINITY,
            TextStyle::Body,
        )
        .size()
        .x
}
