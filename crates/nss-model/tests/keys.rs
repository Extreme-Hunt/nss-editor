use nss_model::keys::{canonical_key, key_fields};
use nss_model::schema::section_keys;
use std::collections::BTreeSet;

fn pieces(path: &str) -> Vec<String> {
    path.split('.').map(str::to_string).collect()
}

#[test]
fn catalog_covers_schema() {
    for section in ["theme", "settings"] {
        let from_schema: BTreeSet<String> = section_keys(section)
            .iter()
            .map(|k| canonical_key(&pieces(k.path)))
            .collect();
        let fields = key_fields(section);
        let from_catalog: BTreeSet<String> = fields.iter().map(|f| f.key.to_string()).collect();
        assert_eq!(
            fields.len(),
            from_catalog.len(),
            "{section}: two fields share a key"
        );
        let missing: Vec<_> = from_schema.difference(&from_catalog).collect();
        let extra: Vec<_> = from_catalog.difference(&from_schema).collect();
        assert!(
            missing.is_empty() && extra.is_empty(),
            "{section}: no field for {missing:?}; no schema key for {extra:?}"
        );
        for f in fields {
            assert_eq!(
                canonical_key(&pieces(f.key)),
                f.key,
                "{} is not canonical",
                f.key
            );
            assert_eq!(
                canonical_key(&pieces(f.write_as)),
                f.key,
                "{} is not a spelling of {}",
                f.write_as,
                f.key
            );
        }
    }
}

#[test]
fn canonical_spellings() {
    let c = |p: &str| canonical_key(&pieces(p));
    assert_eq!(c("item.text.normal-disabled"), "item.text.normal.disabled");
    assert_eq!(c("symbol.chevron.select"), "chevron.select");
    assert_eq!(c("tip"), "tip.enabled");
    assert_eq!(c("modify"), "modify.enabled");
    assert_eq!(c("exclude"), "exclude.where");
    assert_eq!(c("image.display"), "image.align");
    assert_eq!(c("layout.popup"), "layout.popup.align");
    assert_eq!(c("Symbol.Checkmark"), "checkmark");
    assert_eq!(canonical_key(&[]), "name");
    assert_eq!(c("view.small"), "view");
    assert_eq!(c("view.other"), "view.other");
}
