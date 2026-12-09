//! Catalog of inspector-form fields per entry kind. Pure data: which
//! properties a form shows, in which section, with which widget.

use crate::aliases::ALIASES;
use crate::schema::prop_spec;

/// Form sections, displayed in declaration order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    Basic,
    Placement,
    Conditions,
    Command,
    State,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Widget {
    /// A string literal.
    Text,
    Number {
        min: Option<f64>,
        max: Option<f64>,
        int: bool,
    },
    Bool,
    /// One constant from the list.
    Choice(&'static [&'static str]),
    /// A constant from the list or an integer (`pos`).
    ChoiceOrInt(&'static [&'static str]),
    TypeList,
    /// A string or glyph literal, or a flag. The full picker comes later.
    Image,
    /// Always an expression (`where`, `id`).
    ExprOnly,
}

#[derive(Debug, PartialEq)]
pub struct FieldSpec {
    /// Canonical property name.
    pub name: &'static str,
    pub label: &'static str,
    pub section: Section,
    pub widget: Widget,
    /// Whether the property may be written as a bare flag (matches the schema).
    pub bare: bool,
}

const fn f(
    name: &'static str,
    label: &'static str,
    section: Section,
    widget: Widget,
    bare: bool,
) -> FieldSpec {
    FieldSpec {
        name,
        label,
        section,
        widget,
        bare,
    }
}

use Section::{Basic, Command, Conditions, Placement, State};
use Widget::{Bool, Choice, ChoiceOrInt, ExprOnly, Image, Text, TypeList};

const COL: Widget = Widget::Number {
    min: Some(0.0),
    max: None,
    int: true,
};
const CHECKED: Widget = Widget::Number {
    min: Some(0.0),
    max: Some(2.0),
    int: true,
};

static CATALOG: &[FieldSpec] = &[
    f("title", "Title", Basic, Text, false),
    f("image", "Image", Basic, Image, true),
    f("image.sel", "Image (selected)", Basic, Image, false),
    f("tip", "Tip", Basic, Text, false),
    f("keys", "Keys", Basic, Text, false),
    f(
        "pos",
        "Position",
        Placement,
        ChoiceOrInt(&["auto", "top", "middle", "bottom"]),
        false,
    ),
    f(
        "sep",
        "Separator",
        Placement,
        Choice(&["none", "before", "after", "both", "top", "bottom"]),
        true,
    ),
    f("menu", "Parent menu", Placement, Text, false),
    f("col", "Column", Placement, COL, true),
    f("expanded", "Expanded", Placement, Bool, true),
    f("type", "Type", Conditions, TypeList, false),
    f(
        "mode",
        "Selection mode",
        Conditions,
        Choice(&["none", "single", "multi_unique", "multi_single", "multiple"]),
        false,
    ),
    f("where", "Where", Conditions, ExprOnly, false),
    f("find", "Find", Conditions, Text, false),
    f("in", "In", Conditions, Text, false),
    f("clsid", "CLSID", Conditions, Text, false),
    f("cmd", "Command", Command, Text, true),
    f("cmd-line", "Command line", Command, Text, false),
    f("cmd-ps", "PowerShell", Command, Text, false),
    f("cmd-pwsh", "PowerShell Core", Command, Text, false),
    f("cmd-shell", "Shell", Command, Text, false),
    f("cmd-explorer", "Explorer", Command, Text, false),
    f("args", "Arguments", Command, Text, true),
    f("dir", "Directory", Command, Text, true),
    f("admin", "Run as admin", Command, Bool, true),
    f(
        "window",
        "Window",
        Command,
        Choice(&[
            "hidden",
            "show",
            "visible",
            "normal",
            "minimized",
            "maximized",
        ]),
        false,
    ),
    f("wait", "Wait", Command, Bool, true),
    f(
        "invoke",
        "Invoke",
        Command,
        Choice(&["single", "multiple"]),
        true,
    ),
    f(
        "verb",
        "Verb",
        Command,
        Choice(&[
            "open",
            "openas",
            "runas",
            "edit",
            "explore",
            "properties",
            "print",
            "find",
            "null",
        ]),
        false,
    ),
    f(
        "vis",
        "Visibility",
        State,
        Choice(&[
            "normal", "enable", "disable", "hidden", "remove", "static", "label",
        ]),
        false,
    ),
    f("checked", "Checked", State, CHECKED, true),
    f("default", "Default", State, Bool, false),
    f("id", "Id", State, ExprOnly, false),
];

/// The fields the form shows for an entry kind (`Entry::kind_name()`),
/// filtered by the schema and ordered by section, then catalog order.
/// Empty for kinds without properties.
pub fn fields_for(kind_name: &str) -> Vec<&'static FieldSpec> {
    let mut fields: Vec<&'static FieldSpec> = CATALOG
        .iter()
        .filter(|field| prop_spec(field.name).is_some_and(|s| s.on.contains(kind_name)))
        .collect();
    fields.sort_by_key(|field| field.section); // stable: keeps catalog order
    fields
}

/// Alias spellings of a canonical property name, in alias-table order.
pub fn aliases_of(canonical: &str) -> Vec<&'static str> {
    ALIASES
        .iter()
        .filter(|(_, c)| *c == canonical)
        .map(|(alias, _)| *alias)
        .collect()
}
