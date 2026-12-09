use nss_model::form::{aliases_of, fields_for};
use nss_model::schema::{prop_spec, prop_specs};

const KINDS: [&str; 5] = ["item", "menu", "separator", "modify", "remove"];

#[test]
fn catalog_covers_schema() {
    for kind in KINDS {
        let mut expected: Vec<&str> = prop_specs()
            .iter()
            .filter(|s| s.on.contains(kind) && s.name != "commands")
            .map(|s| s.name)
            .collect();
        let mut got: Vec<&str> = fields_for(kind).iter().map(|f| f.name).collect();
        expected.sort_unstable();
        got.sort_unstable();
        assert_eq!(got, expected, "kind {kind}");
    }
    for kind in ["section", "assign", "variable", "image", "import", "error"] {
        assert!(fields_for(kind).is_empty(), "kind {kind}");
    }
}

#[test]
fn modify_gets_modify_subset() {
    let mut got: Vec<&str> = fields_for("modify").iter().map(|f| f.name).collect();
    let mut want: Vec<&str> =
        "type clsid in where find vis mode title tip menu pos sep image image.sel keys checked invoke"
            .split(' ')
            .collect();
    got.sort_unstable();
    want.sort_unstable();
    assert_eq!(got, want);
}

#[test]
fn fields_ordered_by_section() {
    let f = fields_for("item");
    assert!(f.windows(2).all(|w| w[0].section <= w[1].section));
}

#[test]
fn bare_matches_schema() {
    for kind in KINDS {
        for f in fields_for(kind) {
            assert_eq!(f.bare, prop_spec(f.name).unwrap().bare, "{}", f.name);
        }
    }
}

#[test]
fn aliases_reverse() {
    assert_eq!(aliases_of("sep"), ["separator"]);
    let menu = aliases_of("menu");
    for a in ["parent", "sub", "move"] {
        assert!(menu.contains(&a), "{a}");
    }
    assert!(aliases_of("cmd-line").contains(&"cmd.prompt"));
    assert!(aliases_of("nope").is_empty());
}
