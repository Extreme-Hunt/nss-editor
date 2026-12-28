//! The active tab's text editor: a `TextEdit` laid out by `Highlighter`, with
//! the document as the single source of truth for its text.

use std::path::Path;
use std::time::Instant;

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{self, Event, TextBuffer};
use nss_model::diagnostics::{Diagnostic, Severity};
use nss_model::edit::diff_edit;
use nss_model::edit_entries::newline_style;
use rowan::{TextRange, TextSize};

use crate::app::{App, Selection};
use crate::document::{EditKind, keep_crlf};
use crate::highlight::{HighlightTheme, byte_to_char, char_to_byte};
use crate::ui::direction::{lay_out_split, shown};
use crate::ui::gutter::{self, Behind};
use crate::ui::problems::describe;
use crate::ui::{complete, find};

/// Space between the text and the editor area's edges.
const TEXT_PADDING: f32 = 4.0;

/// The id of `path`'s text editor.
pub(crate) fn id(path: &Path) -> egui::Id {
    egui::Id::unique(("nss_editor", path))
}

/// Brings `cursor` into view. The text goes back to the start of its lines wherever that has the
/// cursor in sight: scrolled a little sideways, every line lacks its first letters.
fn scroll_to(
    ui: &egui::Ui,
    output: &egui::text_edit::TextEditOutput,
    cursor: CCursor,
    align: Option<egui::Align>,
) {
    let rect = output.galley.pos_from_cursor(cursor);
    let mut rect = rect.translate(output.galley_pos.to_vec2());
    let start = ui.min_rect().left();
    let end = start + ui.clip_rect().width();
    if rect.right() + TEXT_PADDING <= end {
        rect.min.x = start;
        if align.is_some() {
            rect.max.x = end;
        }
    }
    ui.scroll_to_rect(rect, align);
}

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui, now: Instant) {
    let Some(path) = app.active.clone() else {
        ui.weak("Open a file from the list of files.");
        return;
    };
    find::bar(app, ui);
    let id = id(&path);
    complete::accept_in_editor(app, ui, &path, id, now);
    let Some(ws) = app.ws.as_mut() else { return };
    let Some(doc) = ws.doc(&path) else { return };
    let mut buf = doc.text().to_string();
    let file_diags: Vec<&Diagnostic> = ws.diagnostics().iter().filter(|d| d.file == path).collect();
    let diags: Vec<(TextRange, Severity)> =
        file_diags.iter().map(|d| (d.range, d.severity)).collect();
    let theme = HighlightTheme::of(ui.visuals());
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    // The gutter on the left, the text to its right.
    let line_count = app.gutter.line_starts(&path, doc).len();
    let area = ui.available_rect_before_wrap();
    let gutter_rect = egui::Rect::from_x_y_ranges(
        area.min.x..=area.min.x + gutter::width(ui, &font, line_count),
        area.y_range(),
    );
    let text_rect = area.with_min_x(gutter_rect.max.x);

    // A requested cursor move (e.g. from a link) for this file. Not in a
    // frame with a click: egui takes focus away from the editor on a click
    // elsewhere, which is how the move was requested. The next frame does it.
    let clicking = ui.input(|i| i.pointer.any_pressed() || i.pointer.any_released());
    if clicking && app.pending_cursor.is_some() {
        ui.ctx().request_repaint();
    }
    // A move meant for a file that is no longer active is dropped.
    let jump = (!clicking)
        .then(|| app.pending_cursor.take())
        .flatten()
        .filter(|(file, _)| *file == path)
        .map(|(_, byte)| CCursor::new(byte_to_char(&buf, byte)));
    if let Some(cursor) = jump {
        // A range to select keeps the caret at its start, where the selection sync expects it.
        let anchor = app
            .pending_anchor
            .take()
            .filter(|(file, _)| *file == path)
            .map(|(_, byte)| CCursor::new(byte_to_char(&buf, byte)));
        let range = anchor.map_or(CCursorRange::one(cursor), |end| {
            CCursorRange::two(end, cursor)
        });
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(Some(range));
        state.store(ui.ctx(), id);
        // Only "Edit in text" and the like take focus: after a row click Del must still delete
        // the selected entry, not a character.
        if std::mem::take(&mut app.pending_focus) {
            ui.memory_mut(|m| m.request_focus(id));
            // This frame's keys were for what had the focus: the Enter that pressed "Edit in
            // text" must not replace the text it selects.
            ui.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_)));
            });
        }
    }
    // An edit made elsewhere (a form) moved the text under the caret: the caret follows it,
    // without focus or scrolling.
    if let Some((_, byte)) = app.cursor_fix.take().filter(|(file, _)| *file == path)
        && jump.is_none()
        && let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id)
    {
        let cursor = CCursor::new(byte_to_char(&buf, byte));
        state.cursor.set_char_range(Some(CCursorRange::one(cursor)));
        state.store(ui.ctx(), id);
    }

    let highlighter = &mut app.highlighter;
    let before = egui::TextEdit::load_state(ui.ctx(), id).and_then(|s| s.cursor.char_range());
    let mut layouter = |ui: &egui::Ui, text: &dyn TextBuffer, _wrap_width: f32| {
        let mut job = highlighter.job(text.as_str(), &diags, &theme, font.clone());
        // Code doesn't wrap; the scroll area scrolls horizontally instead.
        job.wrap.max_width = f32::INFINITY;
        lay_out_split(ui.ctx(), job)
    };
    let text_ui = egui::UiBuilder::new().max_rect(text_rect);
    let (output, behind, went) = ui
        .scope_builder(text_ui, |ui| {
            egui::ScrollArea::both()
                .id_salt(("nss_editor_scroll", &path))
                .auto_shrink(false)
                .show(ui, |ui| {
                    let behind = Behind::reserve(ui);
                    let output = ui.name_inputs("Editor", |ui| {
                        egui::TextEdit::multiline(&mut buf)
                            .id(id)
                            .code_editor()
                            .frame(egui::Frame::NONE.inner_margin(TEXT_PADDING))
                            .desired_width(f32::INFINITY)
                            .desired_rows(40)
                            .layouter(&mut layouter)
                            .show(ui)
                    });
                    let moved = output.response.changed() || output.cursor_range != before;
                    let caret = output.cursor_range.filter(|_| moved).map(|r| r.primary);
                    // A click where the caret is already moves nothing.
                    let clicked = output.response.is_pointer_button_down_on();
                    let went = jump.is_none() && (caret.is_some() || clicked);
                    if let Some(cursor) = jump {
                        scroll_to(ui, &output, cursor, Some(egui::Align::Center));
                    } else if let Some(cursor) = caret {
                        scroll_to(ui, &output, cursor, None);
                    }
                    // Scrolling goes half a page past the last line.
                    ui.add_space(behind.viewport.height() / 2.0);
                    (output, behind, went)
                })
                .inner
        })
        .inner;

    if output.response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.text.leave_editor = true;
        ui.ctx().request_repaint();
    }

    // Diagnostic hover: the messages of the diagnostics under the pointer.
    // Only over text: `cursor_from_pos` snaps blank space to the nearest row
    // end, which would report what's there.
    let over_text = output
        .response
        .hover_pos()
        .map(|pos| pos - output.galley_pos)
        .filter(|rel| {
            let rel = rel.to_pos2();
            output.galley.rows.iter().any(|r| r.rect().contains(rel))
        });
    if let Some(rel) = over_text {
        let ch = output.galley.cursor_from_pos(rel).index.0;
        let messages = messages_at(&file_diags, char_to_byte(&buf, ch));
        if !messages.is_empty() {
            output
                .response
                .response
                .clone()
                .on_hover_text(shown(ui, messages.join("\n")));
        }
    }

    let mut range = output.cursor_range;
    let mut store = false;
    let mut edited = false;
    if output.response.changed()
        && let Some(doc) = ws.doc(&path)
        && doc.text() != buf
    {
        // A CRLF file keeps CRLF: the buffer is repaired in place, so it stays
        // byte-identical to the document and needs no offset mapping.
        let cursor = range.map_or(0, |r| r.primary.index.0);
        let (fixed, at) = keep_crlf(doc.text(), &buf, cursor);
        if fixed != buf {
            buf = fixed;
            if range.is_some() {
                range = Some(CCursorRange::one(CCursor::new(at)));
                store = true;
            }
        }
        edited = doc.text() != buf;
    }
    // No cursor rests between a "\r" and its "\n" (where End, a click past
    // the line end or Left from the next line put it, as egui draws "\r" with
    // no width): an edit there would split the pair. It moves before the "\r",
    // or past the "\n" when Right moved it in.
    if let Some(r) = range
        && newline_style(&buf) == "\r\n"
    {
        let forward = ui.input(|i| i.key_pressed(egui::Key::ArrowRight));
        let snapped = CCursorRange {
            primary: off_crlf(&buf, r.primary, forward),
            secondary: off_crlf(&buf, r.secondary, forward),
            ..r
        };
        if snapped != r {
            range = Some(snapped);
            store = true;
        }
    }
    // Unfocused (e.g. while a form field is being typed in), the caret is where it was left:
    // known so edits made elsewhere can move it, but it does not drive the selection.
    let caret = range.or_else(|| output.state.cursor.char_range());
    if store {
        let mut state = output.state.clone();
        state.cursor.set_char_range(range);
        state.store(ui.ctx(), id);
    }
    let byte_of = |r: CCursorRange| (path.clone(), char_to_byte(&buf, r.primary.index.0));
    app.cursor = range.map(byte_of);
    app.caret = caret.map(byte_of);
    if went {
        app.turn_to(&path);
    }
    if edited {
        app.typing_into(&path, id);
        app.changed_in(vec![path.clone()]);
        let mut edits = Vec::new();
        if let Some(ws) = app.ws.as_mut()
            && let Some(doc) = ws.doc_mut(&path)
        {
            edits.extend(diff_edit(doc.text(), &buf));
            doc.set_text(buf, EditKind::Typing, now);
            ws.edited(now);
        }
        // The caret is already in the new text; the selection moves with its entry.
        app.follow_edits(&path, &edits, false);
    }

    if let Some(range) = range {
        app.note_selection(&path, range);
    }
    complete::show_in_editor(app, ui, &path, &output, range, behind.viewport);
    find::mark(app, &behind, &output.galley, output.galley_pos, &theme);
    let frame = gutter::EditorFrame {
        path: &path,
        galley: &output.galley,
        galley_pos: output.galley_pos,
        caret: caret.map(|r| r.primary),
        caret_byte: app.caret_byte(),
        gutter: gutter_rect,
        theme: &theme,
        font: &font,
    };
    let Some(ws) = app.ws.as_mut() else { return };
    let Some(doc) = ws.doc(&path) else { return };
    let markers = gutter::markers(ws.diagnostics(), &path, app.gutter.line_starts(&path, doc));
    let Some(doc) = ws.doc_mut(&path) else { return };
    if let Some(range) = gutter::paint(&mut app.gutter, doc, &markers, &behind, ui, &frame) {
        app.select_text(Selection {
            file: path.clone(),
            range,
        });
    }
}

/// `c`, or the nearest position outside the `"\r\n"` it splits: before the
/// `"\r"`, or after the `"\n"` when `forward`.
fn off_crlf(text: &str, c: CCursor, forward: bool) -> CCursor {
    let b = char_to_byte(text, c.index.0);
    let bytes = text.as_bytes();
    if b == 0 || bytes[b - 1] != b'\r' || bytes.get(b) != Some(&b'\n') {
        return c;
    }
    CCursor::new(if forward {
        c.index.0 + 1
    } else {
        c.index.0 - 1
    })
}

/// The messages of the diagnostics covering `byte`. A range may be stale (from
/// text before the latest edit); comparing offsets is safe either way.
fn messages_at(diags: &[&Diagnostic], byte: usize) -> Vec<String> {
    let Ok(at) = u32::try_from(byte).map(TextSize::new) else {
        return Vec::new();
    };
    diags
        .iter()
        .filter(|d| d.range.contains(at) || (d.range.is_empty() && d.range.start() == at))
        .map(|d| describe(d))
        .collect()
}
