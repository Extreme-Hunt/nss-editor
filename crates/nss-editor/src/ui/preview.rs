//! The Preview tab, and the menu in it, which other tabs show too: the simulated context menu
//! painted from a [`DrawList`] with egui shapes, then the notes about its build. It has its real
//! size and scrolls when it is larger than its room.
//!
//! Each frame: the row under the pointer is found on last frame's draw list (so a hover acts in
//! the same frame), the open submenu chain follows it after `settings.showdelay`, the chain is
//! laid out again only when it (or the build, fonts or room) changed, and every row gets
//! a labelled `Response` for clicks, tooltips and accessibility.
//!
//! User and system rows are drag sources; while one is dragged, the upper half of a row in any
//! open panel means "before it" and the lower half "after it", and hovering a menu row opens it
//! as usual.

use std::path::{Component, Path};
use std::time::Instant;

use eframe::egui::accesskit::Role;
use eframe::egui::text::CCursor;
use eframe::egui::{
    self, Color32, Context, CornerRadius, FontFamily, FontId, Frame, Id, Margin, Painter, Pos2,
    Rect, RichText, Sense, Shape, Stroke, StrokeKind, UiBuilder, Vec2, WidgetInfo,
};
use nss_eval::{Rgba, System};
use nss_model::Entry;
use nss_model::outline::entry_label;
use nss_preview::columns::RowKey;
use nss_preview::{
    CHEVRON_W, Dragged, DrawList, DropTarget, FontSpec, IconSource, MenuNode, NodeKind, NodePath,
    ONLY_REAL, PRect, Panel, Row, SUBMENU_OVERLAP, SourceRef, TextMeasure, VisState,
    layout_with_icons,
};
use nss_preview::{Gradient, GradientShape, PreviewEnv, ResolvedTheme};

use crate::app::{App, Selection, Tab};
use crate::fonts::{
    FontIndex, ShellGlyphs, ensure_font, font_retry, glyph_family, shell_glyphs, take_gave_up,
};
use crate::icons::{IconCache, builtin_glyph};
use crate::preview_cache::FontsPending;
use crate::preview_cache::{chain_to, find_source, node_at, node_at_mut};
use crate::preview_state::{LayoutKey, PreviewState};
use crate::shell_font::SHELL_FONT_FAMILY;
use crate::ui::backdrop::BackdropView;
use crate::ui::columns::evaluated_title;
use crate::ui::project_picture::ProjectMenu;
use crate::ui::scenario_bar;
use crate::ui::style::{PREVIEW_RING, PREVIEW_RING_EDGE, PREVIEW_WARNING, legible_mark};
use crate::ui::{
    DropMark, MenuOf, RowAction, drag_payload, drop_feedback, file_name, focus_ring, has_open_menu,
    row_menu, row_menu_entries,
};

/// Space around the root panel inside the preview area.
const MARGIN: f32 = 16.0;
/// What shows around the selected row when it is scrolled to.
const REVEAL_MARGIN: f32 = 8.0;
const CHEVRON: char = '\u{E76C}';
const CHECKMARK: char = '\u{E73E}';
const RADIO: char = '\u{E915}';
/// How many notes unfold, so the menu keeps its room.
const MAX_NOTES_SHOWN: usize = 6;

/// The widget of the row `key`: an entry keeps its own when it gets another place, so the keyboard
/// focus is never on another one unasked.
pub(crate) fn row_id(key: &RowKey) -> Id {
    Id::unique(("nss-preview-row", key))
}

/// The Preview tab without the details beside it.
pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    app.preview_rect = Some(ui.max_rect());
    ui.spacing_mut().item_spacing.y = 0.0;
    scenario_bar::quick(app, ui);
    let lines = lines_above(app, ui);
    let low = scenario_bar::is_low(ui);
    let padded = Frame::new().inner_margin(Margin::symmetric(12, if low { 4 } else { 8 }));
    if !lines.is_empty() {
        padded.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            if low {
                // As high as the text, not as a button.
                ui.spacing_mut().interact_size.y = 0.0;
                ui.spacing_mut().item_spacing = Vec2::new(18.0, 2.0);
                ui.horizontal_wrapped(|ui| lines.into_iter().for_each(|line| said(ui, line)));
            } else {
                lines.into_iter().for_each(|line| said(ui, line));
            }
        });
    }
    menu(app, ui, false);
}

fn said(ui: &mut egui::Ui, line: RichText) {
    ui.add(egui::Label::new(line).wrap());
}

/// What is said above the menu: that the selected entry isn't in it and why, and why the chosen
/// backdrop isn't there.
fn lines_above(app: &mut App, ui: &egui::Ui) -> Vec<RichText> {
    let hidden = not_shown(app).map(RichText::new);
    let note = app.backdrop.note().filter(|n| !n.is_empty());
    let note = note.map(|n| RichText::new(n).color(ui.visuals().warn_fg_color));
    hidden.into_iter().chain(note).collect()
}

fn not_shown(app: &mut App) -> Option<String> {
    if let Some(note) = app.absent_windows() {
        return Some(note);
    }
    if let Some(key) = app.selected_row().cloned() {
        let row = app
            .preview
            .row(&key)
            .filter(|r| r.hidden.is_some())?
            .clone();
        let name = match row.kind {
            NodeKind::Separator => "The separator".to_string(),
            _ => {
                let title = evaluated_title(app, &row).map(|t| t.text);
                format!("'{}'", title.as_ref().unwrap_or(&row.title))
            }
        };
        let why = row.hidden.unwrap_or_default();
        return Some(format!("{name} isn't shown here: {why}"));
    }
    let file = app.here.selection.as_ref()?.file.clone();
    if app.ws.as_ref()?.is_reachable(&file) {
        return None;
    }
    let (_, entry) = app.current_entry()?;
    let is_shown = matches!(entry, Entry::Item(_) | Entry::Menu(_) | Entry::Separator(_));
    is_shown.then(|| {
        let (label, file) = (entry_label(&entry), file_name(&file));
        format!("'{label}' isn't shown here: {file} isn't imported by shell.nss")
    })
}

/// The menu on its backdrop and the notes about it, in all of the room there is. `looks_only`:
/// pointing at it opens its submenus, but nothing in it can be selected.
pub(crate) fn menu(app: &mut App, ui: &mut egui::Ui, looks_only: bool) {
    if app.preview.tree.is_none() {
        return;
    }
    let ctx = ui.ctx().clone();
    let delay = app.show_delay.unwrap_or(app.preview.show_delay);
    let pending = FontsPending(app.system.as_ref());
    let system: &dyn System = if app.preview.is_provisional() {
        &pending
    } else {
        app.system.as_ref()
    };
    let payload = drag_payload(&ctx);
    let dragging = payload.is_some();
    let p = &mut app.preview;
    let backdrop = &mut app.backdrop;
    let fonts = resolve_fonts(&ctx, p);
    // Bottom-up, so the notes take what they need and the menu fills exactly the rest: the
    // panel's size never depends on an estimate of the notes' height.
    let out = ui
        .with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            notes(ui, p);
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                let area = ui.available_rect_before_wrap();
                ui.shrink_clip_rect(area);
                backdrop.paint(&ctx, ui.painter(), area, app.system.as_ref());
                let backdrop = &*backdrop;
                ui.scope_builder(UiBuilder::new().accessibility_label("Menu preview"), |ui| {
                    // It fades to the window's colour, which is not what is behind the menu.
                    ui.spacing_mut().scroll.fade.strength = 0.0;
                    egui::ScrollArea::both()
                        .id_salt("nss_preview_scroll")
                        .auto_shrink(false)
                        .show_viewport(ui, |ui, viewport| {
                            let input = FrameInput {
                                room: viewport.size(),
                                delay,
                                now: Instant::now(),
                                dragging,
                                looks_only,
                                backdrop,
                            };
                            paint_menu(ui, p, &mut app.icons, system, &fonts, &input)
                        })
                        .inner
                })
                .inner
            })
            .inner
        })
        .inner;
    if let Some(path) = out.click {
        clicked(app, &path);
    }
    if let Some(path) = out.right_click {
        right_clicked(app, &path);
    }
    if let Some((sel, action)) = out.action {
        app.run_row_action(&ctx, sel, action);
    }
    if let Some(dragged) = out.drag_started {
        app.start_drag(&ctx, dragged, crate::drop::DragFrom::Preview);
    }
    if let (Some(payload), Some((target, mark))) = (payload, out.drop) {
        drop_feedback(app, ui, &payload, target, mark);
    }
}

/// What a frame of the menu asks for.
#[derive(Default)]
struct MenuOut {
    /// A row clicked.
    click: Option<NodePath>,
    /// A row right-clicked.
    right_click: Option<NodePath>,
    /// A choice in a row's right-click menu, with the entry the row stands for.
    action: Option<(Selection, RowAction)>,
    /// While something is dragged: the slot under the pointer.
    drop: Option<(DropTarget, DropMark)>,
    /// What a row whose drag started this frame stands for.
    drag_started: Option<Dragged>,
}

/// The preview's notes, small, under the menu (called in a bottom-up layout). What the menu's
/// build noted is folded into one line; anything else (a failed build, a broken file) always
/// shows.
fn notes(ui: &mut egui::Ui, p: &mut PreviewState) {
    if p.notes.is_empty() {
        return;
    }
    let padded = Frame::new().inner_margin(Margin::symmetric(12, 6));
    padded.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        note_lines(ui, p);
    });
}

fn note_lines(ui: &mut egui::Ui, p: &mut PreviewState) {
    let from_build = p.tree.as_ref().map_or(&[][..], |t| &t.notes);
    let (build, other): (Vec<&String>, Vec<&String>) =
        p.notes.iter().partition(|n| from_build.contains(n));
    let line = |ui: &mut egui::Ui, note: &str| {
        ui.add(egui::Label::new(egui::RichText::new(note).small()).truncate())
            .on_hover_text(note);
    };
    let mut toggled = false;
    match build.as_slice() {
        [] => {}
        [one] => line(ui, one),
        many => {
            let text = if p.notes_open {
                "Hide notes".to_string()
            } else {
                format!("{} notes about this menu", many.len())
            };
            let all = many.iter().map(|n| n.as_str()).collect::<Vec<_>>();
            toggled = ui
                .link(egui::RichText::new(text).small())
                .on_hover_text(all.join("\n"))
                .clicked();
            if p.notes_open {
                // Bottom-up: the last one first. The link's tooltip has any beyond these.
                for note in all.iter().take(MAX_NOTES_SHOWN).rev() {
                    line(ui, note);
                }
            }
        }
    }
    for note in other.iter().rev() {
        line(ui, note);
    }
    if toggled {
        p.notes_open = !p.notes_open;
    }
}

/// A right-click selects the entry the row stands for, when the row is current (see
/// `row_refusal`); it never toggles anything.
fn right_clicked(app: &mut App, path: &NodePath) {
    let node = app.preview.tree.as_ref().and_then(|t| node_at(t, path));
    if let Some(key @ RowKey::Own { .. }) = node.and_then(MenuNode::key) {
        app.select_shown(key);
    }
}

/// Click-to-select: an entry of the user's, or one of Windows', whose details have the rules that
/// change it.
fn clicked(app: &mut App, path: &NodePath) {
    let node = app.preview.tree.as_ref().and_then(|t| node_at(t, path));
    let key = node.and_then(MenuNode::key);
    let selected = key.is_some_and(|key| app.select_shown(key));
    if app.tab() == Tab::Preview {
        // Only a narrow window looks at it.
        app.columns.details = selected;
    }
}

struct FrameInput<'a> {
    /// What can be seen of the scroll content at a time.
    room: Vec2,
    delay: std::time::Duration,
    now: Instant,
    /// Something is being dragged.
    dragging: bool,
    /// Its rows can't be clicked or dragged.
    looks_only: bool,
    /// What the menu is drawn over (already painted).
    backdrop: &'a BackdropView,
}

/// The egui families the preview draws with.
struct Fonts {
    text: FontFamily,
    /// Segoe Fluent Icons or MDL2 (or the theme's `image.glyph`), when installed and loaded.
    glyph: Option<FontFamily>,
    /// Shell's own glyph font, when loaded and the theme names no glyph font: it draws the
    /// glyphs it has, ahead of `glyph`.
    shell: Option<ShellGlyphs>,
}

impl Fonts {
    /// The family glyph `ch` is drawn with when the config names no font for it.
    fn glyph_for(&self, ch: char) -> Option<FontFamily> {
        glyph_family(ch, self.shell.as_ref(), self.glyph.clone())
    }
}

/// The egui family of the glyph font `name` once egui has it: an installed font, or Shell's own
/// glyph font (`Nilesoft.Shell`) when it is loaded. Fonts that are not there are not looked up.
pub(crate) fn glyph_font_named(
    ctx: &Context,
    index: Option<&FontIndex>,
    name: &str,
) -> Option<FontFamily> {
    let index = index?;
    let shell = shell_glyphs(ctx).is_some() && name.trim().eq_ignore_ascii_case(SHELL_FONT_FAMILY);
    if !shell && index.find(name).is_none() {
        return None;
    }
    match ensure_font(ctx, index, name, 400, false) {
        (f, None) => usable(ctx, f),
        _ => None,
    }
}

/// The fonts of the menu's theme; what is wrong with them is said in the notes.
fn resolve_fonts(ctx: &Context, p: &mut PreviewState) -> Fonts {
    let (fonts, missing) = fonts_of(ctx, p.theme.as_ref());
    if p.theme.is_some() && FontIndex::ready().is_some() {
        p.set_font_notes(missing, take_gave_up(ctx));
    }
    fonts
}

/// The theme's font and the glyph font, once the font index is ready and egui has them;
/// until then (and in tests, which never scan) the default proportional font. Shell's own glyph
/// font needs no index. With them, what is said of a text font that isn't there.
fn fonts_of(ctx: &Context, theme: Option<&ResolvedTheme>) -> (Fonts, Option<String>) {
    let shell = shell_glyphs(ctx).filter(|g| usable(ctx, g.family().clone()).is_some());
    let (Some(index), Some(theme)) = (FontIndex::ready(), theme) else {
        let fallback = Fonts {
            text: FontFamily::Proportional,
            glyph: None,
            shell,
        };
        return (fallback, None);
    };
    let (text, note) = ensure_font(
        ctx,
        index,
        &theme.font_name,
        theme.font_weight,
        theme.font_italic,
    );
    let text = usable(ctx, text).unwrap_or(FontFamily::Proportional);
    // A glyph font the theme names draws every glyph, as in Shell.
    let themed = theme
        .glyph_font
        .as_deref()
        .and_then(|n| glyph_font_named(ctx, Some(index), n));
    let glyph = themed.clone().or_else(|| {
        ["Segoe Fluent Icons", "Segoe MDL2 Assets"]
            .into_iter()
            .find_map(|n| glyph_font_named(ctx, Some(index), n))
    });
    let shell = if themed.is_some() { None } else { shell };
    (Fonts { text, glyph, shell }, note)
}

/// `family` once egui has it (a font registered this frame becomes active next frame).
pub(crate) fn usable(ctx: &Context, family: FontFamily) -> Option<FontFamily> {
    if !matches!(family, FontFamily::Name(_)) || ctx.fonts(|f| f.families().contains(&family)) {
        return Some(family);
    }
    if let FontFamily::Name(name) = &family
        && font_retry(ctx, name)
    {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
    None
}

/// [`TextMeasure`] with egui's fonts, in points.
struct EguiMeasure {
    ctx: Context,
    family: FontFamily,
}

impl EguiMeasure {
    fn id(&self, font: &FontSpec) -> FontId {
        FontId::new(font.size, self.family.clone())
    }
}

impl TextMeasure for EguiMeasure {
    fn width(&self, text: &str, font: &FontSpec) -> f32 {
        let id = self.id(font);
        self.ctx.fonts_mut(|f| {
            f.layout_no_wrap(text.to_owned(), id, Color32::WHITE)
                .size()
                .x
        })
    }

    fn line_height(&self, font: &FontSpec) -> f32 {
        let id = self.id(font);
        self.ctx.fonts_mut(|f| f.row_height(&id))
    }
}

fn color(c: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

fn rect(r: PRect, offset: Vec2) -> Rect {
    Rect::from_min_size(Pos2::new(r.x, r.y) + offset, Vec2::new(r.w, r.h))
}

fn radius(px: f32) -> CornerRadius {
    CornerRadius::same(px.clamp(0.0, 64.0) as u8)
}

/// Rows the user can act on: never separators, labels or disabled rows.
fn actionable(row: &Row) -> bool {
    row.kind != NodeKind::Separator && row.state == VisState::Normal
}

/// The topmost panel under `pos` and the actionable row there.
fn hit_row(list: &DrawList, pos: Pos2) -> Option<(usize, &Row)> {
    let pi = list
        .panels
        .iter()
        .rposition(|p| p.rect.contains(pos.x, pos.y))?;
    let row = list.panels[pi]
        .rows
        .iter()
        .find(|r| r.rect.contains(pos.x, pos.y))?;
    actionable(row).then_some((pi, row))
}

/// Hover → open chain: the row under the pointer, held for the show delay, opens its submenu
/// (or, for an item, closes the panels deeper than its own). The selection's pinned chain
/// stays open when the new chain leads into it.
fn update_hover(p: &mut PreviewState, pointer: Option<Pos2>, input: &FrameInput, ctx: &Context) {
    let under = p
        .drawn
        .as_ref()
        .zip(pointer)
        .and_then(|((_, list), pos)| hit_row(list, pos))
        .map(|(pi, row)| (pi, row.path.clone(), row.kind));
    let path = under.as_ref().map(|u| u.1.clone());
    if path != p.hover {
        p.hover = path;
        p.hover_since = Some(input.now);
        p.hover_applied = false;
    }
    let Some((panel, path, kind)) = under else {
        return;
    };
    if p.hover_applied {
        return;
    }
    let since = p.hover_since.unwrap_or(input.now);
    let elapsed = input.now.saturating_duration_since(since);
    if elapsed < input.delay {
        ctx.request_repaint_after(input.delay - elapsed);
        return;
    }
    let mut chain: Vec<NodePath> = p.open.iter().take(panel).cloned().collect();
    if kind == NodeKind::Menu {
        chain.push(path);
    }
    if p.pinned.starts_with(&chain) {
        chain = p.pinned.clone();
    }
    p.open = chain;
    p.hover_applied = true;
}

/// Puts each submenu's panel to the right of its parent's. One that would run off the end of `room`
/// moves up, as on a screen, but stays beside the right-click menu when that is higher. What is wider
/// or higher than the room scrolls.
fn place(list: &mut DrawList, room: f32) {
    let Some(root) = list.panels.first().map(|p| p.rect) else {
        return;
    };
    let bottom = room.max(root.y + root.h);
    let mut parent_dy = 0.0;
    for i in 1..list.panels.len() {
        let parent = list.panels[i - 1].rect;
        let panel = &mut list.panels[i];
        let wanted = panel.rect.y + parent_dy;
        let y = wanted.min((bottom - panel.rect.h).max(root.y));
        let dx = parent.x + parent.w - SUBMENU_OVERLAP - panel.rect.x;
        let dy = y - panel.rect.y;
        panel.rect.x += dx;
        panel.rect.y += dy;
        for r in &mut panel.rows {
            r.rect.x += dx;
            r.rect.y += dy;
            if let Some(ir) = &mut r.icon_rect {
                ir.x += dx;
                ir.y += dy;
            }
        }
        parent_dy = dy;
    }
}

/// What a panel needs after it: for its shadow, and to the edge.
fn pad(theme: &ResolvedTheme) -> f32 {
    theme.shadow.map_or(0.0, |s| s.size + s.offset) + MARGIN
}

/// Lays out (when needed), paints and wires up the menu; returns the clicked row's path.
fn paint_menu(
    ui: &mut egui::Ui,
    p: &mut PreviewState,
    icons: &mut IconCache,
    system: &dyn System,
    fonts: &Fonts,
    input: &FrameInput,
) -> MenuOut {
    let ctx = ui.ctx().clone();
    let origin = ui.min_rect().min.to_vec2();
    let pointer = ctx
        .pointer_hover_pos()
        .filter(|_| ui.rect_contains_pointer(ui.clip_rect()))
        .map(|pos| pos - origin);
    update_hover(p, pointer, input, &ctx);

    let key = LayoutKey {
        rebuilds: p.rebuild_count(),
        open: p.open.clone(),
        font: format!("{:?}", fonts.text),
        room: input.room.y.round() as i32,
    };
    if p.drawn.as_ref().is_none_or(|(k, _)| *k != key) {
        let (Some(tree), Some(theme)) = (&p.tree, &p.theme) else {
            return MenuOut::default();
        };
        let env = PreviewEnv {
            scenario: p.scenario(),
            system,
            theme_dark: theme.dark,
            image_colors: theme.image_colors,
        };
        let measure = EguiMeasure {
            ctx: ctx.clone(),
            family: fonts.text.clone(),
        };
        let mut list =
            layout_with_icons(tree, theme, &p.open, (MARGIN, MARGIN), &measure, &mut |n| {
                tree.image_decl(n, &env)
            });
        let room = input.room.y - pad(theme);
        place(&mut list, room);
        // A chain that no longer leads through the menus is cut where it breaks.
        let shown = list.panels.len().saturating_sub(1);
        let mut key = key;
        if p.open.len() > shown {
            p.open.truncate(shown);
            key.open.truncate(shown);
        }
        p.drawn = Some((key, list));
    }
    let Some((_, list)) = p.drawn.as_ref() else {
        return MenuOut::default();
    };
    let theme = &list.theme;

    // The scroll content: every panel plus its shadow and the margin.
    let mut extent = Vec2::ZERO;
    for panel in &list.panels {
        let end = Vec2::new(panel.rect.x + panel.rect.w, panel.rect.y + panel.rect.h);
        extent = extent.max(end + Vec2::splat(pad(theme)));
    }
    ui.expand_to_include_rect(Rect::from_min_size(origin.to_pos2(), extent));

    let painter = ui.painter().clone();

    let Some(tree) = p.tree.as_ref() else {
        return MenuOut::default();
    };
    let mut out = MenuOut::default();
    for panel in &list.panels {
        let prect = rect(panel.rect, origin);
        paint_panel(&painter, prect, theme, input.backdrop);
        for row in &panel.rows {
            let r = rect(row.rect, origin);
            if row.kind == NodeKind::Separator {
                painter.rect_filled(r, 0.0, color(theme.separator.color));
                continue;
            }
            let active = actionable(row)
                && (p.hover.as_ref() == Some(&row.path) || p.open.contains(&row.path));
            let selected = p.selected.as_ref() == Some(&row.path);
            let style = RowStyle {
                active: active || selected,
                selected,
                ..RowStyle::plain(theme, fonts)
            };
            // One out of sight still has its place for the keyboard and for screen readers.
            let seen = ui.is_rect_visible(r);
            if seen {
                paint_row(&painter, r, row, &style, icons, origin);
            }
            if selected && p.reveal {
                ui.scroll_to_rect(r.expand(REVEAL_MARGIN), None);
            }

            let ok = actionable(row);
            let label = if row.text.is_empty() {
                "(untitled)".to_string()
            } else {
                row.text.clone()
            };
            let node = node_at(tree, &row.path);
            // Stable across frames: the row's context menu is remembered under it.
            let key = node.and_then(MenuNode::key);
            let id = match &key {
                Some(key) => row_id(key),
                None => Id::unique(("nss-preview-row", &row.path.0)),
            };
            let sense = if ok && !input.looks_only {
                Sense::click_and_drag()
            } else {
                Sense::hover()
            };
            let resp = ui.interact(r, id, sense);
            resp.widget_info(|| WidgetInfo::selected(Role::MenuItem, ok, selected, &label));
            if row.kind == NodeKind::Menu {
                let open = p.open.contains(&row.path);
                ctx.accesskit_node_builder(resp.id, |n| n.set_expanded(open));
            }
            if row.side_effect {
                let fx = side_effect_rect(r);
                let id = egui::Id::unique(("nss-preview-side-effect", &row.path.0));
                let resp = ui.interact(fx, id, Sense::hover());
                resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, ONLY_REAL));
                resp.on_hover_text(ONLY_REAL);
            }
            // What has the focus or a menu may be scrolled away with it, and a screen reader can
            // click any row.
            let menu_of = key.map(MenuOf::Entry);
            let has_menu = menu_of.as_ref().is_some_and(|of| has_open_menu(&ctx, of));
            if !seen && !resp.has_focus() && !has_menu && !resp.clicked() {
                continue;
            }
            focus_ring(ui, &resp);
            let tip = node
                .and_then(|n| n.tip.clone())
                .filter(|_| theme.tip.enabled);
            let reasons = node.map(|n| n.undetermined.clone()).unwrap_or_default();
            let resp = if tip.is_some() || !reasons.is_empty() {
                resp.on_hover_ui(|ui| {
                    if let Some(tip) = &tip {
                        let c = theme.tip.default;
                        egui::Frame::new()
                            .fill(color(c.back))
                            .inner_margin(4.0)
                            .show(ui, |ui| ui.colored_label(color(c.text), tip));
                    }
                    for why in &reasons {
                        ui.weak(format!("undetermined: {why}"));
                    }
                })
            } else {
                resp
            };
            if ok && resp.clicked() {
                out.click = Some(row.path.clone());
            }
            // A right-click selects its row too, so the menu acts on it.
            if ok && resp.secondary_clicked() {
                out.right_click = Some(row.path.clone());
            }
            if ok
                && resp.drag_started()
                && let Some(n) = node
            {
                out.drag_started = Some(match &n.source {
                    Some(src) => Dragged::Entry(src.clone()),
                    None => Dragged::System {
                        title: n.title.clone(),
                        sys_id: n.sys_id.clone(),
                        modified_by: n.modified_by.clone(),
                        path: row.path.clone(),
                    },
                });
            }
            // Only entries of the user's files; system rows have no menu.
            if ok
                && let Some(src) = node.and_then(|n| n.source.as_ref())
                && let Some(of) = menu_of
            {
                let menu = row_menu(ui, &resp, of, |ui, focus| {
                    row_menu_entries(ui, row.kind == NodeKind::Menu, focus)
                });
                if menu.opened {
                    out.right_click = Some(row.path.clone());
                }
                if let Some(action) = menu.action {
                    let sel = Selection {
                        file: src.file.clone(),
                        range: src.range,
                    };
                    out.action = Some((sel, action));
                }
            }
        }
    }
    if input.dragging
        && let Some(pos) = pointer
        && let Some((parent, index, y, x)) = drop_slot(list, pos)
    {
        let mark = DropMark::Line {
            x: egui::Rangef::new(x.0 + origin.x, x.1 + origin.x),
            y: y + origin.y,
        };
        out.drop = Some((DropTarget::Preview { parent, index }, mark));
    }
    // Once; one that isn't in this menu is still to come into view when it is.
    p.reveal &= p.selected.is_none();
    out
}

/// The icon that a [`Picture`]'s entry has.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PictureIcon {
    /// The one it has in the menu.
    Own,
    Other(Option<IconSource>),
}

/// The menu around one entry, to look at only. It is laid out once per entry and icon, on a copy of
/// what the Preview shows.
pub(crate) struct Picture {
    entry: SourceRef,
    icon: PictureIcon,
    rebuilds: u64,
    font: FontFamily,
    /// The panel, its look and which row the entry is; `None` when it isn't in the menu.
    shown: Option<(Panel, ResolvedTheme, usize)>,
    /// `shown` is the one before: the entry isn't in the menu now.
    held: bool,
}

impl Picture {
    /// Makes `picture` the one of `entry` with `icon`, when it isn't. `holds`: when the menu has no
    /// such entry any more, the picture stays as it was.
    pub(crate) fn update(
        picture: &mut Option<Picture>,
        app: &mut App,
        ctx: &Context,
        entry: &SourceRef,
        icon: PictureIcon,
        holds: bool,
    ) {
        let font = resolve_fonts(ctx, &mut app.preview).text;
        let rebuilds = app.preview.rebuild_count();
        let same = |p: &Picture| {
            p.entry == *entry
                && p.icon == icon
                && p.rebuilds == rebuilds
                && p.font == font
                && (holds || !p.held)
        };
        if picture.as_ref().is_some_and(same) {
            return;
        }
        let measure = EguiMeasure {
            ctx: ctx.clone(),
            family: font.clone(),
        };
        let shown = menu_around(&app.preview, app.system.as_ref(), entry, &icon, &measure);
        let before = picture.take().filter(|_| holds && shown.is_none());
        let before = before.and_then(|p| p.shown);
        let held = before.is_some();
        app.preview.pictures_made += 1;
        *picture = Some(Picture {
            entry: entry.clone(),
            icon,
            rebuilds,
            font,
            shown: shown.or(before),
            held,
        });
    }

    pub(crate) fn has_entry(&self) -> bool {
        self.shown.is_some()
    }

    /// In `area`, over the Preview's backdrop: the entry's row is in the middle when the menu is
    /// larger.
    pub(crate) fn paint(&self, app: &mut App, ui: &mut egui::Ui, area: Rect) {
        let Some((panel, theme, entry)) = &self.shown else {
            return;
        };
        let fonts = resolve_fonts(ui.ctx(), &mut app.preview);
        paint_still(
            app,
            ui,
            area,
            panel,
            &RowStyle::plain(theme, &fonts),
            Some(*entry),
        );
    }
}

/// A panel at the origin in `area`, over the Preview's backdrop: the row `marked` is in the middle
/// when the menu is larger, else its top shows.
fn paint_still(
    app: &mut App,
    ui: &mut egui::Ui,
    area: Rect,
    panel: &Panel,
    style: &RowStyle,
    marked: Option<usize>,
) {
    let theme = style.theme;
    let ctx = ui.ctx().clone();
    let painter = ui.painter_at(area);
    app.backdrop
        .paint(&ctx, &painter, area, app.system.as_ref());
    let room = area.height() - 2.0 * MARGIN;
    let y = match marked.map(|i| &panel.rows[i].rect) {
        _ if panel.rect.h <= room => (area.height() - panel.rect.h) / 2.0,
        Some(row) => {
            let middle = area.height() / 2.0 - (row.y + row.h / 2.0);
            middle.clamp(area.height() - MARGIN - panel.rect.h, MARGIN)
        }
        None => MARGIN,
    };
    // A wide one shows its start, where the icons are.
    let x = ((area.width() - panel.rect.w) / 2.0).max(MARGIN);
    let origin = area.min.to_vec2() + Vec2::new(x, y);
    paint_panel(&painter, rect(panel.rect, origin), theme, &app.backdrop);
    for (i, row) in panel.rows.iter().enumerate() {
        let r = rect(row.rect, origin);
        if !r.intersects(area) {
            continue;
        }
        if row.kind == NodeKind::Separator {
            painter.rect_filled(r, 0.0, color(theme.separator.color));
            continue;
        }
        let style = RowStyle {
            active: Some(i) == marked,
            ..*style
        };
        paint_row(&painter, r, row, &style, &mut app.icons, origin);
    }
    let id = Id::unique("icon_menu_picture");
    ui.interact(area, id, Sense::hover())
        .widget_info(|| WidgetInfo::labeled(Role::Image, true, "Picture of the menu"));
    ctx.accesskit_node_builder(id, |node| {
        let titles = panel.rows.iter().map(|row| row.text.as_str());
        let titles: Vec<&str> = titles.filter(|text| !text.is_empty()).collect();
        node.set_description(titles.join(", "));
    });
}

/// The right-click menu of a project in the folder `root` that isn't open, in `area`. Icon files
/// from elsewhere are left out: nothing but the project is read for it.
pub(crate) fn paint_project(
    app: &mut App,
    ui: &mut egui::Ui,
    area: Rect,
    menu: &ProjectMenu,
    root: &Path,
) {
    let (fonts, _) = fonts_of(ui.ctx(), Some(&menu.theme));
    let mut drawn = menu.drawn.borrow_mut();
    if drawn.as_ref().is_none_or(|(font, _)| *font != fonts.text) {
        let measure = EguiMeasure {
            ctx: ui.ctx().clone(),
            family: fonts.text.clone(),
        };
        *drawn = Some((fonts.text.clone(), project_panel(menu, root, &measure)));
        app.preview.pictures_made += 1;
    }
    let Some((_, Some(panel))) = drawn.as_ref() else {
        return;
    };
    let style = RowStyle {
        // An SVG file has the colours of this menu, not of the one in the Preview.
        image_colors: Some(menu.theme.image_colors),
        ..RowStyle::plain(&menu.theme, &fonts)
    };
    paint_still(app, ui, area, panel, &style, None);
}

/// The panel of the right-click menu of the project in the folder `root`, at the origin.
fn project_panel(menu: &ProjectMenu, root: &Path, measure: &EguiMeasure) -> Option<Panel> {
    let mut images = |name: &str| menu.images.get(name).cloned();
    let list = layout_with_icons(
        &menu.tree,
        &menu.theme,
        &[],
        (0.0, 0.0),
        measure,
        &mut images,
    );
    let mut panel = list.panels.into_iter().next()?;
    let is_ours = |path: &str| {
        let path = Path::new(path);
        path.starts_with(root) && !path.components().any(|c| c == Component::ParentDir)
    };
    for row in &mut panel.rows {
        row.icon
            .take_if(|icon| matches!(icon, IconSource::File { path, .. } if !is_ours(path)));
    }
    Some(panel)
}

/// The panel `entry` is in, at the origin, with `icon` on its row.
fn menu_around(
    p: &PreviewState,
    system: &dyn System,
    entry: &SourceRef,
    icon: &PictureIcon,
    measure: &EguiMeasure,
) -> Option<(Panel, ResolvedTheme, usize)> {
    let (mut tree, theme) = (p.tree.clone()?, p.theme.as_ref()?);
    let selection = Selection {
        file: entry.file.clone(),
        range: entry.range,
    };
    let path = find_source(&tree, &selection)?;
    let node = node_at_mut(&mut tree, &path)?;
    // Not the menu around one that is left out.
    if node.source.as_ref()?.range != entry.range {
        return None;
    }
    if matches!(icon, PictureIcon::Other(_)) {
        // Any image makes room for one.
        node.image = Some(nss_eval::Value::Null);
    }
    let mut open = chain_to(&tree, &path);
    open.retain(|menu| *menu != path);
    let mut list = p.with_env(system, |env| {
        layout_with_icons(&tree, theme, &open, (0.0, 0.0), measure, &mut |n| {
            tree.image_decl(n, env)
        })
    });
    let mut panel = list.panels.pop()?;
    let row = panel.rows.iter().position(|r| r.path == path)?;
    if let PictureIcon::Other(icon) = icon {
        panel.rows[row].icon.clone_from(icon);
    }
    let left = panel.rect.x;
    let top = panel.rect.y;
    for r in &mut panel.rows {
        for at in std::iter::once(&mut r.rect).chain(&mut r.icon_rect) {
            at.x -= left;
            at.y -= top;
        }
    }
    (panel.rect.x, panel.rect.y) = (0.0, 0.0);
    Some((panel, list.theme, row))
}

/// The drop slot under `pos` (content coordinates) in the topmost panel there: before or after
/// the nearest row by which half the pointer is in, as (parent, index, line y, line x range). The
/// pointer's column comes first: rows of other columns are beside it, not below.
/// An empty panel takes a drop at its start.
fn drop_slot(list: &DrawList, pos: Pos2) -> Option<(NodePath, usize, f32, (f32, f32))> {
    let panel = list
        .panels
        .iter()
        .rev()
        .find(|p| p.rect.contains(pos.x, pos.y))?;
    let x = (panel.rect.x, panel.rect.x + panel.rect.w);
    let off = |at: f32, from: f32, size: f32| (from - at).max(at - (from + size)).max(0.0);
    let away = |r: &PRect| (off(pos.x, r.x, r.w), off(pos.y, r.y, r.h));
    let Some(row) = panel.rows.iter().min_by(|a, b| {
        let (a, b) = (away(&a.rect), away(&b.rect));
        a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
    }) else {
        return Some((panel.path.clone(), 0, panel.rect.y, x));
    };
    let (&last, parent) = row.path.0.split_last()?;
    let lower = pos.y >= row.rect.y + row.rect.h / 2.0;
    let y = if lower {
        row.rect.y + row.rect.h
    } else {
        row.rect.y
    };
    let x = (row.rect.x, row.rect.x + row.rect.w);
    Some((NodePath(parent.to_vec()), last + usize::from(lower), y, x))
}

fn list_font_size(theme: &ResolvedTheme) -> f32 {
    if theme.font_size.is_finite() {
        theme.font_size.clamp(1.0, 200.0)
    } else {
        12.0
    }
}

/// Shadow, background (over a blurred sample of the backdrop for a translucent acrylic or mica
/// menu) and border.
fn paint_panel(painter: &Painter, r: Rect, theme: &ResolvedTheme, backdrop: &BackdropView) {
    let rad = theme.border.map_or(0.0, |b| b.radius);
    if let Some(s) = theme.shadow.filter(|s| s.size > 0.0 && s.color.a > 0) {
        let base = r.translate(Vec2::splat(s.offset));
        for i in (1..=3).rev() {
            let grow = s.size * i as f32 / 3.0;
            let a = (f32::from(s.color.a) / (i as f32 + 1.0)) as u8;
            let c = Color32::from_rgba_unmultiplied(s.color.r, s.color.g, s.color.b, a);
            painter.rect_filled(base.expand(grow), radius(rad + grow), c);
        }
    }
    backdrop.paint_under(
        painter,
        r,
        radius(rad),
        theme.background_effect,
        color(theme.background),
        theme.effect_tint.map(color),
    );
    painter.rect_filled(r, radius(rad), color(theme.background));
    if let Some(g) = &theme.gradient {
        // Clipped to the panel's rectangle; the rounded corners are not cut exactly.
        let clipped = painter.with_clip_rect(r.intersect(painter.clip_rect()));
        clipped.add(Shape::mesh(gradient_mesh(r, g)));
    }
    if let Some(b) = theme.border.filter(|b| b.size > 0.0) {
        painter.rect_stroke(
            r,
            radius(rad),
            Stroke::new(b.size, color(b.color)),
            StrokeKind::Inside,
        );
    }
}

/// Segments in one ring of a radial gradient.
const RADIAL_SEGMENTS: u32 = 32;

/// Whether `rect` and the shape's numbers are all finite and the radius is not negative: the
/// mesh of anything else would be garbage, so it is empty.
fn finite_shape(rect: Rect, shape: &GradientShape) -> bool {
    let nums = match *shape {
        GradientShape::Linear { x1, x2, y1, y2 } => [x1, x2, y1, y2],
        GradientShape::Radial { cx, cy, r } => [cx, cy, r, 0.0],
    };
    let radius_ok = !matches!(*shape, GradientShape::Radial { r, .. } if r < 0.0);
    radius_ok && nums.iter().all(|n| n.is_finite()) && rect.min.is_finite() && rect.max.is_finite()
}

/// The gradient as a mesh over `rect`, which may extend past it (paint it clipped to `rect`).
///
/// Linear: a band across the axis per stop interval, plus flat bands before the first and after
/// the last stop. Radial: a fan to the first ring, a ring of quads per stop interval, and a flat
/// outer ring of the last colour.
pub(crate) fn gradient_mesh(rect: Rect, g: &Gradient) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    let (Some(&(_, first)), Some(&(_, last))) = (g.stops.first(), g.stops.last()) else {
        return mesh;
    };
    if !finite_shape(rect, &g.shape) {
        return mesh;
    }
    let at = |fx: f32, fy: f32| rect.min + Vec2::new(fx * rect.width(), fy * rect.height());
    let reach = rect.size().length().max(1.0);
    match g.shape {
        GradientShape::Linear { x1, x2, y1, y2 } => {
            let (p0, p1) = (at(x1, y1), at(x2, y2));
            let axis = if p0 == p1 { Vec2::X } else { p1 - p0 };
            let across = axis.normalized().rot90() * reach;
            // Positions on the axis, as multiples of it, with the flat bands at both ends.
            let pad = reach / axis.length().max(1.0);
            let mut lines = vec![(-pad, first)];
            lines.extend(g.stops.iter().copied());
            lines.push((1.0 + pad, last));
            let mut prev: Option<u32> = None;
            for (t, c) in lines {
                let centre = p0 + axis * t;
                let c = color(c);
                let i = mesh.vertices.len() as u32;
                mesh.colored_vertex(centre - across, c);
                mesh.colored_vertex(centre + across, c);
                if let Some(p) = prev {
                    mesh.add_triangle(p, p + 1, i);
                    mesh.add_triangle(p + 1, i + 1, i);
                }
                prev = Some(i);
            }
        }
        GradientShape::Radial { cx, cy, r } => {
            let centre = at(cx, cy);
            let size = r * rect.width().max(rect.height());
            let mut rings: Vec<(f32, Color32)> =
                g.stops.iter().map(|&(o, c)| (o * size, color(c))).collect();
            rings.push((size + 2.0 * reach, color(last)));
            let hub = mesh.vertices.len() as u32;
            mesh.colored_vertex(centre, color(first));
            let mut prev: Option<u32> = None;
            for (ring_radius, c) in rings {
                let start = mesh.vertices.len() as u32;
                for k in 0..RADIAL_SEGMENTS {
                    let a = k as f32 / RADIAL_SEGMENTS as f32 * std::f32::consts::TAU;
                    mesh.colored_vertex(centre + Vec2::angled(a) * ring_radius, c);
                }
                for k in 0..RADIAL_SEGMENTS {
                    let next = (k + 1) % RADIAL_SEGMENTS;
                    match prev {
                        None => mesh.add_triangle(hub, start + k, start + next),
                        Some(p) => {
                            mesh.add_triangle(p + k, start + k, start + next);
                            mesh.add_triangle(p + k, start + next, p + next);
                        }
                    }
                }
                prev = Some(start);
            }
        }
    }
    mesh
}

struct RowStyle<'a> {
    theme: &'a ResolvedTheme,
    fonts: &'a Fonts,
    font_size: f32,
    /// Hovered, the parent of an open submenu, or the selected entry.
    active: bool,
    /// The selected entry has a ring around it.
    selected: bool,
    /// For an SVG file's `@image.color1`..`3`, when not those of the Preview's theme.
    image_colors: Option<[Rgba; 3]>,
}

impl<'a> RowStyle<'a> {
    fn plain(theme: &'a ResolvedTheme, fonts: &'a Fonts) -> RowStyle<'a> {
        RowStyle {
            theme,
            fonts,
            font_size: list_font_size(theme),
            active: false,
            selected: false,
            image_colors: None,
        }
    }
}

fn side_effect_rect(r: Rect) -> Rect {
    Rect::from_min_size(
        Pos2::new(r.max.x - 14.0, r.center().y - 7.0),
        Vec2::splat(14.0),
    )
}

/// A glyph in the glyph font, or `fallback` in the text font when there is none.
fn glyph_text(fonts: &Fonts, ch: char, fallback: &str, size: f32) -> (String, FontId) {
    match fonts.glyph_for(ch) {
        Some(f) => (ch.to_string(), FontId::new(size, f)),
        None => (fallback.to_string(), FontId::new(size, fonts.text.clone())),
    }
}

fn paint_row(
    painter: &Painter,
    r: Rect,
    row: &Row,
    s: &RowStyle,
    icons: &mut IconCache,
    origin: Vec2,
) {
    let t = s.theme;
    let rad = radius(t.item_radius);
    let pick = |c: &nss_preview::StateColors| match (row.state, s.active) {
        (VisState::Disabled, true) => c.select_disabled,
        (VisState::Disabled, false) => c.normal_disabled,
        (_, true) => c.select,
        (_, false) => c.normal,
    };
    let back = color(pick(&t.item_back));
    if back.a() > 0 {
        painter.rect_filled(r, rad, back);
    }
    let border = color(pick(&t.item_border));
    if border.a() > 0 {
        painter.rect_stroke(r, rad, Stroke::new(1.0, border), StrokeKind::Inside);
    }
    let text_color = color(pick(&t.item_text));
    let pad = t.item_padding;
    let font = FontId::new(s.font_size, s.fonts.text.clone());

    // Icon, or the check mark in the icon slot.
    if let (Some(ir), Some(icon)) = (row.icon_rect, &row.icon) {
        paint_icon(
            painter,
            rect(ir, origin),
            icon,
            s,
            icons,
            color(pick(&t.symbol)),
            s.image_colors,
        );
    }
    if row.check != 0 {
        let slot = Rect::from_min_size(
            Pos2::new(r.min.x + pad.left, r.min.y),
            Vec2::new(t.image_size.max(12.0), r.height()),
        );
        let (ch, fallback) = if row.check == 2 {
            (RADIO, "●")
        } else {
            (CHECKMARK, "✔")
        };
        let (text, id) = glyph_text(s.fonts, ch, fallback, s.font_size);
        let c = color(pick(if row.check == 2 {
            &t.bullet
        } else {
            &t.checkmark
        }));
        painter.text(slot.center(), egui::Align2::CENTER_CENTER, text, id, c);
    }

    // Title, with the mnemonic underlined.
    let slot = if t.image_enabled {
        t.image_size + t.image_gap
    } else {
        0.0
    };
    let text_pos = Pos2::new(r.min.x + pad.left + slot, r.center().y);
    let galley = painter.layout_no_wrap(row.text.clone(), font.clone(), text_color);
    let top_left = Pos2::new(text_pos.x, text_pos.y - galley.size().y / 2.0);
    if let Some(m) = row.mnemonic {
        let a = galley.pos_from_cursor(CCursor::new(m));
        let b = galley.pos_from_cursor(CCursor::new(m + 1));
        if b.min.x > a.min.x {
            let y = top_left.y + a.max.y - 1.0;
            painter.line_segment(
                [
                    Pos2::new(top_left.x + a.min.x, y),
                    Pos2::new(top_left.x + b.min.x, y),
                ],
                Stroke::new(1.0, text_color),
            );
        }
    }
    painter.galley(top_left, galley, text_color);

    // Keys, right-aligned before the chevron.
    let chevron_w = if row.chevron { CHEVRON_W } else { 0.0 };
    if let Some(keys) = &row.keys {
        painter.text(
            Pos2::new(r.max.x - pad.right - chevron_w, r.center().y),
            egui::Align2::RIGHT_CENTER,
            keys,
            font.clone(),
            text_color,
        );
    }
    if row.chevron {
        let (text, id) = glyph_text(s.fonts, CHEVRON, "›", s.font_size * 0.8);
        painter.text(
            Pos2::new(r.max.x - pad.right - CHEVRON_W / 2.0, r.center().y),
            egui::Align2::CENTER_CENTER,
            text,
            id,
            color(pick(&t.chevron)),
        );
    }
    if row.dashed {
        let r = r.shrink(0.5);
        let path = [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
            r.left_top(),
        ];
        painter.extend(Shape::dashed_line(
            &path,
            Stroke::new(1.0, text_color),
            3.0,
            2.0,
        ));
    }
    if row.side_effect {
        painter.text(
            side_effect_rect(r).center(),
            egui::Align2::CENTER_CENTER,
            "⚠",
            FontId::proportional(11.0),
            PREVIEW_WARNING,
        );
    }
    if s.selected {
        // Dark on both sides of the ring, so it shows on any menu and wallpaper.
        let edge = Stroke::new(4.0, PREVIEW_RING_EDGE);
        painter.rect_stroke(r.shrink(1.0), rad, edge, StrokeKind::Outside);
        painter.rect_stroke(r, rad, Stroke::new(2.0, PREVIEW_RING), StrokeKind::Outside);
    }
}

/// Paints `icon` into `rect` for a row on `back` with text in `text`, colours of the window's
/// look: what the icon has in the menu's own colours is drawn in the row's where it would hardly
/// show. Nothing without a theme.
pub(crate) fn paint_icon_on(
    app: &mut App,
    ui: &egui::Ui,
    rect: Rect,
    icon: &IconSource,
    back: Color32,
    text: Color32,
) {
    let fonts = resolve_fonts(ui.ctx(), &mut app.preview);
    let Some((icon, colors)) = recolored(app, icon, back, text) else {
        return;
    };
    let Some(theme) = app.preview.theme.as_ref() else {
        return;
    };
    let style = RowStyle {
        font_size: rect.height(),
        ..RowStyle::plain(theme, &fonts)
    };
    let icons = &mut app.icons;
    paint_icon(ui.painter(), rect, &icon, &style, icons, text, Some(colors));
}

/// `icon` as [`paint_icon_on`] draws it, and what an SVG file's `@image.color1`..`3` are then.
pub(crate) fn recolored(
    app: &App,
    icon: &IconSource,
    back: Color32,
    text: Color32,
) -> Option<(IconSource, [Rgba; 3])> {
    let theme = app.preview.theme.as_ref()?;
    let shown = |c: Rgba| {
        let [r, g, b, a] = legible_mark(color(c), back, text).to_array();
        Rgba { r, g, b, a }
    };
    let colors = theme.image_colors.map(shown);
    let mut icon = icon.clone();
    match &mut icon {
        IconSource::Glyph { color: Some(c), .. } => *c = shown(*c),
        IconSource::Svg(svg) => {
            for (old, new) in theme.image_colors.iter().zip(&colors) {
                if old != new {
                    *svg = svg.replace(&old.to_hex(), &new.to_hex());
                }
            }
        }
        _ => {}
    }
    Some((icon, colors))
}

/// `colors`: for an SVG file's `@image.color1`..`3`, when not the theme's.
fn paint_icon(
    painter: &Painter,
    ir: Rect,
    icon: &IconSource,
    s: &RowStyle,
    icons: &mut IconCache,
    symbol: Color32,
    colors: Option<[Rgba; 3]>,
) {
    let glyph = match icon {
        IconSource::Glyph {
            ch, color: c, font, ..
        } => Some((*ch, c.map_or(symbol, color), font.as_deref())),
        IconSource::Builtin(name) => builtin_glyph(name).map(|ch| (ch, symbol, None)),
        _ => None,
    };
    if let Some((ch, c, font)) = glyph {
        let ctx = painter.ctx();
        let family = font
            .zip(FontIndex::ready())
            .and_then(
                |(name, index)| match ensure_font(ctx, index, name, 400, false) {
                    (f, None) => usable(ctx, f),
                    _ => None,
                },
            )
            .or_else(|| s.fonts.glyph_for(ch));
        match family {
            Some(f) => {
                painter.text(
                    ir.center(),
                    egui::Align2::CENTER_CENTER,
                    ch,
                    FontId::new(ir.height().max(1.0), f),
                    c,
                );
            }
            None => {
                // No icon font: a box keeps the slot visible.
                painter.rect_stroke(ir.shrink(2.0), 2.0, Stroke::new(1.0, c), StrokeKind::Inside);
            }
        }
        return;
    }
    let ppp = painter.ctx().pixels_per_point();
    let px = (ir.width() * ppp).round().clamp(1.0, 256.0) as u32;
    let texture = match colors {
        None => icons.get(painter.ctx(), icon, px),
        _ => icons.get_in(painter.ctx(), icon, px, colors),
    };
    if let Some(tex) = texture {
        painter.image(
            tex.id(),
            ir,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nss_preview::{Panel, resolve_theme};

    fn rgb(r: u8, g: u8, b: u8) -> Rgba {
        Rgba { r, g, b, a: 255 }
    }

    fn linear() -> GradientShape {
        GradientShape::Linear {
            x1: 0.0,
            x2: 1.0,
            y1: 0.0,
            y2: 0.0,
        }
    }

    #[test]
    fn gradient_paints() {
        let rect = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(200.0, 100.0));
        let stops = vec![
            (0.0, rgb(255, 0, 0)),
            (0.5, rgb(0, 255, 0)),
            (1.0, rgb(0, 0, 255)),
        ];
        let radial = GradientShape::Radial {
            cx: 0.5,
            cy: 0.5,
            r: 0.5,
        };
        for shape in [linear(), radial] {
            let g = Gradient {
                shape,
                stops: stops.clone(),
            };
            let mesh = gradient_mesh(rect, &g);
            assert!(!mesh.indices.is_empty() && mesh.indices.len().is_multiple_of(3));
            assert!(
                mesh.indices
                    .iter()
                    .all(|&i| (i as usize) < mesh.vertices.len())
            );
            for &(_, c) in &stops {
                assert!(
                    mesh.vertices.iter().any(|v| v.color == color(c)),
                    "{shape:?} lacks {c:?}"
                );
            }
        }
    }

    #[test]
    fn gradient_is_painted_in_the_panel() {
        let mut t = theme();
        t.gradient = Some(Gradient {
            shape: linear(),
            stops: vec![(0.0, rgb(255, 0, 1)), (1.0, rgb(1, 0, 255))],
        });
        let mut out = Context::default().run_ui(egui::RawInput::default(), |ui| {
            let painter = ui.painter().clone();
            let r = Rect::from_min_size(Pos2::ZERO, Vec2::splat(100.0));
            paint_panel(&painter, r, &t, &BackdropView::default());
        });
        out.textures_delta.clear();
        let marker = color(rgb(255, 0, 1));
        let painted = out.shapes.iter().any(
            |s| matches!(&s.shape, Shape::Mesh(m) if m.vertices.iter().any(|v| v.color == marker)),
        );
        assert!(painted);
        let clip = out
            .shapes
            .iter()
            .find(|s| matches!(&s.shape, Shape::Mesh(m) if m.vertices.iter().any(|v| v.color == marker)))
            .map(|s| s.clip_rect)
            .unwrap();
        assert!(
            Rect::from_min_size(Pos2::ZERO, Vec2::splat(100.0)).contains_rect(clip),
            "{clip:?}"
        );
    }

    #[test]
    fn gradient_mesh_survives_degenerate_input() {
        let stops = vec![(0.0, rgb(255, 0, 0)), (1.0, rgb(0, 0, 255))];
        let rects = [
            Rect::from_min_size(Pos2::ZERO, Vec2::ZERO),
            Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 0.0)),
            Rect::from_min_size(Pos2::ZERO, Vec2::splat(100.0)),
            Rect::from_min_size(Pos2::new(f32::NAN, 0.0), Vec2::splat(100.0)),
            Rect::from_min_size(Pos2::ZERO, Vec2::splat(f32::INFINITY)),
        ];
        let bad = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30];
        let mut shapes = vec![
            GradientShape::Linear {
                x1: 0.5,
                x2: 0.5,
                y1: 0.5,
                y2: 0.5,
            },
            GradientShape::Radial {
                cx: 0.5,
                cy: 0.5,
                r: 0.0,
            },
            GradientShape::Radial {
                cx: 0.5,
                cy: 0.5,
                r: -1.0,
            },
        ];
        for b in bad {
            shapes.push(GradientShape::Linear {
                x1: b,
                x2: 1.0,
                y1: 0.0,
                y2: b,
            });
            shapes.push(GradientShape::Radial {
                cx: b,
                cy: 0.5,
                r: b,
            });
        }
        for rect in rects {
            for &shape in &shapes {
                let mesh = gradient_mesh(
                    rect,
                    &Gradient {
                        shape,
                        stops: stops.clone(),
                    },
                );
                assert!(mesh.indices.len().is_multiple_of(3));
                assert!(
                    mesh.indices
                        .iter()
                        .all(|&i| (i as usize) < mesh.vertices.len())
                );
                assert!(
                    mesh.vertices
                        .iter()
                        .all(|v| v.pos.x.is_finite() && v.pos.y.is_finite()),
                    "{rect:?} {shape:?}"
                );
            }
        }
    }

    fn theme() -> ResolvedTheme {
        let td = tempfile::tempdir().unwrap();
        std::fs::write(td.path().join("shell.nss"), "").unwrap();
        let project = nss_model::project::Project::open(td.path()).unwrap();
        let scenario = nss_eval::builtin_scenarios().remove(0);
        resolve_theme(&project, &scenario, &nss_eval::FakeSystem::new())
    }

    fn row(kind: NodeKind, state: VisState, rect: PRect, path: &[usize]) -> Row {
        Row {
            rect,
            path: NodePath(path.to_vec()),
            kind,
            text: String::new(),
            mnemonic: None,
            keys: None,
            icon: None,
            icon_rect: Some(rect),
            chevron: false,
            check: 0,
            state,
            dashed: false,
            side_effect: false,
        }
    }

    fn r(x: f32, y: f32, w: f32, h: f32) -> PRect {
        PRect { x, y, w, h }
    }

    fn panel(rect: PRect, rows: Vec<Row>) -> Panel {
        Panel {
            rect,
            rows,
            path: NodePath::default(),
        }
    }

    #[test]
    fn hit_row_skips_separators_and_prefers_topmost() {
        let normal = |rect, path: &[usize]| row(NodeKind::Item, VisState::Normal, rect, path);
        let root = panel(
            r(0.0, 0.0, 100.0, 100.0),
            vec![
                normal(r(0.0, 0.0, 100.0, 20.0), &[0]),
                row(
                    NodeKind::Separator,
                    VisState::Normal,
                    r(0.0, 20.0, 100.0, 10.0),
                    &[1],
                ),
                row(
                    NodeKind::Item,
                    VisState::Disabled,
                    r(0.0, 30.0, 100.0, 20.0),
                    &[2],
                ),
                normal(r(0.0, 50.0, 100.0, 20.0), &[3]),
            ],
        );
        // Overlaps the root panel for x in 50..100.
        let sub = panel(
            r(50.0, 0.0, 100.0, 40.0),
            vec![normal(r(50.0, 0.0, 100.0, 20.0), &[0, 0])],
        );
        let list = DrawList {
            panels: vec![root, sub],
            theme: theme(),
        };
        let hit = |x, y| hit_row(&list, Pos2::new(x, y)).map(|(pi, row)| (pi, row.path.0.clone()));
        assert_eq!(hit(10.0, 10.0), Some((0, vec![0])), "root only");
        assert_eq!(hit(60.0, 10.0), Some((1, vec![0, 0])), "topmost panel wins");
        assert_eq!(hit(10.0, 25.0), None, "separator");
        assert_eq!(hit(10.0, 35.0), None, "disabled row");
        assert_eq!(hit(10.0, 55.0), Some((0, vec![3])));
        // Under the submenu panel but on none of its rows: no fall-through to the root row.
        assert_eq!(hit(60.0, 30.0), None);
        assert_eq!(hit(500.0, 500.0), None, "outside every panel");
    }

    #[test]
    fn drop_slot_counts_separators_and_takes_halves() {
        let item = |y, path: &[usize]| {
            row(
                NodeKind::Item,
                VisState::Normal,
                r(0.0, y, 100.0, 20.0),
                path,
            )
        };
        let root = panel(
            r(0.0, 0.0, 100.0, 70.0),
            vec![
                item(0.0, &[0]),
                row(
                    NodeKind::Separator,
                    VisState::Normal,
                    r(0.0, 20.0, 100.0, 10.0),
                    &[1],
                ),
                item(30.0, &[2]),
            ],
        );
        let mut empty = panel(r(150.0, 0.0, 100.0, 20.0), vec![]);
        empty.path = NodePath(vec![2]);
        let list = DrawList {
            panels: vec![root, empty],
            theme: theme(),
        };
        let slot = |x, y| drop_slot(&list, Pos2::new(x, y)).map(|(p, i, y, _)| (p.0, i, y));
        assert_eq!(
            slot(10.0, 5.0),
            Some((vec![], 0, 0.0)),
            "upper half: before"
        );
        assert_eq!(
            slot(10.0, 15.0),
            Some((vec![], 1, 20.0)),
            "lower half: after"
        );
        assert_eq!(
            slot(10.0, 45.0),
            Some((vec![], 3, 50.0)),
            "past the separator"
        );
        assert_eq!(
            slot(10.0, 60.0),
            Some((vec![], 3, 50.0)),
            "below the rows: nearest"
        );
        assert_eq!(slot(160.0, 5.0), Some((vec![2], 0, 0.0)), "an empty panel");
        assert_eq!(slot(500.0, 5.0), None, "outside every panel");
    }

    #[test]
    fn drop_slot_stays_in_its_column() {
        let item = |x, y, i| {
            let rect = r(x, y, 100.0, 20.0);
            row(NodeKind::Item, VisState::Normal, rect, &[i])
        };
        let rows = vec![item(0.0, 0.0, 0), item(0.0, 20.0, 1), item(100.0, 0.0, 2)];
        let list = DrawList {
            panels: vec![panel(r(0.0, 0.0, 200.0, 40.0), rows)],
            theme: theme(),
        };
        let slot = |x, y| drop_slot(&list, Pos2::new(x, y)).map(|(_, i, y, x)| (i, y, x));
        assert_eq!(slot(150.0, 5.0), Some((2, 0.0, (100.0, 200.0))));
        assert_eq!(
            slot(150.0, 35.0),
            Some((3, 20.0, (100.0, 200.0))),
            "below it"
        );
        assert_eq!(slot(50.0, 35.0), Some((2, 40.0, (0.0, 100.0))));
    }

    fn placed(root: PRect, sub: PRect, room: f32) -> Panel {
        let mut list = DrawList {
            panels: vec![
                panel(root, vec![]),
                panel(
                    sub,
                    vec![row(NodeKind::Item, VisState::Normal, sub, &[0, 0])],
                ),
            ],
            theme: theme(),
        };
        place(&mut list, room);
        list.panels.remove(1)
    }

    #[test]
    fn place_goes_right_and_stays_above_the_end() {
        let root = r(10.0, 5.0, 100.0, 50.0);
        // To the right, overlapping the parent, however narrow the room is.
        let p = placed(root, r(0.0, 0.0, 100.0, 50.0), 200.0);
        assert_eq!(p.rect.x, 10.0 + 100.0 - SUBMENU_OVERLAP);
        // Running off the end: moves up, and its rows and icons move with it.
        let low = r(0.0, 180.0, 100.0, 50.0);
        let p = placed(root, low, 200.0);
        assert_eq!(p.rect.y, 150.0);
        assert_eq!(p.rows[0].rect.y, 150.0);
        assert_eq!(p.rows[0].icon_rect.unwrap().y, 150.0);
        assert_eq!(p.rows[0].rect.x, p.rect.x);
        // The right-click menu is higher than the room: beside its last row there is room.
        let p = placed(r(10.0, 5.0, 100.0, 400.0), low, 200.0);
        assert_eq!(p.rect.y, 180.0);
        // Never above the right-click menu.
        let p = placed(root, r(0.0, 30.0, 100.0, 300.0), 200.0);
        assert_eq!(p.rect.y, 5.0);
    }
}
