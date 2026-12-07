use nss_syntax::parse;
use proptest::prelude::*;

proptest! {
  #![proptest_config(ProptestConfig::with_cases(2000))]
  #[test] fn any_input_is_lossless(s in "\\PC*") { prop_assert_eq!(parse(&s).syntax().to_string(), s); }
  #[test] fn nss_alphabet_is_lossless(s in "[a-z(){}\\[\\]='\"`@$#.,:\\-+*/!<>&|?\\\\ \n\t0-9]{0,200}") {
      prop_assert_eq!(parse(&s).syntax().to_string(), s);
  }
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out.sort();
    out
}

fn fixture(rel: &str) -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(rel);
    String::from_utf8(std::fs::read(p).unwrap()).unwrap()
}

#[test]
fn fixtures_round_trip_without_errors() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut n = 0;
    let mut failures = Vec::new();
    for path in walk(&dir)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "nss"))
    {
        let text = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
        let p = parse(&text);
        assert_eq!(p.syntax().to_string(), text, "{}", path.display());
        if !p.errors().is_empty() {
            failures.push(format!("{}: {:?}", path.display(), p.errors()));
        }
        n += 1;
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert_eq!(n, 21);
}

#[test]
fn develop_tree_snapshot() {
    insta::assert_snapshot!(parse(&fixture("user/imports/develop.nss")).debug_tree());
}

#[test]
fn terminal_tree_snapshot() {
    insta::assert_snapshot!(parse(&fixture("user/imports/terminal.nss")).debug_tree());
}
