//! One line on what each property and key does, for people who don't know its name.
//! From docs/reference/nss-language.md; what it doesn't explain is said as far as it is known.

use crate::form::FieldSpec;
use crate::keys::KeyField;

impl FieldSpec {
    pub fn about(&self) -> &'static str {
        match self.name {
            "title" => "The text of the entry; an & marks the letter that opens it",
            "image" => "The icon: a glyph, a file, an SVG or a color",
            "image.sel" => "Another icon for while the entry is pointed at",
            "tip" => "Text that pops up when the entry is pointed at",
            "keys" => "A note at the right end, such as a shortcut; it only shows the text",
            "pos" => "The place in the menu: top, bottom, a number or next to another entry",
            "sep" => "Draws a line before or after the entry",
            "menu" => "The path of another submenu to move the entry to",
            "col" => "Starts a new column at this entry",
            "expanded" => "Shows the submenu's entries directly in the menu above it",
            "type" => "What must be right-clicked: a file, folder, drive, the desktop…",
            "mode" => "How many files may be selected",
            "where" => "A condition: the entry only counts when it is true",
            "find" => "Matches names: of the selected files, or in a rule of menu entries",
            "in" => "The submenu the rule works in; without it, only the top level",
            "clsid" => "Matches Windows entries by the id of the program that adds them",
            "cmd" => "The program, file or address to open",
            "cmd-line" => "A command to run in the Command Prompt (cmd)",
            "cmd-ps" => "A command to run in Windows PowerShell",
            "cmd-pwsh" => "A command to run in PowerShell 7 (pwsh)",
            "cmd-shell" => "Something Windows opens by itself, such as shell:downloads",
            "cmd-explorer" => "What to open in File Explorer",
            "args" => "What the program gets after its name, such as the selected path",
            "dir" => "The folder the command runs in",
            "admin" => "Runs the command as administrator",
            "window" => "How the command's window opens: hidden, maximized…",
            "wait" => "Waits until the command is done",
            "invoke" => "With several files: run once for all of them, or once for each",
            "verb" => "The Windows action to use, such as open, edit or print",
            "vis" => "Shows, hides or disables the entry, or makes it plain text",
            "checked" => "Puts a check mark or a bullet before the entry",
            "default" => "Makes this the default entry of the menu",
            "id" => "An id from Shell's own list, such as id.copy",
            _ => "",
        }
    }
}

impl KeyField {
    /// What the key does, in `section` ("theme" or "settings").
    pub fn about(&self, section: &str) -> &'static str {
        if section.eq_ignore_ascii_case("settings") {
            settings_key(self.key)
        } else {
            theme_key(self.key)
        }
    }
}

fn tip_key(key: &str) -> &'static str {
    match key {
        "tip.enabled" => "Whether tooltips are shown at all",
        "tip.default" => "Background and text color of a normal tooltip",
        "tip.primary" => "Background and text color of a tooltip of the kind primary",
        "tip.info" => "Background and text color of a tooltip of the kind info",
        "tip.success" => "Background and text color of a tooltip of the kind success",
        "tip.warning" => "Background and text color of a tooltip of the kind warning",
        "tip.danger" => "Background and text color of a tooltip of the kind danger",
        "tip.border" => "Color of the line around a tooltip",
        "tip.width" => "The widest a tooltip gets, from 200 to 2000",
        "tip.opacity" => "How solid tooltips are: 0 is invisible, 100 solid",
        "tip.radius" => "How round a tooltip's corners are, from 0 to 3",
        "tip.time" => "How many seconds go by for a tooltip",
        "tip.padding" => "Space between a tooltip's edge and its text",
        _ => "",
    }
}

fn settings_key(key: &str) -> &'static str {
    match key {
        "priority" => "A number; Shell's own example has 1",
        "showdelay" => "How long pointing at a submenu takes to open it, up to 4000 ms",
        "exclude.where" => "Where this is true, Shell leaves the menu alone",
        "exclude.window" => "Windows where Shell leaves the menu alone, by name",
        "exclude.process" => "Programs where Shell leaves the menu alone, by process name",
        "modify.enabled" => "Whether modify and remove rules work at all",
        "modify.image" => "What rules may do with icons: 0, 1 or 2",
        "modify.title" => "Whether rules may change titles",
        "modify.visibility" => "Whether rules may hide or disable entries",
        "modify.parent" => "Whether rules may move entries to another submenu",
        "modify.position" => "Whether rules may change the place of entries",
        "modify.separator" => "Whether rules may add lines before and after entries",
        "modify.auto" => "A switch Shell has but does not explain",
        "modify.remove.duplicate" => "Leaves out Windows entries that are there twice",
        "modify.remove.disabled" => "Leaves out Windows entries that are disabled",
        "modify.remove.separator" => "Leaves out the lines between Windows' entries",
        "new.enabled" => "Off: none of the entries in this config are shown",
        "new.image" => "An image setting for the entries of this config",
        "screenshot.enabled" => "Whether screenshots of the menu can be made",
        "screenshot.directory" => "The folder screenshots are saved in",
        _ => tip_key(key),
    }
}

fn theme_key(key: &str) -> &'static str {
    match key {
        "name" => "The base look the other theme settings change",
        "dark" => "Dark or light, or as Windows is set",
        "view" => "How much room the entries get, from compact to wide",
        "background.color" => "Color of the menu's background",
        "background.opacity" => "How solid the background is: 0 is invisible, 100 solid",
        "background.effect" => "Lets what is behind the menu shine through: blur, acrylic, mica…",
        "background.tintcolor" => "Color laid over the background effect",
        "background.image" => "A picture behind the entries",
        "background.gradient.enabled" => "Whether the background has a gradient",
        "background.gradient.linear" => "A straight gradient: where it starts and ends",
        "background.gradient.radial" => "A round gradient: its center, size and focus",
        "background.gradient.stop" => "The colors of the gradient and where each one is",
        "item.opacity" => "How solid the entries are: 0 is invisible, 100 solid",
        "item.radius" => "How round the corners of the pointed-at entry are, from 0 to 3",
        "item.prefix" => "How the underlined letters of titles are shown: auto, 0, 1 or 2",
        "item.text.align" => "Where the titles stand within their row",
        "item.padding" => "Space inside each entry, around its text and icon",
        "item.margin" => "Space around each entry",
        "border.enabled" => "Whether there is a line around the menu",
        "border.size" => "How thick the line around the menu is, from 0 to 10",
        "border.color" => "Color of the line around the menu",
        "border.opacity" => "How solid the line around the menu is: 0 to 100",
        "border.radius" => "How round the corners of the menu are",
        "border.padding" => "Space between the menu's edge and the entries",
        "shadow.enabled" => "Whether the menu has a shadow",
        "shadow.size" => "How far the shadow spreads, from 0 to 30",
        "shadow.color" => "Color of the menu's shadow",
        "shadow.opacity" => "How solid the shadow is: 0 is invisible, 100 solid",
        "shadow.offset" => "How far the shadow is moved away from the menu, from 0 to 30",
        "font.size" => "Size of the text, 6 or more",
        "font.name" => "The font of the text, by its name in Windows",
        "font.weight" => "How bold the text is, from 1 (thin) to 9 (black)",
        "font.italic" => "Whether the text is slanted",
        "separator.size" => "How thick the lines between groups are, from 0 to 40",
        "separator.color" => "Color of the lines between groups",
        "separator.opacity" => "How solid the lines between groups are: 0 to 100",
        "separator.margin" => "Space around the lines between groups",
        "item.text" => "Color of the titles, in every state",
        "item.back" => "Color behind an entry, in every state",
        "item.border" => "Color of the line around an entry, in every state",
        "symbol" => "Color of the arrows, check marks and bullets, in every state",
        "chevron" => "Color of the arrow of a submenu, in every state",
        "checkmark" => "Color of the check mark, in every state",
        "bullet" => "Color of the bullet, in every state",
        "image.enabled" => "Whether entries have icons",
        "image.color" => "The three colors the icons are drawn in",
        "image.color1" => "First color of the icons, image.color1 in an SVG",
        "image.color2" => "Second color of the icons, image.color2 in an SVG",
        "image.color3" => "Third color of the icons, image.color3 in an SVG",
        "image.gap" => "Space between the icon and the title",
        "image.size" => "Width and height of the icons",
        "image.glyph" => "The font glyphs are taken from when none is named",
        "image.scale" => "How much the icons are enlarged",
        "image.align" => "At the left: 0 the check mark, 1 the icon, 2 both",
        "layout.rtl" => "Lays the menu out from right to left",
        "layout.popup.align" => "Moves submenus closer or further away, from -20 to 20",
        "layout.width" => "A width for the menu",
        _ => state_key(key),
    }
}

/// The states of a family (`item.text.select`); its label says which family.
fn state_key(key: &str) -> &'static str {
    if key.ends_with(".normal.disabled") {
        "Its color in a disabled entry"
    } else if key.ends_with(".select.disabled") {
        "Its color in a disabled entry that is pointed at"
    } else if key.ends_with(".normal") {
        "Its color in an entry that is not pointed at"
    } else if key.ends_with(".select") {
        "Its color in the entry that is pointed at"
    } else {
        tip_key(key)
    }
}

#[cfg(test)]
mod tests {
    use crate::form::fields_for;
    use crate::keys::key_fields;

    fn check(name: &str, label: &str, about: &str) {
        assert!(!about.is_empty(), "{name} has no explanation");
        assert!(about.chars().count() <= 90, "{name}: {about}");
        assert!(!about.ends_with('.'), "{name}: {about}");
        assert!(about.split(' ').count() >= 3, "{name}: {about}");
        assert_ne!(about.to_lowercase(), label.to_lowercase(), "{name}");
    }

    #[test]
    fn every_property_is_explained() {
        for kind in ["item", "menu", "separator", "modify", "remove"] {
            let fields = fields_for(kind);
            assert!(!fields.is_empty(), "{kind}");
            for f in fields {
                check(f.name, f.label, f.about());
            }
        }
    }

    #[test]
    fn every_key_is_explained() {
        for section in ["theme", "settings"] {
            for f in key_fields(section) {
                check(f.key, f.label, f.about(section));
            }
        }
    }
}
