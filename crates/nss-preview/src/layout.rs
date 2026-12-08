//! Renderer-agnostic layout: a menu level plus a resolved theme become a [`DrawList`] of
//! panels and rows in pixels, and [`hit`] maps a point back to a row.
//!
//! Geometry (all values are clamped to finite, bounded numbers first):
//! - A panel is inset by the border size. Each column is as wide as its widest row:
//!   `item_margin.l + padding.l + [image + gap] + text + [TEXT_GAP + keys] + [CHEVRON_W] +
//!   padding.r + item_margin.r`, but never below [`MIN_PANEL_WIDTH`] for the whole panel.
//! - A row is `max(line + padding.t + padding.b, image + padding, row_height)` tall, surrounded
//!   by `item_margin`. Separators are `separator.size` tall inside `separator.margin`.
//! - A submenu panel starts at the parent row's top and overlaps the parent by
//!   [`SUBMENU_OVERLAP`]; with `rtl` it opens to the left instead.

use crate::icons::{IconSource, icon_source};
use crate::theme::{ResolvedTheme, Sides, metrics};
use crate::tree::{MenuNode, MenuTree, NodeKind, VisState};
use nss_eval::Value;

/// Gap between a row's text and its shortcut keys.
pub const TEXT_GAP: f32 = 16.0;
/// Space reserved at the end of a row that opens a submenu.
pub const CHEVRON_W: f32 = 20.0;
/// Smallest panel width.
pub const MIN_PANEL_WIDTH: f32 = 120.0;
/// How far a submenu panel overlaps its parent.
pub const SUBMENU_OVERLAP: f32 = 2.0;

const MAX_PX: f32 = 4096.0;

pub trait TextMeasure {
    fn width(&self, text: &str, font: &FontSpec) -> f32;
    fn line_height(&self, font: &FontSpec) -> f32;
}

#[derive(Debug, Clone, PartialEq)]
pub struct FontSpec {
    pub family: String,
    pub size: f32,
    pub weight: u16,
    pub italic: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl PRect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// Indices from `MenuTree.root`; empty means the root menu itself.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NodePath(pub Vec<usize>);

#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub rect: PRect,
    pub rows: Vec<Row>,
    /// The menu this panel shows; empty is the root.
    pub path: NodePath,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub rect: PRect,
    pub path: NodePath,
    pub kind: NodeKind,
    pub text: String,
    /// Char index into `text` to underline.
    pub mnemonic: Option<usize>,
    pub keys: Option<String>,
    pub icon: Option<IconSource>,
    pub icon_rect: Option<PRect>,
    pub chevron: bool,
    /// 0 none, 1 check, 2 radio.
    pub check: u8,
    pub state: VisState,
    pub dashed: bool,
    pub side_effect: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawList {
    pub panels: Vec<Panel>,
    pub theme: ResolvedTheme,
}

fn fin(v: f32, max: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, max)
    } else {
        0.0
    }
}

fn sides(s: Sides) -> Sides {
    Sides {
        left: fin(s.left, 200.0),
        right: fin(s.right, 200.0),
        top: fin(s.top, 200.0),
        bottom: fin(s.bottom, 200.0),
    }
}

/// Splits `&` markers: `&&` is a literal `&`, `&x` marks `x` (the first mark wins).
fn parse_title(raw: &str) -> (String, Option<usize>) {
    let mut out = String::new();
    let mut mnemonic = None;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            match chars.peek() {
                Some('&') => {
                    chars.next();
                    out.push('&');
                }
                Some(_) => {
                    if mnemonic.is_none() {
                        mnemonic = Some(out.chars().count());
                    }
                }
                None => out.push('&'),
            }
        } else {
            out.push(c);
        }
    }
    (out, mnemonic)
}

/// A node that will become a row, with its path.
struct Entry<'a> {
    path: Vec<usize>,
    node: &'a MenuNode,
}

/// Flattens a level, splicing `expanded` menus inline.
fn flatten<'a>(nodes: &'a [MenuNode], prefix: &[usize], out: &mut Vec<Entry<'a>>) {
    for (i, node) in nodes.iter().enumerate() {
        let mut path = prefix.to_vec();
        path.push(i);
        if node.kind == NodeKind::Menu && node.expanded {
            flatten(&node.children, &path, out);
        } else {
            out.push(Entry { path, node });
        }
    }
}

struct Prepared<'a> {
    entry: Entry<'a>,
    text: String,
    mnemonic: Option<usize>,
    keys: Option<String>,
    text_w: f32,
    keys_w: f32,
}

struct Ctx<'a> {
    theme: &'a ResolvedTheme,
    measure: &'a dyn TextMeasure,
    font: FontSpec,
    pad: Sides,
    margin: Sides,
    sep_margin: Sides,
    sep_size: f32,
    border: f32,
    image: f32,
    image_gap: f32,
    line: f32,
    min_row_h: f32,
}

impl Ctx<'_> {
    fn slot(&self) -> f32 {
        if self.theme.image_enabled {
            self.image + self.image_gap
        } else {
            0.0
        }
    }

    fn row_h(&self) -> f32 {
        let content = if self.theme.image_enabled {
            self.line.max(self.image)
        } else {
            self.line
        };
        (content + self.pad.top + self.pad.bottom).max(self.min_row_h)
    }
}

fn prepare<'a>(entries: Vec<Entry<'a>>, cx: &Ctx) -> Vec<Prepared<'a>> {
    entries
        .into_iter()
        .map(|entry| {
            if entry.node.kind == NodeKind::Separator {
                return Prepared {
                    entry,
                    text: String::new(),
                    mnemonic: None,
                    keys: None,
                    text_w: 0.0,
                    keys_w: 0.0,
                };
            }
            let (title, split_keys) = match entry.node.title.split_once('\t') {
                Some((t, k)) => (t.to_string(), Some(k.to_string())),
                None => (entry.node.title.clone(), None),
            };
            let keys = entry.node.keys.clone().or(split_keys);
            let (text, mnemonic) = parse_title(&title);
            let text_w = fin(cx.measure.width(&text, &cx.font), MAX_PX);
            let keys_w = keys
                .as_deref()
                .map_or(0.0, |k| fin(cx.measure.width(k, &cx.font), MAX_PX));
            Prepared {
                entry,
                text,
                mnemonic,
                keys,
                text_w,
                keys_w,
            }
        })
        .collect()
}

fn build_panel(
    nodes: &[MenuNode],
    path: &[usize],
    origin: (f32, f32),
    cx: &Ctx,
    images: &mut dyn FnMut(&str) -> Option<Value>,
) -> Panel {
    let mut entries = Vec::new();
    flatten(nodes, path, &mut entries);
    let prepared = prepare(entries, cx);

    // Split into columns at every `col` node except a leading one.
    let mut columns: Vec<Vec<Prepared>> = Vec::new();
    for p in prepared {
        let starts = p.entry.node.col && columns.last().is_some_and(|c| !c.is_empty());
        if starts || columns.is_empty() {
            columns.push(Vec::new());
        }
        if let Some(c) = columns.last_mut() {
            c.push(p);
        }
    }

    let is_chevron = |p: &Prepared| p.entry.node.kind == NodeKind::Menu;
    let widths: Vec<f32> = columns
        .iter()
        .map(|col| {
            let text = col.iter().map(|p| p.text_w).fold(0.0, f32::max);
            let keys = col.iter().map(|p| p.keys_w).fold(0.0, f32::max);
            let chev = col.iter().any(is_chevron);
            let mut w = cx.margin.left + cx.margin.right + cx.pad.left + cx.pad.right;
            w += cx.slot() + text;
            if keys > 0.0 {
                w += TEXT_GAP + keys;
            }
            if chev {
                w += CHEVRON_W;
            }
            w
        })
        .collect();
    let inner_min = (MIN_PANEL_WIDTH - 2.0 * cx.border).max(0.0);
    let total: f32 = widths.iter().sum();
    // Any shortfall against the minimum goes to the last column.
    let extra = (inner_min - total).max(0.0);

    let mut rows = Vec::new();
    let mut col_x = origin.0 + cx.border;
    let mut max_end = cx.border;
    let last = columns.len().saturating_sub(1);
    for (ci, col) in columns.into_iter().enumerate() {
        let colw = widths.get(ci).copied().unwrap_or(0.0) + if ci == last { extra } else { 0.0 };
        let mut y = origin.1 + cx.border;
        for p in col {
            let node = p.entry.node;
            if node.kind == NodeKind::Separator {
                y += cx.sep_margin.top;
                let w = (colw - cx.sep_margin.left - cx.sep_margin.right).max(0.0);
                rows.push(row_of(
                    p,
                    PRect {
                        x: col_x + cx.sep_margin.left,
                        y,
                        w,
                        h: cx.sep_size,
                    },
                    None,
                    false,
                ));
                y += cx.sep_size + cx.sep_margin.bottom;
            } else {
                y += cx.margin.top;
                let h = cx.row_h();
                let rect = PRect {
                    x: col_x + cx.margin.left,
                    y,
                    w: (colw - cx.margin.left - cx.margin.right).max(0.0),
                    h,
                };
                let has_image = node.image.is_some() || node.image_from_cmd;
                let icon_rect = (cx.theme.image_enabled && has_image).then(|| {
                    let x = if cx.theme.rtl {
                        rect.x + rect.w - cx.pad.right - cx.image
                    } else {
                        rect.x + cx.pad.left
                    };
                    PRect {
                        x,
                        y: rect.y + (h - cx.image) / 2.0,
                        w: cx.image,
                        h: cx.image,
                    }
                });
                let chevron = node.kind == NodeKind::Menu;
                // A null image (a side effect, an undetermined value) draws nothing.
                let icon = match &node.image {
                    Some(Value::Null) | None => None,
                    Some(v) => Some(icon_source(v, images, cx.theme)),
                };
                let mut row = row_of(p, rect, icon_rect, chevron);
                row.icon = icon;
                rows.push(row);
                y += h + cx.margin.bottom;
            }
        }
        max_end = max_end.max(y - origin.1);
        col_x += colw;
    }
    // An empty menu still gets a panel of the minimum size.
    let width = (col_x - origin.0 + cx.border).max(MIN_PANEL_WIDTH);
    Panel {
        rect: PRect {
            x: origin.0,
            y: origin.1,
            w: width,
            h: max_end + cx.border,
        },
        rows,
        path: NodePath(path.to_vec()),
    }
}

fn row_of(p: Prepared, rect: PRect, icon_rect: Option<PRect>, chevron: bool) -> Row {
    let node = p.entry.node;
    Row {
        rect,
        path: NodePath(p.entry.path),
        kind: node.kind,
        text: p.text,
        mnemonic: p.mnemonic,
        keys: p.keys,
        icon: None,
        icon_rect,
        chevron,
        check: node.checked,
        state: node.state,
        dashed: !node.undetermined.is_empty(),
        side_effect: node.side_effect,
    }
}

/// The children of the node at `path` (empty path is the root level).
fn children_at<'a>(tree: &'a MenuTree, path: &[usize]) -> Option<&'a [MenuNode]> {
    let mut nodes: &[MenuNode] = &tree.root;
    for &i in path {
        let n = nodes.get(i)?;
        if n.kind != NodeKind::Menu {
            return None;
        }
        nodes = &n.children;
    }
    Some(nodes)
}

pub fn layout(
    tree: &MenuTree,
    theme: &ResolvedTheme,
    open: &[NodePath],
    origin: (f32, f32),
    measure: &dyn TextMeasure,
) -> DrawList {
    layout_with_icons(tree, theme, open, origin, measure, &mut |_| None)
}

/// [`layout`] that also fills each row's `icon`. `images` looks up a project `@name` image
/// declaration (typically `|n| tree.image_decl(n, &env)`).
pub fn layout_with_icons(
    tree: &MenuTree,
    theme: &ResolvedTheme,
    open: &[NodePath],
    origin: (f32, f32),
    measure: &dyn TextMeasure,
    images: &mut dyn FnMut(&str) -> Option<Value>,
) -> DrawList {
    let met = metrics(theme.view);
    let font = FontSpec {
        family: theme.font_name.clone(),
        size: if theme.font_size.is_finite() {
            theme.font_size.clamp(1.0, 200.0)
        } else {
            met.font_size
        },
        weight: theme.font_weight,
        italic: theme.font_italic,
    };
    let cx = Ctx {
        theme,
        measure,
        pad: sides(theme.item_padding),
        margin: sides(theme.item_margin),
        sep_margin: sides(theme.separator.margin),
        sep_size: fin(theme.separator.size, 40.0),
        border: theme.border.map_or(0.0, |b| fin(b.size, 50.0)),
        image: fin(theme.image_size, 256.0),
        image_gap: fin(theme.image_gap, 100.0),
        line: fin(measure.line_height(&font), 400.0),
        min_row_h: fin(met.row_height, 400.0),
        font,
    };
    let origin = (fin_pos(origin.0), fin_pos(origin.1));

    let mut panels = Vec::new();
    if let Some(root) = children_at(tree, &[]) {
        panels.push(build_panel(root, &[], origin, &cx, images));
    }
    for path in open {
        let Some(parent) = panels.last() else { break };
        let Some(row) = parent
            .rows
            .iter()
            .find(|r| r.path == *path && r.kind == NodeKind::Menu)
        else {
            break;
        };
        let Some(children) = children_at(tree, &path.0) else {
            break;
        };
        let (row_y, parent_rect) = (row.rect.y, parent.rect);
        // Measure first at x = 0, then place by direction.
        let mut panel = build_panel(children, &path.0, (0.0, row_y), &cx, images);
        let x = if theme.rtl {
            parent_rect.x - panel.rect.w + SUBMENU_OVERLAP
        } else {
            parent_rect.x + parent_rect.w - SUBMENU_OVERLAP
        };
        shift_x(&mut panel, x);
        panels.push(panel);
    }
    DrawList {
        panels,
        theme: theme.clone(),
    }
}

fn fin_pos(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(-1.0e6, 1.0e6)
    } else {
        0.0
    }
}

fn shift_x(panel: &mut Panel, dx: f32) {
    panel.rect.x += dx;
    for r in &mut panel.rows {
        r.rect.x += dx;
        if let Some(i) = &mut r.icon_rect {
            i.x += dx;
        }
    }
}

/// The row under a point. The topmost (last) panel wins; a point inside a panel but outside any
/// row (padding, margins) hits nothing rather than falling through to a panel underneath.
pub fn hit(list: &DrawList, x: f32, y: f32) -> Option<&Row> {
    let panel = list.panels.iter().rev().find(|p| p.rect.contains(x, y))?;
    panel.rows.iter().find(|r| r.rect.contains(x, y))
}
