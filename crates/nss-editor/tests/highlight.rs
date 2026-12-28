use std::path::{Path, PathBuf};

use eframe::egui::{Color32, FontId, Visuals};
use nss_editor::highlight::{
    HighlightTheme, Highlighter, TokenClass, byte_to_char, char_to_byte, classify, layout_job,
};
use nss_model::Root;
use nss_model::diagnostics::Severity;
use nss_model::project::SourceFile;
use rowan::{TextRange, TextSize};

fn nss_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            nss_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "nss") {
            out.push(p);
        }
    }
}

fn range(start: usize, end: usize) -> TextRange {
    TextRange::new(TextSize::new(start as u32), TextSize::new(end as u32))
}

#[test]
fn classes_cover_every_byte() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures");
    let mut files = Vec::new();
    nss_files(&base.join("user"), &mut files);
    nss_files(&base.join("upstream"), &mut files);
    assert_eq!(files.len(), 21);
    for f in files {
        let text = SourceFile::load(&f).unwrap().text;
        let (root, _) = Root::parse(&text);
        let mut pos = 0usize;
        for (r, _) in classify(&root) {
            assert_eq!(usize::from(r.start()), pos, "gap in {}", f.display());
            pos = usize::from(r.end());
        }
        assert_eq!(pos, text.len(), "{}", f.display());
    }
}

fn class_of(text: &str, needle: &str) -> TokenClass {
    let (root, _) = Root::parse(text);
    let start = text.find(needle).unwrap();
    let r = range(start, start + needle.len());
    let classes = classify(&root);
    let (_, c) = classes
        .iter()
        .find(|(cr, _)| *cr == r)
        .unwrap_or_else(|| panic!("no token exactly covering {needle:?}"));
    *c
}

#[test]
fn classes_by_role() {
    let t = "item(title='a' cmd=x) // c\nsettings{ tip.enabled=1 }\n$v=@sel.name";
    assert_eq!(class_of(t, "item"), TokenClass::Keyword);
    assert_eq!(class_of(t, "settings"), TokenClass::Keyword);
    assert_eq!(class_of(t, "title"), TokenClass::Property);
    assert_eq!(class_of(t, "cmd"), TokenClass::Property);
    assert_eq!(class_of(t, "tip"), TokenClass::Key);
    assert_eq!(class_of(t, "."), TokenClass::Key);
    assert_eq!(class_of(t, "enabled"), TokenClass::Key);
    assert_eq!(class_of(t, "'a'"), TokenClass::String);
    assert_eq!(class_of(t, "// c"), TokenClass::Comment);
    assert_eq!(class_of(t, "1"), TokenClass::Number);
    assert_eq!(class_of(t, "$"), TokenClass::Variable);
    assert_eq!(class_of(t, "v"), TokenClass::Variable);
    assert_eq!(class_of(t, "="), TokenClass::Operator);
    assert_eq!(class_of(t, "("), TokenClass::Punct);
    assert_eq!(class_of(t, "x"), TokenClass::Plain);
}

#[test]
fn classes_misc() {
    assert_eq!(class_of("item(vis=true)", "true"), TokenClass::Keyword);
    assert_eq!(class_of("import 'a'", "import"), TokenClass::Keyword);
    assert_eq!(class_of("item(c=#ff00ff)", "#ff00ff"), TokenClass::Color);
    assert_eq!(class_of("item(c=\\uE001)", "\\uE001"), TokenClass::String);
    assert_eq!(class_of("item(c=;)", ";"), TokenClass::Error);
}

#[test]
fn stale_diagnostic_ranges_are_clamped() {
    let theme = HighlightTheme::of(&Visuals::dark());
    let font = FontId::monospace(12.0);
    let text = "item(";
    let (root, _) = Root::parse(text);
    let classes = classify(&root);
    let job = layout_job(
        text,
        &classes,
        &[(range(10, 999), Severity::Error)],
        &theme,
        font.clone(),
    );
    assert_eq!(job.text, text);

    let text = "// é ok";
    let (root, _) = Root::parse(text);
    let classes = classify(&root);
    // Byte 4 is inside the two-byte `é`.
    let job = layout_job(
        text,
        &classes,
        &[(range(4, 5), Severity::Warning)],
        &theme,
        font,
    );
    assert_eq!(job.text, text);
    for s in &job.sections {
        assert!(text.is_char_boundary(s.byte_range.start.0));
        assert!(text.is_char_boundary(s.byte_range.end.0));
    }
}

#[test]
fn underline_marks_diagnostic() {
    let theme = HighlightTheme::of(&Visuals::dark());
    let text = "item(title='a')";
    let (root, _) = Root::parse(text);
    let classes = classify(&root);
    let job = layout_job(
        text,
        &classes,
        &[(range(5, 10), Severity::Warning)],
        &theme,
        FontId::monospace(12.0),
    );
    let mut underlined = Vec::new();
    for s in &job.sections {
        let has =
            s.format.underline.width > 0.0 && s.format.underline.color != Color32::TRANSPARENT;
        if has {
            underlined.push(s.byte_range.start.0..s.byte_range.end.0);
        }
    }
    assert_eq!(underlined, vec![5..10]);
}

/// Each byte is underlined for the most severe of the diagnostics it is in, however they overlap.
#[test]
fn the_most_severe_diagnostic_underlines() {
    let theme = HighlightTheme::of(&Visuals::dark());
    let text = "item(title='a' image=b)";
    let classes = classify(&Root::parse(text).0);
    let severities = [Severity::Info, Severity::Error, Severity::Warning];
    let diags: Vec<_> = (0..12)
        .map(|i| {
            let start = i * 7 % text.len();
            let end = (start + i % 5 * 2).min(text.len());
            (range(start, end), severities[i % 3])
        })
        .collect();
    let job = layout_job(text, &classes, &diags, &theme, FontId::monospace(12.0));
    assert_eq!(job.text, text);
    for s in &job.sections {
        for at in s.byte_range.start.0..s.byte_range.end.0 {
            let here = |r: &TextRange| (r.start().into()..r.end().into()).contains(&at);
            let most = diags.iter().filter(|(r, _)| here(r)).map(|d| d.1).min();
            let color = most.map(|s| match s {
                Severity::Error => theme.underline_error,
                Severity::Warning => theme.underline_warning,
                Severity::Info => theme.underline_info,
            });
            let line = s.format.underline;
            assert_eq!((line.width > 0.0).then_some(line.color), color, "at {at}");
        }
    }
}

#[test]
fn highlighter_caches() {
    let theme = HighlightTheme::of(&Visuals::dark());
    let font = FontId::monospace(12.0);
    let mut h = Highlighter::default();
    let a = h.job("item(title='a')", &[], &theme, font.clone());
    let b = h.job("item(title='a')", &[], &theme, font.clone());
    assert_eq!(a.text, b.text);
    assert_eq!(h.computations, 1);
    h.job("item(title='b')", &[], &theme, font.clone());
    assert_eq!(h.computations, 2);
    h.job(
        "item(title='b')",
        &[(range(0, 4), Severity::Info)],
        &theme,
        font,
    );
    assert_eq!(h.computations, 3);
}

#[test]
fn byte_char_round_trip() {
    let t = "äö😀x";
    for (b, _) in t.char_indices().chain([(t.len(), ' ')]) {
        assert_eq!(char_to_byte(t, byte_to_char(t, b)), b);
    }
    assert_eq!(
        byte_to_char(t, 5),
        2,
        "inside the emoji floors to its start"
    );
    assert_eq!(byte_to_char(t, 999), 4);
    assert_eq!(char_to_byte(t, 999), t.len());
}
