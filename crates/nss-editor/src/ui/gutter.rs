//! The editor's gutter (line numbers and problem markers) and what is painted behind the text
//! (the current line band, the find matches and the matching bracket pair).
//!
//! Everything is drawn from the `TextEdit`'s own galley, for its visible rows only. What needs a
//! pass over the whole text (line starts, the galley's logical lines, the bracket pair) is
//! cached and recomputed only when the text, the galley or the caret changes.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::accesskit::Role;
use eframe::egui::epaint::RectShape;
use eframe::egui::text::CCursor;
use eframe::egui::{
    self, Align2, FontId, Galley, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, UiBuilder,
    WidgetInfo, pos2, vec2,
};
use nss_model::AstNode;
use nss_model::diagnostics::{Diagnostic, Severity};
use rowan::{TextRange, TextSize};

use crate::document::Document;
use crate::highlight::{HighlightTheme, byte_to_char};
use crate::ui::direction::shown;
use crate::ui::focus_ring;
use crate::ui::problems::describe;

/// The marker column, left of the numbers.
const MARKER_WIDTH: f32 = 14.0;
/// Space between the numbers and the divider.
const NUMBER_PAD: f32 = 8.0;
const MIN_DIGITS: usize = 3;

/// A caret: its file, the document version and its byte offset.
type CaretKey = (PathBuf, u64, usize);

/// Derived data the gutter reuses across frames.
#[derive(Default)]
pub(crate) struct GutterCache {
    /// Byte offset of each line's start, for a file at a version.
    lines: Option<(PathBuf, u64, Vec<usize>)>,
    /// Index of the first galley row of each logical line, for that galley.
    rows: Option<(Arc<Galley>, Vec<usize>)>,
    /// The caret (file, version, byte) and the char indices of the bracket pair there.
    brackets: Option<(CaretKey, Option<[usize; 2]>)>,
}

impl GutterCache {
    /// The byte offsets where `doc`'s lines start (the first is 0).
    pub(crate) fn line_starts(&mut self, path: &Path, doc: &Document) -> &[usize] {
        let fresh = self
            .lines
            .as_ref()
            .is_some_and(|(p, v, _)| p == path && *v == doc.version());
        if !fresh {
            let starts = std::iter::once(0)
                .chain(doc.text().match_indices('\n').map(|(i, _)| i + 1))
                .collect();
            self.lines = Some((path.to_path_buf(), doc.version(), starts));
        }
        self.lines.as_ref().map_or(&[], |(_, _, s)| s)
    }

    /// The first row of each logical line of `galley` (wrapped rows start no line).
    fn line_rows(&mut self, galley: &Arc<Galley>) -> &[usize] {
        if !self
            .rows
            .as_ref()
            .is_some_and(|(g, _)| Arc::ptr_eq(g, galley))
        {
            let starts = galley
                .rows
                .iter()
                .enumerate()
                .filter(|&(i, _)| i == 0 || galley.rows[i - 1].ends_with_newline)
                .map(|(i, _)| i)
                .collect();
            self.rows = Some((galley.clone(), starts));
        }
        self.rows.as_ref().map_or(&[], |(_, r)| r)
    }

    /// The char indices of the bracket pair at the caret, from the document's parse.
    fn brackets(&mut self, path: &Path, doc: &mut Document, caret: usize) -> Option<[usize; 2]> {
        let key = (path.to_path_buf(), doc.version(), caret);
        if let Some((k, pair)) = &self.brackets
            && *k == key
        {
            return *pair;
        }
        let pair = TextSize::try_from(caret).ok().and_then(|at| {
            let parsed = doc.parsed();
            nss_syntax::matching_bracket(parsed.root.syntax(), at)
        });
        let text = doc.text();
        let pair = pair
            .map(|(open, close)| [open, close].map(|r| byte_to_char(text, usize::from(r.start()))));
        self.brackets = Some((key, pair));
        pair
    }
}

/// The gutter's width for a text of `line_count` lines.
pub(crate) fn width(ui: &egui::Ui, font: &FontId, line_count: usize) -> f32 {
    let digits = line_count.max(1).ilog10() as usize + 1;
    let digit = ui.fonts_mut(|f| f.glyph_width(font, '0'));
    MARKER_WIDTH + digits.max(MIN_DIGITS) as f32 * digit + NUMBER_PAD + 1.0
}

/// Shape slots reserved in the text's painter before the `TextEdit` paints, so what is put
/// there lies behind the text.
pub(crate) struct Behind {
    painter: Painter,
    /// The visible part of the text area.
    pub viewport: Rect,
    band: egui::layers::ShapeIdx,
    matches: egui::layers::ShapeIdx,
    brackets: [egui::layers::ShapeIdx; 2],
}

impl Behind {
    pub(crate) fn reserve(ui: &egui::Ui) -> Self {
        let painter = ui.painter().clone();
        Self {
            band: painter.add(Shape::Noop),
            matches: painter.add(Shape::Noop),
            brackets: [painter.add(Shape::Noop), painter.add(Shape::Noop)],
            viewport: ui.clip_rect(),
            painter,
        }
    }

    /// Puts the marks of the find matches behind the text.
    pub(crate) fn set_matches(&self, marks: Vec<Shape>) {
        self.painter.set(self.matches, Shape::Vec(marks));
    }
}

/// One frame of the editor, as laid out.
pub(crate) struct EditorFrame<'a> {
    pub path: &'a Path,
    pub galley: &'a Arc<Galley>,
    pub galley_pos: Pos2,
    /// The caret as a char index into the galley, focused or not.
    pub caret: Option<CCursor>,
    /// The caret as a byte offset into the document's text.
    pub caret_byte: Option<usize>,
    pub gutter: Rect,
    pub theme: &'a HighlightTheme,
    pub font: &'a FontId,
}

/// Paints the current line band, the bracket pair and the gutter. Returns the range of the
/// diagnostic whose marker was clicked.
pub(crate) fn paint(
    cache: &mut GutterCache,
    doc: &mut Document,
    markers: &[Marker],
    behind: &Behind,
    ui: &mut egui::Ui,
    f: &EditorFrame,
) -> Option<TextRange> {
    // The bracket pair first: the rows below borrow the cache.
    let pair = f
        .caret_byte
        .and_then(|caret| cache.brackets(f.path, doc, caret));

    let rows = &f.galley.rows;
    let row_rect = |i: usize| rows[i].rect().translate(f.galley_pos.to_vec2());
    let line_rows = cache.line_rows(f.galley);
    let line_of_row = |row: usize| line_rows.partition_point(|&r| r <= row).saturating_sub(1);

    let current = f
        .caret
        .filter(|_| !rows.is_empty())
        .map(|c| line_of_row(f.galley.layout_from_cursor(c).row));
    if let Some(line) = current {
        let first = line_rows.get(line).copied().unwrap_or(rows.len());
        let end = line_rows.get(line + 1).copied().unwrap_or(rows.len());
        if first < end {
            let y = row_rect(first).y_range().union(row_rect(end - 1).y_range());
            let band = Rect::from_x_y_ranges(behind.viewport.x_range(), y);
            behind.painter.set(
                behind.band,
                Shape::rect_filled(band, 0.0, f.theme.current_line),
            );
        }
    }

    for (slot, ch) in behind.brackets.iter().zip(pair.into_iter().flatten()) {
        let a = f.galley.pos_from_cursor(CCursor::new(ch));
        let b = f.galley.pos_from_cursor(CCursor::new(ch + 1));
        let rect = Rect::from_min_max(a.min, pos2(b.min.x, a.max.y))
            .translate(f.galley_pos.to_vec2())
            .expand(0.5);
        let shape = RectShape::new(
            rect,
            2.0,
            f.theme.bracket_match,
            Stroke::new(1.0, f.theme.bracket_match_stroke),
            StrokeKind::Inside,
        );
        behind.painter.set(*slot, shape);
    }

    gutter(ui, f, behind.viewport, line_rows, current, markers)
}

/// A gutter marker: the line (0-based), its worst severity, the range a click selects and the
/// messages a hover shows.
pub(crate) struct Marker {
    line: usize,
    severity: Severity,
    range: TextRange,
    messages: Vec<String>,
}

/// One marker per line with errors or warnings, sorted by line. A diagnostic's line is counted
/// in the current text: a range from an older text still lands on a line (the last at most).
pub(crate) fn markers(diagnostics: &[Diagnostic], path: &Path, starts: &[usize]) -> Vec<Marker> {
    let mut found: Vec<(usize, &Diagnostic)> = diagnostics
        .iter()
        .filter(|d| d.file == path && d.severity != Severity::Info)
        .map(|d| {
            let byte = usize::from(d.range.start());
            (starts.partition_point(|&s| s <= byte).saturating_sub(1), d)
        })
        .collect();
    found.sort_by_key(|&(line, d)| (line, d.severity, d.range.start()));
    let mut out: Vec<Marker> = Vec::new();
    for (line, d) in found {
        match out.last_mut() {
            Some(m) if m.line == line => m.messages.push(describe(d)),
            _ => out.push(Marker {
                line,
                severity: d.severity,
                range: d.range,
                messages: vec![describe(d)],
            }),
        }
    }
    out
}

fn gutter(
    ui: &mut egui::Ui,
    f: &EditorFrame,
    viewport: Rect,
    line_rows: &[usize],
    current: Option<usize>,
    markers: &[Marker],
) -> Option<TextRange> {
    let rows = &f.galley.rows;
    let clip = Rect::from_x_y_ranges(f.gutter.x_range(), viewport.y_range());
    let builder = UiBuilder::new()
        .max_rect(f.gutter)
        .accessibility_label("Line numbers");
    ui.scope_builder(builder, |ui| {
        let painter = ui.painter_at(clip);
        let divider_x = f.gutter.max.x - 0.5;
        painter.vline(
            divider_x,
            f.gutter.y_range(),
            Stroke::new(1.0, f.theme.gutter_divider),
        );
        let numbers_right = f.gutter.max.x - 1.0 - NUMBER_PAD;
        // The visible logical lines: the rows are sorted top to bottom.
        let first =
            line_rows.partition_point(|&r| rows[r].rect().max.y + f.galley_pos.y < clip.min.y);
        let mut clicked = None;
        for (line, &row) in line_rows.iter().enumerate().skip(first) {
            let rect = rows[row].rect().translate(f.galley_pos.to_vec2());
            if rect.min.y > clip.max.y {
                break;
            }
            let is_current = current == Some(line);
            let color = if is_current {
                f.theme.line_number_current
            } else {
                f.theme.line_number
            };
            let label = (line + 1).to_string();
            painter.text(
                pos2(numbers_right, rect.min.y),
                Align2::RIGHT_TOP,
                &label,
                f.font.clone(),
                color,
            );
            let number = Rect::from_x_y_ranges(
                f.gutter.min.x + MARKER_WIDTH..=numbers_right,
                rect.y_range(),
            )
            .intersect(clip);
            ui.interact(number, ui.scope_id().with(("line", line)), Sense::hover())
                .widget_info(|| WidgetInfo::selected(Role::Label, true, is_current, &label));
        }
        let first_marker = markers.partition_point(|m| m.line < first);
        for m in &markers[first_marker..] {
            let Some(&row) = line_rows.get(m.line) else {
                break;
            };
            let rect = rows[row].rect().translate(f.galley_pos.to_vec2());
            if rect.min.y > clip.max.y {
                break;
            }
            let (color, name) = match m.severity {
                Severity::Error => (f.theme.underline_error, "Error"),
                _ => (f.theme.underline_warning, "Warning"),
            };
            let center = pos2(f.gutter.min.x + MARKER_WIDTH / 2.0, rect.center().y);
            painter.circle_filled(center, 3.5, color);
            let hit =
                Rect::from_center_size(center, vec2(MARKER_WIDTH, rect.height())).intersect(clip);
            let label = format!("{name} on line {}", m.line + 1);
            let response = ui
                .interact(hit, ui.scope_id().with(("marker", m.line)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
            focus_ring(ui, &response);
            if response
                .on_hover_text(shown(ui, m.messages.join("\n")))
                .clicked()
            {
                clicked = Some(m.range);
            }
        }
        clicked
    })
    .inner
}
