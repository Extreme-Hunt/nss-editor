//! Pictures from a project of someone else: none may end the app, hold the window or fill the memory.
#![cfg(windows)]

use std::time::{Duration, Instant};

use eframe::egui;
use nss_editor::icons::{IconCache, Look};
use nss_preview::IconSource;

/// The longest that a hostile picture may take, refused or drawn; in a debug build.
const SOON: Duration = Duration::from_secs(5);

fn svg(body: &str) -> String {
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' \
         viewBox='0 0 16 16'>{body}</svg>"
    )
}

/// Why `text` can't be drawn; `None` when it is.
fn why_not(text: &str, size: u32) -> Option<String> {
    let started = Instant::now();
    let src = IconSource::Svg(text.to_string());
    let look = IconCache::default().look(&egui::Context::default(), &src, size);
    let took = started.elapsed();
    assert!(took < SOON, "{took:?}");
    match look {
        Look::Ready(_) => None,
        Look::Failed(why) => Some(why),
        other => panic!("{other:?}"),
    }
}

fn refused(what: &str, body: &str) {
    let why = why_not(&svg(body), 32);
    let why = why.unwrap_or_else(|| panic!("{what} was drawn"));
    assert!(!why.contains("too long"), "{what} is only stopped by time");
}

const RECT: &str = "<rect width='16' height='16' fill='red'/>";

/// `levels` groups, each naming the one before ten times by `link`.
fn doubling(levels: usize, link: impl Fn(&str) -> String) -> String {
    let mut out = format!("<defs><g id='l0'>{RECT}</g>");
    for i in 1..=levels {
        let one = link(&format!("l{}", i - 1));
        out += &format!("<g id='l{i}'>{}</g>", one.repeat(10));
    }
    format!("{out}</defs>{}", link(&format!("l{levels}")))
}

#[test]
fn deep_nesting_is_refused() {
    for (open, close) in [
        ("<g>", "</g>"),
        ("<svg>", "</svg>"),
        ("<g opacity='.5'>", "</g>"),
    ] {
        for levels in [1_000, 100_000] {
            let body = format!("{}{RECT}{}", open.repeat(levels), close.repeat(levels));
            refused(open, &body);
        }
    }
    // Through links instead of elements.
    for (tag, link) in [
        ("clipPath", "clip-path"),
        ("mask", "mask"),
        ("pattern", "fill"),
    ] {
        let mut body = format!("<{tag} id='l0' width='9' height='9'>{RECT}</{tag}>");
        for i in 1..300 {
            let before = i - 1;
            body += &format!(
                "<{tag} id='l{i}' width='9' height='9'><rect width='9' height='9' {link}='url(#l{before})'/></{tag}>"
            );
        }
        body += &format!("<rect width='16' height='16' {link}='url(#l299)'/>");
        refused(tag, &body);
    }
}

/// What the limits let through fits on the stack, in a debug build too.
#[test]
fn nesting_at_the_limit_is_drawn() {
    for (open, close) in [
        ("<g>", "</g>"),
        ("<svg>", "</svg>"),
        ("<g opacity='.5'>", "</g>"),
        ("<g transform='scale(.99)' filter='url(#f)'>", "</g>"),
        ("<g clip-path='url(#c)' mask='url(#m)'>", "</g>"),
    ] {
        let defs = format!(
            "<filter id='f'><feOffset dx='0'/></filter><clipPath id='c'>{RECT}</clipPath><mask id='m'>{RECT}</mask>"
        );
        let body = format!("{defs}{}{RECT}{}", open.repeat(55), close.repeat(55));
        assert_eq!(why_not(&svg(&body), 32), None, "{open}");
    }
}

#[test]
fn a_few_lines_that_draw_millions_of_shapes_are_refused() {
    let uses = |id: &str| format!("<use xlink:href='#{id}'/>");
    refused("use", &doubling(5, uses));
    refused(
        "use without xlink",
        &doubling(9, |id| format!("<use href='#{id}'/>")),
    );
    // The same through masks and patterns, whose content is drawn for each that names it.
    for (tag, link) in [
        ("mask", "mask"),
        ("pattern", "fill"),
        ("clipPath", "clip-path"),
    ] {
        let mut body = format!("<{tag} id='l0' width='9' height='9'>{RECT}</{tag}>");
        for i in 1..=6 {
            let one = format!("<rect width='9' height='9' {link}='url(#l{})'/>", i - 1);
            body += &format!(
                "<{tag} id='l{i}' width='9' height='9'>{}</{tag}>",
                one.repeat(10)
            );
        }
        refused(
            tag,
            &format!("{body}<rect width='9' height='9' {link}='url(#l6)'/>"),
        );
        // Named by a style sheet or a style attribute.
        let styled = body.replace(&format!(" {link}='url("), &format!(" style='{link}:url("));
        refused(
            tag,
            &format!("{styled}<rect width='9' height='9' style='{link}: url( \"#l6\" )'/>"),
        );
        let mut sheet = String::new();
        let mut plain = body;
        for i in 0..=6 {
            sheet += &format!(".k{i}{{{link}:url(#l{i})}}");
            plain = plain.replace(&format!("{link}='url(#l{i})'"), &format!("class='a k{i}'"));
        }
        let body = format!("<style>{sheet}</style>{plain}<rect width='9' height='9' class='k6'/>");
        refused(tag, &body);
    }
    // A marker is drawn at every point of a path.
    let shapes = RECT.repeat(500);
    let points = "L1 1".repeat(5_000);
    refused(
        "marker",
        &format!("<marker id='m'>{shapes}</marker><path d='M0 0{points}' marker-mid='url(#m)'/>"),
    );
}

#[test]
fn a_picture_that_needs_a_huge_canvas_is_refused() {
    refused(
        "pattern",
        "<pattern id='p' width='900000' height='900000' patternUnits='userSpaceOnUse'><path d='M0 0h9v9'/></pattern>\
         <rect width='16' height='16' fill='url(#p)'/>",
    );
    refused(
        "filter",
        "<filter id='f' x='-90000' y='-90000' width='900000' height='900000'><feFlood/></filter>\
         <rect width='16' height='16' filter='url(#f)'/>",
    );
}

#[test]
fn a_filter_that_takes_forever_is_refused() {
    refused(
        "turbulence",
        "<filter id='f'><feTurbulence baseFrequency='.1' numOctaves='4000000000'/></filter>\
         <rect width='16' height='16' filter='url(#f)'/>",
    );
    let heavy = "<feMorphology operator='dilate' radius='16'/>".repeat(300);
    refused(
        "morphology",
        &format!("<filter id='f'>{heavy}</filter><rect width='16' height='16' filter='url(#f)'/>"),
    );
    let dashes = "<path d='M0 0H9999999' stroke='red' stroke-dasharray='.01'/>".repeat(1000);
    refused("dashes", &dashes);
}

#[test]
fn text_that_grows_when_read_is_refused() {
    let long = "x".repeat(200_000);
    let many = "&a;".repeat(200_000);
    let text = format!(
        "<!DOCTYPE svg [<!ENTITY a '{long}'>]><svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'><desc>{many}</desc>{RECT}</svg>"
    );
    assert!(why_not(&text, 16).is_some());
}

/// What drawing programs write is still drawn.
#[test]
fn ordinary_pictures_are_drawn() {
    let illustrator = format!(
        "<!DOCTYPE svg PUBLIC '-//W3C//DTD SVG 1.1//EN' 'x' [<!ENTITY ns_svg 'http://www.w3.org/2000/svg'>]>\
         <svg xmlns='&ns_svg;' viewBox='0 0 16 16'>{RECT}</svg>"
    );
    assert_eq!(why_not(&illustrator, 32), None);
    let styled = (0..40).fold(String::new(), |all, i| {
        format!(
            "{all}<linearGradient id='g{i}'><stop stop-color='red'/></linearGradient>\
             <clipPath id='c{i}'>{RECT}</clipPath><style>.a{i}{{fill:url(#g{i})}} .b{i}{{clip-path:url(#c{i})}}</style>\
             <g class='b{i}'><path class='a{i}' d='M0 0h16v16z'/></g>"
        )
    });
    assert_eq!(why_not(&svg(&styled), 32), None);
    let shadow = "<filter id='s' x='-20%' y='-20%' width='140%' height='140%'><feGaussianBlur stdDeviation='1'/>\
         <feOffset dy='1'/><feMerge><feMergeNode/><feMergeNode in='SourceGraphic'/></feMerge></filter>\
         <g filter='url(#s)'><path d='M2 2h9v9z' stroke='red' stroke-dasharray='1 2'/></g>";
    assert_eq!(why_not(&svg(shadow), 256), None);
    let pattern = "<pattern id='p' width='2' height='2' patternUnits='userSpaceOnUse'><path d='M0 0h1v1z'/></pattern>\
         <rect width='16' height='16' fill='url(#p)'/><use href='#r'/><rect id='r' width='3' height='3'/>";
    assert_eq!(why_not(&svg(pattern), 256), None);
    // Drawing programs leave markers behind that nothing uses, or few points do.
    let marker = format!(
        "<defs><marker id='m'>{RECT}</marker></defs><path marker-end='none' d='M0 0{}'/><path marker-end='url(#m)' d='M0 0L9 9'/>",
        "L1 1".repeat(3000)
    );
    assert_eq!(why_not(&svg(&marker), 32), None);
}

/// The window doesn't wait for a picture: it has a placeholder until it is there.
#[test]
fn a_slow_picture_does_not_hold_the_window() {
    let ctx = egui::Context::default();
    let mut icons = IconCache::default();
    icons.set_patience(Duration::ZERO);
    let td = tempfile::tempdir().unwrap();
    let file = td.path().join("large.png");
    image::RgbaImage::from_pixel(4000, 4000, image::Rgba([255, 0, 0, 255]))
        .save(&file)
        .unwrap();
    let src = IconSource::File {
        path: file.display().to_string(),
        index: 0,
    };
    let started = Instant::now();
    assert!(matches!(icons.look(&ctx, &src, 32), Look::Drawing));
    assert!(started.elapsed() < Duration::from_millis(100));
    assert!(icons.get(&ctx, &src, 32).is_none());
    assert_eq!(icons.raster_attempts(), 1, "asked for once");
    let done = Instant::now() + Duration::from_secs(30);
    while matches!(icons.look(&ctx, &src, 32), Look::Drawing) {
        assert!(Instant::now() < done);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(matches!(icons.look(&ctx, &src, 32), Look::Ready(_)));
}

/// What no limit foresees: one picture is given up, and those after it are drawn.
#[test]
fn a_picture_that_never_ends_is_given_up() {
    // The parser compares each attribute with all before it.
    let attributes: String = (0..100_000).map(|i| format!(" a{i}=''")).collect();
    let endless = |n: u32| {
        let body = format!("<g id='{n}'{attributes}/>");
        IconSource::Svg(svg(&body))
    };
    let ctx = egui::Context::default();
    let mut icons = IconCache::default();
    let good = IconSource::Svg(svg(RECT));
    let failed = |icons: &mut IconCache, src: &IconSource| match icons.look(&ctx, src, 16) {
        Look::Failed(why) => why,
        other => panic!("{other:?}"),
    };
    let started = Instant::now();
    assert!(failed(&mut icons, &endless(0)).contains("too long"));
    assert!(started.elapsed() < Duration::from_secs(20));
    assert!(icons.get(&ctx, &good, 16).is_some());
    // Not one more thread for each.
    for n in 1..3 {
        failed(&mut icons, &endless(n));
    }
    let started = Instant::now();
    assert!(failed(&mut icons, &endless(3)).contains("others"));
    assert!(started.elapsed() < Duration::from_secs(1));
}
