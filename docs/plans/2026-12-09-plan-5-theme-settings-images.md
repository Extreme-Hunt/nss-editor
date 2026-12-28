# Plan 5: Theme, settings and image editors (implementation plan)

> This is a record of the work as it was done. What holds now is in the [status](../status.md).

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every `theme` and `settings` key, and every image, can be edited through a form.
- **Theme and settings forms** cover every key in reference §3–4, each with the right widget:
  - colour pickers with opacity;
  - sliders with the documented ranges;
  - dropdowns;
  - padding/margin editors.
- **Effective value and its source:** where a key is set in several places (a theme file plus
  `imports/theme.nss`), the form shows the effective value and the file/line that sets it. Editing
  changes that line.
- **Gradient-stop editor**, with the gradient painted in the preview.
- **An image picker** with tabs:
  - built-in icons and `@` declarations;
  - glyph fonts (Segoe Fluent, MDL2, any installed font);
  - image files with an index;
  - inline SVG with a live render;
  - a colour swatch.
- **Variable and image-declaration lists**, with every declared image rendered.

**Architecture:**
- **`nss-model` (pure):**
  - A key catalog (`keys.rs`): the theme and settings keys with label, group and widget, plus one
    `canonical_key` that every crate uses to compare key spellings.
  - Key sites and key edits (`section_edit.rs`):
    - find where a key is written;
    - set it, preferring an existing block, then the dotted form;
    - remove it.
  - Value states for keys, reusing Plan 4's `FieldState`/`Literal` with new literal kinds:
    colour, sides, colour list, gradient stops, `default`.
  - Image-value builders (`image_raw.rs`) that turn a picker choice into source text.
- **`nss-preview` (pure):**
  - `key_values`: for each key, every source in evaluation order, which one wins, and its
    evaluated value.
  - Gradient resolution and an egui-free description of the gradient.
- **`nss-editor`:**
  - The theme and settings forms (`ui/inspector/keys.rs`).
  - The gradient editor.
  - The image picker window (`ui/image_picker.rs`).
  - The variable and image lists.
  - Gradient painting in the preview.
- **Plan 4 backlog first:** Task 1 merges the lookups that Plan 4 wrote several times, before
  this plan adds more callers.

**Tech Stack:** as Plans 1–4. Rust 2024, toolchain 1.100 `x86_64-pc-windows-gnu`, rowan 0.16,
eframe, egui and egui_kittest 0.38, `rust-lld`, ttf-parser 0.25, resvg 0.45. No new crates.

**Spec:** `docs/superpowers/specs/2026-12-07-nss-editor-design.md`.
- §6.1: theme/settings forms, image picker, variable and image lists.
- §5.1: lossless editing.
- §7.4: rendering.
- §11: Shell's glyph font.
- Language reference `docs/reference/nss-language.md`:
  - §3: settings keys;
  - §4: theme keys and the padding shorthand;
  - §7: `icon.*`;
  - §8: image forms.

## Global Constraints

- **Plan 4's constraints all still hold.** In summary:
  - **Text is the single source of truth.**
    - Every change is a minimal set of `TextEdit`s applied through `App::edit_file`, with one
      undo step per action.
    - Comments, indentation (tabs stay tabs), quotes, CRLF and the BOM survive.
  - **Nothing is coerced.**
    - A value no widget can show exactly opens as ƒx.
    - Opening a form, selecting or scrolling never edits.
    - A field is rewritten only when the user changes it.
  - **Edits are planned on the live document** (`Document::parsed()`).
  - **Destructive actions never act on an unverified offset.** Use `row_is_current` or a
    re-find in the live root.
  - **`nss-model` and `nss-preview` stay GUI-free.** No egui, eframe or windows-sys.
  - **Nothing on the UI thread panics on user data.**
  - **Plan 3's evaluation caps and "nothing is executed" still apply.**
- **Key spellings stay as written.**
  - `normal-disabled` stays `normal-disabled`, `tip=` stays `tip=`, and `symbol.chevron` stays.
  - A new key uses the canonical spelling from the catalog (`normal.disabled`).
- **One key, one meaning:**
  - Two spellings of the same key are the same key everywhere: in the form, in the source list
    and in the preview's resolver.
  - That comparison goes through `nss_model::keys::canonical_key`; no crate keeps its own
    normalisation.
- **Edits target the winning source.** Editing a key that is set in several places changes the
  source that wins (the last in evaluation order). It never adds a second assignment, and it never
  edits an overridden one.
- **New keys go to the target file.**
  - It defaults to the file holding the last `theme` (or `settings`) write in evaluation order;
    for the user's config that is `imports/theme.nss`.
  - The form shows the target file and lets the user change it for the session (ruling D1).
- **Images never block the UI.**
  - A list or picker rasterises at most 16 new images per frame and caches the rest.
  - A malformed SVG, an unreadable file or a font without glyphs shows a placeholder, never a
    panic.
- **Toolchain:** never set `RUSTFLAGS`, and run cargo from the worktree root.
- **Manual runs** only launch the app and take screenshots (ruling R11).

## Review Focus

1. **Looking must never edit (RF1).** Test `inspecting_theme_never_edits` (Task 7).
   - Open the theme form and the settings form on the user fixture.
   - Expand every group, and select every theme/settings outline node.
   - Open the image picker on an image field and close it without choosing.
   - Every file must stay byte-identical, not dirty, and with empty undo stacks.
2. **Keys set twice, or spelled differently (RF2).** Test `edits_the_winning_source` (Task 7).
   - In the user fixture, `background.opacity` is set in the macchiato theme and again in
     `imports/theme.nss`, as `sys.is11 ? default : 65`.
   - The form shows that value as ƒx, sourced from `imports/theme.nss`, and lists the theme file's
     `65` as overridden.
   - `item.text.normal-disabled` (theme file) and the canonical `normal.disabled` are one row.
     Editing it rewrites the existing line and keeps the `-` spelling.
3. **Adding next to commented-out keys (RF3).** Test `add_key_keeps_comments` (Task 3).
   - The `font{ … // size = 14 … }` block: setting `font.size` inserts one new line inside the
     block, indented with the block's tabs.
   - The comment line stays byte-identical. The test also runs on a CRLF + BOM copy.
4. **Expressions and `default` (RF4).** Test `default_and_expr_states` (Task 4).
   - `color = default` reads as the Default state.
   - `opacity = sys.is11 ? default : 65` reads as ƒx.
   - `effect = [3, #000, 50]` reads as ƒx for the Choice widget.
   - Choosing "default" writes the bare word `default`.
5. **120 image declarations (RF5).** Test `image_list_is_bounded` (Task 10).
   - Open the images list on the user fixture: no frame rasterises more than 16 new images, and
     after enough frames every image is cached.
   - A declaration holding `'<svg' broken` shows a placeholder.

---

### Task 1: Plan 4 backlog: one lookup per question

**Files:**
- Create: `crates/nss-model/src/locate.rs`.
- Modify, removing their private copies:
  - `crates/nss-model/src/{lib.rs, templates.rs, outline.rs}`;
  - `crates/nss-preview/src/{drop.rs, pipeline.rs, tree.rs}`;
  - `crates/nss-editor/src/{app.rs, drop.rs, ui/outline.rs}`.
- Split: move the field-value and icon caches out of `crates/nss-editor/src/preview_state.rs` into
  `crates/nss-editor/src/preview_cache.rs`.
- Test: `crates/nss-model/tests/locate.rs`.

**Interfaces:**
- **Produces** (`nss_model::locate`):
  - `pub fn entry_at(root: &Root, offset: TextSize) -> Option<Entry>`: the innermost entry whose
    range contains the offset.
  - `pub fn entry_starting_at(root: &Root, start: TextSize) -> Option<Entry>`.
  - `pub fn container_of(root: &Root, entry_start: TextSize) -> Option<(Container, usize)>`: the
    container and the entry's index in it, counted the way `insert_entry` counts.
- `outline::entry_label` stays the only label function. nss-preview's second `entry_label` is
  deleted and its callers use the outline one.

- [ ] **Step 1: Write the tests.** Table tests on the user fixture:
  - `entry_at_innermost`: an offset inside `commit` in `develop.nss` gives that item, not the
    enclosing menu.
  - `container_of_matches_insert_entry`: for every entry in every fixture file,
    `insert_entry(&c, i, …)` with `(c, i) = container_of(start)` inserts immediately before that
    entry.
  - `starting_at_exact`: only an exact start matches.
- [ ] **Step 2:** Confirm RED, implement, and replace every private copy found by grepping for
  `fn placement_point`, `fn drop_target`, `fn entry_at`, `fn entry_starting_at` and
  `fn entry_label`.
- [ ] **Step 3:** `cargo test --workspace` passes, with no behaviour change. `preview_state.rs` is
  under 500 lines.
- [ ] **Step 4: Commit** with `refactor: one lookup per question; preview caches in their own module`.

### Task 2: The key catalog (`nss-model`)

**Files:**
- Create: `crates/nss-model/src/keys.rs`.
- Modify:
  - `crates/nss-model/src/{lib.rs, schema.rs}`: make `SETTINGS`/`THEME` reachable through
    `section_keys`, and add `image.color1`, `image.color2`, `image.color3` (Color).
  - `crates/nss-model/src/form.rs`: new `Widget` variants.
  - `crates/nss-preview/src/theme.rs`: its `normalize` is replaced by `canonical_key`.
- Test: `crates/nss-model/tests/keys.rs`.

**Interfaces:**
- **Produces:**
  - `pub fn section_keys(section: &str) -> &'static [KeySpec]` in `schema.rs`.
  - `pub fn canonical_key(path: &[String]) -> String` in `keys.rs`. It returns the lowercased
    dotted key, with these rewrites applied (the spellings the resolver already accepts):
    - `-disabled` becomes `.disabled`;
    - `symbol.chevron*` becomes `chevron*`, and the same for `checkmark` and `bullet`;
    - `image.display` becomes `image.align`;
    - `layout.popup` becomes `layout.popup.align`;
    - bare `tip` becomes `tip.enabled`, and bare `modify` becomes `modify.enabled`;
    - `exclude` becomes `exclude.where`.
  - `pub struct KeyField { pub key: &'static str /* canonical */, pub write_as: &'static str, pub label: &'static str, pub group: &'static str, pub widget: Widget, pub default_word: bool }`.
    - `write_as` is the spelling used when the key is new. For the chevron family it is
      `symbol.chevron.…`.
    - `default_word` is true where Shell accepts `default`: every colour, opacity, size and
      effect key in `theme`.
  - `pub fn key_fields(section: &str) -> &'static [KeyField]`.
- **New `form::Widget` variants:**
  - `Color`: a colour token, alpha allowed.
  - `Sides`: `n`, `[x,y]` or `[l,r,t,b]`.
  - `ColorList(u8)`: an array of exactly n colours, used for `tip.*` `[back, text]` and
    `image.color`.
  - `Gradient`: used for `background.gradient.stop`.
- **Widgets for the keys the schema calls `Any`:**
  - `view`: `Choice(["auto","compact","small","medium","large","wide"])`, written namespaced as
    `view.small`.
  - `dark`: `Choice(["true","false","default","auto"])`.
  - `background.effect`: `ChoiceOrInt(["none","transparent","blur","acrylic","mica","tabbed"])`.
    It is written as its number 0–3, or as `effect.mica` / `effect.tabbed`.
  - `item.prefix`: `ChoiceOrInt(["auto","0","1","2"])`.
  - `image.align`: `ChoiceOrInt(["0","1","2"])`, labelled "checkmark / image / both".
  - `exclude.window`, `exclude.process`, `new.image`: `Text`.
- **Groups, in this order:**
  - Theme:
    - "General": `name`, `dark`, `view`.
    - "Background", "Item", "Border", "Shadow", "Font", "Separator", "Symbols", "Image",
      "Layout", "Tooltip".
  - Settings: "General", "Exclude", "Tooltip", "Modify", "New items", "Screenshot".

- [ ] **Step 1: Write the tests.**
  - `catalog_covers_schema`: every `KeySpec` of both sections has exactly one `KeyField` with the
    same canonical key, and the reverse.
  - `canonical_spellings`:
    - `["item","text","normal-disabled"]` gives `item.text.normal.disabled`;
    - `["symbol","chevron","select"]` gives `chevron.select`;
    - `["tip"]` gives `tip.enabled`.
  - `resolver_uses_canonical`: the nss-preview theme tests still pass after `normalize` is removed.
- [ ] **Step 2:** Confirm RED, implement, GREEN.
- [ ] **Step 3: Commit** with `feat(model): key catalog with groups, widgets and one canonical key`.

### Task 3: Key sites and key edits (`nss-model`)

**Files:**
- Create: `crates/nss-model/src/section_edit.rs`.
- Modify: `crates/nss-model/src/edit_entries.rs` (`Container::Section`).
- Test: `crates/nss-model/tests/section_edit.rs`.

**Interfaces:**
- **Produces:**
  - `pub struct KeySite { pub canonical: String, pub written: String /* the KEY_PATH text as written, prefixes joined */, pub assign: Assign, pub value: Option<SyntaxNode> }`.
  - `pub fn key_sites(root: &Root, section: &str) -> Vec<KeySite>`: in source order, across every
    block and dotted form. A bare `theme = "modern"` is included as `name`; `flatten` is extended
    so the preview sees it too.
  - `pub fn set_key(root: &Root, section: &str, field: &KeyField, raw: &str) -> Vec<TextEdit>`. It
    adds the key with the placement rule below. It is only called when the key is not yet in this
    file.
  - `pub fn set_key_value(site: &KeySite, raw: &str) -> Vec<TextEdit>`: replaces the value node's
    range only.
  - `pub fn remove_key(site: &KeySite) -> Vec<TextEdit>`: `delete_entry` on the Assign.
  - `Container::Section(Section)`, so that `insert_entry` can insert into a block.
- **Placement rule for a new key** `a.b.c`:
  1. Find the deepest existing block on the key's path in this file: `section{ a{ b{ } } }`, or a
     dotted block such as `section.a{ }`. The last such block wins.
  2. Insert the remaining path as one assignment, as the last entry of that block.
     - The spelling is `write_as` minus the part already given by the block.
     - Indentation and newline follow the block's existing children. With no children, use the
       block's indent plus `indent_unit`.
  3. With no block of the section in the file, append `section{ <rest> = <raw> }` to the end of
     the file, in the multi-line form and the file's newline style.
  4. **Spacing:** `key = value` vs `key=value` copies the most common style of the block's sibling
     assignments. With none, it copies the file's; with none there either, it uses `key = value`.
  5. **Comments:** a commented-out line in the target block (`// size = 14`) is never edited or
     matched. The new line goes after the last real child, or after the last comment line when the
     block holds only comments.

- [ ] **Step 1: Write the tests.**
  - `sites_cover_all_forms`: for `theme{ a{ b=1 } } theme.a.c=2 theme{ a.d=3 }`, the sites are
    `a.b`, `a.c` and `a.d`, each with its written spelling.
  - `set_into_existing_block`: `font.size` into `theme{\n\tfont{\n\t\tname = "X"\n\t}\n}` gives
    `\t\tsize = 14` after `name`.
  - `add_key_keeps_comments` (RF3): the macchiato fixture `font{}` block; on a CRLF + BOM copy,
    only the inserted line differs.
  - `set_dotted_when_no_block`: `shadow.size` into `theme{ name = "modern" }` gives
    `shadow.size = …` inside `theme{}`.
  - `set_new_section`: `settings` keys into a file without `settings` append a block at the end.
  - `spacing_follows_siblings`: `showdelay=…` style in the fixture's `settings{}` gives `tip.width=300`.
  - `value_only_replaced`: `set_key_value` on `normal-disabled = #a5adcb` keeps the key text and
    every byte around the value.
  - `remove_takes_line`: `remove_key` deletes the whole line, including a trailing comment, and
    nothing else.
- [ ] **Step 2:** Confirm RED, implement, GREEN.
- [ ] **Step 3: Commit** with `feat(model): key sites; set, add and remove theme and settings keys in place`.

### Task 4: Value states for keys (`nss-model`)

**Files:**
- Modify: `crates/nss-model/src/form.rs`.
- Test: `crates/nss-model/tests/key_states.rs`.

**Interfaces:**
- **Consumes:**
  - `KeyField`, the new `Widget` variants (Task 2).
  - `KeySite` (Task 3).
- **Produces:**
  - New `Literal` variants:
    - `Color(String)`: the token as written, normalised to a lowercase `#rrggbb[aa]` only when
      written by the editor;
    - `Sides(Vec<f64>)`: 1, 2 or 4 numbers;
    - `Colors(Vec<String>)`;
    - `Stops(Vec<Stop>)`, with `pub struct Stop { pub offset: f64, pub color: String, pub opacity: Option<f64> }`;
    - `Default(String)`: `default` or `auto` as written.
  - `pub fn value_state(root: &Root, value: Option<&SyntaxNode>, widget: &Widget, default_word: bool) -> FieldState`
    is the key counterpart of `field_state`. It shares `recognise` with it, so both read values
    the same way. Rules:
    - **Colour:** only a `COLOR` token. `color.red`, `#fff.opacity(50)` and `rgb(…)` read as ƒx.
    - **Sides:** a number literal, or an array of exactly 2 or 4 number literals.
    - **ColorList(n):** an array of exactly n colour tokens.
    - **Gradient:** a single `[offset, color(, opacity)]`, or an array of those. Anything else
      reads as ƒx.
    - **Default:** the bare identifiers `default` or `auto`, only when `default_word` is set.
      For a Choice that lists the word itself (`dark`), it reads as that Choice instead.
  - `pub fn key_edits(root: &Root, section: &str, field: &KeyField, site: Option<&KeySite>, new: &FieldState) -> Vec<TextEdit>`.
    - It returns no edits when `new` equals the current state.
    - With a site it rewrites the value in place (`Unset` removes the key); without one it adds the
      key with `set_key`.
    - `Bare` and `Block` never apply to keys.
  - `render_literal` handles the new variants:
    - colours are written as `#rrggbb`, or `#rrggbbaa` when alpha < 255;
    - an existing token's letter case is kept when only its digits change;
    - Sides keeps the arity the user chose;
    - Stops is written as one array when there is one stop, and as nested arrays otherwise.

- [ ] **Step 1: Write the tests.**
  - `default_and_expr_states` (RF4).
  - `color_states`:
    - `#24273A` reads as `Color("#24273A")`;
    - rendering it with only the red channel changed keeps the uppercase hex;
    - `color.red` reads as ƒx.
  - `sides_arity`: `4`, `[4,2]` and `[1,2,3,4]` are read and round-tripped; `[1,2,3]` reads as ƒx.
  - `stops_forms`: `[0, #fff]` and `[[0,#fff],[1,#000,50]]` round-trip byte-identically.
  - `catalog_roundtrip`: for every key site in every fixture file, `value_state` followed by
    `render_literal` (when the state is a literal) reproduces the value text exactly, and
    `key_edits` with the unchanged state is empty.
- [ ] **Step 2:** Confirm RED, implement, GREEN.
- [ ] **Step 3: Commit** with `feat(model): colour, sides, stops and default states for theme keys`.

### Task 5: Effective values and their sources (`nss-preview`)

**Files:**
- Create: `crates/nss-preview/src/key_values.rs`.
- Test: `crates/nss-preview/tests/key_values.rs`.

**Interfaces:**
- **Consumes:** `key_sites` and `canonical_key` (Tasks 2–3), `flatten_project`, and
  `FieldValue` (Plan 4).
- **Produces:**
  - `pub struct KeySource { pub file: PathBuf, pub site_start: TextSize, pub range: TextRange }`.
  - `pub struct KeyValue { pub canonical: String, pub sources: Vec<KeySource> /* evaluation order */, pub value: FieldValue }`.
    The last source wins.
  - `pub fn key_values(project: &Project, tree: &MenuTree, env: &PreviewEnv, section: &str) -> BTreeMap<String, KeyValue>`.
    - The order is `flatten_project`'s order: imports followed from `shell.nss`, partial imports
      prefixed.
    - `value` is the winning source's value, evaluated in the global scope with the same budget as
      `field_value`.
  - `pub fn target_file(project: &Project, section: &str) -> PathBuf`: the file holding the last
    write of the section in evaluation order, else `shell.nss`.

- [ ] **Step 1: Write the tests** on the user fixture.
  - `background_opacity_sources`:
    - two sources: the macchiato theme file, then `imports/theme.nss`;
    - the value is a number when `sys.is11` is false in the scenario, and `Text("default")` when
      it is true.
  - `spellings_merge`: `item.text.normal-disabled` and `item.text.normal.disabled` written in two
    files become one entry with two sources.
  - `commented_import_ignored`: the commented-out mocha and latte themes contribute no sources.
  - `target_is_theme_nss`: `target_file(project, "theme")` is `imports/theme.nss`.
- [ ] **Step 2:** Confirm RED, implement, GREEN.
- [ ] **Step 3: Commit** with `feat(preview): effective theme and settings values with their sources`.

### Task 6: Gradients in the preview (`nss-preview` + editor painter)

**Files:**
- Modify:
  - `crates/nss-preview/src/theme.rs`;
  - `crates/nss-editor/src/ui/preview.rs`: the painter.
- Test: `crates/nss-preview/tests/theme.rs`, `crates/nss-editor/tests/ui_preview.rs`.

**Interfaces:**
- **Produces:**
  - `ResolvedTheme.gradient: Option<Gradient>`.
  - `pub struct Gradient { pub shape: GradientShape, pub stops: Vec<(f32 /* 0..=1 */, Rgba)> }`.
  - `pub enum GradientShape { Linear { x1: f32, x2: f32, y1: f32, y2: f32 }, Radial { cx: f32, cy: f32, r: f32 } }`.
- **Resolution:**
  - The gradient is resolved only when `background.gradient.enabled` is truthy.
  - `linear=[x1,x2,y1,y2]` and `radial=[cx,cy,r,fx,fy]` are read as fractions of the panel. Values
    above 1 are divided by 100, so `[0,100,0,0]` works. The focus point `fx,fy` is ignored and
    noted in `sources` as unsupported.
  - A stop's opacity (0–100) multiplies its colour's alpha.
  - Stops are sorted by offset. With fewer than two stops there is no gradient.
- **Painting:**
  - The painter fills the panel background with an `egui::Mesh`.
  - Linear: one quad strip per stop interval, along the axis.
  - Radial: a triangle fan with 32 segments per ring, one ring per stop.
  - It is clipped to the rounded panel by painting inside the panel's clip rect. Exact corner
    clipping is not required.

- [ ] **Step 1: Write the tests.**
  - `gradient_resolves`: a linear and a radial example, a stop with opacity, `enabled=false`, and
    one stop only.
  - `gradient_paints`: the preview panel's mesh contains at least one vertex with each stop colour.
    Use kittest's shapes output.
- [ ] **Step 2:** Confirm RED, implement, GREEN.
- [ ] **Step 3: Commit** with `feat(preview): background gradients`.

### Task 7: The theme and settings forms

**Files:**
- Create: `crates/nss-editor/src/ui/inspector/keys.rs`.
- Modify:
  - `crates/nss-editor/src/ui/inspector/{mod.rs, widgets.rs}`: the new widgets;
  - `crates/nss-editor/src/{app.rs, preview_cache.rs}`;
  - `crates/nss-editor/src/ui/{outline.rs, menu_bar.rs}`.
- Test: `crates/nss-editor/tests/ui_theme.rs`.

**Interfaces:**
- **Consumes:**
  - `key_fields`, `value_state`, `key_edits`, `key_sites` (Tasks 2–4);
  - `key_values`, `target_file` (Task 5);
  - `App::edit_file`, `row_is_current`, `select`.
- **Opening a form:**
  - Selecting the outline's "theme" or "settings" group node, or any theme/settings Section or
    Assign, shows that section's form instead of the read-only grid.
  - When an Assign is selected, its group is expanded and its row is scrolled into view and
    highlighted.
  - The View menu gets "Theme" and "Settings" entries, which select the group node.
- **Form layout:**
  - **Header:** the section name, and "New keys go to: [file ▾]", defaulting to `target_file`
    (ruling D1). The choice is kept per project for the session.
  - **Groups:** one collapsing header per catalog group. A group is open by default when any of its
    keys is set.
  - **Each row** is labelled with its canonical key, for kittest, and shows:
    - the label;
    - a mode selector: `unset` / `default` (only when `default_word` is set) / `value` / `ƒx`;
    - the widget;
    - the evaluated value;
    - a source line: "imports/theme.nss:7" as a link that selects the Assign. When there is more
      than one source, it adds "overrides themes/…:5", with each overridden source as a link.
  - **Widgets:**
    - **Color:** a colour button opening egui's picker with alpha.
    - **Number:** a slider over the catalog range, falling back to a `DragValue` when unbounded.
    - **Sides:** 1, 2 or 4 `DragValue`s with an arity selector `n | x,y | l,r,t,b`.
    - **ColorList:** n colour buttons.
    - **Gradient:** Task 8.
    - Text, Bool and Choice reuse Plan 4's widgets.
- **Committing edits:**
  - Text drafts and slider drags commit as `Typing`: one undo step per drag. Discrete widgets
    commit as `Other`.
  - The edit is planned in the live root of the winning source's file, re-finding the site by
    canonical key. If it can't be re-found there, the edit is refused with `FILE_CHANGED`.
  - A key without a source is added to the target file.
- **Settings form:** the same form for `settings`. The preview's `show_delay` reads the effective
  `showdelay` from `key_values`.

- [ ] **Step 1: Write the tests** (kittest, on the user fixture):
  - `inspecting_theme_never_edits` (RF1).
  - `edits_the_winning_source` (RF2).
  - `color_edit_changes_one_token`: set `background.color` in the macchiato theme file through the
    picker state. Only that token changes, and the preview background changes after the refresh.
  - `add_key_goes_to_target`: setting `shadow.size` (unset everywhere) appends it inside the
    `theme{}` of `imports/theme.nss`. Undo removes it in one step.
  - `slider_drag_is_one_undo`: dragging `font.size` across 5 values gives one undo step.
  - `source_link_selects`: clicking the overridden source link selects that Assign in the theme
    file.
  - `settings_showdelay_drives_preview`: setting `showdelay` to 0 makes a submenu open on the first
    hover frame.
- [ ] **Step 2:** Confirm RED, implement, GREEN. Do a manual run (launch and screenshot only).
- [ ] **Step 3: Commit** with `feat(editor): theme and settings forms with sources and overrides`.

### Task 8: The gradient editor

**Files:**
- Create: `crates/nss-editor/src/ui/inspector/gradient.rs`.
- Test: `crates/nss-editor/tests/ui_theme.rs`.

**Interfaces:**
- **Consumes:** `Literal::Stops` (Task 4), the key-form row plumbing (Task 7), and `Gradient`
  (Task 6) for the preview bar.
- **What it shows:**
  - A horizontal bar painted with the stops.
  - A handle per stop: dragging moves its offset, and clicking selects it.
  - For the selected stop: a colour button, an opacity slider (0–100, or unset), and Remove.
  - "Add stop" inserts a stop at 0.5, coloured by interpolating its neighbours.
  - The `linear`/`radial` keys and `enabled` are ordinary rows in the same group.
- **Committing:** a handle drag commits as `Typing`; adding and removing commit as `Other`.

- [ ] **Step 1: Write the tests.**
  - `gradient_add_stop`: starting from a two-stop gradient in a tempdir project, the text becomes a
    three-stop nested array, and undo restores it.
  - `gradient_expr_stays`: `stop = $stops` opens as ƒx with no bar.
- [ ] **Step 2:** Confirm RED, implement, GREEN.
- [ ] **Step 3: Commit** with `feat(editor): gradient-stop editor`.

### Task 9: The image picker

**Files:**
- Create:
  - `crates/nss-model/src/image_raw.rs`;
  - `crates/nss-editor/src/ui/image_picker.rs`.
- Modify:
  - `crates/nss-eval/src/{ids.rs, builtins.rs}`;
  - `crates/nss-editor/src/{fonts.rs, ui/inspector/widgets.rs}`.
- Test: `crates/nss-model/tests/image_raw.rs`, `crates/nss-editor/tests/ui_image_picker.rs`.

**Interfaces:**
- **Produces:**
  - `nss_eval::ids::all_ids() -> impl Iterator<Item = &'static IdInfo>`.
  - `nss_eval::css_color_names() -> &'static [(&'static str, Rgba)]`.
  - `fonts::FontIndex::families(&self) -> Vec<String>`.
  - `fonts::glyph_codes(path: &Path, face: u32) -> Vec<char>`: the font's codepoints in
    U+E000–U+F8FF, read with ttf-parser's cmap and cached per font.
  - `pub enum ImageChoice` in `nss_model::image_raw`:
    ```rust
    Builtin(String), Decl(String), Glyph { ch: char, color: Option<String>, size: Option<f64>, font: Option<String> },
    File { path: String, index: i32 }, Svg(String), Swatch { color: String, size: Option<f64> }
    ```
  - `pub fn image_raw(root: &Root, choice: &ImageChoice) -> String`:
    - Builtin gives `icon.x`.
    - Decl gives `icon.name`.
    - Glyph gives `\uXXXX` when color, size and font are all None. Otherwise it gives
      `[\uXXXX, color, size, "font"]`, with trailing Nones omitted and an inner None as `null`.
    - File gives `'path'` when the index is 0, else `'path,index'`, quoted in the file's preferred
      style.
    - Svg gives a string literal of the SVG, with the quote chosen so no escaping is needed. If
      none works, it uses the preferred quote with escapes.
    - Swatch gives `#rrggbb` when the size is None, else `image.rect(#rrggbb, size)`.
  - `pub fn image_choice(value_text: &str) -> Option<ImageChoice>`: the inverse, used to preselect
    the tab. It returns None for anything that isn't exactly one of the forms above.
- **The picker window:**
  - It opens from the "…" button of every Image widget:
    - item and menu `image` and `image.sel`;
    - image declaration values;
    - `background.image`.
  - It is modal over the inspector and preselects the tab of the current value.
  - **Tabs:**
    - **Icons:** `all_ids()` with a glyph, plus the project's `@` declarations rendered through
      `IconCache`, with a filter box.
    - **Glyphs:** a font combo listing the theme's `image.glyph` font, then Segoe Fluent Icons,
      Segoe MDL2 Assets, and every other installed family. It shows a grid of `glyph_codes`, a
      colour button and a size `DragValue`, and a "write font name" checkbox, off when the font is
      the default glyph font. (Ruling D2: Shell's own embedded glyph font is not extracted; its
      `icon.*` names are on the Icons tab.)
    - **File:** a path field, "Browse…" (rfd, filtering `exe dll ico png bmp svg`), an index
      `DragValue`, and a live preview at 32 px.
    - **SVG:** a multi-line monospace editor and a live render using the theme's
      `image.color1/2/3`. Errors show as "can't render: reason".
    - **Swatch:** a colour button and an optional size.
  - **OK** writes `image_raw(...)` through the field as one edit (Plan 4 `field_edits` with
    `FieldState::Expr(raw)`, or `key_edits`). **Cancel** writes nothing.
- **Bounded rendering:** grids use `IconCache` and rasterise at most 16 new images per frame.

- [ ] **Step 1: Write the tests.**
  - `image_raw_forms`: each variant, including a Glyph with color only, giving `[\uE115, #fff]`.
  - `image_choice_roundtrip`: `image_raw` then `image_choice` gives the same choice, for every
    variant.
  - `picker_cancel_never_edits`: open, switch every tab, cancel. The file is unchanged and the undo
    stack is empty.
  - `picker_writes_glyph`: pick U+E115 in Segoe Fluent on the commit item. The text becomes
    `image=\uE115`, in one undo step.
  - `picker_file_index`: a File choice of `C:\Windows\explorer.exe` with index 2 gives
    `image='C:\Windows\explorer.exe,2'`.
- [ ] **Step 2:** Confirm RED, implement, GREEN. Do a manual run (launch and screenshot only).
- [ ] **Step 3: Commit** with `feat(editor): image picker with icons, glyphs, files, SVG and swatches`.

### Task 10: Variable and image lists, and the docs

**Files:**
- Create: `crates/nss-editor/src/ui/inspector/lists.rs`.
- Modify: `crates/nss-editor/src/ui/inspector/mod.rs`, `docs/todo.md`.
- Test: `crates/nss-editor/tests/ui_lists.rs`.

**Interfaces:**
- **Variables list:** selecting the outline's "variables" group shows a table across reachable
  files.
  - Columns: name, value (ƒx text, editable as `Typing` through `set_decl_value`), evaluated value,
    and file:line as a link.
  - It has a filter box.
- **Images list:** selecting the "images" group shows a grid of every `@` declaration.
  - Each cell shows the rendered image at 32 px and its names.
  - Clicking a cell selects the declaration, and its form has the "…" picker from Task 9.
  - It has a filter box.
- **Add:** both lists have an "Add" button that uses Plan 4's `add_entry` with
  `NewEntry::Variable` / `NewEntry::Image` in the target file.
- **Docs:** `docs/todo.md`:
  - mark Plan 5 [x];
  - extend the "Editing" note with theme, settings, gradients, the image picker and the lists.

- [ ] **Step 1: Write the tests.**
  - `image_list_is_bounded` (RF5).
  - `variable_edit_in_list`: editing `$color3` in the list changes only its value text.
  - `list_link_selects`: clicking an image cell selects that `ImageDecl`.
- [ ] **Step 2:** Confirm RED, implement, GREEN. Then run the full workspace tests, clippy with
  `-D warnings`, and `fmt --check`.
- [ ] **Step 3: Commit** with `feat(editor): variable and image lists; docs for Plan 5`.

---

## Decisions made in this plan (for the user to confirm)

- **D1: where new keys go.** New theme or settings keys go to the file with the last write of that
  section in evaluation order. For this config that is `imports/theme.nss`, which already overrides
  the catppuccin file, so the new key takes effect. A combo on the form changes it for the session.
- **D2: Shell's glyph font.** It is not extracted from `shell.dll`. The Icons tab covers its
  `icon.*` names, drawn with their Segoe Fluent equivalents from Plan 3's id table, and the Glyphs
  tab browses any installed font.
- **D3: a fourth field mode, `default`,** is offered on theme keys where Shell accepts `default`.
  It writes the bare word.
- **D4: the gradient focus point** (`fx`, `fy`) is ignored in the preview, and corners are clipped
  only roughly.
- **D5: colours written by the editor.** They are lowercase `#rrggbb`, with `aa` added only below
  full alpha. An existing token keeps its letter case.
- **Not in this plan** (left on the backlog): Plan 4 backlog items 3–7. These are the Shell
  semantics to check, `$vars` from spliced menu bodies, per-frame costs, test gaps and small
  items. Task 1 covers item 2.
