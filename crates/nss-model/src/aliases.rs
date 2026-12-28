//! Property-name alias table (reference section 5).

use std::borrow::Cow;

/// `(alias, canonical)`; canonical names themselves are not listed.
pub(crate) const ALIASES: &[(&str, &str)] = &[
    ("text", "title"),
    ("visibility", "vis"),
    ("separator", "sep"),
    ("position", "pos"),
    ("icon", "image"),
    ("image.select", "image.sel"),
    ("image-sel", "image.sel"),
    ("image-select", "image.sel"),
    ("parent", "menu"),
    ("sub", "menu"),
    ("move", "menu"),
    ("column", "col"),
    ("condition", "where"),
    ("sel", "mode"),
    ("path", "in"),
    ("location", "in"),
    ("command", "cmd"),
    ("arg", "args"),
    ("arguments", "args"),
    ("directory", "dir"),
    ("cmd-prompt", "cmd-line"),
    ("cmd.line", "cmd-line"),
    ("cmd.prompt", "cmd-line"),
    ("cmd-powershell", "cmd-ps"),
    ("cmd.ps", "cmd-ps"),
    ("cmd.powershell", "cmd-ps"),
    ("cmd.pwsh", "cmd-pwsh"),
    ("cmd.shell", "cmd-shell"),
    ("cmd.explorer", "cmd-explorer"),
    ("cmds", "commands"),
];

/// Canonical spelling of a property name (case-insensitive). Known aliases map
/// to their canonical `'static` name; any other name is returned lowercased.
pub fn canonical_prop(name: &str) -> Cow<'static, str> {
    for (alias, canonical) in ALIASES {
        if alias.eq_ignore_ascii_case(name) {
            return Cow::Borrowed(canonical);
        }
    }
    Cow::Owned(name.to_lowercase())
}

/// Whether `canonical_prop(name)` is `canonical`, which has to be a canonical name. The lookups of
/// the preview ask it for every property there is, dozens of times.
pub(crate) fn is_canonically(name: &str, canonical: &str) -> bool {
    name.eq_ignore_ascii_case(canonical)
        || ALIASES
            .iter()
            .any(|(alias, c)| *c == canonical && alias.eq_ignore_ascii_case(name))
        || (!name.is_ascii() && name.to_lowercase() == canonical)
}

/// The other spellings of the property `canonical`.
pub fn aliases_of(canonical: &str) -> impl Iterator<Item = &'static str> + '_ {
    ALIASES
        .iter()
        .filter(move |(_, c)| *c == canonical)
        .map(|(alias, _)| *alias)
}

/// Every alias spelling (not the canonical names), for typo suggestions.
pub fn alias_names() -> impl Iterator<Item = &'static str> {
    ALIASES.iter().map(|(alias, _)| *alias)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::prop_specs;

    #[test]
    fn a_name_is_what_it_stands_for() {
        let own = prop_specs().iter().map(|s| s.name);
        let mut names: Vec<String> = own.chain(alias_names()).map(String::from).collect();
        names.extend(names.clone().iter().map(|n| n.to_uppercase()));
        names.extend(["foo", "", "\u{212A}eys", "\u{212A}EYS"].map(String::from));
        let canonical: Vec<_> = names.iter().map(|n| canonical_prop(n)).collect();
        for name in &names {
            for c in &canonical {
                assert_eq!(
                    is_canonically(name, c),
                    canonical_prop(name) == *c,
                    "{name} {c}"
                );
            }
        }
    }
}
