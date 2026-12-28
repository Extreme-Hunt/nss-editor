//! The field for a number: what all of them read, and what becomes of what they can't.

use std::cell::{Cell, RefCell};
use std::ops::RangeInclusive;
use std::rc::Rc;

use eframe::egui::emath::{Numeric, round_to_decimals};
use eframe::egui::{self, DragValue, Id, Response, Stroke, StrokeKind, Ui, Widget};

use crate::app::App;

const MAX_DECIMALS: usize = 6;

/// egui's field writes the part of a text that it could read on the way: "2" of "2,5", as it knows
/// no comma. This one takes a comma as well as a point, and with a text it can't read the number is
/// again the one before. The status bar says so.
pub(crate) struct NumberField<'a> {
    field: DragValue<'a>,
    before: f64,
    /// The number, as the field sets it.
    now: Rc<Cell<f64>>,
    /// By how much a point dragged changes it.
    drag: f64,
    whole: bool,
    decimals: Rc<Cell<usize>>,
}

/// Of the field with the focus: the number before something was typed, the one after the last frame,
/// and whether its text can't be read.
#[derive(Clone, Copy)]
struct Typing {
    before: f64,
    last: f64,
    refused: bool,
    frame: u64,
}

impl<'a> NumberField<'a> {
    pub(crate) fn new<N: Numeric>(value: &'a mut N, drag: f64) -> Self {
        let before = value.to_f64();
        let now = Rc::new(Cell::new(before));
        let decimals = Rc::new(Cell::new(MAX_DECIMALS));
        let (set, places) = (now.clone(), decimals.clone());
        let field = DragValue::from_get_set(move |new| {
            if let Some(new) = new {
                // What is typed can have more: the field keeps its text only while the number is
                // the one it set.
                *value = N::from_f64(round_to_decimals(new, places.get()));
                set.set(value.to_f64());
            }
            value.to_f64()
        });
        NumberField {
            field: field.range(N::MIN..=N::MAX),
            before,
            now,
            drag,
            whole: N::INTEGRAL,
            decimals,
        }
    }

    /// How many places after the point are kept.
    pub(crate) fn decimals(self, most: usize) -> Self {
        self.decimals.set(most);
        self
    }

    pub(crate) fn whole(mut self, whole: bool) -> Self {
        self.whole = whole;
        self
    }

    pub(crate) fn range(self, range: RangeInclusive<f64>) -> Self {
        self.with(|field| field.range(range))
    }

    /// Sets what else egui's field has to be set.
    pub(crate) fn with(mut self, set: impl FnOnce(DragValue<'a>) -> DragValue<'a>) -> Self {
        self.field = set(self.field);
        self
    }
}

impl Widget for NumberField<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let whole = self.whole;
        if whole {
            self.decimals.set(0);
        }
        let id = ui.next_auto_id();
        let of_field = id.with("typing");
        let left = !ui.memory(|m| m.has_focus(id));
        let frame = ui.ctx().cumulative_frame_nr();
        let typing = ui.data(|d| d.get_temp::<Typing>(of_field));
        // Another number than in the last frame wasn't typed: there is a new one to go back to.
        let typing = typing.filter(|t| t.frame + 1 >= frame && t.last == self.before);
        let before = typing.map_or(self.before, |t| t.before);

        // The text it can't read, if it was asked: only when the text changed or the field is left.
        let read: RefCell<Option<Option<String>>> = RefCell::default();
        let field = self.field.custom_parser(|text| {
            let number = parse(text, whole);
            let is_wrong =
                number.is_none() && !(is_begun(text) && !left) && !text.trim().is_empty();
            read.replace(Some(is_wrong.then(|| text.trim().to_string())));
            Some(number.unwrap_or(before))
        });
        // egui goes by the same step for the arrow keys as for each point it is dragged; a fraction
        // of one, right for dragging, would be rounded away for the keys.
        let step = match whole && !ui.ctx().is_being_dragged(id) {
            true => 1.0,
            false => self.drag,
        };
        let r = ui.add(field.speed(step).max_decimals(self.decimals.get()));

        let read = read.into_inner();
        let refused = match &read {
            Some(wrong) => wrong.is_some(),
            None => typing.is_some_and(|t| t.refused),
        };
        if let Some(wrong) = read {
            let kind = if whole { "whole number" } else { "number" };
            let note = wrong.map(|text| format!("'{text}' is not a {kind}{STAYS}{before}"));
            say(ui.ctx(), note);
        }
        if !r.has_focus() {
            ui.data_mut(|d| d.remove::<Typing>(of_field));
            return r;
        }
        let typing = Typing {
            before,
            last: self.now.get(),
            refused,
            frame,
        };
        ui.data_mut(|d| d.insert_temp(of_field, typing));
        if refused {
            let line = Stroke::new(1.0, ui.visuals().error_fg_color);
            let inside = StrokeKind::Inside;
            ui.painter().rect_stroke(r.rect, 2.0, line, inside);
        }
        r
    }
}

/// The number in `text`: digits with one comma or point at most. More of them could be meant either
/// way, and so could "1,000" where only a whole number goes: a thousand, or one.
fn parse(text: &str, whole: bool) -> Option<f64> {
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let text = text.replace('−', "-").replace(',', ".");
    let digits = text.strip_prefix(['-', '+']).unwrap_or(&text);
    let is_number = digits.contains(|c: char| c.is_ascii_digit())
        && digits.chars().all(|c| c.is_ascii_digit() || c == '.');
    let is_unclear = whole && text.rsplit_once('.').is_some_and(|(_, end)| end.len() == 3);
    let number = text.parse::<f64>().ok();
    let number = number.filter(|_| is_number && !is_unclear)?;
    (!whole || number.fract() == 0.0).then_some(number)
}

/// Whether a number can still come of `text`.
fn is_begun(text: &str) -> bool {
    matches!(text.trim(), "-" | "+" | "−" | "." | "," | "-." | "-,")
}

const STAYS: &str = "; it stays ";

/// What a field has for the status bar: `None` once its text can be read.
#[derive(Clone, Default)]
struct Note(Option<String>);

impl Note {
    fn id() -> Id {
        Id::unique("number_note")
    }
}

fn say(ctx: &egui::Context, note: Option<String>) {
    ctx.data_mut(|d| d.insert_temp(Note::id(), Note(note)));
    ctx.request_repaint();
}

/// Hands on what the fields said since the last frame.
pub(crate) fn pass_on_note(app: &mut App, ctx: &egui::Context) {
    match ctx.data_mut(|d| d.remove_temp::<Note>(Note::id())) {
        Some(Note(Some(note))) => app.status_note = Some(note),
        Some(Note(None)) => {
            app.status_note.take_if(|note| note.contains(STAYS));
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_read_whole_or_not_at_all() {
        for (text, number) in [
            ("2.5", Some(2.5)),
            ("2,5", Some(2.5)),
            (" 1 000,5", Some(1000.5)),
            ("\u{2212}3", Some(-3.0)),
            ("+3", Some(3.0)),
            (",5", Some(0.5)),
            ("2,", Some(2.0)),
            ("1.234,5", None),
            ("1,234,567", None),
            ("2x", None),
            ("inf", None),
            ("NaN", None),
            ("1e3", None),
            ("--1", None),
            ("-", None),
            ("", None),
        ] {
            assert_eq!(parse(text, false), number, "{text:?}");
        }
        assert_eq!(parse("12,0", true), Some(12.0));
        assert_eq!(parse("12,5", true), None);
        assert_eq!(parse("1 000", true), Some(1000.0));
        assert_eq!(parse("1,00", true), Some(1.0));
        // A thousand to whoever types it, not one.
        for text in ["1,000", "1.000", "-1,000", "12.000"] {
            assert_eq!(parse(text, true), None, "{text}");
        }
        assert_eq!(parse("1.000", false), Some(1.0));
    }
}
