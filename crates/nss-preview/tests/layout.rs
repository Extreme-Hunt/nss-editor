use nss_eval::{FakeSystem, builtin_scenarios};
use nss_model::project::Project;
use nss_preview::{
    CHEVRON_W, DrawList, FontSpec, MIN_PANEL_WIDTH, MenuNode, MenuTree, NodeKind, NodePath,
    ResolvedTheme, SUBMENU_OVERLAP, TEXT_GAP, TextMeasure, hit, layout, resolve_theme,
};

struct MonoMeasure;
impl TextMeasure for MonoMeasure {
    fn width(&self, text: &str, _: &FontSpec) -> f32 {
        text.chars().count() as f32 * 8.0
    }
    fn line_height(&self, _: &FontSpec) -> f32 {
        16.0
    }
}

struct ZeroMeasure;
impl TextMeasure for ZeroMeasure {
    fn width(&self, _: &str, _: &FontSpec) -> f32 {
        0.0
    }
    fn line_height(&self, _: &FontSpec) -> f32 {
        0.0
    }
}

fn theme() -> ResolvedTheme {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), "").unwrap();
    let p = Project::open(td.path()).unwrap();
    let sc = builtin_scenarios().into_iter().next().unwrap();
    resolve_theme(&p, &sc, &FakeSystem::new())
}

fn item(t: &str) -> MenuNode {
    MenuNode::new(NodeKind::Item, t)
}

fn tree(root: Vec<MenuNode>) -> MenuTree {
    MenuTree {
        root,
        ..MenuTree::default()
    }
}

fn lay(t: &MenuTree, th: &ResolvedTheme, open: &[NodePath]) -> DrawList {
    layout(t, th, open, (10.0, 20.0), &MonoMeasure)
}

fn slot(th: &ResolvedTheme) -> f32 {
    if th.image_enabled {
        th.image_size + th.image_gap
    } else {
        0.0
    }
}

fn base_width(th: &ResolvedTheme) -> f32 {
    let border = th.border.map_or(0.0, |b| b.size);
    2.0 * border
        + th.item_margin.left
        + th.item_margin.right
        + th.item_padding.left
        + th.item_padding.right
        + slot(th)
}

#[test]
fn rows_stack_and_size() {
    let th = theme();
    let t = tree(vec![
        item("One"),
        MenuNode::new(NodeKind::Separator, ""),
        item("Longest title"),
        item("Two"),
    ]);
    let l = lay(&t, &th, &[]);
    assert_eq!(l.panels.len(), 1);
    let p = &l.panels[0];
    assert_eq!((p.rect.x, p.rect.y), (10.0, 20.0));
    assert_eq!(p.rows.len(), 4);
    for w in p.rows.windows(2) {
        assert!(w[1].rect.y > w[0].rect.y);
    }
    assert_eq!(p.rows[1].rect.h, th.separator.size);
    assert_eq!(p.rows[1].kind, NodeKind::Separator);
    let expect = (base_width(&th) + "Longest title".len() as f32 * 8.0).max(MIN_PANEL_WIDTH);
    assert_eq!(p.rect.w, expect);
    assert_eq!(p.rows[2].path, NodePath(vec![2]));
}

#[test]
fn keys_and_chevron_widen_panel() {
    let th = theme();
    let mut k = item("A very long title indeed for width");
    k.keys = Some("Ctrl+C".into());
    let mut m = MenuNode::new(NodeKind::Menu, "Sub");
    m.children = vec![item("c")];
    let l = lay(&tree(vec![k, m]), &th, &[]);
    let text = "A very long title indeed for width".len() as f32 * 8.0;
    let expect = base_width(&th) + text + TEXT_GAP + 6.0 * 8.0 + CHEVRON_W;
    assert_eq!(l.panels[0].rect.w, expect.max(MIN_PANEL_WIDTH));
}

#[test]
fn submenu_opens_right_of_row() {
    let mut th = theme();
    let mut m = MenuNode::new(NodeKind::Menu, "Sub");
    m.children = vec![item("Child")];
    let t = tree(vec![item("A"), m]);
    let open = [NodePath(vec![1])];
    let l = lay(&t, &th, &open);
    assert_eq!(l.panels.len(), 2);
    assert!(l.panels[0].rows[1].chevron);
    let (a, b) = (&l.panels[0], &l.panels[1]);
    assert_eq!(b.path, NodePath(vec![1]));
    assert_eq!(b.rect.x, a.rect.x + a.rect.w - SUBMENU_OVERLAP);
    assert_eq!(b.rect.y, a.rows[1].rect.y);
    assert_eq!(b.rows[0].path, NodePath(vec![1, 0]));
    th.rtl = true;
    let l = lay(&t, &th, &open);
    let (a, b) = (&l.panels[0], &l.panels[1]);
    assert_eq!(b.rect.x + b.rect.w, a.rect.x + SUBMENU_OVERLAP);
}

#[test]
fn mnemonic_and_tab_keys() {
    let th = theme();
    let t = tree(vec![item("&Develop"), item("Copy\tCtrl+C"), item("A && B")]);
    let l = lay(&t, &th, &[]);
    let r = &l.panels[0].rows;
    assert_eq!(r[0].text, "Develop");
    assert_eq!(r[0].mnemonic, Some(0));
    assert_eq!(r[1].text, "Copy");
    assert_eq!(r[1].keys.as_deref(), Some("Ctrl+C"));
    assert_eq!(r[2].text, "A & B");
    assert_eq!(r[2].mnemonic, None);
}

#[test]
fn columns() {
    let th = theme();
    let mut c = item("Second");
    c.col = true;
    let t = tree(vec![item("First"), c, item("Third")]);
    let l = lay(&t, &th, &[]);
    let p = &l.panels[0];
    let r = &p.rows;
    assert!(r[1].rect.x >= r[0].rect.x + r[0].rect.w);
    assert_eq!(r[1].rect.y, r[0].rect.y);
    assert!(r[2].rect.y > r[1].rect.y);
    assert_eq!(r[2].rect.x, r[1].rect.x);
    assert!(r[1].rect.x + r[1].rect.w <= p.rect.x + p.rect.w);
}

#[test]
fn expanded_menu_is_spliced() {
    let th = theme();
    let mut m = MenuNode::new(NodeKind::Menu, "Group");
    m.expanded = true;
    m.children = vec![item("X"), item("Y")];
    let l = lay(&tree(vec![item("A"), m]), &th, &[]);
    let r = &l.panels[0].rows;
    assert_eq!(r.len(), 3);
    assert_eq!(r[2].path, NodePath(vec![1, 1]));
    assert!(!r[2].chevron);
}

#[test]
fn hit_finds_row() {
    let th = theme();
    let mut m = MenuNode::new(NodeKind::Menu, "Sub");
    m.children = vec![item("Child")];
    let t = tree(vec![item("A"), m]);
    let l = lay(&t, &th, &[NodePath(vec![1])]);
    let r0 = &l.panels[0].rows[0];
    let h = hit(&l, r0.rect.x + 1.0, r0.rect.y + 1.0).unwrap();
    assert_eq!(h.path, NodePath(vec![0]));
    let c = &l.panels[1].rows[0];
    let h = hit(&l, c.rect.x + 1.0, c.rect.y + 1.0).unwrap();
    assert_eq!(h.path, NodePath(vec![1, 0]));
    assert!(hit(&l, -50.0, -50.0).is_none());
}

#[test]
fn degenerate_inputs_do_not_panic() {
    let th = theme();
    let l = lay(&tree(vec![]), &th, &[NodePath(vec![3])]);
    assert_eq!(l.panels.len(), 1);
    let seps = tree(vec![
        MenuNode::new(NodeKind::Separator, ""),
        MenuNode::new(NodeKind::Separator, ""),
    ]);
    let l = lay(&seps, &th, &[]);
    assert_eq!(l.panels[0].rows.len(), 2);
    let l = layout(&tree(vec![item("a")]), &th, &[], (0.0, 0.0), &ZeroMeasure);
    assert!(l.panels[0].rect.w.is_finite());
}

#[test]
fn hostile_theme_stays_finite() {
    let mut th = theme();
    th.item_padding.left = f32::MAX;
    th.item_padding.top = f32::INFINITY;
    th.item_margin.right = f32::NAN;
    th.font_size = 0.0;
    th.image_size = f32::MAX;
    th.separator.size = f32::INFINITY;
    th.separator.margin.top = f32::MAX;
    let t = tree(vec![item("a"), MenuNode::new(NodeKind::Separator, "")]);
    let l = layout(&t, &th, &[], (f32::NAN, 0.0), &MonoMeasure);
    let p = &l.panels[0];
    for r in std::iter::once(&p.rect).chain(p.rows.iter().map(|r| &r.rect)) {
        assert!(r.x.is_finite() && r.y.is_finite() && r.w.is_finite() && r.h.is_finite());
    }
}

#[test]
fn rows_carry_icon_sources_from_the_image_lookup() {
    use nss_eval::{IconRef, Value};
    use nss_preview::{IconSource, layout_with_icons};
    let mut a = item("a");
    a.image = Some(Value::Glyph('\u{E0F3}'));
    let mut b = item("b");
    b.image = Some(Value::Null);
    let mut c = item("c");
    c.image = Some(Value::Icon(IconRef {
        name: "copy".into(),
        args: vec![],
    }));
    let d = item("d");
    let mut th = theme();
    th.image_enabled = true;
    let mut asked = Vec::new();
    let l = layout_with_icons(
        &tree(vec![a, b, c, d]),
        &th,
        &[],
        (0.0, 0.0),
        &MonoMeasure,
        &mut |n| {
            asked.push(n.to_string());
            Some(Value::Str("<svg/>".into()))
        },
    );
    let icons: Vec<_> = l.panels[0].rows.iter().map(|r| r.icon.clone()).collect();
    assert!(matches!(icons[0], Some(IconSource::Glyph { .. })));
    assert_eq!(icons[1], None, "a null image draws nothing");
    assert_eq!(icons[2], Some(IconSource::Svg("<svg/>".into())));
    assert_eq!(icons[3], None);
    assert_eq!(asked, ["copy"], "only shown icons are looked up");
}
