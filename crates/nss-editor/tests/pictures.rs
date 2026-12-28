//! Pictures from a project of someone else: none may end the app, hold the window or fill the memory.
#![cfg(windows)]

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use eframe::egui;
use nss_editor::icons::{IconCache, Look};
use nss_preview::IconSource;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT};
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_SUSPEND_RESUME, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    TerminateProcess, WaitForSingleObject,
};

/// The longest that a hostile picture may take: its time, and that of starting the process.
const SOON: Duration = Duration::from_secs(15);
/// The most memory this test binary may take, which is the app here. Hostile pictures want more.
const MEMORY: usize = 400 << 20;

fn cache() -> IconCache {
    nss_editor::svg_process::use_exe(env!("CARGO_BIN_EXE_nss-editor"));
    IconCache::default()
}

/// The most memory this process ever took.
fn peak_memory() -> usize {
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    // SAFETY: the pseudo handle of this process, and a struct of the size named.
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut counters,
            size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
    };
    assert_ne!(ok, 0);
    counters.PeakPagefileUsage
}

fn svg(body: &str) -> String {
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' \
         viewBox='0 0 16 16'>{body}</svg>"
    )
}

/// Why `text` can't be drawn; `None` when it is. The app comes to no harm, and the pictures after
/// it are drawn.
fn why_not(text: &str, size: u32) -> Option<String> {
    let ctx = egui::Context::default();
    let mut icons = cache();
    let started = Instant::now();
    let look = icons.look(&ctx, &IconSource::Svg(text.into()), size);
    let took = started.elapsed();
    let good = icons.look(&ctx, &IconSource::Svg(svg(RECT).into()), 32);
    assert!(matches!(good, Look::Ready(_)), "{good:?}");
    assert!(took < SOON, "{took:?}");
    let peak = peak_memory() >> 20;
    assert!(peak < MEMORY >> 20, "{peak} MB");
    match look {
        Look::Ready(_) => None,
        Look::Failed(why) => Some(why),
        other => panic!("{other:?}"),
    }
}

/// Drawn or not, in this debug build or in another: [`why_not`] checks what matters.
fn harmless(what: &str, body: &str) {
    let started = Instant::now();
    let why = why_not(&svg(body), 32);
    println!("{what}: {why:?}, {:?}", started.elapsed());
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
fn deep_nesting_is_harmless() {
    for (open, close) in [
        ("<g>", "</g>"),
        ("<svg>", "</svg>"),
        ("<g opacity='.5'>", "</g>"),
    ] {
        for levels in [1_000, 100_000] {
            let body = format!("{}{RECT}{}", open.repeat(levels), close.repeat(levels));
            harmless(open, &body);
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
        harmless(tag, &body);
    }
}

/// Deeper than any drawing program writes, in a debug build too.
#[test]
fn ordinary_nesting_is_drawn() {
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
fn a_few_lines_that_draw_millions_of_shapes_are_harmless() {
    let uses = |id: &str| format!("<use xlink:href='#{id}'/>");
    harmless("use", &doubling(5, uses));
    harmless(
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
        harmless(
            tag,
            &format!("{body}<rect width='9' height='9' {link}='url(#l6)'/>"),
        );
        // Named by a style sheet or a style attribute.
        let styled = body.replace(&format!(" {link}='url("), &format!(" style='{link}:url("));
        harmless(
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
        harmless(tag, &body);
    }
    // A marker is drawn at every point of a path.
    let shapes = RECT.repeat(500);
    let points = "L1 1".repeat(5_000);
    harmless(
        "marker",
        &format!("<marker id='m'>{shapes}</marker><path d='M0 0{points}' marker-mid='url(#m)'/>"),
    );
}

/// The ways around a count of what a picture asks for: the reader and the drawer don't agree with
/// it on what an id, a style sheet or a link means. Their memory grew to gigabytes.
#[test]
fn what_a_count_would_miss_does_not_fill_the_memory() {
    for (tag, link) in [("mask", "mask"), ("pattern", "fill")] {
        let empty: String = (0..8).map(|i| format!("<g id='l{i}'/>")).collect();
        let mut body = format!("{empty}<{tag} id='l0' width='9' height='9'>{RECT}</{tag}>");
        for i in 1..=8 {
            let one = format!("<rect width='9' height='9' {link}='url(#l{})'/>", i - 1);
            let ten = one.repeat(10);
            body += &format!("<{tag} id='l{i}' width='9' height='9'>{ten}</{tag}>");
        }
        body += &format!("<rect width='9' height='9' {link}='url(#l8)'/>");
        harmless(tag, &body);
        let spaced = body
            .replace("='url(#l", "='url(\"#l ")
            .replace(")'", "\")'")
            .replace("id='l", "id='l ");
        harmless("ids with a space", &spaced);
    }
    let fill = "a".repeat(1 << 20);
    let groups = "<g/>".repeat(19_000);
    harmless("style", &format!("<style>g{{fill:{fill}}}</style>{groups}"));
    let shapes = RECT.repeat(500);
    let points = "L1 1".repeat(5_000);
    let marker = format!("<marker id='m'>{shapes}</marker>");
    let path = |with: &str| format!("<path d='M0 0{points}' {with}/>");
    let used = path("marker-mid='url(#m)'");
    harmless("second id", &format!("<g id='m'/>{marker}{used}"));
    let sheet = "<style>a{content:'}'} path{marker-mid:url(#m)}</style>";
    harmless(
        "string in a style sheet",
        &format!("{sheet}{marker}{}", path("")),
    );
    let through = "<use href='#path' marker-mid='url(#m)'/>";
    let body = format!("{marker}<defs>{}</defs>{through}", path("id='path'"));
    harmless("use", &body);
}

#[test]
fn a_picture_that_needs_a_huge_canvas_is_harmless() {
    harmless(
        "pattern",
        "<pattern id='p' width='900000' height='900000' patternUnits='userSpaceOnUse'><path d='M0 0h9v9'/></pattern>\
         <rect width='16' height='16' fill='url(#p)'/>",
    );
    harmless(
        "filter",
        "<filter id='f' x='-90000' y='-90000' width='900000' height='900000'><feFlood/></filter>\
         <rect width='16' height='16' filter='url(#f)'/>",
    );
}

#[test]
fn a_filter_that_takes_forever_is_harmless() {
    harmless(
        "turbulence",
        "<filter id='f'><feTurbulence baseFrequency='.1' numOctaves='4000000000'/></filter>\
         <rect width='16' height='16' filter='url(#f)'/>",
    );
    let heavy = "<feMorphology operator='dilate' radius='16'/>".repeat(300);
    harmless(
        "morphology",
        &format!("<filter id='f'>{heavy}</filter><rect width='16' height='16' filter='url(#f)'/>"),
    );
    let dashes = "<path d='M0 0H9999999' stroke='red' stroke-dasharray='.01'/>".repeat(1000);
    harmless("dashes", &dashes);
}

#[test]
fn text_that_grows_when_read_is_harmless() {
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
    let mut icons = cache();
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

/// What there is of `src` in the end. On a busy machine the process may get too little time to say
/// anything of a picture; the app then tries it again, and so does this.
fn final_look(icons: &mut IconCache, ctx: &egui::Context, src: &IconSource) -> Look {
    let before = icons.raster_attempts();
    let end = Instant::now() + Duration::from_secs(120);
    let mut look = icons.look(ctx, src, 16);
    let mut tried_again = false;
    while matches!(&look, Look::Failed(why) if why.contains("tried again soon")) {
        assert!(Instant::now() < end, "no answer but {look:?}");
        std::thread::sleep(Duration::from_millis(50));
        look = icons.look(ctx, src, 16);
        tried_again = true;
    }
    let tries = icons.raster_attempts() - before;
    assert!(tried_again || tries == 1, "{tries} tries for {look:?}");
    look
}

/// Memory, stack and time each end only the process that draws, which a new one replaces.
#[test]
fn a_picture_that_takes_too_much_is_given_up() {
    let ctx = egui::Context::default();
    let mut icons = cache();
    // The parser compares each attribute with all before it.
    let attributes: String = (0..100_000).map(|i| format!(" a{i}=''")).collect();
    let mut memory = format!("<mask id='l0'>{RECT}</mask>");
    for i in 1..=8 {
        let ten = format!("<rect width='9' height='9' mask='url(#l{})'/>", i - 1).repeat(10);
        memory += &format!("<mask id='l{i}'>{ten}</mask>");
    }
    memory += "<rect width='9' height='9' mask='url(#l8)'/>";
    // 2 MB of them, more than the stack of a release build takes.
    let deep = 280_000;
    let stack = format!("{}{RECT}{}", "<g>".repeat(deep), "</g>".repeat(deep));
    let mut ids = Vec::new();
    for (what, body) in [
        ("memory", memory),
        ("stack", stack),
        ("time", format!("<g{attributes}/>")),
    ] {
        let good = IconSource::Svg(svg(&format!("<g id='{what}'/>{RECT}")).into());
        let look = final_look(&mut icons, &ctx, &good);
        assert!(matches!(look, Look::Ready(_)), "before {what}: {look:?}");
        ids.push(icons.svg_process().expect("one is kept"));
        let hostile = IconSource::Svg(svg(&body).into());
        // Counted with those tries that the machine was too busy for.
        let look = final_look(&mut icons, &ctx, &hostile);
        let attempts = icons.raster_attempts();
        for look in [look, icons.look(&ctx, &hostile, 16)] {
            let is_final = matches!(&look, Look::Failed(why) if why == "too complex to draw");
            assert!(is_final, "{what}: {look:?}");
        }
        assert_eq!(
            icons.raster_attempts(),
            attempts,
            "{what} is not tried again"
        );
        assert_eq!(icons.svg_process(), None, "{what} ends it");
    }
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 3);
}

/// A few icons after one another don't each start a process, and it doesn't stay for good.
#[test]
fn the_process_is_kept_for_the_next_picture_and_ends_when_idle() {
    let ctx = egui::Context::default();
    let mut icons = cache();
    icons.set_idle(Duration::from_millis(500));
    let look = |icons: &mut IconCache, n: u32| {
        let text = svg(&format!("<g id='{n}'/>{RECT}"));
        assert!(icons.get(&ctx, &IconSource::Svg(text.into()), 16).is_some());
        icons.svg_process().expect("a process")
    };
    let first = look(&mut icons, 0);
    assert_eq!(look(&mut icons, 1), first);
    assert!(is_running(first));
    let done = Instant::now() + Duration::from_secs(10);
    while icons.svg_process().is_some() || is_running(first) {
        assert!(Instant::now() < done, "it stays");
        std::thread::sleep(Duration::from_millis(20));
    }
    let next = look(&mut icons, 2);
    drop(icons);
    while is_running(next) {
        assert!(Instant::now() < done, "it outlives the app's pictures");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn is_running(id: u32) -> bool {
    // SAFETY: the handle is checked, used and closed here.
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, id);
        if process.is_null() {
            return false;
        }
        let running = WaitForSingleObject(process, 0) == WAIT_TIMEOUT;
        CloseHandle(process);
        running
    }
}

/// Something else ends the process, a virus scanner or the user: that says nothing about the
/// picture, so it isn't given up.
#[test]
fn a_picture_whose_process_was_ended_from_outside_is_tried_again() {
    let ctx = egui::Context::default();
    let mut icons = cache();
    let good = IconSource::Svg(svg(RECT).into());
    assert!(icons.get(&ctx, &good, 16).is_some());
    let id = icons.svg_process().unwrap();
    icons.set_patience(Duration::ZERO);
    let slow = IconSource::Svg(svg(&doubling(5, |id| format!("<use href='#{id}'/>"))).into());
    icons.look(&ctx, &slow, 16);
    std::thread::sleep(Duration::from_millis(300));
    // SAFETY: the handle is checked, used and closed here.
    unsafe {
        let process = OpenProcess(PROCESS_TERMINATE, 0, id);
        assert!(!process.is_null());
        assert_ne!(TerminateProcess(process, 1), 0);
        CloseHandle(process);
    }
    icons.set_patience(Duration::MAX);
    let look = icons.look(&ctx, &slow, 16);
    let is_kept = matches!(&look, Look::Failed(why) if why.contains("again"));
    assert!(is_kept, "{look:?}");
    // The others don't wait for it.
    let other = IconSource::Svg(svg(&format!("<g/>{RECT}")).into());
    assert!(icons.get(&ctx, &other, 16).is_some());
}

/// The time that the process computed for pictures before this one says nothing about it.
#[test]
fn a_picture_that_got_no_time_is_tried_again_also_later() {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtSuspendProcess(process: HANDLE) -> i32;
    }
    let ctx = egui::Context::default();
    let mut icons = cache();
    let started = Instant::now();
    let work = doubling(3, |id| format!("<use href='#{id}'/>"));
    let mut n = 0;
    // Half of the 3 s for a picture and more, nearly all of it spent drawing.
    while started.elapsed() < Duration::from_secs(4) {
        n += 1;
        let icon = IconSource::Svg(svg(&format!("<g id='n{n}'/>{work}")).into());
        assert!(icons.get(&ctx, &icon, 32).is_some());
    }
    let id = icons.svg_process().unwrap();
    // SAFETY: the handle is checked, used and closed here.
    unsafe {
        let process = OpenProcess(PROCESS_SUSPEND_RESUME, 0, id);
        assert!(!process.is_null());
        assert_eq!(NtSuspendProcess(process), 0);
        CloseHandle(process);
    }
    let look = icons.look(&ctx, &IconSource::Svg(svg(RECT).into()), 16);
    let is_kept = matches!(&look, Look::Failed(why) if why.contains("again"));
    assert!(is_kept, "{look:?}");
}

/// The app is ended while its process draws: that one goes too, though it isn't listening.
#[test]
fn the_process_ends_with_the_app() {
    let mut app = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "stand_in_for_the_app",
            "--ignored",
            "--nocapture",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(app.stdout.take().unwrap()).lines();
    let id = lines.find_map(|l| l.unwrap().split("draws in ").nth(1)?.parse().ok());
    let id = id.expect("the id of the process");
    assert!(is_running(id));
    app.kill().unwrap();
    app.wait().unwrap();
    let done = Instant::now() + Duration::from_secs(3);
    while is_running(id) {
        assert!(Instant::now() < done, "it outlives the app");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "started by the test above, which ends it"]
fn stand_in_for_the_app() {
    let ctx = egui::Context::default();
    let mut icons = cache();
    let good = IconSource::Svg(svg(RECT).into());
    assert!(icons.get(&ctx, &good, 16).is_some());
    let id = icons.svg_process().unwrap();
    icons.set_patience(Duration::ZERO);
    let attributes: String = (0..100_000).map(|i| format!(" a{i}=''")).collect();
    let endless = IconSource::Svg(svg(&format!("<g{attributes}/>")).into());
    icons.look(&ctx, &endless, 16);
    std::thread::sleep(Duration::from_millis(500));
    println!("draws in {id}");
    std::thread::sleep(Duration::from_secs(4));
}
