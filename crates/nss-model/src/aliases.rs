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
