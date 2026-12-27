//! What a `modify` or `remove` rule says: which entries, and what it does to them.

use nss_model::rule_text::{Says, Words, says};
use nss_model::{Property, Root};

/// The words of a project where `title.more_options` is "More options".
struct Known;

impl Words for Known {
    fn id_title(&self, id: &str) -> Option<String> {
        (id == "cast_to_device").then(|| "Cast to Device".into())
    }

    fn value(&mut self, p: &Property) -> Option<String> {
        (p.value_text()? == "title.more_options").then(|| "More options".into())
    }
}

fn rule(text: &str) -> Says {
    let (root, _) = Root::parse(text);
    says(&root.entries().next().expect("a rule"), &mut Known)
}

fn check(text: &str, which: &str, what: &str) {
    let s = rule(text);
    assert_eq!((s.which.as_str(), s.what.as_str()), (which, what), "{text}");
}

#[test]
fn rules_say_what_they_do() {
    for (text, which, what) in [
        // Moves.
        (
            "modify(find='pin*' pos=top menu='Pin/Unpin')",
            "pin*",
            "Move to Pin/Unpin, first",
        ),
        (
            "modify(find='a' menu='T' pos=\"bottom\")",
            "a",
            "Move to T, last",
        ),
        (
            "modify(find='a' menu='T' pos=middle)",
            "a",
            "Move to T, in the middle",
        ),
        (
            "modify(find='a' menu=title.more_options pos=1)",
            "a",
            "Move to More options, at position 1",
        ),
        (
            "modify(find='a' menu='/')",
            "a",
            "Move to the right-click menu",
        ),
        (
            "modify(find='a' menu=if(1,'x','y'))",
            "a",
            "Move to another menu",
        ),
        ("modify(find='a' pos=0)", "a", "Put first"),
        (
            "modify(find='a' pos=indexof('b'))",
            "a",
            "Put at a set place",
        ),
        // Hides.
        (
            "modify(find=\"jetbrains\" vis=vis.remove)",
            "jetbrains",
            "Hide",
        ),
        ("modify(find='a' vis='hidden')", "a", "Hide"),
        ("remove(find='a')", "a", "Hide"),
        ("modify(find='a' vis=disable)", "a", "Grey out"),
        (
            "modify(find='a' vis=key.shift())",
            "a",
            "Set whether it shows",
        ),
        // The rest, and several at once: where it goes comes first.
        ("modify(find='a' title='X')", "a", "Rename to 'X'"),
        ("modify(find='a' title='&Copy')", "a", "Rename to 'Copy'"),
        ("modify(find='a' image=\\uE115)", "a", "Change the icon"),
        (
            "modify(find='a' title='X' image=\\uE115 menu='T' pos=top keys='K' checked=1)",
            "a",
            "Move to T, first, rename to 'X', change the icon, change the shortcut text, set checked=",
        ),
        ("modify(find='a' vis=normal)", "a", "Change nothing"),
    ] {
        check(text, which, what);
    }
}

#[test]
fn rules_say_which_entries() {
    let long =
        "modify(where=this.id(id.send_to, id.share, id.cast_to_device, id.a, id.b) vis=remove)";
    for (text, which) in [
        (
            "modify(find='\"cut\"|copy|*as path')",
            "cut, copy, *as path",
        ),
        ("modify(find='a|b|c|d')", "a, b, c, d"),
        ("modify(find='a|b|c|d|e')", "a, b, c and 2 more"),
        (long, "Send to, Share, Cast to Device and 2 more"),
        ("modify(where=this.id==id.copy_as_path)", "Copy as path"),
        ("modify(where=(this.id==id.a or this.id==id.b))", "A, B"),
        (
            "modify(where=this.name=='Open' || this.title==\"Edit\")",
            "Open, Edit",
        ),
        (
            "modify(where=str.equals(this.name, [\"open in terminal\",\"linux\"]) || this.id==id.x)",
            "open in terminal, linux, X",
        ),
        // What else has to hold is not left out.
        (
            "modify(where=window.is_desktop and this.id==id.empty_recycle_bin)",
            "Empty recycle bin, where window.is_desktop",
        ),
        ("modify(find='a' where=sel.count>1)", "a, where sel.count>1"),
        ("modify(find='a' in='Git/New')", "a in Git/New"),
        ("modify(find='a' in='*')", "a"),
        // An expression as itself.
        ("modify(where=this.id!=id.a)", "this.id!=id.a"),
        (
            "modify(where=this.id==id.a || sel.count>1)",
            "this.id==id.a || sel.count>1",
        ),
        ("modify(find=$words)", "$words"),
        // None.
        ("modify(vis=remove)", "All entries"),
        ("modify(find='*' vis=remove)", "All entries"),
        ("modify(find='' vis=normal)", "No entries yet"),
    ] {
        assert_eq!(rule(text).which, which, "{text}");
    }
}

/// The heading of its form.
#[test]
fn a_rule_has_a_title() {
    for (text, title) in [
        ("modify(find='pin*' menu='T' title='x')", "Move pin*"),
        ("modify(find='a' pos=top)", "Move a"),
        ("remove(find='a|b')", "Hide a, b"),
        ("modify(find='a' title='x')", "Rename a"),
        ("modify(find='a' image=\\uE115)", "Change the icon of a"),
        ("modify(find='a' tip='x')", "Change a"),
        (
            "modify(where=sel.count>1 vis=remove)",
            "Hide entries where sel.count>1",
        ),
        ("modify(vis=remove)", "Hide all entries"),
        ("modify(find='' vis=normal)", "Rule for no entries yet"),
    ] {
        assert_eq!(rule(text).title, title, "{text}");
    }
}
