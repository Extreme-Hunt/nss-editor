//! The problems list: one row per diagnostic, `file:line:col  severity
//! message`. Clicking a row selects its range.

use std::path::Path;

use eframe::egui;
use nss_model::diagnostics::{Diagnostic, Severity};

use crate::app::{App, Selection};
use crate::highlight::{byte_to_char, char_to_byte};
use crate::ui::style::subheading;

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

/// The diagnostics' rows: text, severity, and the range a click selects.
fn diagnostic_rows(app: &App) -> Vec<(String, Severity, Selection)> {
    let Some(ws) = &app.ws else {
        return Vec::new();
    };
    ws.diagnostics()
        .iter()
        .map(|d| {
            let rel = d.file.strip_prefix(ws.root()).unwrap_or(&d.file);
            // Counted in the text the diagnostics were computed on.
            let (line, col) = ws
                .refreshed_text(&d.file)
                .map_or((0, 0), |text| line_col(text, d.range.start().into()));
            let text = format!(
                "{}:{line}:{col}  {}  {}",
                display(rel),
                severity_name(d.severity),
                describe(d)
            );
            let sel = Selection {
                file: d.file.clone(),
                range: d.range,
            };
            (text, d.severity, sel)
        })
        .collect()
}

/// One line per file or folder that can't be read (it has no text to go to).
fn unreadable_rows(app: &App) -> Vec<String> {
    let Some(ws) = &app.ws else {
        return Vec::new();
    };
    ws.unreadable()
        .iter()
        .map(|(path, u)| {
            let rel = path.strip_prefix(ws.root()).unwrap_or(path);
            let shown = match ws.doc(path) {
                Some(_) => " (the editor still shows the text it had before)",
                None => "",
            };
            format!("{}  error  can't be read: {}{shown}", display(rel), u.error)
        })
        .collect()
}

/// How many problems there are, for the Text tab's name.
pub(crate) fn count(app: &App) -> usize {
    let of_files = app.ws.as_ref();
    let of_files = of_files.map_or(0, |ws| ws.unreadable().len() + ws.diagnostics().len());
    of_files + app.shell_log.lines.len()
}

/// One row per unreadable file and per diagnostic, and one per `shell.log` line of the last check ("Shell: <line>",
/// no file location; they stay until the next check).
pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    if app.ws.is_none() && app.shell_log.lines.is_empty() {
        ui.weak("Problems");
        return;
    }
    let unreadable = unreadable_rows(app);
    let rows = diagnostic_rows(app);
    let mut clicked = None;
    ui.scope_builder(
        egui::UiBuilder::new().accessibility_label("Problems"),
        |ui| {
            ui.label(subheading(format!("Problems ({})", count(app))));
            let row = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
            egui::ScrollArea::vertical()
                .id_salt("problems")
                .min_scrolled_height(2.0 * row)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for line in &app.shell_log.lines {
                        ui.colored_label(ui.visuals().warn_fg_color, format!("Shell: {line}"));
                    }
                    for text in &unreadable {
                        ui.colored_label(ui.visuals().error_fg_color, text);
                    }
                    for (text, severity, sel) in rows {
                        let color = match severity {
                            Severity::Error => ui.visuals().error_fg_color,
                            Severity::Warning => ui.visuals().warn_fg_color,
                            Severity::Info => ui.visuals().text_color(),
                        };
                        let selected = app.here.selection.as_ref() == Some(&sel);
                        let mut label = egui::RichText::new(text);
                        // The selection's own text colour on its fill; the row names the
                        // severity in words.
                        if !selected {
                            label = label.color(color);
                        }
                        if ui.selectable_label(selected, label).clicked() {
                            clicked = Some(sel);
                        }
                    }
                });
        },
    );
    if let Some(sel) = clicked {
        // Its range is from the last refresh, like an outline row's.
        app.click_row(sel, false);
    }
}

fn display(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::line_col;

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
