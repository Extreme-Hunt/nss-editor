//! Find: the bar above the code editor (Ctrl+F), the marks behind its matches, and the project
//! search in the bottom panel (Ctrl+Shift+F).
//!
//! Matches are computed when the text, the query or the case option changes, not every frame.
//! The current match is the one the editor's caret is at the start of, so it follows edits,
//! clicks and undo like the caret does.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::{Path, PathBuf};

use eframe::egui::accesskit::Live;
use eframe::egui::epaint::RectShape;
use eframe::egui::text::{CCursorRange, CharIndex, LayoutJob, TextFormat};
use eframe::egui::{
    self, Button, Event, EventFilter, Galley, Id, Key, KeyboardShortcut, Modifiers, Pos2, Rect,
    Response, Shape, Stroke, StrokeKind, TextStyle, pos2,
};

use crate::app::{App, Tab};
use crate::highlight::{HighlightTheme, char_to_byte};
use crate::search::{Match, find_all};
use crate::ui::editor;
use crate::ui::focus_ring;
use crate::ui::gutter::Behind;
use crate::ui::style::subheading;

const FIND: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
const FIND_IN_PROJECT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::F);

/// The most results the project search lists.
const MAX_RESULTS: usize = 500;
/// How much of a line a result shows: chars before the match, and in all.
const LEAD: usize = 60;
const SHOWN: usize = 240;
/// Room for "No matches", so the field keeps its width while the count changes.
const COUNT_WIDTH: f32 = 76.0;

/// A query and its field, in the bar or in the project search.
#[derive(Default)]
struct Query {
    text: String,
    match_case: bool,
    /// The field takes the focus, with its text selected, when next drawn.
    take_focus: bool,
    /// Something of the bar or panel had the focus when last drawn. (egui has already taken it
    /// away when Esc arrives.)
    focused: bool,
}

/// The bar above the editor.
#[derive(Default)]
pub(crate) struct FindBar {
    open: bool,
    query: Query,
    /// What `matches` are for: file, document version, query, case option.
    key: Option<(PathBuf, u64, String, bool)>,
    matches: Vec<Match>,
    /// What was selected (chars) in which text (file, version) while an editor last had the
    /// focus: egui drops the selection with the focus, e.g. when the Edit menu opens.
    selection: Option<(PathBuf, u64, Range<usize>)>,
}

impl FindBar {
    pub fn close(&mut self) {
        self.open = false;
        self.query.focused = false;
    }
}

/// The project search in the bottom panel.
#[derive(Default)]
pub(crate) struct ProjectSearch {
    pub open: bool,
    query: Query,
    /// Hash of what `files` are for: the documents' versions, query and case option.
    key: Option<u64>,
    files: Vec<FileHits>,
    /// The result with the focus when last drawn.
    row: Option<usize>,
    /// There are more than `MAX_RESULTS`.
    capped: bool,
}

impl ProjectSearch {
    /// Whether a result has the focus.
    pub fn in_results(&self) -> bool {
        self.open && self.row.is_some()
    }
}

struct FileHits {
    path: PathBuf,
    /// Relative to the project.
    name: String,
    hits: Vec<Hit>,
}

struct Hit {
    bytes: Range<usize>,
    /// 1-based.
    line: usize,
    /// The line around the match, and the match in it.
    text: String,
    mark: Range<usize>,
}

fn bar_field() -> Id {
    Id::unique("find_in_file")
}

fn search_field() -> Id {
    Id::unique("find_in_project")
}

/// Whether the focus is in a find field: its text has its own undo.
pub(crate) fn field_focused(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.has_focus(bar_field()) || m.has_focus(search_field()))
}

impl App {
    /// Ctrl+F, Ctrl+Shift+F, F3 and Esc. Called while no dialog is up.
    pub(crate) fn find_shortcuts(&mut self, ctx: &egui::Context) {
        // With Shift first: `consume_shortcut` ignores extra Shift.
        let (project, file) = ctx.input_mut(|i| {
            let project = i.consume_shortcut(&FIND_IN_PROJECT);
            (project, i.consume_shortcut(&FIND))
        });
        if project {
            self.open_project_search(ctx);
        } else if file {
            self.open_find(ctx);
        }
        let (previous, next) = ctx.input_mut(|i| {
            let previous = i.consume_key(Modifiers::SHIFT, Key::F3);
            (previous, i.consume_key(Modifiers::NONE, Key::F3))
        });
        if (previous || next) && self.active.is_some() {
            if self.find.query.text.is_empty() {
                self.open_find(ctx);
            } else {
                self.open_text();
                self.find.open = true;
                self.find_step(next);
            }
        }
        let escape = |i: &mut egui::InputState| i.consume_key(Modifiers::NONE, Key::Escape);
        // A menu or the completion list closes first.
        if egui::Popup::is_any_open(ctx) || self.complete.is_open(ctx) {
            return;
        }
        if self.search.open && self.search.query.focused && ctx.input_mut(escape) {
            self.close_search(ctx);
        }
        // From the editor too: `cursor` is set while it has the focus.
        let in_editor = self.cursor.is_some();
        if self.find.open && (self.find.query.focused || in_editor) && ctx.input_mut(escape) {
            self.close_find(ctx);
        }
    }

    /// Opens the bar (or goes back to it), with the text selected in the editor.
    pub(crate) fn open_find(&mut self, ctx: &egui::Context) {
        self.open_some_file();
        if self.active.is_none() {
            return;
        }
        self.open_text();
        self.find.open = true;
        self.find.query.take_focus = true;
        if ctx.memory(|m| m.has_focus(bar_field())) {
            return;
        }
        if let Some((text, start)) = self.selected_text() {
            self.find.query.text = text;
            self.find_from(start);
        }
    }

    /// Opens the project search (or goes back to it), with the text selected in the editor.
    pub(crate) fn open_project_search(&mut self, ctx: &egui::Context) {
        if self.ws.is_none() {
            return;
        }
        // It opens over the tab.
        self.drop_over();
        self.search.open = true;
        self.search.query.take_focus = true;
        if ctx.memory(|m| m.has_focus(search_field())) {
            return;
        }
        if let Some((text, _)) = self.selected_text() {
            self.search.query.text = text;
        }
    }

    /// The text selected in the active editor, when it is within one line, and where it starts.
    fn selected_text(&self) -> Option<(String, usize)> {
        let doc = self.ws.as_ref()?.doc(self.active.as_ref()?)?;
        let (path, version, chars) = self.find.selection.as_ref()?;
        if path != doc.path() || *version != doc.version() {
            return None;
        }
        let text = doc.text();
        let [start, end] = [chars.start, chars.end].map(|c| char_to_byte(text, c));
        // The caret went elsewhere since (a click in the outline).
        if !self.caret_byte().is_some_and(|c| c == start || c == end) {
            return None;
        }
        let selected = &text[start..end];
        (!selected.is_empty() && !selected.contains(['\r', '\n']))
            .then(|| (selected.to_string(), start))
    }

    /// Notes what is selected in `path`'s focused editor.
    pub(crate) fn note_selection(&mut self, path: &Path, range: CCursorRange) {
        let version = self
            .ws
            .as_ref()
            .and_then(|ws| ws.doc(path))
            .map(|d| d.version());
        let [from, to] = range.sorted_cursors();
        self.find.selection = version.map(|v| (path.to_path_buf(), v, from.index.0..to.index.0));
    }

    fn close_find(&mut self, ctx: &egui::Context) {
        self.find.close();
        self.refresh_matches();
        match self.current_match() {
            Some(i) => self.go_to_match(i, true),
            None => self.focus_editor(ctx),
        }
    }

    fn close_search(&mut self, ctx: &egui::Context) {
        self.search.open = false;
        self.search.query.focused = false;
        self.focus_editor(ctx);
    }

    fn focus_editor(&self, ctx: &egui::Context) {
        if self.tab() == Tab::Text
            && let Some(path) = &self.active
        {
            ctx.memory_mut(|m| m.request_focus(editor::id(path)));
        }
    }

    /// Recomputes the active file's matches when the text or the query changed.
    fn refresh_matches(&mut self) {
        let doc = self
            .active
            .as_ref()
            .and_then(|path| self.ws.as_ref()?.doc(path));
        let Some(doc) = doc else {
            self.find.key = None;
            self.find.matches.clear();
            return;
        };
        let q = &self.find.query;
        let fresh = self
            .find
            .key
            .as_ref()
            .is_some_and(|(path, version, text, case)| {
                path == doc.path()
                    && *version == doc.version()
                    && *text == q.text
                    && *case == q.match_case
            });
        if !fresh {
            self.find.matches = find_all(doc.text(), &q.text, q.match_case, usize::MAX);
            self.find.key = Some((
                doc.path().to_path_buf(),
                doc.version(),
                q.text.clone(),
                q.match_case,
            ));
        }
    }

    /// Where the caret is, or is about to go (a move is carried out when the editor is drawn).
    fn caret_or_pending(&self) -> usize {
        match (&self.pending_cursor, &self.active) {
            (Some((file, byte)), Some(active)) if file == active => *byte,
            _ => self.caret_byte().unwrap_or(0),
        }
    }

    /// The match the caret is at the start of. The matches must be fresh.
    fn current_match(&self) -> Option<usize> {
        let caret = self.caret_or_pending();
        self.find
            .matches
            .binary_search_by_key(&caret, |m| m.bytes.start)
            .ok()
    }

    /// Goes to the next or previous match, around the ends.
    fn find_step(&mut self, next: bool) {
        self.refresh_matches();
        let caret = self.caret_or_pending();
        let found = &self.find.matches;
        if found.is_empty() {
            return;
        }
        let i = if next {
            found.partition_point(|m| m.bytes.start <= caret) % found.len()
        } else {
            let before = found.partition_point(|m| m.bytes.start < caret);
            before.checked_sub(1).unwrap_or(found.len() - 1)
        };
        self.go_to_match(i, false);
    }

    /// Goes to the first match at or after `byte` (around the end), if there is one.
    fn find_from(&mut self, byte: usize) {
        self.refresh_matches();
        let found = &self.find.matches;
        if !found.is_empty() {
            let i = found.partition_point(|m| m.bytes.start < byte) % found.len();
            self.go_to_match(i, false);
        }
    }

    /// Selects match `i` in the editor and scrolls to it.
    fn go_to_match(&mut self, i: usize, focus: bool) {
        if let (Some(path), Some(m)) = (self.active.clone(), self.find.matches.get(i)) {
            let bytes = m.bytes.clone();
            self.select_bytes(path, bytes, focus);
        }
    }

    fn select_bytes(&mut self, path: PathBuf, bytes: Range<usize>, focus: bool) {
        self.pending_cursor = Some((path.clone(), bytes.start));
        self.pending_anchor = Some((path, bytes.end));
        self.pending_focus = focus;
    }
}

/// Takes the key press that clicked a button away, before the editor gets the focus and would
/// type it.
fn swallow_press(ui: &egui::Ui) {
    ui.input_mut(|i| {
        i.events.retain(|e| {
            !matches!(
                e,
                Event::Text(_)
                    | Event::Key {
                        key: Key::Enter | Key::Space,
                        ..
                    }
            )
        });
    });
}

/// The query field; true when its text changed. It leaves `after` for what follows it.
fn query_field(ui: &mut egui::Ui, query: &mut Query, id: Id, name: &str, after: f32) -> bool {
    let width = (ui.available_width() - after).max(60.0);
    let edit = egui::TextEdit::singleline(&mut query.text)
        .id(id)
        .hint_text(name)
        .desired_width(width);
    let output = edit.show(ui);
    ui.ctx()
        .accesskit_node_builder(id, |n| n.set_label(name.to_string()));
    if std::mem::take(&mut query.take_focus) {
        output.response.request_focus();
        let mut state = output.state;
        let all = output.galley.begin()..output.galley.end();
        state
            .cursor
            .set_char_range(Some(CCursorRange::two(all.start, all.end)));
        state.store(ui.ctx(), id);
    }
    query.focused = output.response.has_focus();
    output.response.changed()
}

/// A small button that is a sign, with a name for everyone who can't see it or knows no better.
fn sign(ui: &mut egui::Ui, query: &mut Query, button: Button, name: &str, hint: &str) -> Response {
    let r = ui.add(button);
    ui.ctx()
        .accesskit_node_builder(r.id, |n| n.set_label(name.to_string()));
    query.focused |= r.has_focus();
    r.on_hover_text(hint)
}

fn case_button(ui: &mut egui::Ui, query: &mut Query) -> bool {
    let button = Button::selectable(query.match_case, "Aa");
    let clicked = sign(ui, query, button, "Match case", "Match case").clicked();
    query.match_case ^= clicked;
    clicked
}

/// The number of matches; read out as it changes.
fn count_label(ui: &mut egui::Ui, text: &str) {
    let r = ui.weak(text);
    ui.ctx()
        .accesskit_node_builder(r.id, |n| n.set_live(Live::Polite));
    ui.add_space(COUNT_WIDTH - r.rect.width());
}

/// The width the texts take as buttons and labels in a row.
fn row_width(ui: &egui::Ui, buttons: &[&str]) -> f32 {
    let font = TextStyle::Button.resolve(ui.style());
    let s = ui.spacing();
    let (pad, gap) = (2.0 * s.button_padding.x, s.item_spacing.x);
    buttons
        .iter()
        .map(|t| {
            let galley = ui.painter().layout_no_wrap(
                (*t).to_string(),
                font.clone(),
                ui.visuals().text_color(),
            );
            (galley.size().x + pad).max(s.interact_size.y) + gap
        })
        .sum()
}

/// The bar, while open. Call right above the editor.
pub(crate) fn bar(app: &mut App, ui: &mut egui::Ui) {
    if !app.find.open {
        return;
    }
    app.refresh_matches();
    // Before the field sees it: Enter would take the focus away.
    let step = ui
        .memory(|m| m.has_focus(bar_field()))
        .then(|| {
            ui.input_mut(|i| {
                if i.consume_key(Modifiers::SHIFT, Key::Enter) {
                    Some(false)
                } else {
                    i.consume_key(Modifiers::NONE, Key::Enter).then_some(true)
                }
            })
        })
        .flatten();
    if let Some(next) = step {
        app.find_step(next);
    }
    let count = match (app.current_match(), app.find.matches.len()) {
        _ if app.find.query.text.is_empty() => String::new(),
        (_, 0) => "No matches".to_string(),
        (Some(i), n) => format!("{} of {n}", i + 1),
        (None, 1) => "1 match".to_string(),
        (None, n) => format!("{n} matches"),
    };
    let builder = egui::UiBuilder::new().accessibility_label("Find in file");
    ui.scope_builder(builder, |ui| {
        ui.horizontal(|ui| {
            let after = row_width(ui, &["↑", "↓", "Aa", "×"])
                + row_width(ui, &[&count]).max(COUNT_WIDTH)
                + 2.0 * ui.spacing().item_spacing.x;
            let query = &mut app.find.query;
            let mut changed = query_field(ui, query, bar_field(), "Find", after);
            count_label(ui, &count);
            let any = !app.find.matches.is_empty();
            let mut arrow = |text: &str, name: &str, keys: &str| {
                ui.add_enabled_ui(any, |ui| {
                    sign(
                        ui,
                        query,
                        Button::new(text),
                        name,
                        &format!("{name} ({keys})"),
                    )
                    .clicked()
                })
                .inner
            };
            let previous = arrow("↑", "Previous match", "Shift+F3");
            let next = arrow("↓", "Next match", "F3");
            changed |= case_button(ui, query);
            let close = sign(ui, query, Button::new("×"), "Close find", "Close (Esc)").clicked();
            if changed {
                app.find_from(app.caret_or_pending());
                ui.ctx().request_repaint();
            }
            if previous || next {
                app.find_step(next);
                ui.ctx().request_repaint();
            }
            if close {
                swallow_press(ui);
                app.close_find(ui.ctx());
            }
        });
    });
    ui.add_space(ui.spacing().item_spacing.y);
}

/// Marks the matches in the visible rows of the editor's `galley`, the current one stronger.
pub(crate) fn mark(
    app: &mut App,
    behind: &Behind,
    galley: &Galley,
    galley_pos: Pos2,
    theme: &HighlightTheme,
) {
    if !app.find.open {
        return;
    }
    app.refresh_matches();
    let current = app.current_match();
    let found = &app.find.matches;
    let view = behind.viewport.translate(-galley_pos.to_vec2());
    let mut shapes = Vec::new();
    let mut row_start = 0;
    for row in &galley.rows {
        let start = row_start;
        row_start += row.char_count_including_newline().0;
        let y = row.rect().y_range();
        if y.max < view.min.y {
            continue;
        }
        if y.min > view.max.y {
            break;
        }
        // The code does not wrap and a query has no line break: a match is within one row.
        let first = found.partition_point(|m| m.chars.start < start);
        for (i, m) in found.iter().enumerate().skip(first) {
            if m.chars.start >= row_start {
                break;
            }
            let x = |char: usize| row.pos.x + row.x_offset(CharIndex(char - start));
            let (left, right) = (x(m.chars.start), x(m.chars.end));
            if right < view.min.x || left > view.max.x {
                continue;
            }
            let rect = Rect::from_min_max(pos2(left, y.min), pos2(right, y.max));
            let stroke = if current == Some(i) {
                Stroke::new(2.0, theme.find_current)
            } else {
                Stroke::new(1.0, theme.find_outline)
            };
            shapes.push(Shape::Rect(RectShape::new(
                rect.translate(galley_pos.to_vec2()).expand(1.0),
                2.0,
                theme.find_match,
                stroke,
                StrokeKind::Inside,
            )));
        }
    }
    behind.set_matches(shapes);
}

/// The result for the match `bytes` of `text`, on line `line`.
fn hit(text: &str, bytes: Range<usize>, line: usize) -> Hit {
    let line_start = text[..bytes.start].rfind('\n').map_or(0, |i| i + 1);
    let before = text[line_start..bytes.start].trim_start();
    // Far into a long line, from a little before the match.
    let skip = before.chars().count().saturating_sub(LEAD);
    let cut = before
        .char_indices()
        .nth(skip)
        .map_or(before.len(), |(i, _)| i);
    let mut shown = String::from(if skip > 0 { "…" } else { "" });
    shown.push_str(&before[cut..]);
    let mark = shown.len()..shown.len() + bytes.len();
    shown.push_str(&text[bytes.clone()]);
    let rest = text[bytes.end..].split(['\r', '\n']).next().unwrap_or("");
    let room = SHOWN.saturating_sub(shown.chars().count());
    match rest.char_indices().nth(room) {
        Some((end, _)) => {
            shown.push_str(&rest[..end]);
            shown.push('…');
        }
        None => shown.push_str(rest.trim_end()),
    }
    Hit {
        bytes,
        line,
        text: shown,
        mark,
    }
}

/// Searches the project again when a text or the query changed.
fn refresh_results(app: &mut App) {
    let Some(ws) = &app.ws else {
        app.search.files.clear();
        app.search.key = None;
        return;
    };
    let query = &app.search.query;
    let docs: Vec<(&Path, &crate::document::Document)> =
        ws.files().filter_map(|f| Some((f, ws.doc(f)?))).collect();
    let mut h = DefaultHasher::new();
    (&query.text, query.match_case).hash(&mut h);
    for (_, doc) in &docs {
        doc.version().hash(&mut h);
    }
    let key = Some(h.finish());
    if app.search.key == key {
        return;
    }
    let mut files = Vec::new();
    let mut room = MAX_RESULTS;
    let mut capped = false;
    for (path, doc) in docs {
        let text = doc.text();
        // One more than there is room for: whether there are more.
        let mut found = find_all(text, &query.text, query.match_case, room + 1);
        if found.len() > room {
            capped = true;
            found.truncate(room);
        }
        room -= found.len();
        if !found.is_empty() {
            let (mut line, mut counted) = (1, 0);
            let hits = found.into_iter().map(|m| {
                line += text[counted..m.bytes.start].matches('\n').count();
                counted = m.bytes.start;
                hit(text, m.bytes, line)
            });
            let rel = path.strip_prefix(ws.root()).unwrap_or(path);
            files.push(FileHits {
                path: path.to_path_buf(),
                name: rel.to_string_lossy().replace('\\', "/"),
                hits: hits.collect(),
            });
        }
        if capped {
            break;
        }
    }
    app.search.files = files;
    app.search.capped = capped;
    app.search.key = key;
}

/// What the search found, in words.
fn summary(search: &ProjectSearch) -> String {
    if search.query.text.is_empty() {
        return String::new();
    }
    if search.capped {
        return format!("First {MAX_RESULTS} matches");
    }
    let (hits, files) = (
        search.files.iter().map(|f| f.hits.len()).sum::<usize>(),
        search.files.len(),
    );
    let s = |n: usize| if n == 1 { "" } else { "s" };
    match hits {
        0 => "No matches".to_string(),
        n => format!("{n} in {files} file{}", s(files)),
    }
}

/// A result's line: its number, and its text with the match marked.
fn hit_job(ui: &egui::Ui, hit: &Hit, digits: usize, theme: &HighlightTheme) -> LayoutJob {
    let font_id = TextStyle::Monospace.resolve(ui.style());
    let format = |color| TextFormat {
        font_id: font_id.clone(),
        color,
        ..Default::default()
    };
    let plain = format(ui.visuals().text_color());
    let marked = TextFormat {
        background: theme.find_match,
        underline: Stroke::new(1.0, theme.find_current),
        ..format(ui.visuals().strong_text_color())
    };
    let number = format(ui.visuals().weak_text_color());
    let mut job = LayoutJob::default();
    job.append(&format!("{:>digits$}  ", hit.line), 0.0, number);
    job.append(&hit.text[..hit.mark.start], 0.0, plain.clone());
    job.append(&hit.text[hit.mark.clone()], 0.0, marked);
    job.append(&hit.text[hit.mark.end..], 0.0, plain);
    job
}

/// The result Enter or Down in the field, or Up and Down in the results, go to. Up from the
/// first is back in the field.
fn move_to(app: &mut App, ui: &egui::Ui) -> Option<usize> {
    let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
    if ui.memory(|m| m.has_focus(search_field())) {
        return (pressed(Key::Enter) | pressed(Key::ArrowDown)).then_some(0);
    }
    let row = app.search.row?;
    if pressed(Key::ArrowDown) {
        let last = app.search.files.iter().map(|f| f.hits.len()).sum::<usize>();
        return Some((row + 1).min(last.saturating_sub(1)));
    }
    if pressed(Key::ArrowUp) {
        app.search.query.take_focus = row == 0;
        return row.checked_sub(1);
    }
    None
}

/// The project search: the query and its results, by file. Enter in the field goes to the first.
pub(crate) fn search_panel(app: &mut App, ui: &mut egui::Ui) {
    let builder = egui::UiBuilder::new().accessibility_label("Find in project");
    ui.scope_builder(builder, |ui| {
        let target = move_to(app, ui);
        let mut close = false;
        ui.horizontal(|ui| {
            ui.label(subheading("Find in project"));
            let count = summary(&app.search);
            let after = row_width(ui, &["Aa", "×"])
                + row_width(ui, &[&count]).max(COUNT_WIDTH)
                + 2.0 * ui.spacing().item_spacing.x;
            let query = &mut app.search.query;
            let changed = query_field(ui, query, search_field(), "Find in project", after);
            count_label(ui, &count);
            if changed | case_button(ui, query) {
                // The count beside the field is of the query before.
                ui.ctx().request_repaint();
            }
            close = sign(ui, query, Button::new("×"), "Close search", "Close (Esc)").clicked();
        });
        refresh_results(app);
        let theme = HighlightTheme::of(ui.visuals());
        let mut open = None;
        let mut focused = None;
        egui::ScrollArea::vertical()
            .id_salt("find_results")
            .auto_shrink(false)
            .show(ui, |ui| {
                let mut n = 0;
                for file in &app.search.files {
                    ui.horizontal(|ui| {
                        ui.label(subheading(&file.name));
                        ui.weak(format!("({})", file.hits.len()));
                    });
                    let last = file.hits.last().map_or(1, |h| h.line);
                    let digits = last.ilog10() as usize + 1;
                    for hit in &file.hits {
                        let job = hit_job(ui, hit, digits, &theme);
                        let row = ui.add(Button::selectable(false, job).truncate());
                        let name = format!("{}: {}", hit.line, hit.text);
                        ui.ctx()
                            .accesskit_node_builder(row.id, |n| n.set_label(name));
                        if target == Some(n) {
                            row.request_focus();
                        }
                        focus_ring(ui, &row);
                        if row.has_focus() {
                            focused = Some(n);
                            // Up and Down are `move_to`'s.
                            let filter = EventFilter {
                                vertical_arrows: true,
                                ..Default::default()
                            };
                            ui.memory_mut(|m| m.set_focus_lock_filter(row.id, filter));
                        }
                        n += 1;
                        if row.clicked() {
                            open = Some((file.path.clone(), hit.bytes.clone()));
                        }
                    }
                }
                if app.search.capped {
                    ui.weak(format!(
                        "Only the first {MAX_RESULTS} matches are listed. A longer text finds fewer."
                    ));
                }
            });
        app.search.query.focused |= focused.is_some();
        app.search.row = focused;
        if let Some((path, bytes)) = open {
            swallow_press(ui);
            app.open_text();
            app.open_file(&path);
            app.select_bytes(path, bytes, true);
        } else if close {
            swallow_press(ui);
            app.close_search(ui.ctx());
        }
    });
}
