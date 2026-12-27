//! The variables table and the images grid: the inspector's view of the outline's "variables" and
//! "images" groups. Both list every declaration of the reachable files, with a filter box and an
//! "Add" button. Looking never edits; a variable's value is edited in place as `Typing`.

use std::path::Path;

use eframe::egui::{
    self, Align, Color32, FontId, Layout, Rect, Sense, Stroke, StrokeKind, Vec2, WidgetInfo,
    accesskit::Role,
};
use nss_model::edit::set_decl_value;
use nss_model::edit_entries::insert_entry;
use nss_model::outline::{OutlineKind, OutlineNode};
use nss_model::templates::{NewEntry, entry_template, insertion_point};
use nss_model::{AstNode, Entry, Root};
use rowan::TextSize;

use super::fields::{Shown, value_id, value_label};
use super::widgets::expr_edit;
use super::{FieldKey, edit, keep_draft, refreshed_entry, settle_draft, unapplied};
use crate::app::{App, Selection};
use crate::document::EditKind;
use crate::drop::FILE_CHANGED;
use crate::ui::focus_ring;
use crate::ui::image_picker::{NEW_IMAGES_PER_FRAME, Painted, paint_budgeted};
use crate::ui::style::subheading;

/// The group names the inspector routes here (`App::form_section`).
pub(super) const VARIABLES: &str = "variables";
pub(super) const IMAGES: &str = "images";

/// The space under a variable's two lines.
const ROW_GAP: f32 = 8.0;
/// The rendered image of a cell, and the cell it sits in, in points.
const IMAGE: f32 = 32.0;
const CELL: Vec2 = Vec2::new(104.0, 62.0);

/// The list for `group` (`variables` or `images`).
pub(super) fn show(app: &mut App, ui: &mut egui::Ui, group: &str) {
    let variables = group == VARIABLES;
    let (kind, noun) = if variables {
        (NewEntry::Variable, "variables")
    } else {
        (NewEntry::Image, "images")
    };
    let nodes = nodes_of(app, variables);
    ui.horizontal(|ui| {
        ui.label(subheading(format!(
            "{} ({})",
            noun.to_uppercase(),
            nodes.len()
        )));
        if ui.button("Add").clicked() {
            add(app, kind);
        }
    });
    ui.horizontal(|ui| {
        ui.label("Filter");
        let mut filter = std::mem::take(&mut app.here.inspector.list_filter);
        ui.name_inputs(format!("{noun} filter"), |ui| {
            ui.add(egui::TextEdit::singleline(&mut filter).desired_width(f32::INFINITY))
        });
        app.here.inspector.list_filter = filter;
    });
    ui.separator();
    let filter = app.here.inspector.list_filter.trim().to_lowercase();
    let shown: Vec<OutlineNode> = nodes
        .into_iter()
        .filter(|n| filter.is_empty() || n.label.to_lowercase().contains(&filter))
        .collect();
    if shown.is_empty() {
        ui.weak("Nothing to show.");
    } else if variables {
        variable_table(app, ui, &shown);
    } else {
        image_grid(app, ui, &shown);
    }
}

/// The declarations of the group, as the last refresh read them, in evaluation order.
fn nodes_of(app: &App, variables: bool) -> Vec<OutlineNode> {
    let Some(ws) = app.ws.as_ref() else {
        return Vec::new();
    };
    let o = ws.outline();
    let nodes = if variables { &o.variables } else { &o.images };
    let kind = if variables {
        OutlineKind::Variable
    } else {
        OutlineKind::Image
    };
    nodes.iter().filter(|n| n.kind == kind).cloned().collect()
}

/// The declaration a row stands for, in the parse of the last refresh.
fn row_entry(app: &mut App, node: &OutlineNode) -> Option<Entry> {
    let root = app.ws.as_mut()?.parsed(&node.file)?;
    nss_model::locate::entry_starting_at(&root, node.range.start())
}

/// Appends a new declaration to the end of the root of the file that holds the last declaration
/// of its kind in evaluation order, else `shell.nss`; selects it.
fn add(app: &mut App, kind: NewEntry) {
    let Some(ws) = app.ws.as_ref() else { return };
    let o = ws.outline();
    let last = match kind {
        NewEntry::Variable => o.variables.last(),
        _ => o.images.last(),
    };
    let file = last.map_or_else(|| ws.root().join("shell.nss"), |n| n.file.clone());
    let mut inserted = None;
    let mut failed = None;
    let result = app.edit_file(&file, EditKind::Other, |root| {
        let (container, index) = insertion_point(root, None, kind);
        match insert_entry(&container, index, &entry_template(kind, root)) {
            Ok(edits) => {
                inserted = crate::drop::inserted_entry_start(&edits);
                edits
            }
            Err(e) => {
                failed = Some(e);
                Vec::new()
            }
        }
    });
    if let Some(e) = result
        .err()
        .map(|e| e.to_string())
        .or(failed.map(|e| e.to_string()))
    {
        app.status_error = Some(format!("Could not add the entry: {e}"));
    } else if let Some(offset) = inserted {
        app.select_after_edit(&file, offset);
    }
}

/// `file:line` of `start` in the text of the last refresh.
fn place(app: &App, file: &Path, start: TextSize) -> String {
    let name = file.file_name().map_or_else(
        || file.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let line = app
        .ws
        .as_ref()
        .and_then(|ws| ws.refreshed_text(file))
        .map_or(1, |t| {
            let end = usize::from(start).min(t.len());
            t.as_bytes()[..end].iter().filter(|&&b| b == b'\n').count() + 1
        });
    format!("{name}:{line}")
}

/// Shows the declaration of `node` in the text, unless its file changed since the row was drawn.
fn select_node(app: &mut App, node: &OutlineNode) {
    app.open_text();
    app.click_row(
        Selection {
            file: node.file.clone(),
            range: node.range,
        },
        false,
    );
}

/// One variable per row of two lines, so the list fits the panel at any width.
fn variable_table(app: &mut App, ui: &mut egui::Ui, rows: &[OutlineNode]) {
    let line = ui.spacing().interact_size.y;
    let height = 2.0 * line + ui.spacing().item_spacing.y + ROW_GAP;
    egui::ScrollArea::vertical()
        .id_salt("inspector_variables")
        .auto_shrink([false, false])
        .show_rows(ui, height, rows.len(), |ui, range| {
            for node in &rows[range] {
                ui.allocate_ui(Vec2::new(ui.available_width(), height), |ui| {
                    ui.set_min_height(height);
                    variable_row(app, ui, node);
                });
            }
        });
}

/// The name and what it evaluates to, then the value and where it is written.
fn variable_row(app: &mut App, ui: &mut egui::Ui, node: &OutlineNode) {
    let Some(Entry::VarDecl(decl)) = row_entry(app, node) else {
        return;
    };
    let name = format!("${}", decl.name());
    // What is shown and edited is the live text's; the row's place may be a refresh behind.
    let live = app
        .ws
        .as_mut()
        .and_then(|ws| ws.doc_mut(&node.file))
        .and_then(|doc| find_var(&doc.parsed().root, node.range.start(), &name));
    let Some(Entry::VarDecl(decl)) = live else {
        return;
    };
    let start = decl.syntax().text_range().start();
    let value = decl.value();
    let evaluated = value.as_ref().and_then(|v| evaluated(app, node, v));
    let key = FieldKey {
        file: node.file.clone(),
        start: Some(start),
        name: "value",
    };
    let written = value.as_ref().map(|v| v.text().to_string());
    keep_draft(app, ui, &key, written);
    let evaluated = unapplied(app, &key).or(evaluated);
    let label = format!("{name} value");
    let link = place(app, &node.file, node.range.start());
    ui.horizontal(|ui| {
        ui.monospace(&name);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            value_label(ui, evaluated);
        });
    });
    ui.horizontal(|ui| {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let link_width = ui
            .painter()
            .layout_no_wrap(link.clone(), font, Color32::WHITE)
            .size()
            .x;
        let after = link_width + ui.spacing().item_spacing.x;
        match &value {
            Some(v) if v.text().to_string().contains('\n') => {
                ui.weak("(several lines)")
                    .on_hover_text("Edit it in the text");
            }
            Some(v) => {
                if let Some(text) =
                    expr_edit(app, ui, &key, &label, v.text().to_string(), after, "")
                {
                    commit(app, ui, start, &name, &key, &text);
                }
            }
            None => {
                ui.weak("(no value)");
            }
        }
        if ui.link(link).on_hover_text("Show in the text").clicked() {
            select_node(app, node);
        }
    });
}

/// What the variable's value evaluates to in the preview's scenario, once the preview was
/// built from the text on screen.
fn evaluated(app: &mut App, node: &OutlineNode, expr: &nss_syntax::SyntaxNode) -> Option<Shown> {
    let Some(entry) = refreshed_entry(app, &node.file, node.range.start()) else {
        return Some(Shown::Pending);
    };
    let range = entry.syntax().text_range();
    app.preview
        .field_value(app.system.as_ref(), &node.file, range, "value", expr)
        .map(Shown::Value)
}

/// The declaration of the variable `name` at `start` in `root`, else (an edit above it moved it)
/// the file's last top-level one of that name.
fn find_var(root: &Root, start: TextSize, name: &str) -> Option<Entry> {
    let is_it = |e: &Entry| matches!(e, Entry::VarDecl(_)) && label_of(e) == name;
    nss_model::locate::entry_starting_at(root, start)
        .filter(is_it)
        .or_else(|| root.entries().filter(is_it).last())
}

/// Writes `text` as the value of the variable `name` at `start` (found again in the live text),
/// as `Typing`. When it is gone nothing is edited.
fn commit(app: &mut App, ui: &egui::Ui, start: TextSize, name: &str, key: &FieldKey, text: &str) {
    app.typing_into(&key.file, value_id(key));
    let mut found = false;
    let result = edit(app, &key.file, EditKind::Typing, |root| {
        match find_var(root, start, name) {
            Some(e) => {
                found = true;
                set_decl_value(&e, text)
            }
            None => Ok(Vec::new()),
        }
    });
    if result.is_ok() && !found {
        app.status_note = Some(FILE_CHANGED.into());
        return;
    }
    settle_draft(app, ui, key, result);
}

fn label_of(entry: &Entry) -> String {
    nss_model::outline::entry_label(entry)
}

fn image_grid(app: &mut App, ui: &mut egui::Ui, nodes: &[OutlineNode]) {
    let mut budget = NEW_IMAGES_PER_FRAME;
    let columns = ((ui.available_width() - 16.0) / (CELL.x + ui.spacing().item_spacing.x))
        .floor()
        .max(1.0) as usize;
    let mut picked = None;
    egui::ScrollArea::vertical()
        .id_salt("inspector_images")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for chunk in nodes.chunks(columns) {
                ui.horizontal(|ui| {
                    for node in chunk {
                        if image_cell(app, ui, node, &mut budget) {
                            picked = Some(node.clone());
                        }
                    }
                });
            }
        });
    if let Some(node) = picked {
        select_node(app, &node);
    }
    if budget == 0 {
        // Images are still waiting for their turn.
        ui.ctx().request_repaint();
    }
}

/// One declaration: its image at 32 px and its names; clicked?
fn image_cell(app: &mut App, ui: &mut egui::Ui, node: &OutlineNode, budget: &mut usize) -> bool {
    let (rect, response) = ui.allocate_exact_size(CELL, Sense::click());
    let (names, source) = match row_entry(app, node) {
        Some(Entry::ImageDecl(d)) => {
            let names = d.names();
            let src = names.first().and_then(|first| {
                refreshed_entry(app, &node.file, node.range.start())?;
                app.preview
                    .icon(app.system.as_ref(), &node.file, node.range, Some(first))
            });
            (names.join(", "), src)
        }
        _ => (node.label.clone(), None),
    };
    // Cells scrolled out of view are drawn too (clipped): every image gets its turn, a few
    // a frame.
    let visuals = ui.style().interact(&response);
    if response.hovered() {
        ui.painter().rect_filled(rect, 3.0, visuals.weak_bg_fill);
    }
    let image = Rect::from_center_size(
        rect.center_top() + Vec2::new(0.0, 3.0 + IMAGE / 2.0),
        Vec2::splat(IMAGE),
    );
    let look = crate::ui::style::palette(ui.visuals());
    let failed = match source {
        Some(src) => matches!(
            paint_budgeted(app, ui, image, &src, [look.background, look.text], budget),
            Painted::Failed
        ),
        None => false,
    };
    if failed {
        placeholder(ui, image);
    }
    paint_names(ui, rect, &names);
    let label = if failed {
        format!("@{names} (no preview)")
    } else {
        format!("@{names}")
    };
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    focus_ring(ui, &response);
    response.on_hover_text(format!("@{names}")).clicked()
}

/// A crossed box where an image cannot be drawn.
fn placeholder(ui: &egui::Ui, rect: Rect) {
    let stroke = Stroke::new(1.0, Color32::from_gray(140));
    let p = ui.painter();
    p.rect_stroke(rect.shrink(2.0), 2.0, stroke, StrokeKind::Inside);
    p.line_segment(
        [
            rect.left_top() + Vec2::splat(6.0),
            rect.right_bottom() - Vec2::splat(6.0),
        ],
        stroke,
    );
    p.line_segment(
        [
            rect.right_top() + Vec2::new(-6.0, 6.0),
            rect.left_bottom() + Vec2::new(6.0, -6.0),
        ],
        stroke,
    );
}

/// The names under the image, cut to the cell's width.
fn paint_names(ui: &egui::Ui, cell: Rect, names: &str) {
    let mut job = egui::text::LayoutJob::simple_singleline(
        names.to_string(),
        FontId::proportional(11.0),
        ui.visuals().text_color(),
    );
    job.wrap.max_width = cell.width() - 4.0;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.ctx().fonts_mut(|f| f.layout_job(job));
    let pos = egui::pos2(
        cell.center().x - galley.size().x / 2.0,
        cell.bottom() - 3.0 - galley.size().y,
    );
    ui.painter().galley(pos, galley, Color32::WHITE);
}
