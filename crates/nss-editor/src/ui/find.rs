//! Find: the bar above the code editor (Ctrl+F), the marks behind its matches, and the page that
//! searches the project (Ctrl+Shift+F). That page only shows: the entry beside a match is changed
//! where "Open in Text" or "Show in Menu" leads.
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
    self, Button, Event, Galley, Id, Key, KeyboardShortcut, Modifiers, Pos2, Rect, Response,
    RichText, Sense, Shape, Stroke, StrokeKind, TextStyle, UiBuilder, Vec2, pos2, vec2,
};
use nss_model::Entry;
use nss_model::ast::PropValue;
use nss_model::form::fields_for;
use nss_model::literal::{LiteralValue, literal_value};
use nss_model::locate::entry_at;
use nss_model::outline::{as_label, entry_label};
use nss_model::project::relative;
use nss_preview::shown_title;
use rowan::TextSize;

use crate::app::{App, Selection, Tab};
use crate::highlight::{HighlightTheme, char_to_byte};
use crate::search::{Match, find_all};
use crate::ui::direction::{by_direction, in_field};
use crate::ui::editor;
use crate::ui::gutter::Behind;
use crate::ui::inspector;
use crate::ui::over::{self, INSET, Item, MARGIN, Next, Over, Rows, row_id};
use crate::ui::preview::Picture;
use crate::ui::shown_name;
use crate::ui::style::{palette, subheading};
use crate::ui::text_tab::small_menu;

const FIND: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
const FIND_IN_PROJECT: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::F);

/// The most results the project search lists.
const MAX_RESULTS: usize = 500;
/// How much of a line a result shows: chars before the match, and in all.
const LEAD: usize = 60;
const SHOWN: usize = 240;
/// The page, its field and its lists.
pub(crate) const PAGE: &str = "Find";
const FIELD: &str = "Find in the whole project";
const FILES: &str = "Files with matches";
const MATCHES: &str = "Matches";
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

/// The search of the project. It stays when its page is closed, for the next time.
#[derive(Default)]
pub(crate) struct ProjectSearch {
    query: Query,
    /// Hash of what `files` are for: the documents' versions, query and case option.
    key: Option<u64>,
    /// The text and the case option `files` are for.
    searched: (String, bool),
    files: Vec<FileHits>,
    /// There are more than `MAX_RESULTS`.
    capped: bool,
    /// The file whose matches are listed; `None`: all of them.
    file: Option<PathBuf>,
    /// The chosen match, by its place in the list.
    chosen: usize,
    /// The entry the chosen match is in, and what that was worked out for.
    found: Option<(FoundFor, Option<Found>)>,
    picture: Option<Picture>,
    /// The column that shows in a narrow window.
    step: Step,
    /// The column whose chosen row gets the focus once it is drawn.
    focus: Option<Step>,
    /// Scroll to the chosen match.
    reveal: bool,
}

impl ProjectSearch {
    /// Another project was opened: what was found is not of it.
    pub fn forget(&mut self) {
        let query = std::mem::take(&mut self.query);
        *self = ProjectSearch {
            query,
            ..Default::default()
        };
    }

    /// The matches that are listed, each with its file.
    fn listed(&self) -> impl Iterator<Item = (&FileHits, &Hit)> {
        let of_file = |f: &&FileHits| self.file.as_ref().is_none_or(|file| *file == f.path);
        let files = self.files.iter().filter(of_file);
        files.flat_map(|f| f.hits.iter().map(move |hit| (f, hit)))
    }

    fn chosen_place(&self) -> Option<(PathBuf, usize)> {
        let (file, hit) = self.listed().nth(self.chosen)?;
        Some((file.path.clone(), hit.bytes.start))
    }

    /// The place in the list of the match nearest to `byte` in `file`; the first when it has none.
    fn nearest(&self, file: &Path, byte: usize) -> usize {
        let of_file = self.listed().enumerate();
        let of_file = of_file.filter(|(_, (f, _))| f.path == file);
        let nearest = of_file.min_by_key(|(_, (_, hit))| hit.bytes.start.abs_diff(byte));
        nearest.map_or(0, |(i, _)| i)
    }
}

/// The search, the preview's build, and the file and place of a match.
type FoundFor = (u64, u64, PathBuf, usize);

/// The columns of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Step {
    #[default]
    Files,
    Matches,
    Entry,
}

const STEPS: [Step; 3] = [Step::Files, Step::Matches, Step::Entry];

/// The entry a match is in, as the page shows it.
struct Found {
    sel: Selection,
    entry: Entry,
    name: String,
    /// The menus around it.
    path: Option<String>,
    /// Its properties, by their names in the form.
    fields: Vec<(String, String)>,
    /// The text of one that has no properties.
    written: Option<String>,
    /// The tab with a list that has it; `None`: only the text.
    tab: Option<Tab>,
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

/// Whether the focus is in the bar's field: its text has its own undo.
pub(crate) fn field_focused(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.has_focus(bar_field()))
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

    /// Opens the page that searches the project (or goes back to its field), with the text selected
    /// in the editor.
    pub(crate) fn open_project_search(&mut self, ctx: &egui::Context) {
        if self.ws.is_none() {
            return;
        }
        self.search.query.take_focus = true;
        self.search.step = Step::Files;
        if matches!(self.over, Some(Over::Find)) {
            return;
        }
        self.drop_over();
        // From the text it was opened with a key or a button that takes the focus.
        let editor = self.active.as_deref().map(editor::id);
        let opener = editor.filter(|_| self.tab() == Tab::Text);
        let opener = opener.or_else(|| ctx.memory(|m| m.focused()));
        if let Some((text, _)) = self.selected_text() {
            self.search.query.text = text;
        }
        self.open_over(Over::Find, opener);
        ctx.request_repaint();
    }

    /// Whether the page that searches the project is open.
    pub(crate) fn is_finding(&self) -> bool {
        matches!(self.over, Some(Over::Find))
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
        // The caret went elsewhere since (a click on a problem).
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

    pub(crate) fn select_bytes(&mut self, path: PathBuf, bytes: Range<usize>, focus: bool) {
        self.pending_cursor = Some((path.clone(), bytes.start));
        self.pending_anchor = Some((path, bytes.end));
        self.pending_focus = focus;
    }
}

/// Takes the key press that clicked a button away, before the editor gets the focus and would
/// type it.
pub(crate) fn swallow_press(ui: &egui::Ui) {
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
    let mut layouter = in_field(egui::FontSelection::Default);
    let edit = egui::TextEdit::singleline(&mut query.text)
        .layouter(&mut layouter)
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
    // An edit keeps the place in the list, another search starts at its top.
    let searched = (query.text.clone(), query.match_case);
    let same = app.search.searched == searched;
    let before = app.search.chosen_place().filter(|_| same);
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
            files.push(FileHits {
                path: path.to_path_buf(),
                name: relative(ws.root(), path),
                hits: hits.collect(),
            });
        }
        if capped {
            break;
        }
    }
    let search = &mut app.search;
    search.files = files;
    search.capped = capped;
    search.key = key;
    search.searched = searched;
    let still = |file: &mut PathBuf| !search.files.iter().any(|f| f.path == *file);
    search.file.take_if(still);
    search.chosen = before.map_or(0, |(file, byte)| search.nearest(&file, byte));
    search.reveal = true;
}

/// What the search found, in words.
fn summary(search: &ProjectSearch) -> String {
    let s = |n: usize| if n == 1 { "" } else { "es" };
    if search.query.text.is_empty() {
        return "Matches".into();
    }
    if let Some(of) = search
        .files
        .iter()
        .find(|f| Some(&f.path) == search.file.as_ref())
    {
        let n = of.hits.len();
        return format!("{n} match{} in {}", s(n), of.name);
    }
    if search.capped {
        return format!("First {MAX_RESULTS} matches");
    }
    match (search.listed().count(), search.files.len()) {
        (0, _) => "No matches".to_string(),
        (n, 1) => format!("{n} match{} in 1 file", s(n)),
        (n, files) => format!("{n} matches in {files} files"),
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
    let look = palette(ui.visuals());
    let plain = format(look.text);
    let marked = TextFormat {
        background: theme.find_match,
        underline: Stroke::new(1.0, theme.find_current),
        ..format(ui.visuals().strong_text_color())
    };
    let mut job = LayoutJob::default();
    job.append(&format!("{:>digits$}  ", hit.line), 0.0, format(look.muted));
    job.append(&hit.text[..hit.mark.start], 0.0, plain.clone());
    job.append(&hit.text[hit.mark.clone()], 0.0, marked);
    job.append(&hit.text[hit.mark.end..], 0.0, plain);
    by_direction(job)
}

/// One step back: in a narrow window to the column before, else out of the page.
pub(crate) fn back(app: &mut App, narrow: bool) -> Next {
    let to = match app.search.step {
        Step::Entry if narrow => Step::Matches,
        Step::Matches if narrow => Step::Files,
        _ => return Next::Leave,
    };
    app.search.step = to;
    app.search.focus = Some(to);
    app.search.reveal = true;
    Next::Stay(Over::Find)
}

/// What a frame of the page asks for.
enum Go {
    Text,
    /// To the entry, in this tab.
    Show(Tab),
}

/// The page: the search and the files, the matches, and the entry of the chosen one. Enter in the
/// field goes to the first match, and on a match opens it in the text.
pub(crate) fn page(app: &mut App, ui: &mut egui::Ui) -> Next {
    if ui.input_mut(|i| i.consume_shortcut(&FIND_IN_PROJECT)) {
        app.search.query.take_focus = true;
        app.search.step = Step::Files;
    }
    keys_between(app, ui);
    refresh_results(app);
    let width = ui.available_width();
    let share = |share: f32, least: f32, most: f32| (width * share).clamp(least, most);
    let widths = [share(0.28, 230.0, 360.0), share(0.383, 340.0, 560.0)];
    let mut go = None;
    let step = app.search.step as usize;
    over::columns(ui, &widths, step, |ui, i| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        match STEPS[i] {
            Step::Files => query_and_files(app, ui),
            Step::Matches => {
                if matches(app, ui) {
                    go = Some(Go::Text);
                }
            }
            Step::Entry => {
                if let Some(asked) = entry(app, ui) {
                    go = Some(asked);
                }
            }
        }
    });
    let chosen = app.search.listed().nth(app.search.chosen);
    let Some((path, bytes)) = chosen.map(|(f, hit)| (f.path.clone(), hit.bytes.clone())) else {
        return Next::Stay(Over::Find);
    };
    match go {
        None => return Next::Stay(Over::Find),
        Some(Go::Text) => {
            swallow_press(ui);
            app.open_text();
            app.open_file(&path);
            app.select_bytes(path, bytes, true);
        }
        Some(Go::Show(tab)) => {
            if let Some(sel) = found(app).map(|f| f.sel.clone()) {
                app.set_tab(tab);
                app.click_row(sel, false);
            }
        }
    }
    Next::Done
}

/// Enter or Down in the field go to the matches, and Up from the first match is back in the field.
fn keys_between(app: &mut App, ui: &egui::Ui) {
    let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
    let search = &mut app.search;
    if ui.memory(|m| m.has_focus(search_field())) {
        if (pressed(Key::Enter) | pressed(Key::ArrowDown)) && search.listed().next().is_some() {
            search.chosen = 0;
            (search.step, search.focus) = (Step::Matches, Some(Step::Matches));
        }
    } else if ui.memory(|m| m.has_focus(row_id(MATCHES, 0))) && pressed(Key::ArrowUp) {
        search.query.take_focus = true;
        search.step = Step::Files;
    }
}

fn query_and_files(app: &mut App, ui: &mut egui::Ui) {
    let place = egui::Frame::new().inner_margin(egui::Margin::symmetric(18, 12));
    place.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        over::field_label(ui, FIELD);
        let query = &mut app.search.query;
        let changed = query_field(ui, query, search_field(), FIELD, 0.0);
        if changed | ui.checkbox(&mut query.match_case, "Match case").changed() {
            // The matches are of the query before.
            ui.ctx().request_repaint();
        }
    });
    let search = &mut app.search;
    if search.files.is_empty() {
        // A narrow window doesn't have the matches beside it.
        if over::is_narrow(ui.ctx()) {
            note(ui, nothing(search));
        }
        return;
    }
    // One file goes without saying that it is all.
    let all = usize::from(search.files.len() > 1);
    let total: usize = search.files.iter().map(|f| f.hits.len()).sum();
    let counted = |title, hits: usize| Item {
        title,
        name: String::from(title),
        description: match hits {
            1 => "1 match".into(),
            n => format!("{n} matches"),
        },
        aside: Some(hits.to_string()),
        ..Item::default()
    };
    let mut items = Vec::new();
    if all == 1 {
        items.push(counted("All files", total));
    }
    items.extend(search.files.iter().map(|f| counted(&f.name, f.hits.len())));
    let chosen = search
        .files
        .iter()
        .position(|f| Some(&f.path) == search.file.as_ref());
    let chosen = chosen.map_or(0, |i| i + all);
    let focus = search.focus.take_if(|f| *f == Step::Files).is_some();
    let did = over::list(ui, FILES, &items, Some(chosen), focus);
    if let Some(i) = did.chosen {
        let file = i.checked_sub(all).map(|i| search.files[i].path.clone());
        search.file = file;
        (search.chosen, search.reveal) = (0, true);
        ui.ctx().request_repaint();
    }
    if did.click || did.enter {
        search.step = Step::Matches;
        search.focus = did.enter.then_some(Step::Matches);
        ui.ctx().request_repaint();
    }
}

/// Why there are no matches.
fn nothing(search: &ProjectSearch) -> &'static str {
    match search.query.text.is_empty() {
        true => {
            "Type what to look for. All files of the project are searched, also those that Shell doesn't read."
        }
        false => "No file of the project has this text.",
    }
}

fn note(ui: &mut egui::Ui, text: &str) {
    let muted = palette(ui.visuals()).muted;
    let place = egui::Frame::new().inner_margin(egui::Margin::symmetric(18, 4));
    place.show(ui, |ui| ui.label(RichText::new(text).color(muted)));
}

/// The matches; whether the chosen one is to be opened.
fn matches(app: &mut App, ui: &mut egui::Ui) -> bool {
    over::column_heading(ui, "");
    let heading = ui.min_rect().shrink2(vec2(INSET + MARGIN, 0.0));
    let middle = UiBuilder::new()
        .max_rect(heading)
        .layout(egui::Layout::left_to_right(egui::Align::Center));
    let count = ui
        .new_child(middle)
        .add(egui::Label::new(subheading(summary(&app.search))).truncate());
    ui.ctx()
        .accesskit_node_builder(count.id, |n| n.set_live(Live::Polite));
    if app.search.capped {
        let text =
            format!("Only the first {MAX_RESULTS} matches are listed. A longer text finds fewer.");
        note(ui, &text);
    }
    let listed: Vec<(&FileHits, &Hit)> = app.search.listed().collect();
    if listed.is_empty() {
        note(ui, nothing(&app.search));
        return false;
    }
    let chosen = app.search.chosen.min(listed.len() - 1);
    // Of more than one file each says which.
    let named = app.search.file.is_none() && app.search.files.len() > 1;
    let last = listed.iter().map(|(_, hit)| hit.line).max().unwrap_or(1);
    let digits = last.ilog10() as usize + 1;
    let theme = HighlightTheme::of(ui.visuals());
    let rows = Rows {
        name: MATCHES,
        count: listed.len(),
        tall: if named { listed.len() } else { 0 },
        stop: chosen,
        reveal: app.search.reveal.then_some(chosen),
        heading: None,
    };
    if app.search.focus == Some(Step::Matches) {
        ui.memory_mut(|m| m.request_focus(row_id(MATCHES, chosen)));
    }
    let did = over::rows(ui, &rows, |ui, place| {
        let (file, hit) = listed[place.index];
        let item = Item {
            title: &hit.text,
            name: format!("{}: {}", hit.line, hit.text),
            description: file.name.clone(),
            about: named.then_some(file.name.as_str()),
            job: Some(hit_job(ui, hit, digits, &theme)),
            ..Item::default()
        };
        over::row(ui, &place, &item, chosen == place.index, Sense::CLICK)
    });
    app.search.focus.take_if(|f| *f == Step::Matches);
    app.search.reveal = false;
    app.search.chosen = did.chosen.unwrap_or(chosen);
    if did.click {
        app.search.step = Step::Entry;
    }
    if did.click || did.chosen.is_some() {
        ui.ctx().request_repaint();
    }
    did.enter
}

/// The entry of the chosen match, worked out when that, a text or the preview changed.
fn found(app: &mut App) -> Option<&Found> {
    let (file, hit) = app.search.listed().nth(app.search.chosen)?;
    let at = (file.path.clone(), hit.bytes.start);
    let key = (app.search.key?, app.preview.rebuild_count(), at.0, at.1);
    if app.search.found.as_ref().is_none_or(|(of, _)| *of != key) {
        let found = find_entry(app, &key.2, key.3);
        app.search.found = Some((key, found));
    }
    app.search.found.as_ref()?.1.as_ref()
}

fn find_entry(app: &mut App, file: &Path, byte: usize) -> Option<Found> {
    let root = app.ws.as_mut()?.doc_mut(file)?.parsed().root.clone();
    let entry = entry_at(&root, TextSize::new(u32::try_from(byte).ok()?))?;
    let sel = Selection {
        file: file.to_path_buf(),
        range: entry.syntax().text_range(),
    };
    let around = entry.syntax().ancestors().skip(1).filter_map(Entry::cast);
    let mut path: Vec<String> = around.map(|e| shown_title(&entry_label(&e))).collect();
    path.reverse();
    let name = match inspector::keys_of(app, file, &entry) {
        Some((_, keys)) if keys.len() == 1 => keys[0].0.clone(),
        _ => shown_title(&shown_name(app, file, &entry, None)),
    };
    let fields = fields_for(entry.kind_name())
        .into_iter()
        .filter_map(|spec| {
            let text = entry.prop(spec.name)?.value_text()?;
            let text = match entry.prop(spec.name)?.value() {
                PropValue::Expr(n) => match literal_value(&n) {
                    Some(LiteralValue::Str(s)) => s,
                    _ => text,
                },
                _ => text,
            };
            Some((spec.label.to_string(), as_label(&text)))
        });
    let fields: Vec<_> = fields.collect();
    let written = fields.is_empty().then(|| entry.syntax().text().to_string());
    let reads = app.ws.as_ref()?.is_reachable(file);
    let tab = app.tab_of(&sel);
    Some(Found {
        tab: Some(tab).filter(|tab| reads && *tab != Tab::Text),
        path: (!path.is_empty()).then(|| path.join(" › ")),
        sel,
        name,
        fields,
        written,
        entry,
    })
}

/// The entry of the chosen match, to look at, and where it can be gone to.
fn entry(app: &mut App, ui: &mut egui::Ui) -> Option<Go> {
    app.search.listed().nth(app.search.chosen)?;
    let place = ui.max_rect();
    let label = UiBuilder::new().accessibility_label("Entry of the match");
    ui.scope_builder(label.max_rect(place), |ui| {
        picture(app, ui);
        let muted = palette(ui.visuals()).muted;
        let mut go = None;
        let frame = egui::Frame::new().inner_margin(egui::Margin::symmetric(20, 14));
        frame.show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let tab = found(app).map(|f| {
                ui.add(egui::Label::new(RichText::new(&f.name).heading()).truncate());
                if let Some(path) = &f.path {
                    ui.label(RichText::new(path).color(muted));
                }
                f.tab
            });
            if tab.is_none() {
                let text = "This match is in no entry, but between them.";
                ui.label(RichText::new(text).color(muted));
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("Open in Text").clicked() {
                    go = Some(Go::Text);
                }
                if let Some(tab) = tab.flatten()
                    && ui.button(format!("Show in {}", tab.name())).clicked()
                {
                    go = Some(Go::Show(tab));
                }
            });
            egui::ScrollArea::vertical()
                .id_salt("match_entry")
                .auto_shrink(false)
                .show(ui, |ui| {
                    let Some(f) = found(app) else { return };
                    for (label, value) in &f.fields {
                        ui.add_space(4.0);
                        ui.label(RichText::new(label).small().color(muted));
                        ui.add(egui::Label::new(value).wrap());
                    }
                    if let Some(text) = &f.written {
                        over::source_text(ui, text);
                    }
                });
        });
        go
    })
    .inner
}

fn picture(app: &mut App, ui: &mut egui::Ui) {
    let Some(found) = found(app) else { return };
    let (file, entry) = (found.sel.file.clone(), found.entry.clone());
    let mut picture = app.search.picture.take();
    small_menu(app, ui, &file, &entry, false, &mut picture);
    app.search.picture = picture;
}
