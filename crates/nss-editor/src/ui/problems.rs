//! The problems: the list under the text, and what the other tabs say of a file that has some.

use std::ops::Range;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};

use eframe::egui::{self, Align, Layout, Link, Rect, RichText, Sense, Stroke, pos2, vec2};
use nss_model::diagnostics::{DiagCode, Diagnostic, Severity};
use nss_model::edit::TextEdit;
use nss_model::project::relative;
use rowan::{TextRange, TextSize};

use crate::app::{App, Selection, Tab};
use crate::document::EditKind;
use crate::highlight::{byte_to_char, char_to_byte};
use crate::ui::direction::shown;
use crate::ui::link_ring;
use crate::ui::over::{self, COLUMN_HEADING, INSET, Item, MARGIN, Place, Rows, TALL_ROW};
use crate::ui::top_bar::{button_width, flat};

const LIST: &str = "List of problems";
/// The list with its heading and two rows.
pub(crate) const HEIGHT_OF_TWO: f32 = COLUMN_HEADING + 2.0 * TALL_ROW;
/// The sign before a row.
const MARK: f32 = 14.0;

/// A diagnostic's message, with its suggestion if it has one.
pub(crate) fn describe(d: &Diagnostic) -> String {
    match &d.suggestion {
        Some(s) => format!("{} (did you mean '{s}'?)", d.message),
        None => d.message.clone(),
    }
}

fn severity_name(s: Severity) -> &'static str {
    match s {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Info => "info",
    }
}

/// 1-based line and column (in characters) of `byte`, clamped to the text.
fn line_col(text: &str, byte: usize) -> (usize, usize) {
    // Floor to a char boundary within the text.
    let before = &text[..char_to_byte(text, byte_to_char(text, byte))];
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let line = before.bytes().filter(|&b| b == b'\n').count() + 1;
    (line, before[line_start..].chars().count() + 1)
}

/// What can be done about a problem right here.
enum Fix {
    /// The misspelt word, and what is meant.
    Change(Selection, String),
    Create(PathBuf),
}

/// A problem in the list.
struct Row {
    /// All of it in one line: `file:line:col  severity  message`.
    name: String,
    title: String,
    /// Where it is, and how bad.
    about: String,
    severity: Severity,
    /// The message with whole paths, when it has shorter ones here.
    whole: Option<String>,
    /// What a click selects; `None`: there is no text to go to.
    sel: Option<Selection>,
}

impl Row {
    fn show(&self, ui: &mut egui::Ui, place: &Place, chosen: bool) -> egui::Response {
        let item = Item {
            title: &self.title,
            name: self.name.clone(),
            description: self.about.clone(),
            about: Some(&self.about),
            picture: MARK,
            hint: self.whole.as_deref(),
            ..Item::default()
        };
        let r = over::row(ui, place, &item, chosen, Sense::CLICK);
        mark(ui, place.rect, self.severity);
        r
    }
}

/// `d` as a row of another list than that of the problems.
pub(crate) fn row(
    app: &App,
    ui: &mut egui::Ui,
    place: &Place,
    d: &Diagnostic,
    chosen: bool,
) -> egui::Response {
    diagnostic_row(app, d).show(ui, place, chosen)
}

/// What `d` says and where it is, as its row has them.
pub(crate) fn said(app: &App, d: &Diagnostic) -> (String, String) {
    let row = diagnostic_row(app, d);
    (row.title, row.about)
}

/// Goes to the place of `d` in the text, unless that changed since.
pub(crate) fn show_in_text(app: &mut App, d: &Diagnostic) {
    app.open_text();
    if let Some(why) = app.row_refusal(&d.file, false) {
        app.status_note = Some(why);
        return;
    }
    app.open_file(&d.file);
    let range = usize::from(d.range.start())..usize::from(d.range.end());
    app.select_bytes(d.file.clone(), range, true);
}

/// With a capital first letter.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + chars.as_str()
}

/// `message` with a file of the project named by its place in the folder `root`. The whole path
/// hides its own end, which is what tells it from others.
fn in_project(message: &str, root: &Path) -> String {
    let folder = format!("'{}{MAIN_SEPARATOR}", root.display());
    let Some((before, rest)) = message.split_once(&folder) else {
        return message.into();
    };
    let (path, after) = rest.split_once('\'').unwrap_or((rest, ""));
    format!("{before}'{}'{after}", path.replace('\\', "/"))
}

fn diagnostic_row(app: &App, d: &Diagnostic) -> Row {
    let root = app.ws.as_ref().map(|ws| ws.root()).unwrap_or(Path::new(""));
    let rel = relative(root, &d.file);
    // Counted in the text the diagnostics were computed on.
    let text = app.ws.as_ref().and_then(|ws| ws.refreshed_text(&d.file));
    let (line, col) = text.map_or((0, 0), |text| line_col(text, d.range.start().into()));
    let severity = severity_name(d.severity);
    let mut about = format!("{} · {rel}:{line}:{col}", sentence(severity));
    if let Some(s) = &d.suggestion {
        about = format!("{about} · Did you mean “{s}”?");
    }
    let message = in_project(&d.message, root);
    Row {
        name: format!(
            "{rel}:{line}:{col}  {severity}  {}",
            in_project(&describe(d), root)
        ),
        title: sentence(&message),
        about,
        severity: d.severity,
        whole: (message != d.message).then(|| sentence(&d.message)),
        sel: Some(Selection {
            file: d.file.clone(),
            range: d.range,
        }),
    }
}

/// What has no text to go to: lines of `shell.log` (of the last check; they stay until the next)
/// and files or folders that can't be read.
fn other_rows(app: &App) -> Vec<Row> {
    let lines = app.shell_log.lines.iter().map(|line| Row {
        name: format!("Shell: {line}"),
        title: line.clone(),
        about: "Warning · From Shell's log".into(),
        severity: Severity::Warning,
        whole: None,
        sel: None,
    });
    let mut rows: Vec<Row> = lines.collect();
    let Some(ws) = &app.ws else { return rows };
    rows.extend(ws.unreadable().iter().map(|(path, u)| {
        let rel = relative(ws.root(), path);
        let shown = match ws.doc(path) {
            Some(_) => " (the editor still shows the text it had before)",
            None => "",
        };
        Row {
            name: format!("{rel}  error  can't be read: {}{shown}", u.error),
            title: format!("{rel} can't be read"),
            about: format!("Error · {}{shown}", u.error),
            severity: Severity::Error,
            whole: None,
            sel: None,
        }
    }));
    rows
}

/// How many problems there are, for the Text tab's name.
pub(crate) fn count(app: &App) -> usize {
    let of_files = app.ws.as_ref();
    let of_files = of_files.map_or(0, |ws| ws.unreadable().len() + ws.diagnostics().len());
    of_files + app.shell_log.lines.len()
}

/// How many `file` has.
pub(crate) fn count_in(app: &App, file: &Path) -> usize {
    app.ws.as_ref().map_or(0, |ws| {
        ws.diagnostics().iter().filter(|d| d.file == file).count()
            + usize::from(ws.unreadable().contains_key(file))
    })
}

/// `2 problems`
pub(crate) fn number(count: usize) -> String {
    match count {
        1 => "1 problem".into(),
        n => format!("{n} problems"),
    }
}

/// "2 problems in imports/tools.nss", which goes to the first in the text; nothing when there are
/// none.
pub(crate) fn link(app: &mut App, ui: &mut egui::Ui, file: &Path) {
    let count = count_in(app, file);
    let Some(ws) = app.ws.as_ref().filter(|_| count > 0) else {
        return;
    };
    let rel = relative(ws.root(), file);
    let mut of_file = ws.diagnostics().iter().filter(|d| d.file == file);
    let first = of_file.next().map(|d| d.range);
    let color = ui.visuals().warn_fg_color;
    let text = RichText::new(format!("{} in {rel}", number(count)));
    let link = ui.add_enabled(
        first.is_some(),
        Link::new(shown(ui, text.color(color).underline())),
    );
    link_ring(ui, &link);
    if let Some(range) = first.filter(|_| link.clicked()) {
        app.open_text();
        let file = file.to_path_buf();
        app.click_row(Selection { file, range }, false);
    }
}

/// The files with syntax errors that the open tab shows something of, above what it shows: that is
/// how they last were, or not all there. Files says it at each file, and Text has the list.
pub(crate) fn notice(app: &mut App, ui: &mut egui::Ui) {
    let Some(ws) = app.ws.as_ref() else { return };
    let section = app.tab().section();
    let mut files: Vec<PathBuf> = Vec::new();
    let mut errors = ws.diagnostics().iter();
    while let Some(d) = errors.find(|d| d.code == DiagCode::Parse) {
        let of_tab = |section| {
            ws.doc(&d.file)
                .is_some_and(|doc| doc.text().contains(section))
        };
        if !files.contains(&d.file) && ws.is_reachable(&d.file) && section.is_none_or(of_tab) {
            files.push(d.file.clone());
        }
    }
    if files.is_empty() || matches!(app.tab(), Tab::Files | Tab::Text) {
        return;
    }
    egui::Panel::top("problems_notice").show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            for file in &files {
                link(app, ui, file);
            }
        });
    });
}

/// The word of `text` to change into `right`, and what to: `wrong` is what the message calls it, a
/// key with its groups or a name.
fn misspelt(text: &str, wrong: &str, right: &str) -> Option<(Range<usize>, String)> {
    let is_part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
    // A suggestion is for one piece of a key.
    let is_like = |piece: &&str| nss_model::schema::suggest(piece, [right]).is_some();
    let piece = wrong.split('.').find(is_like)?.to_lowercase();
    let lower = text.to_lowercase();
    // Lengths can differ where a letter has no lower case of its own size.
    let lower = if lower.len() == text.len() {
        lower
    } else {
        text.into()
    };
    let mut found = lower.match_indices(&piece).map(|(i, m)| i..i + m.len());
    let word = found
        .find(|r| !lower[..r.start].ends_with(is_part) && !lower[r.end..].starts_with(is_part))?;
    Some((word, right.to_string()))
}

fn fix_for(app: &App, d: &Diagnostic) -> Option<Fix> {
    let ws = app.ws.as_ref()?;
    match d.code {
        DiagCode::UnknownProperty | DiagCode::UnknownKey | DiagCode::BadTypeList => {
            let wrong = d.message.split('\'').nth(1)?;
            let text = ws.refreshed_text(&d.file)?;
            let of = text.get(usize::from(d.range.start())..usize::from(d.range.end()))?;
            let (word, right) = misspelt(of, wrong, d.suggestion.as_deref()?)?;
            let at = |i: usize| Some(d.range.start() + TextSize::new(u32::try_from(i).ok()?));
            let range = TextRange::new(at(word.start)?, at(word.end)?);
            let file = d.file.clone();
            Some(Fix::Change(Selection { file, range }, right))
        }
        DiagCode::MissingImport => {
            let others = ws.import_places().others().iter();
            let mut here = others.filter(|(at, _)| at.file == d.file && at.line.range == d.range);
            let target = here.find_map(|(at, _)| at.line.target(&at.file))?;
            let is_nss = target
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("nss"));
            (is_nss && target.starts_with(ws.root())).then_some(Fix::Create(target))
        }
        _ => None,
    }
}

fn apply(app: &mut App, fix: Fix) {
    match fix {
        Fix::Change(sel, right) => {
            if !app.click_row(sel.clone(), false) {
                return;
            }
            let edit = TextEdit {
                range: sel.range,
                insert: right,
            };
            if let Err(e) = app.edit_file(&sel.file, EditKind::Other, |_| vec![edit]) {
                app.status_error = Some(format!("Could not change it: {e}"));
            }
        }
        Fix::Create(path) => {
            app.create_file(&path);
        }
    }
}

/// The list of all problems: a row goes to its place in the text, and what can be put right here
/// has a button for that.
pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    if app.ws.is_none() && app.shell_log.lines.is_empty() {
        return;
    }
    let others = other_rows(app);
    let of_files = app.ws.as_ref().map_or(0, |ws| ws.diagnostics().len());
    let count = others.len() + of_files;
    let mut fix = None;
    let mut go_to = None;
    ui.scope_builder(
        egui::UiBuilder::new().accessibility_label("Problems"),
        |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            over::column_heading(ui, &format!("Problems ({count})"));
            format_button(app, ui);
            // One in the lowest windows: the text needs the rest.
            let sure = if ui.ctx().content_rect().height() < 380.0 {
                1
            } else {
                2
            };
            let least = count.min(sure) as f32 * TALL_ROW;
            let (width, height) = (ui.available_width(), ui.available_height().max(least));
            let (_, place) = ui.allocate_space(vec2(width, height));
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(place));
            if count == 0 {
                return;
            }
            let row_of = |app: &App, i: usize| match i.checked_sub(others.len()) {
                None => None,
                Some(i) => app.ws.as_ref()?.diagnostics().get(i).cloned(),
            };
            let selected = app.here.selection.as_ref();
            let chosen = app.ws.as_ref().zip(selected).and_then(|(ws, sel)| {
                let mut all = ws.diagnostics().iter();
                all.position(|d| d.range == sel.range && d.file == sel.file)
            });
            let chosen = chosen.map(|i| i + others.len());
            let rows = Rows {
                name: LIST,
                count,
                tall: count,
                stop: chosen.unwrap_or(0),
                reveal: None,
                heading: None,
            };
            let did = over::rows(&mut ui, &rows, |ui, mut place| {
                let d = row_of(app, place.index);
                let of_file;
                let (row, can) = match &d {
                    Some(d) => {
                        of_file = diagnostic_row(app, d);
                        (&of_file, fix_for(app, d))
                    }
                    None => (&others[place.index], None),
                };
                let button = can.map(|fix| {
                    let text = match &fix {
                        Fix::Change(_, right) => format!("Change to “{right}”"),
                        Fix::Create(_) => "Create the file".to_string(),
                    };
                    let width = button_width(ui, shown(ui, &text));
                    let at = place.rect.right() - INSET - width;
                    let y = place.rect.center().y;
                    let size = vec2(width, ui.spacing().interact_size.y);
                    let at = Rect::from_center_size(pos2(at + width / 2.0, y), size);
                    place.rect.max.x = at.left();
                    (fix, text, at)
                });
                let r = row.show(ui, &place, chosen == Some(place.index));
                if let Some((what, text, at)) = button
                    && ui.put(at, egui::Button::new(shown(ui, text))).clicked()
                {
                    fix = Some(what);
                }
                r
            });
            app.text.in_lists |= did.focused;
            go_to = did
                .chosen
                .and_then(|i| diagnostic_row(app, &row_of(app, i)?).sel);
        },
    );
    if let Some(fix) = fix {
        apply(app, fix);
    } else if let Some(sel) = go_to {
        // Its range is from the last refresh, like a list row's.
        app.click_row(sel, false);
    }
}

/// "Format" for the open file, at the end of the heading that was just drawn.
fn format_button(app: &mut App, ui: &mut egui::Ui) {
    if app.active().is_none() {
        return;
    }
    let heading = ui.min_rect().shrink2(vec2(INSET, 0.0));
    let right = Layout::right_to_left(Align::Center);
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(heading).layout(right));
    let button = ui.add(flat("Format")).on_hover_text("Format document");
    if std::mem::take(&mut app.text.leave_editor) {
        button.request_focus();
    }
    if button.clicked() {
        app.format_document();
    }
}

/// A sign before a row: a cross, or an exclamation mark in a ring.
fn mark(ui: &egui::Ui, row: Rect, severity: Severity) {
    let look = ui.visuals();
    let color = match severity {
        Severity::Error => look.error_fg_color,
        Severity::Warning => look.warn_fg_color,
        Severity::Info => look.text_color(),
    };
    let middle = pos2(row.left() + INSET + MARGIN + MARK / 2.0, row.center().y);
    let stroke = Stroke::new(1.5, color);
    let p = ui.painter();
    p.circle_stroke(middle, 6.5, stroke);
    if severity == Severity::Error {
        let d = 2.5;
        p.line_segment([middle - vec2(d, d), middle + vec2(d, d)], stroke);
        p.line_segment([middle - vec2(d, -d), middle + vec2(d, -d)], stroke);
    } else {
        p.line_segment([middle - vec2(0.0, 3.0), middle + vec2(0.0, 0.5)], stroke);
        p.circle_filled(middle + vec2(0.0, 3.0), 1.0, color);
    }
}

#[cfg(test)]
mod tests {
    use super::{line_col, misspelt};

    #[test]
    fn only_the_misspelt_word_is_changed() {
        let change = |text: &str, wrong, right| {
            let (at, to) = misspelt(text, wrong, right)?;
            Some(format!("{}{to}{}", &text[..at.start], &text[at.end..]))
        };
        for (text, wrong, right, now) in [
            ("titel='titel'", "titel", "title", "title='titel'"),
            ("Titel = 'x'", "titel", "title", "title = 'x'"),
            ("~drivve|file", "drivve", "drive", "~drive|file"),
            ("border.sise = 3", "border.sise", "size", "border.size = 3"),
            ("sise = 3", "border.sise", "size", "size = 3"),
        ] {
            assert_eq!(change(text, wrong, right).as_deref(), Some(now), "{text}");
        }
        assert_eq!(change("x = titel1", "titel", "title"), None);
    }

    #[test]
    fn line_col_counts_chars_and_clamps() {
        let text = "// äöü 😀\r\nitem(titel='x')\r\n";
        let at = text.find("titel").unwrap();
        assert_eq!(line_col(text, at), (2, 6));
        assert_eq!(line_col(text, 0), (1, 1));
        // Past the end, and inside a multi-byte character.
        assert_eq!(line_col(text, 10_000), (3, 1));
        assert_eq!(line_col(text, text.find('😀').unwrap() + 1), (1, 8));
    }
}
