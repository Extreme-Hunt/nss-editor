//! What completion offers, by where the caret is (`|` in the texts).

use std::path::Path;

use nss_eval::builtin_names;
use nss_model::complete::{Completion, Kind, Names, Owner, complete, complete_value};

fn names() -> (Vec<String>, Vec<String>) {
    let v = |names: &[&str]| names.iter().map(|n| n.to_string()).collect();
    (v(&["accent", "path_code"]), v(&["copy_as_path", "vscode"]))
}

fn split(marked: &str) -> (String, usize) {
    let at = marked.find('|').expect("a caret");
    (marked.replacen('|', "", 1), at)
}

fn at(marked: &str) -> Option<Completion> {
    let (text, offset) = split(marked);
    let (variables, images) = names();
    let names = Names {
        variables: &variables,
        images: &images,
        builtins: builtin_names(),
    };
    complete(&text, offset, &names)
}

fn labels(marked: &str) -> Vec<String> {
    at(marked).map_or_else(Vec::new, |c| {
        c.candidates.into_iter().map(|c| c.label).collect()
    })
}

fn has(marked: &str, label: &str) -> bool {
    labels(marked).iter().any(|l| l == label)
}

/// The text after accepting the candidate `label`, with the caret.
fn accept(marked: &str, label: &str) -> String {
    let (mut text, _) = split(marked);
    let c = at(marked).unwrap_or_else(|| panic!("nothing at {marked}"));
    let chosen = c
        .candidates
        .iter()
        .find(|c| c.label == label)
        .unwrap_or_else(|| panic!("no {label} at {marked}: {:?}", labels(marked)));
    text.replace_range(c.range.clone(), &format!("{}|", chosen.insert));
    text
}

#[test]
fn entries_start_with_a_keyword() {
    assert_eq!(labels("it|"), ["item"]);
    assert!(has("|", "theme") && has("|", "menu"));
    assert!(has("item(title='a')\r\nse|", "settings"));
    assert!(has("menu(title='a') {\n\tit|\n}", "item"));
    assert!(has("menu(title='a') { it|", "item"));
    // Sections are for the top level.
    assert!(!has("menu(title='a') {\n\t|\n}", "theme"));
    // A name of its own is given here.
    assert_eq!(labels("$ac|"), [""; 0]);
    assert_eq!(labels("@co|"), [""; 0]);
}

#[test]
fn properties_are_those_of_the_entry_that_are_not_set() {
    assert_eq!(labels("item(ti|"), ["title", "tip"]);
    assert_eq!(accept("item(TI|)", "title"), "item(title|)");
    let set = labels("item(| title='a' icon=\\uE000)");
    assert!(!set.contains(&"title".into()) && !set.contains(&"image".into()));
    assert!(set.contains(&"cmd".into()));
    // Not for a menu, and the other way round.
    assert!(!has("menu(|", "cmd") && has("menu(|", "expanded"));
    assert!(!has("item(|", "expanded"));
    assert!(has("modify(find='a' |", "in"));
    // The one being written does not count as set; one after a value does.
    assert!(has("item(title|)", "title"));
    assert!(has("item(title='a' cm|)", "cmd"));
    assert!(has("item(where=sel.count>1 cm|)", "cmd"));
    // A command group has its commands again.
    assert!(has("item(title='a' cmd='x') { cm|", "cmd"));
}

#[test]
fn names_with_dots_and_dashes_are_replaced_whole() {
    assert_eq!(accept("item(cmd-l|)", "cmd-line"), "item(cmd-line|)");
    assert_eq!(accept("item(cmd-|)", "cmd-ps"), "item(cmd-ps|)");
    assert_eq!(accept("item(ima|ge.sel=1)", "image"), "item(image|=1)");
    assert_eq!(
        accept("theme.back|=1", "background.opacity"),
        "theme.background.opacity|=1"
    );
    // In front of a word nothing of it goes.
    assert_eq!(accept("item(|title='a')", "tip"), "item(tip|title='a')");
}

#[test]
fn values_of_the_property_come_first() {
    let vis = labels("item(vis=|");
    assert_eq!(vis[..2], ["normal", "enable"]);
    assert!(vis.contains(&"sel".into()));
    assert_eq!(accept("item(vis=hid|)", "hidden"), "item(vis=hidden|)");
    assert!(has("item(vis=if(sel.count>1, hid|", "hidden"));
    assert!(!has("item(vis=if(sel.count>hid|", "hidden"));
    assert!(!has("item(title=hid|", "hidden"));
    assert!(has("item(admin=t|", "true"));
    // Written as the file writes them; types only as a string.
    assert_eq!(
        accept("item(mode=\"single\")\nitem(mode=mul|)", "multiple"),
        "item(mode=\"single\")\nitem(mode=\"multiple\"|)"
    );
    assert_eq!(accept("item(type=fi|)", "file"), "item(type='file'|)");
    assert!(has("item(image=|", "icon.vscode"));
    assert!(has("theme { background.effect = mi|", "mica"));
    assert!(has("theme { background { effect = mi|", "mica"));
    assert!(has("theme { name = mod|", "modern") && has("theme = mod|", "modern"));
    assert!(has("settings.modify.enabled = t|", "true"));
}

#[test]
fn keys_are_relative_to_their_block() {
    assert!(has("theme { back|", "background.opacity"));
    assert!(has("theme { background { op|", "opacity"));
    assert!(!has("theme { background { |", "border.size"));
    assert!(has("theme.background { effect.m|", "effect.mica"));
    assert!(has("settings { sho|\n}", "showdelay"));
    assert!(has("settings.t|", "tip.enabled"));
    assert!(!has("settings { |", "background.opacity"));
    // A part of the path is enough, after those that start with it.
    let found = labels("theme { size|");
    assert!(found.contains(&"font.size".into()));
    assert_eq!(labels("lang { |"), [""; 0]);
}

#[test]
fn names_in_expressions() {
    assert_eq!(labels("item(title=$ac|"), ["$accent"]);
    assert_eq!(accept("$a = $PATH|", "$path_code"), "$a = $path_code|");
    assert_eq!(accept("$a = acc|", "$accent"), "$a = $accent|");
    assert!(has("item(title=var.a|", "accent"));
    assert_eq!(
        accept("item(image=@cop|)", "icon.copy_as_path"),
        "item(image=@icon.copy_as_path|)"
    );
    assert!(has("item(image=icon.vs|", "vscode"));
    // An image is most likely one of the project's.
    assert_eq!(labels("item(image=@|")[0], "icon.copy_as_path");
    assert_eq!(labels("item(where=@|")[0], "@accent");
    assert!(has("item(where=sel.|", "count") && has("item(where=@sel.co|", "count"));
    assert!(has("item(where=sel.file.|", "ext"));
    assert!(has("$a = str.rep|", "replace"));
    assert!(has("$a = color.dodg|", "dodgerblue"));
    assert!(has("item(where=this.id == id.cop|", "copy"));
    assert!(has("$a = $accent.|", "light") && has("$a = f(1).le|", "len"));
    assert!(has("item(where=SEL.co|", "count"));
    // Prefix matches first, whatever the case.
    let found = labels("$a = str.RE|");
    assert_eq!(found[..3], ["replace", "remove", "repeat"]);
}

#[test]
fn nothing_in_comments_strings_and_numbers() {
    for text in [
        "// it|",
        "item(title='a') // ti|",
        "/* it|",
        "/* it| */",
        "item(title='ti|')",
        "item(title='ti|",
        "item(title=\"@se|\")",
        "item(title=`se|`)",
        "item(title='a@@se|')",
        "item(title='mail @ se|')",
        "$a = 12|",
        "$a = 0xf|",
        "$a = #f|",
        "item(image=\\uE|",
    ] {
        assert_eq!(labels(text), [""; 0], "{text}");
    }
    assert!(has("/* a */ it|", "item") && has("// a\nit|", "item"));
    assert!(has("item(title='a' ti|", "tip"));
}

#[test]
fn interpolations_are_expressions() {
    assert!(has("item(title='a @se|')", "sel"));
    assert!(has("item(title='a @sel.co| b')", "count"));
    assert!(has("item(title='a @(sel.co|", "count"));
    assert!(has("item(title='@(str.up|)')", "upper"));
    assert!(has("item(title='@{sel.co|}')", "count"));
    assert!(has("item(title='@if(sel.co|')", "count"));
    assert!(has("item(title='@|')", "sel"));
    assert_eq!(
        accept("item(title='é 😀 @acc|' tip='x')\r\n", "@accent"),
        "item(title='é 😀 @accent|' tip='x')\r\n"
    );
    // A string in it is a string again, with interpolations of its own.
    assert_eq!(labels("item(title='@(str.len('se|"), [""; 0]);
    assert!(has("item(title='@(str.len('@se|", "sel"));
}

#[test]
fn values_on_their_own() {
    let (variables, images) = names();
    let names = Names {
        variables: &variables,
        images: &images,
        builtins: builtin_names(),
    };
    let value = |owner, marked: &str| {
        let (text, offset) = split(marked);
        complete_value(owner, &text, offset, &names)
            .map(|c| (c.range, c.candidates[0].label.clone(), c.candidates[0].kind))
    };
    let vis = Owner::Property {
        kind: "item",
        name: "vis",
    };
    assert_eq!(
        value(vis, "hid|"),
        Some((0..3, "hidden".into(), Kind::Value))
    );
    assert_eq!(value(vis, "|").unwrap().1, "normal");
    assert_eq!(
        value(vis, "'é' + sel.cou|"),
        Some((11..14, "count".into(), Kind::Builtin))
    );
    // No property can follow in the field.
    assert_eq!(value(vis, "'a' ti|"), None);
    let effect = Owner::Key {
        section: "theme",
        key: "background.effect",
    };
    assert_eq!(value(effect, "mi|").unwrap().1, "mica");
    assert_eq!(value(Owner::Declaration, "$acc|").unwrap().1, "$accent");
    assert_eq!(value(Owner::Declaration, "'acc|'"), None);
}

/// Every offset of every fixture, with the rest of the text there and cut off: no panic, and a
/// range that can be replaced around the caret.
#[test]
fn every_offset_of_the_fixtures() {
    fn collect(dir: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                collect(&path, out);
            } else if path.extension().is_some_and(|e| e == "nss") {
                out.push(String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned());
            }
        }
    }
    let mut texts = Vec::new();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures");
    collect(&fixtures, &mut texts);
    assert!(!texts.is_empty());
    texts.push("item(title='é @(ß|😀' \\u @ $ . theme{a{b.-c}} menu(){@{'`\"\r\n/*".into());
    let (variables, images) = names();
    let names = Names {
        variables: &variables,
        images: &images,
        builtins: builtin_names(),
    };
    for text in &texts {
        // Mid-character offsets too. Only the start of a file: more of it is
        // more of the same, and each offset parses all of it.
        let mut end = text.len().min(800);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let text = &text[..end];
        for offset in 0..=text.len() + 1 {
            let mut cut = offset.min(text.len());
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            for text in [text, &text[..cut]] {
                let Some(c) = complete(text, offset, &names) else {
                    continue;
                };
                assert!(c.range.start <= cut && cut <= c.range.end);
                assert!(text.get(c.range.clone()).is_some());
                assert!(!text[c.range].contains(['\r', '\n', ' ', '\'']));
                assert!(!c.candidates.is_empty());
            }
        }
    }
}
