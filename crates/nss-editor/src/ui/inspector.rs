//! The inspector: read-only for now. Shows the selected entry's kind, label
//! and properties; the forms come in Plan 4.

use eframe::egui;
use nss_model::ast::entry_at;
use nss_model::outline::entry_label;
use nss_preview::Explain;

use crate::app::App;

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    // The entry at the selection's start: the selected entry itself, or for a
    // problem's range the entry the problem is in.
    let entry = match (&app.selection, app.ws.as_mut()) {
        (Some(sel), Some(ws)) => ws
            .parsed(&sel.file)
            .and_then(|root| entry_at(&root, sel.range.start())),
        _ => None,
    };
    // What the preview's current scenario does with the entry (cached; not recomputed per frame).
    let explain = match (&entry, &app.selection) {
        (Some(entry), Some(sel)) => app
            .preview
            .explain(&sel.file, entry.syntax().text_range())
            .cloned(),
        _ => None,
    };
    ui.scope_builder(
        egui::UiBuilder::new().accessibility_label("Inspector"),
        |ui| {
            ui.strong("INSPECTOR");
            ui.separator();
            match &entry {
                None => {
                    ui.weak("Nothing selected.");
                }
                Some(entry) => {
                    ui.heading(format!("{}  \"{}\"", entry.kind_name(), entry_label(entry)));
                    let props = entry.props();
                    if !props.is_empty() {
                        egui::ScrollArea::vertical()
                            .id_salt("inspector_props")
                            .max_height(ui.available_height() - 40.0)
                            .show(ui, |ui| {
                                egui::Grid::new("inspector_props_grid")
                                    .num_columns(2)
                                    .striped(true)
                                    .show(ui, |ui| {
                                        for p in props {
                                            ui.monospace(p.name_text());
                                            match p.value_text() {
                                                Some(v) => ui.monospace(collapse(&v)),
                                                None if p.has_assign() => ui.weak("(empty)"),
                                                None => ui.weak("(flag)"),
                                            };
                                            ui.end_row();
                                        }
                                    });
                            });
                    }
                }
            }
            ui.separator();
            if entry.is_some() {
                preview_section(ui, explain.as_ref());
                ui.separator();
            }
            ui.weak("Forms arrive in Plan 4.");
        },
    );
}

/// "Preview": whether the entry is in the menu for the current scenario, and why.
fn preview_section(ui: &mut egui::Ui, explain: Option<&Explain>) {
    ui.strong("In the preview");
    let Some(e) = explain else {
        ui.weak("No preview information for this entry");
        return;
    };
    if e.rule {
        for r in &e.reasons {
            ui.label(r);
        }
    } else if e.shown {
        ui.label("Shown");
        for r in &e.reasons {
            ui.weak(format!("Can't tell: {r}"));
        }
    } else {
        ui.label(format!("Hidden: {}", e.reasons.join("; ")));
    }
    for (name, value) in &e.evaluated {
        ui.monospace(format!("{name}: {value}"));
    }
    if e.side_effect {
        ui.weak("side effect skipped");
    }
}

/// Whitespace runs (multi-line values) as single spaces.
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
