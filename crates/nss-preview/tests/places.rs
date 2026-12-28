//! Where an entry shows, and the `type` that changes one place of it.

use nss_eval::{BackOf, DriveKind, FakeSystem, Rgba, Scenario, Target};
use nss_model::project::Project;
use nss_model::schema::TYPE_NAMES;
use nss_model::{Entry, Root};
use nss_preview::places::{
    Cause, Chain, Place, Shows, TARGETS, TypeEdit, ignored_type, only_elsewhere, shows, with_place,
};
use nss_preview::{MenuNode, PreviewEnv, TypeFilter, build_menu_with_budget};
use std::collections::BTreeSet;

fn entries(text: &str) -> Vec<Entry> {
    let (root, errors) = Root::parse(text);
    // `where=`, still being typed, is fine.
    let half_written = |message: &str| message == "expected a value";
    assert!(
        errors.iter().all(|e| half_written(&e.message)),
        "{text}: {errors:?}"
    );
    root.entries().collect()
}

/// The first entry of `text`, or with `menu(…) { … }` the innermost first one, in its menus.
fn chain(text: &str) -> Chain {
    let mut entry = entries(text).remove(0);
    let mut written_in = Vec::new();
    while let Entry::Menu(m) = &entry {
        let Some(inner) = m.body().into_iter().next() else {
            break;
        };
        written_in.push(std::mem::replace(&mut entry, inner));
    }
    Chain {
        entry,
        written_in,
        lands_in: None,
    }
}

/// `text` moved into the menus of `dest`, whose innermost has no entries.
fn moved(text: &str, dest: &str) -> Chain {
    let to = chain(dest);
    let mut lands_in = to.written_in;
    lands_in.push(to.entry);
    Chain {
        lands_in: Some(lands_in),
        ..chain(text)
    }
}

/// An item with these properties, at the top level.
fn item(props: &str) -> Chain {
    chain(&format!("item(title='a' {props})"))
}

fn sometimes(why: &str) -> Shows {
    Shows::Sometimes { why: why.into() }
}

fn no(by: Cause, menu: Option<&str>) -> Shows {
    Shows::No {
        by,
        menu: menu.map(str::to_string),
    }
}

fn set(text: &str) -> TypeEdit {
    TypeEdit::Set(text.into())
}

/// The reason `with_place` gives.
fn refused(chain: &Chain, place: Place, on: bool) -> String {
    match with_place(chain, place, on) {
        TypeEdit::Refused(why) => why,
        other => panic!("{place:?} {on}: {other:?}"),
    }
}

/// The places as `✓`, `◐` and `–`, in the order of the buttons.
fn marks(chain: &Chain) -> String {
    let mark = |p| match shows(chain, p) {
        Shows::Yes => '✓',
        Shows::Sometimes { .. } => '◐',
        Shows::No { .. } => '–',
    };
    Place::ALL.into_iter().map(mark).collect()
}

#[test]
fn each_row_of_the_marks_table() {
    // ✓
    assert_eq!(marks(&item("type='*'")), "✓✓✓✓✓");
    assert_eq!(marks(&item("type='file|dir'")), "✓✓–––");
    for props in [
        "vis=disable",
        "vis=vis.static",
        "vis='label'",
        "vis=1",
        "mode='multiple'",
        "mode=single",
        "where=",
    ] {
        assert_eq!(
            marks(&item(&format!("type='*' {props}"))),
            "✓✓✓✓✓",
            "{props}"
        );
    }
    // ◐, for each condition, and never where the type leaves it out.
    for (props, why) in [
        ("where=true", "its 'Only when' decides"),
        ("find='.txt'", "its 'Find' decides"),
        ("mode='multi_unique'", "its 'Selection mode' decides"),
        ("mode=none", "its 'Selection mode' decides"),
        ("vis=if(key.shift(), 'hidden')", "its 'Visibility' decides"),
        (
            "find='.txt' where=true",
            "its 'Only when' and its 'Find' decide",
        ),
        (
            "vis=key.shift() mode=none where=1",
            "its 'Only when', its 'Selection mode' and its 'Visibility' decide",
        ),
    ] {
        let it = item(&format!("type='file' {props}"));
        assert_eq!(shows(&it, Place::File), sometimes(why), "{props}");
        assert_eq!(shows(&it, Place::Folder), no(Cause::Type, None), "{props}");
    }
    let menu = chain("menu(title='&Tools' type='*' where=1) { item(title='a' find='b') }");
    let why = "the 'Only when' of the submenu 'Tools' and its 'Find' decide";
    assert_eq!(shows(&menu, Place::File), sometimes(why));
    // –
    assert_eq!(
        shows(&item("type='file'"), Place::Drive),
        no(Cause::Type, None)
    );
    assert_eq!(
        shows(&item("vis=hidden where=1"), Place::File),
        no(Cause::Vis, None)
    );
}

#[test]
fn some_kinds_of_a_place_are_named() {
    for (types, place, why) in [
        ("usb", Place::Drive, "only on USB drives"),
        (
            "fixed|usb|remote",
            Place::Drive,
            "only on fixed, USB and network drives",
        ),
        (
            "drive|~dvd|~vhd|~removable",
            Place::Drive,
            "only on fixed, USB and network drives",
        ),
        ("desktop", Place::Desktop, "only on the desktop's icon area"),
        ("back", Place::Desktop, "only on the desktop's background"),
    ] {
        assert_eq!(
            shows(&item(&format!("type='{types}'")), place),
            sometimes(why),
            "{types}"
        );
    }
    let both = item("type='usb' where=1");
    let why = "only on USB drives, and its 'Only when' decides";
    assert_eq!(shows(&both, Place::Drive), sometimes(why));
    let menu = chain("menu(title='T' type='usb') { item(title='a' type='drive') }");
    let why = "only on USB drives, because of the submenu 'T'";
    assert_eq!(shows(&menu, Place::Drive), sometimes(why));
}

#[test]
fn a_submenu_limits_its_entries() {
    let it = chain(
        "menu(title='T' type='file|usb') { menu(title='U') { item(title='a' type='file|dir|dvd') } }",
    );
    assert_eq!(marks(&it), "✓––––");
    assert_eq!(shows(&it, Place::Folder), no(Cause::Type, Some("T")));
    // Neither leaves out all drives; together they do, and the entry's own type can change that.
    assert_eq!(shows(&it, Place::Drive), no(Cause::Type, None));
    assert_eq!(
        with_place(&it, Place::Drive, true),
        set("file|dir|dvd|drive")
    );
    for on in [true, false] {
        let why = refused(&it, Place::Folder, on);
        assert_eq!(why, "The submenu 'T' doesn't show on folders.");
    }
    // Both leave it out: the submenu is what stands in the way.
    assert_eq!(shows(&it, Place::Taskbar), no(Cause::Type, Some("T")));
    // A submenu without a type at the top level leaves out the taskbar.
    let it = chain("menu(title='T') { item(title='a' type='*') }");
    assert_eq!(shows(&it, Place::Taskbar), no(Cause::Type, Some("T")));
    assert_eq!(
        refused(&it, Place::Taskbar, true),
        "The submenu 'T' doesn't show on the taskbar."
    );
}

#[test]
fn an_entry_in_a_submenu_without_type_follows_it() {
    let it = chain("menu(title='T' type='file|taskbar') { item(title='a') }");
    assert_eq!(marks(&it), "✓–––✓");
    // What the submenu leaves out stays on in the entry's own type.
    assert_eq!(with_place(&it, Place::Taskbar, false), set("~taskbar"));
    assert_eq!(with_place(&it, Place::File, false), set("*|~file"));
    let it = chain("menu(title='T' type='*') { item(title='a' type='*|~file') }");
    assert_eq!(with_place(&it, Place::File, true), TypeEdit::Clear);
}

#[test]
fn the_top_level_default_leaves_out_the_taskbar() {
    assert_eq!(marks(&item("")), "✓✓✓✓–");
    assert_eq!(marks(&item("type=")), "✓✓✓✓–");
    assert_eq!(shows(&item(""), Place::Taskbar), no(Cause::Type, None));
    assert_eq!(with_place(&item(""), Place::Taskbar, true), set("*"));
    assert_eq!(
        with_place(&item("type='*'"), Place::Taskbar, false),
        TypeEdit::Clear
    );
    assert_eq!(
        with_place(&item("type='~file'"), Place::File, true),
        TypeEdit::Clear
    );
    assert_eq!(
        with_place(&item(""), Place::File, true),
        TypeEdit::Clear,
        "as it is"
    );
}

#[test]
fn the_shortest_edit_keeps_what_the_user_wrote() {
    for (types, place, on, want) in [
        // A word more or less.
        ("file", Place::Folder, true, "file|dir"),
        ("Directory|FILE|root", Place::File, false, "Directory|root"),
        ("file | dir", Place::Drive, true, "file | dir | drive"),
        ("file|root|usb", Place::Drive, false, "file"),
        ("file|usb", Place::Drive, true, "file|usb|drive"),
        ("file", Place::Desktop, true, "file|desktop|back.desktop"),
        ("*|~file|-dir", Place::File, true, "*|-dir"),
        ("~file|~dir", Place::File, true, "~dir"),
        // Words that mean nothing stay.
        ("file|nonsense", Place::Folder, true, "file|nonsense|dir"),
        // An exclusion.
        ("*", Place::File, false, "*|~file"),
        ("~dir", Place::File, false, "~dir|~file"),
        (
            "file|back",
            Place::Desktop,
            false,
            "file|back|~back.desktop",
        ),
        ("~dir", Place::Taskbar, true, "*|~dir"),
        ("*|~dir", Place::Taskbar, false, "~dir"),
        // The rest of a group.
        (
            "*|~back",
            Place::Desktop,
            true,
            "*|~back.dir|~back.drive|~back.namespace",
        ),
        // Already as asked.
        ("file | dir", Place::File, true, "file | dir"),
    ] {
        let it = item(&format!("type='{types}'"));
        assert_eq!(
            with_place(&it, place, on),
            set(want),
            "{types} {place:?} {on}"
        );
    }
    assert_eq!(with_place(&item(""), Place::File, false), set("~file"));
}

#[test]
fn the_last_place_is_refused() {
    let last = "This is the last place it shows. Use Only when to limit it, or Delete.";
    assert_eq!(refused(&item("type='file'"), Place::File, false), last);
    assert_eq!(refused(&item("type='usb|dvd'"), Place::Drive, false), last);
    let it = chain("menu(title='T' type='file') { item(title='a') }");
    assert_eq!(
        refused(&it, Place::File, false),
        last,
        "of what the submenu leaves"
    );
    // The last of the five, but not the last of all.
    let it = item("type='file|recyclebin'");
    assert_eq!(with_place(&it, Place::File, false), set("recyclebin"));
}

#[test]
fn an_expression_as_type_is_ignored() {
    let it = item("type=if(1, 'file')");
    assert_eq!(marks(&it), "✓✓✓✓–");
    for on in [true, false] {
        let why = refused(&it, Place::Taskbar, on);
        assert_eq!(
            why,
            "Its `type` is an expression, which Shell ignores. Write plain text to choose places."
        );
    }
    let it = chain("menu(title='T' type='*') { item(title='a' type=if(1, 'file')) }");
    assert_eq!(marks(&it), "✓✓✓✓✓");
}

#[test]
fn vis_hidden_is_no_everywhere_and_refused() {
    for vis in ["hidden", "vis.remove", "'Hidden'", "0", "false", "no"] {
        let it = item(&format!("type='file' vis={vis}"));
        for place in Place::ALL {
            assert_eq!(shows(&it, place), no(Cause::Vis, None), "{vis}");
            assert_eq!(
                refused(&it, place, true),
                "Its Visibility hides it everywhere."
            );
        }
    }
    let it = chain("menu(title='T' vis=hidden) { item(title='a' type='*') }");
    assert_eq!(shows(&it, Place::File), no(Cause::Vis, Some("T")));
    let why = refused(&it, Place::File, false);
    assert_eq!(
        why,
        "The Visibility of the submenu 'T' hides it everywhere."
    );
}

#[test]
fn a_moved_entry_is_limited_by_both_places() {
    let text = "menu(title='From' type='file|dir') { item(title='a' menu='To') }";
    let it = moved(text, "menu(title='To' type='dir|drive' where=1) {}");
    assert_eq!(marks(&it), "–◐–––");
    assert_eq!(shows(&it, Place::File), no(Cause::Type, Some("To")));
    assert_eq!(shows(&it, Place::Drive), no(Cause::Type, Some("From")));
    assert_eq!(
        shows(&it, Place::Folder),
        sometimes("the 'Only when' of the submenu 'To' decides")
    );
    // Without a type, what counts is where it is written, not where it lands.
    let it = moved("item(title='a' menu='To')", "menu(title='To' type='*') {}");
    assert_eq!(shows(&it, Place::Taskbar), no(Cause::Type, None));
    assert_eq!(with_place(&it, Place::Taskbar, true), set("*"));
}

#[test]
fn a_moved_entry_keeps_its_last_place() {
    let last = "This is the last place it shows. Use Only when to limit it, or Delete.";
    // Without the taskbar its `type` would say what none says, and it would show nowhere.
    let it = moved(
        "item(title='a' type='*' menu='To')",
        "menu(title='To' type='taskbar') {}",
    );
    assert_eq!(marks(&it), "––––✓");
    assert_eq!(refused(&it, Place::Taskbar, false), last);
    // A click that changes nothing is not refused.
    let it = moved(
        "item(title='a' menu='To')",
        "menu(title='To' type='file') {}",
    );
    assert_eq!(with_place(&it, Place::File, true), TypeEdit::Clear);
    assert_eq!(refused(&it, Place::File, false), last);
    // With another place left, it can go.
    let dest = "menu(title='To' type='file|dir') {}";
    let it = moved("item(title='a' menu='To')", dest);
    assert_eq!(with_place(&it, Place::File, false), set("~file"));
    let why = refused(&it, Place::Drive, false);
    assert_eq!(why, "The submenu 'To' doesn't show on drives.");
}

#[test]
fn a_submenu_it_is_written_in_and_lands_in_counts_once() {
    let it = chain("menu(title='M' type='*' where=1) { item(title='a') }");
    let to = entries("menu(title='To' type='*') {}").remove(0);
    let lands_in = Some(vec![to, it.written_in[0].clone()]);
    let it = Chain { lands_in, ..it };
    let why = "the 'Only when' of the submenu 'M' decides";
    assert_eq!(shows(&it, Place::File), sometimes(why));
}

#[test]
fn submenus_that_only_together_leave_a_place_out_are_all_named() {
    let nested = |t: &str, u: &str| {
        chain(&format!(
            "menu(title='T' type='{t}') {{ menu(title='U' type='{u}') {{ item(title='a') }} }}"
        ))
    };
    for (t, u, place, why) in [
        (
            "usb",
            "dvd",
            Place::Drive,
            "The submenus 'T' and 'U' have no drives in common.",
        ),
        (
            "desktop",
            "back",
            Place::Desktop,
            "The submenus 'T' and 'U' have no part of the desktop in common.",
        ),
        (
            "usb",
            "file",
            Place::Drive,
            "The submenu 'U' doesn't show on drives.",
        ),
    ] {
        let it = nested(t, u);
        assert_eq!(shows(&it, place), no(Cause::Type, Some("U")), "{t} {u}");
        assert_eq!(refused(&it, place, true), why);
    }
    assert_eq!(
        shows(&nested("usb|dvd", "usb|vhd"), Place::Drive),
        sometimes("only on USB drives, because of the submenus 'T' and 'U'")
    );
}

/// Without a condition a place is `No` exactly when the simulated menu leaves the entry out.
#[test]
fn the_marks_agree_with_the_preview() {
    for text in [
        "item(title='a')",
        "item(title='a' type='*|~usb')",
        "item(title='a' type='')",
        "item(title='a' type=1)",
        "item(title='a' type=if(1, 'file'))",
        "item(title='a' vis=hidden)",
        "item(title='a' vis=vis.remove)",
        "item(title='a' vis='HIDDEN')",
        "item(title='a' vis='false')",
        "item(title='a' vis=no)",
        "item(title='a' vis=0)",
        "item(title='a' vis='0')",
        "item(title='a' vis=2)",
        "item(title='a' vis=static)",
        "item(title='a' vis=disable)",
        "menu(title='T' type='*') { item(title='a') }",
        "menu(title='T' type='*') { item(title='a' type='') }",
        "menu(title='T' type='*') { item(title='a' type='~file') }",
        "menu(title='T') { item(title='a' type='*') }",
        "menu(title='T' type='file|usb') { menu(title='U') { item(title='a' type='file|dvd') } }",
    ] {
        agrees_with_preview(text, &chain(text));
    }
    for (text, dest) in [
        ("item(title='a' menu='To')", "menu(title='To') {}"),
        ("item(title='a' menu='To')", "menu(title='To' type='*') {}"),
        (
            "item(title='a' type='*' menu='To')",
            "menu(title='To' type='taskbar') {}",
        ),
        (
            "item(title='a' type='file|drive|taskbar' menu='To')",
            "menu(title='To' type='dir|usb|taskbar') {}",
        ),
        (
            "item(title='a' type='*' menu='To')",
            "menu(title='To' vis=hidden) {}",
        ),
        (
            "item(title='a' type='*' menu='To/In')",
            "menu(title='To' type='*') { menu(title='In') {} }",
        ),
    ] {
        agrees_with_preview(&format!("{text}\n{dest}"), &moved(text, dest));
    }
}

fn agrees_with_preview(text: &str, it: &Chain) {
    for place in Place::ALL {
        let seen: Vec<bool> = place
            .targets()
            .iter()
            .map(|&t| in_preview(text, t))
            .collect();
        let want = match shows(it, place) {
            Shows::Yes => seen.iter().all(|s| *s),
            Shows::Sometimes { .. } => seen.contains(&true) && seen.contains(&false),
            Shows::No { .. } => !seen.contains(&true),
        };
        assert!(want, "{text} {place:?}: {:?}, {seen:?}", shows(it, place));
    }
}

/// Whether the item `a` is in the menu that `text` gives for `target`.
fn in_preview(text: &str, target: Target) -> bool {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), text).unwrap();
    let project = Project::open(td.path()).unwrap();
    let grey = Rgba {
        r: 100,
        g: 100,
        b: 100,
        a: 255,
    };
    let sc = Scenario {
        target,
        paths: vec![r"C:\Users\example\a.txt".into()],
        ..Scenario::default()
    };
    let env = PreviewEnv {
        scenario: &sc,
        system: &FakeSystem::new(),
        theme_dark: false,
        image_colors: [grey; 3],
    };
    let tree = build_menu_with_budget(&project, &env, None);
    has_a(&tree.root)
}

fn has_a(nodes: &[MenuNode]) -> bool {
    nodes.iter().any(|n| n.title == "a" || has_a(&n.children))
}

#[test]
fn every_type_name_has_a_target() {
    for word in TYPE_NAMES {
        let f = TypeFilter::parse(word);
        assert!(TARGETS.iter().any(|t| f.matches(t)), "{word}");
    }
    for (i, t) in TARGETS.iter().enumerate() {
        assert!(!TARGETS[..i].contains(t), "{t:?} is there twice");
    }
    for place in Place::ALL {
        assert!(!place.targets().is_empty() && place.targets().iter().all(|t| TARGETS.contains(t)));
    }
    assert_eq!(Place::Drive.targets().len(), 6);
    assert!(
        Place::Drive
            .targets()
            .contains(&Target::Drive(DriveKind::Vhd))
    );
    let desktop = [Target::Desktop, Target::Back(BackOf::Desktop)];
    assert_eq!(Place::Desktop.targets(), desktop);
}

/// Every `type` of up to three words, at both levels, and of up to two when it is moved: a click
/// changes its place and nothing else.
#[test]
fn one_click_changes_one_place() {
    let names: BTreeSet<&str> = TARGETS
        .iter()
        .flat_map(|t| t.type_names())
        .copied()
        .collect();
    let mut words = vec!["*".to_string()];
    for name in names {
        words.extend([name.to_string(), format!("~{name}")]);
    }
    let mut short: Vec<Option<String>> = vec![None];
    let mut long = Vec::new();
    for (i, a) in words.iter().enumerate() {
        short.push(Some(a.clone()));
        for (j, b) in words.iter().enumerate().skip(i + 1) {
            short.push(Some(format!("{a}|{b}")));
            long.extend(words[j + 1..].iter().map(|c| Some(format!("{a}|{b}|{c}"))));
        }
    }
    let to = |types: &str| Some(types.to_string());
    click_all(
        &short,
        &[None, to("*"), to("taskbar"), to("file|usb|desktop")],
    );
    click_all(&long, &[None]);
}

/// Clicks each place of an entry with each of `types`, at the top level and in a submenu, and
/// moved into a menu with each `type` of `dests` (`None`: not moved).
fn click_all(types: &[Option<String>], dests: &[Option<String>]) {
    let threads = std::thread::available_parallelism().map_or(4, usize::from);
    std::thread::scope(|s| {
        for part in types.chunks(types.len().div_ceil(threads)) {
            s.spawn(move || {
                for text in part {
                    for dest in dests {
                        click_each_place(text.as_deref(), "", dest.as_deref());
                        let menu = "menu(title='T' type='*') {}";
                        click_each_place(text.as_deref(), menu, dest.as_deref());
                    }
                }
            });
        }
    });
}

/// Which of [`TARGETS`] a `type` matches at the top level, or in a submenu.
fn matched(text: Option<&str>, in_submenu: bool) -> Vec<bool> {
    let f = match text {
        Some(text) => TypeFilter::parse(text),
        None if in_submenu => TypeFilter::parse("*"),
        None => TypeFilter::default(),
    };
    TARGETS.iter().map(|t| f.matches(t)).collect()
}

fn click_each_place(text: Option<&str>, menu: &str, dest: Option<&str>) {
    let props = text.map(|t| format!("type='{t}'")).unwrap_or_default();
    let it = Chain {
        written_in: entries(menu),
        lands_in: dest.map(|t| entries(&format!("menu(title='To' type='{t}') {{}}"))),
        ..item(&props)
    };
    let inside = !it.written_in.is_empty();
    let before = matched(text, inside);
    let reach = matched(Some(dest.unwrap_or("*")), false);
    // Whether any of `set` shows where the entry lands.
    let any = |set: &[bool]| set.iter().zip(&reach).any(|(a, b)| *a && *b);
    for place in Place::ALL {
        let its: Vec<bool> = TARGETS
            .iter()
            .map(|t| place.targets().contains(t))
            .collect();
        for on in [true, false] {
            let bits = its.iter().zip(&before);
            let want: Vec<bool> = bits
                .map(|(its, was)| if *its { on } else { *was })
                .collect();
            let edit = with_place(&it, place, on);
            let what = format!("{text:?} {place:?} {on} in {menu:?} to {dest:?}: {edit:?}");
            let refuse = !any(&its) || (want != before && !any(&want));
            assert_eq!(matches!(edit, TypeEdit::Refused(_)), refuse, "{what}");
            let after = match &edit {
                TypeEdit::Set(new) => matched(Some(new), inside),
                TypeEdit::Clear => matched(None, inside),
                TypeEdit::Refused(_) => continue,
            };
            assert_eq!(after, want, "{what}");
            let default = want == matched(None, inside);
            assert_eq!(edit == TypeEdit::Clear, default, "{what}");
        }
    }
}

#[test]
fn the_submenus_say_what_they_decide() {
    let it = chain(
        "menu(title='&A' where=1 find='x') { menu(title='B' mode=single) { \
         menu(title='C') { item(title='a' find='b' where=2) } } }",
    );
    assert_eq!(it.conditions(), ["where", "find"]);
    let around = it.around();
    let said: Vec<_> = around
        .iter()
        .map(|a| (a.name.as_str(), &a.conditions[..], a.one_only))
        .collect();
    // Without a `mode`, one at the top level is for one thing and one in it follows.
    assert_eq!(
        said,
        [
            ("A", &["where", "find"][..], true),
            ("B", &[], true),
            ("C", &[], false),
        ]
    );
    // One it is written in and lands in is there once.
    let twice = Chain {
        lands_in: Some(it.written_in.clone()),
        ..it.clone()
    };
    assert_eq!(twice.around().len(), 3);
}

#[test]
fn one_only_goes_by_the_mode() {
    for (props, one_only) in [
        ("", true),
        ("mode", true),
        ("mode=single", true),
        ("mode='Single'", true),
        ("mode=mode.none", true),
        ("mode='none|single'", true),
        ("mode=\"multiple\"", false),
        ("mode=mode.multi_unique", false),
        ("mode='multi_single'", false),
        ("mode='single|multiple'", false),
        // Worked out at each right-click: it may let several through.
        ("mode=if(key.shift(), 'single')", false),
    ] {
        assert_eq!(item(props).one_only(), one_only, "{props}");
    }
    let inside = |props: &str| chain(&format!("menu(title='m') {{ item(title='a' {props}) }}"));
    assert!(!inside("").one_only());
    assert!(inside("mode=single").one_only());
}

#[test]
fn where_else_it_shows_when_no_place_has_it() {
    for (props, expected) in [
        ("type='recyclebin'", Some("the recycle bin")),
        (
            "type='edit|titlebar|computer|recyclebin'",
            Some("the recycle bin, This PC, title bars and text boxes"),
        ),
        (
            "type='back|~desktop.back'",
            Some(
                "the background of folders, the background of drives and the background of namespaces",
            ),
        ),
        ("type='start|namespace'", Some("namespaces and Start")),
        // One of the five is on, if only partly.
        ("type='recyclebin|usb'", None),
        ("", None),
        ("type='~file'", None),
        // Nowhere.
        ("type='nonsense'", None),
        ("type='recyclebin' vis=hidden", None),
        // Nothing is selected there, and this `mode` asks for something.
        ("type='titlebar|edit|start' mode=multiple", None),
        (
            "type='titlebar|recyclebin' mode=multiple",
            Some("the recycle bin"),
        ),
        ("type='titlebar' mode='none'", Some("title bars")),
        ("type='dir.back|titlebar' mode='none'", Some("title bars")),
    ] {
        assert_eq!(only_elsewhere(&item(props)).as_deref(), expected, "{props}");
    }
    let inside = |menu: &str| {
        let text =
            format!("menu(title='m' {menu}) {{ item(title='a' type='titlebar|recyclebin') }}");
        only_elsewhere(&chain(&text))
    };
    assert_eq!(
        inside("type='recyclebin|file'").as_deref(),
        Some("the recycle bin")
    );
    assert_eq!(
        inside("mode='multiple'").as_deref(),
        Some("the recycle bin")
    );
    assert_eq!(inside("type='file'"), None);
    assert_eq!(inside("vis=hidden"), None);
}

#[test]
fn a_type_that_is_ignored_says_why() {
    for (props, ignored) in [
        ("", false),
        ("type='file|dir'", false),
        ("type='nonsense'", false),
        ("type", false),
        ("type=a", true),
        ("type='@a'", true),
        ("type=if(key.shift(), 'file')", true),
    ] {
        let it = item(props);
        assert_eq!(ignored_type(&it.entry).is_some(), ignored, "{props}");
    }
    let it = item("type=a");
    assert_eq!(
        ignored_type(&it.entry),
        Some(refused(&it, Place::File, false).as_str())
    );
}
