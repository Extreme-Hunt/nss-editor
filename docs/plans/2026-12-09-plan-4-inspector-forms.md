# Plan 4: Inspector forms, add/delete/move, import toggles (implementation plan)

> This is a record of the work as it was done. What holds now is in the [status](../status.md).

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Click-to-edit becomes the main way of working.
- Selecting an item, menu, separator, rule, variable or import shows a form.
- Every field can be unset, a literal value in a fitting widget, or a raw expression, with its
  evaluated value for the current scenario next to it.
- Entries can be added, deleted and dragged, in both the outline and the preview.
- Imports can be switched on and off.
- Every action is a minimal text edit with undo.

**Architecture:**
- **`nss-model` (pure):**
  - A form catalog: which fields each entry kind shows, in which section, with which widget.
  - Reading a property into a `FieldState` (unset / flag / literal / expression / block), and
    writing a `FieldState` back as minimal `TextEdit`s through Plan 1's `set_property` and
    `remove_property`.
  - Import line toggles (comment/uncomment).
  - New-entry templates and insertion points.
  - `map_range` for keeping the selection on its entry across edits.
- **`nss-preview` (pure):**
  - `field_value`: one field evaluated in the entry's own context.
  - `plan_drop`: turns a drag-and-drop into a source move, a `menu=`/`pos=` edit, or a new or
    edited `modify` rule, with a sentence explaining which.
- **`nss-editor`:**
  - An edit path that always plans against the **live** document text, never the 150 ms-old
    refresh.
  - The inspector forms.
  - Add/delete commands.
  - Drag and drop in the outline and the preview.
  - An imports list with checkboxes.
- **Plan 3 backlog first:** Tasks 1–2 clear the Plan 3 review backlog items that affect this work:
  test determinism, `find` phrases and preview UX.

**Tech Stack:** as Plans 1–3. Rust 2024, toolchain 1.100 `x86_64-pc-windows-gnu`, rowan 0.16, eframe,
egui and egui_kittest 0.38, linking with `rust-lld`. No new crates expected. If one is needed, pick the
newest that builds on GNU and record it in the task report.

**Spec:** `docs/superpowers/specs/2026-12-07-nss-editor-design.md`.
- Sections: §5.1 (lossless editing), §6 (UI: drag rule, add-entry toolbar), §6.1 (inspector forms),
  §10 (edit golden tests, UI smoke tests).
- Language reference: `docs/reference/nss-language.md` §1 (constants), §5 (properties per kind,
  aliases, modify subset).
- APIs this plan builds on: see "Existing APIs" at the end of this plan.

## Global Constraints

- **Text is the single source of truth.**
  - Every form change, add, delete, move and import toggle is a set of minimal `TextEdit`s from
    `nss-model`.
  - Each is applied through `Document` with undo.
  - Nothing else in the file changes: comments, indentation, quotes, newlines (CRLF stays CRLF)
    and the BOM all stay.
- **Nothing is ever coerced.**
  - A value the widget can't represent exactly opens in expression mode.
  - Opening, inspecting or switching selection never edits a file.
  - A field is rewritten only when the user changes it.
- **Aliases stay as written** (`separator=` stays `separator=`, `text=` stays `text=`). New
  properties use the canonical name.
- **Bare flags** (`admin`, `sep`, `image`, `cmd`, …) are a distinct state and stay bare.
- **Forms plan edits against the live document** (`Document::parsed()`), never against
  `Workspace::parsed`, which lags the text by up to 150 ms.
- **The preview and model logic stay GUI-free.** `nss-model` and `nss-preview` don't depend on
  egui, eframe or windows-sys.
- **Nothing on the UI thread may panic on user data.** Use `get` on user data and clamp ranges.
- **Plan 3 still holds:** nothing is ever executed, read-only system queries go through `System`,
  and the preview caps apply. Plan 3's rulings R1–R16 remain binding.
- **Toolchain:** never set `RUSTFLAGS`, and run cargo from the worktree root.
- **Manual runs** only launch the app and take screenshots. They never drive the user's mouse or
  keyboard (ruling R11). The kittest tests cover interaction.

## Review Focus

These are failure modes the spec implies but feature tests don't exercise. Each gets a test in the
named task.

1. **Looking must never edit.** `inspecting_never_edits` (Task 9), plus the catalog round-trip in
   Task 4.
   - Selecting every outline entry of the user fixture, one by one, with the inspector open must
     leave every document byte-identical and not dirty.
   - This includes entries whose values the widgets can't represent: `mode=mode.multiple`,
     `vis=key.shift()`, interpolated titles, `args{…}`, `window='<svg…'`.
2. **An edit right after typing lands in the right place.** `form_edit_right_after_typing`
   (Task 8). Type text before an entry in the same file, then change that entry's title through
   the form in the same frame burst, before the 150 ms refresh. The title edit must land on the
   entry, not at stale offsets.
3. **Undo is exact.** `form_edit_undo_is_exact` (Task 8).
   - Ctrl+Z after a form edit, an add, a delete and a move (each separately) restores the file
     byte-for-byte.
   - A burst of keystrokes in one text field is one undo step.
4. **Refused drops change nothing.** `refused_drops_change_nothing` (Task 11). Each of these is
   refused with a reason in the tooltip, and no file changes:
   - a menu dropped into its own submenu;
   - an `@image` declaration dropped into a menu body;
   - a drop onto its own slot.
5. **CRLF and BOM survive every action.** `crlf_bom_actions_keep_encoding` (Task 12). In a CRLF
   file with a UTF-8 BOM, a form edit, an add, a delete, a move and an import toggle all keep CRLF
   line endings and the BOM when saved.

---

### Task 1: Plan 3 backlog: test determinism and correctness

**Files:**
- Modify:
  - `crates/nss-preview/src/{pipeline.rs, matchers.rs, tree.rs}`
  - `crates/nss-editor/src/{app.rs, preview_state.rs, ui/preview.rs}`
  - The tests that call `build_menu`.
- Test:
  - `crates/nss-preview/tests/{pipeline.rs, matchers.rs}`
  - `crates/nss-editor/tests/preview_state.rs`

**Interfaces:**
- Produces:
  - `pub fn build_menu_with_budget(project: &Project, env: &PreviewEnv, budget: Option<Duration>) -> MenuTree`.
    `build_menu` delegates with `Some(BUILD_BUDGET)`. `None` means no overall deadline; the
    per-expression caps still apply.
  - Every test that asserts exact outcomes uses `None`, as do the editor's test harness
    (`PreviewState` gets a `budget: Option<Duration>` that the harness sets to `None`) and the
    pipeline and icons test helpers. `one_build_has_an_overall_time_budget` keeps the real budget.

- [ ] **Step 1: Write failing tests:**
  - `harness_builds_have_no_wall_clock_budget`: a project whose build would exceed 250 ms (the
    existing slow-`where` synthetic) built through the harness gives no
    `"preview time budget"` reasons.
  - `quoted_phrase_find_matches`: `FindPattern::parse("\"task manager\"")` matches "Task Manager"
    and "Open task manager", and not "Task" or "manager tasks". A phrase is whole consecutive
    words.
  - `font_note_is_not_duplicated`: two failed rebuilds while fonts are pending give one
    "font list is still loading" note.
  - `menu_tree_eq_sees_global_decls`: two trees that differ only in a global `$var` are not equal.
  - `global_vars_see_loc`: a global `$x = loc.foo`, read by an image declaration, evaluates with
    the collected `loc` texts.
  - `hit_row_skips_separators_and_prefers_topmost` and `place_flips_and_clamps` (editor unit
    tests on `hit_row` and `place`).
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement. A phrase pattern is quoted words compared word by word against the
  title's word sequence (case-insensitive, with `&` mnemonics removed).
- [ ] **Step 4:** Run `cargo test --workspace` twice: both runs are GREEN.
- [ ] **Step 5: Commit** with `fix(preview,editor): deterministic test budget, find phrases, tree equality, notes`.

### Task 2: Plan 3 backlog: preview UX

**Files:**
- Modify:
  - `crates/nss-editor/src/{preview_state.rs, ui/preview.rs, ui/scenario_bar.rs, app.rs}`
  - `crates/nss-eval/src/store.rs`
- Test:
  - `crates/nss-editor/tests/{ui_preview.rs, preview_state.rs}`
  - `crates/nss-eval/tests/system.rs`

- [ ] **Step 1: Write failing tests:**
  - `rebuild_keeps_hover_opened_chain`: with an entry selected, the user hover-opens a different
    submenu. A refresh rebuild keeps that submenu open. Only a **selection change** re-opens the
    selection's chain.
  - `path_field_rebuilds_once_after_typing`: typing 5 characters into the scenario Path field
    causes one rebuild, after the same 150 ms debounce as text edits, or on focus loss.
  - `stale_file_rows_do_not_select`:
    - Applies to a row whose source file is in `stale_files()`.
    - Clicking the row does not change the selection.
    - The status bar shows "<file> has errors; the preview shows its last good version".
  - `bad_backup_is_never_overwritten`: two malformed saves keep `scenarios.toml.bad` and
    `scenarios.toml.bad.1`.
  - `scenario_names_are_case_insensitive`: saving as "file" replaces the built-in "File" in place,
    and loading treats names case-insensitively.
  - `font_family_retry_is_capped`: a family that never appears stops requesting repaints after
    20 tries and adds a note.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement. Keep the selection half of the `pinned_for` key across rebuilds and
  reset only the rebuild half.
- [ ] **Step 4:** All tests GREEN. Run the full workspace check.
- [ ] **Step 5: Commit** with `fix(editor): preview keeps hovered chain, debounced scenario fields, stale-row guard`.

### Task 3: The form catalog (`nss-model`)

**Files:**
- Create: `crates/nss-model/src/form.rs`. Export it from `lib.rs`.
- Test: `crates/nss-model/tests/form_catalog.rs`.

**Interfaces:**
- Consumes: `schema::{prop_spec, prop_specs, EntryKinds, TYPE_NAMES}` and
  `aliases::{canonical_prop, alias_names}`.
- Produces:
  - `pub enum Section { Basic, Placement, Conditions, Command, State }`, displayed in that order.
  - `pub enum Widget`:
    - `Text`: a string literal.
    - `Number { min: Option<f64>, max: Option<f64>, int: bool }`.
    - `Bool`.
    - `Choice(&'static [&'static str])`: one constant from the list.
    - `ChoiceOrInt(&'static [&'static str])`: a constant or an integer, for `pos`.
    - `TypeList`.
    - `Image`: a string or glyph literal, or a flag. The full picker is Plan 5.
    - `ExprOnly`: always an expression, for `where` and `id`.
  - `pub struct FieldSpec { pub name: &'static str /* canonical */, pub label: &'static str, pub section: Section, pub widget: Widget, pub bare: bool }`.
  - `pub fn fields_for(kind_name: &str) -> Vec<&'static FieldSpec>`. Filtered by the schema's `on`
    for that kind, so modify gets the modify subset. Ordered by section, then catalog order.
    Empty for non-property kinds.
  - `pub fn aliases_of(canonical: &str) -> Vec<&'static str>`, the reverse of the alias table.
- **The catalog**, with widgets fixed by reference §1 and §5:
  - **Basic:**
    - `title` Text
    - `image` Image (bare)
    - `image.sel` Image
    - `tip` Text
    - `keys` Text
  - **Placement:**
    - `pos` ChoiceOrInt[`auto top middle bottom`]
    - `sep` Choice[`none before after both top bottom`] (bare)
    - `menu` Text
    - `col` Number{min 0, int} (bare)
    - `expanded` Bool (bare)
  - **Conditions:**
    - `type` TypeList
    - `mode` Choice[`none single multi_unique multi_single multiple`]
    - `where` ExprOnly
    - `find` Text
    - `in` Text
    - `clsid` Text
  - **Command:**
    - `cmd` Text (bare)
    - `cmd-line`, `cmd-ps`, `cmd-pwsh`, `cmd-shell` and `cmd-explorer`, each Text
    - `args` Text (bare)
    - `dir` Text (bare)
    - `admin` Bool (bare)
    - `window` Choice[`hidden show visible normal minimized maximized`]
    - `wait` Bool (bare)
    - `invoke` Choice[`single multiple`]
    - `verb` Choice[`open openas runas edit explore properties print find null`]
  - **State:**
    - `vis` Choice[`normal enable disable hidden remove static label`]
    - `checked` Number{0..2, int} (bare)
    - `default` Bool
    - `id` ExprOnly
  - `commands` is not in the catalog. Command groups are shown read-only (Task 9).

- [ ] **Step 1: Write failing tests:**
  - `catalog_covers_schema`: for each of item, menu, separator, modify and remove, every schema
    property allowed on that kind except `commands` appears exactly once in `fields_for`, and
    nothing else does.
  - `modify_gets_modify_subset`: `fields_for("modify")` names exactly
    `type clsid in where find vis mode title tip menu pos sep image image.sel keys checked invoke`.
  - `bare_matches_schema`: `FieldSpec.bare` equals the schema's `bare` for every field.
  - `aliases_reverse`: `aliases_of("sep") == ["separator"]`. `aliases_of("menu")` contains
    `parent`, `sub` and `move`.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN.
- [ ] **Step 5: Commit** with `feat(model): form catalog of fields per entry kind`.

### Task 4: Reading and writing field states (`nss-model`)

**Files:**
- Modify: `crates/nss-model/src/form.rs`.
- Test: `crates/nss-model/tests/form_fields.rs`.

**Interfaces:**
- Consumes:
  - `Entry`, `Property`, `PropValue`, `literal_value` and `string_value`.
  - `edit::{set_property, remove_property, NewValue, string_literal_styled, preferred_quote, QuoteStyle}`.
- Produces:
  - `pub enum ChoiceStyle { Ident, Namespaced, Quoted(QuoteStyle) }`: `label`, `vis.label` and `'label'`.
  - `pub enum BoolStyle { Word, Digit }`: `true`/`false` or `1`/`0`.
  - `pub enum Literal`:
    - `Text(String)`
    - `Number(f64)`
    - `Bool(bool, BoolStyle)`
    - `Choice(String, ChoiceStyle)`
    - `TypeList(Vec<(String, bool /* excluded */)>)`
    - `Glyph(char)`
  - `pub enum FieldState`:
    - `Unset`
    - `Bare`
    - `Literal(Literal)`
    - `Expr(String)`: the value's source text, exactly as written.
    - `Block(String)`: `args{…}`, read-only.
  - `pub fn field_state(entry: &Entry, spec: &FieldSpec) -> FieldState`.
  - `pub fn field_edits(root: &Root, entry: &Entry, spec: &FieldSpec, new: &FieldState) -> Vec<TextEdit>`.
    It returns an **empty vec when `new` equals the current state**.
  - `pub fn render_literal(root: &Root, spec: &FieldSpec, lit: &Literal, current_quote: Option<QuoteStyle>) -> String`.
- **Recognition rules:**
  - No property gives `Unset`.
  - A bare property without `=` gives `Bare`. A broken `name=` gives `Expr("")`.
  - A block gives `Block`.
  - Otherwise, by widget:
    - **Text:** a single non-interpolated string literal (`string_value` is Some).
    - **Number:** `literal_value` gives a Number within the range; `int` requires an integer.
    - **Bool:** the names `true`/`yes`/`ok`/`false`/`no` (case-insensitive) give Word; the
      numbers `0`/`1` give Digit.
    - **Choice:**
      - a single name that is a member (case-insensitive) gives Ident;
      - `<prop>.<member>` gives Namespaced, where `<prop>` is the canonical name, or `sel` for
        `mode`;
      - a string literal of a member gives Quoted.
    - **ChoiceOrInt:** a Choice, or an integer Number.
    - **TypeList:** one string literal splitting on `|` into tokens. Each token is an optional
      `~` or `-` followed by a known `TYPE_NAMES` entry or `back.<x>`/`<x>.back`.
    - **Image:** a Glyph literal, or a Text string.
    - **ExprOnly:** always `Expr`.
  - Anything else gives `Expr(source text)`.
- **Writing rules:**
  - `Unset` → `remove_property`.
  - `Bare` → `set_property(.., NewValue::Bare)`, only when `spec.bare`.
  - `Literal` → `set_property(.., Raw(render_literal(..)))`.
  - `Expr(t)` → `Raw(t)`, unvalidated. A parse error then shows as a diagnostic.
  - `Block` is never written.
  - **Quoting:** text uses the field's current quote style, else `preferred_quote(root, name)`.
  - **Numbers** are written without a trailing `.0`.
  - **Choices** keep their current style. A new choice uses the style most used for that
    property in the file, defaulting to Ident.
  - **Type lists** are joined with `|`. An excluded token keeps its `~`/`-` character, defaulting
    to `~`. An empty list writes `Unset`.

- [ ] **Step 1: Write failing tests:**
  - `round_trip_every_fixture_property` (the Task 4 half of RF1):
    - Covers every property of every entry in every user and upstream fixture, for every
      `FieldSpec` that names it.
    - `field_edits(field_state)` is empty.
    - For each `Literal` state, writing it to a copy and reading it back gives the same state.
  - `recognises_three_choice_styles`: `mode="single"`, `vis=label` and `vis=vis.remove` give the
    Quoted, Ident and Namespaced styles, and changing the value keeps the style.
  - `unrepresentable_is_expr`: `pos=indexof('Open',1)`, `vis=key.shift()`, `title='@sel.name'`,
    `checked=io.attribute.hidden(atrr)` and `admin=has_admin` each give `Expr` with the exact
    source text.
  - `alias_kept_on_write`: setting `sep` to `after` on `separator=before` gives
    `separator=after`.
  - `type_list_edit`: `type='file|dir'` minus `dir` plus an excluded `drive` gives
    `type='file|~drive'`.
  - `bare_round_trip`: `admin` changed to `Literal(Bool(false))` and back to `Bare` gives `admin`.
  - `unset_removes_line`: unsetting a property alone on its line removes the line.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN.
- [ ] **Step 5: Commit** with `feat(model): read and write form field states without coercion`.

### Task 5: Import toggles, entry templates, insertion points (`nss-model`)

**Files:**
- Create: `crates/nss-model/src/{imports.rs, templates.rs}`.
- Test: `crates/nss-model/tests/{imports.rs, templates.rs}`.

**Interfaces:**
- Produces:
  - `pub struct ImportLine { pub range: TextRange, pub path: String, pub enabled: bool, pub partial: bool }`.
    For an enabled import, `range` is the import entry. For a disabled one, it is the `//`
    comment token.
  - `pub fn import_lines(root: &Root) -> Vec<ImportLine>`, in file order.
    - A disabled import is a `//` line comment alone on its line. Its text after `//` and
      spaces must parse (`Root::parse`) to exactly one `import` entry with no errors.
    - Comments inside strings are not seen; the CST already guarantees this.
  - `pub fn set_import_enabled(root: &Root, line: &ImportLine, enabled: bool) -> Vec<TextEdit>`:
    - Disable inserts `// ` before the `import` keyword.
    - Enable deletes the `//` and at most one following space.
    - The result is empty when the state is already right, or when the import shares its line
      with other code.
  - `pub enum NewEntry { Item, Menu, Separator, Modify, Remove, Variable, Image }`.
  - `pub fn entry_template(kind: NewEntry, root: &Root) -> String`:
    - `item(title='New item')`
    - `menu(title='New menu') {}`
    - `separator`
    - `modify(find='' vis=normal)`
    - `remove(find='')`
    - `$new_var = ''`
    - `@new_image = `
    - Quotes follow `preferred_quote(root, "title")`.
    - Names are unique within the file (`$new_var2`, `@new_image2`, and so on).
  - `pub fn insertion_point(root: &Root, at: Option<TextSize>, kind: NewEntry) -> (Container, usize)`:
    - If the entry at `at` is a menu and the kind is allowed in a menu, the slot is the end of
      its body.
    - Otherwise it is right after that entry in its own container, if the kind is allowed there.
    - Otherwise it is right after its top-level ancestor at the root.
    - With no `at`, it is the end of the root.
    - `Image` always goes at the root.

- [ ] **Step 1: Write failing tests:**
  - `user_theme_imports`: `import_lines` on the user `shell.nss` lists the three catppuccin
    imports, with only macchiato enabled, and the eight `imports/*` lines enabled.
  - `toggle_switches_theme`: disabling macchiato and enabling mocha changes exactly those two
    lines, and re-parsing shows the expected states.
  - `toggle_keeps_crlf_and_comment_text`: a CRLF copy keeps its CRLF, and a trailing
    `// comment` after an enabled import stays.
  - `commented_prose_is_not_an_import`: `// import the theme here` is not listed.
  - `templates_parse_alone`: every template parses to exactly one entry with no errors.
    `insert_entry` accepts it at its insertion point in every user fixture.
  - `insertion_rules`: covers into a menu, after an item inside a menu, an image from inside a
    menu (lands at the root, after the ancestor), and no selection.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN.
- [ ] **Step 5: Commit** with `feat(model): import toggles, entry templates and insertion points`.

### Task 6: Evaluating one field in its entry's context (`nss-preview`)

**Files:**
- Modify: `crates/nss-preview/src/{tree.rs, pipeline.rs, lib.rs}`.
- Test: `crates/nss-preview/tests/field_value.rs`.

**Interfaces:**
- Consumes:
  - `MenuTree`, which already holds `global_decls` with an env-keyed memo, `rules`, `hidden`
    and `evaluated`.
  - `PreviewEnv`.
  - `nss_eval::{Evaluator, ScenarioCtx, ThisItem}`.
- Produces:
  - `pub enum FieldValue { Yes, No, Text(String), CantEvaluate(String), SideEffect }`.
  - `pub fn field_value(tree: &MenuTree, env: &PreviewEnv, source: &SourceRef, name: &str, expr: &SyntaxNode) -> FieldValue`.
- **Lookup order:**
  1. If the node, the hidden entry or the rule log for `source` already recorded `name` in
     `evaluated`, map it: `✓` to `Yes`, `✗` to `No`, `can't evaluate: r` to `CantEvaluate(r)`,
     and anything else to `Text`.
  2. Otherwise evaluate `expr` once:
     - Use a `ScenarioCtx` for `env.scenario`.
     - Use `ThisItem` from the node with that source, if it is shown; otherwise no `this`.
     - Use the global variables from the tree's memo.
  3. Map the result: `Bool` to Yes/No, any other value to `Text(value.to_text())` (at most 200
     characters), undetermined to `CantEvaluate(reason)`, and a side effect to `SideEffect`.
- It never panics. It uses the normal per-expression caps.

- [ ] **Step 1: Write failing tests**, using the user fixture on "File":
  - `recorded_where_is_reused`: the `file-manage.nss` menu's `where` gives `Yes` without a new
    evaluation. A counting `System` shows no extra calls.
  - `cmd_is_evaluated`: a terminal item's `cmd` gives `Text` with the evaluated path.
  - `side_effect_field`: `cmd=command.copy(sel.path)` gives `SideEffect`.
  - `unknown_fn`: `nope.fn()` gives `CantEvaluate` containing "unknown".
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN.
- [ ] **Step 5: Commit** with `feat(preview): evaluate one field in its entry's context`.

### Task 7: Planning a drop (`nss-preview`)

**Files:**
- Create: `crates/nss-preview/src/drop.rs`.
- Test: `crates/nss-preview/tests/drop.rs`.

**Interfaces:**
- Consumes:
  - `nss_model::{Project, Root, Entry, entry_at, edit_entries::{allowed_in, Container}}`.
  - `MenuTree` and `NodePath`.
- Produces:
  - `pub enum Dragged { Entry(SourceRef), System { title: String, sys_id: Option<String>, modified_by: Vec<SourceRef> } }`.
  - `pub enum DropTarget`:
    - `Source { file: PathBuf, menu_start: Option<TextSize> /* None = root */, index: usize }`:
      from the outline.
    - `Preview { parent: NodePath /* empty = root */, index: usize }`: an index among the
      parent's visible children.
  - `pub enum Placement { Keep, Remove, Set(String) }`.
  - `pub enum DropPlan`:
    - `Move { from: SourceRef, file: PathBuf, menu_start: Option<TextSize>, index: usize, note: Option<String> }`.
    - `SetPlacement { entry: SourceRef, menu: Placement, pos: Placement }`.
    - `EditRule { rule: SourceRef, menu: Placement, pos: Placement }`.
    - `NewModify { file: PathBuf, find: String, menu: Placement, pos: Placement }`.
    - `Refused(String)`.
  - `pub fn plan_drop(project: &Project, tree: &MenuTree, dragged: &Dragged, target: &DropTarget) -> DropPlan`.
  - `pub fn describe(plan: &DropPlan) -> String`, the tooltip text.
- **The drop rule** (spec §6):
  - **Outline drop:** always a source move.
    - If the entry has `menu=` or `pos=`, the plan carries the note "its position comes from
      menu=/pos=, so the preview won't change".
    - It is refused when the target container doesn't allow the kind, when the target is the
      entry or inside it, or when the slot is the entry's own position.
  - **Preview drop of an entry:**
    - **Source move:** when the entry has no `menu=`/`pos=`, the slot's neighbour (the child at
      `index`, else the one at `index-1`) has a `source` and no `menu=`/`pos=`, and the neighbour
      sits in the same parent the drop targets, the plan is a `Move` next to that neighbour in
      the neighbour's container (cross-file allowed).
    - **Placement edit:** otherwise, `SetPlacement`:
      - `menu` is `Remove` at the root, else `Set(parent path)`.
      - The parent path is the cleaned parent titles joined with `/`, without `&`.
      - `pos` is `Set("top")` for index 0, `Set("bottom")` for the last slot, and
        `Set(index as integer)` otherwise.
  - **Preview drop of a system item:**
    - If its last `modified_by` rule sets `menu` or `pos`, the plan is `EditRule` on that rule.
    - Otherwise it is `NewModify` in the project file with the most `modify` rules, else
      `shell.nss`, with `find` = the item's cleaned title quoted as a phrase.
  - **Refused:**
    - A menu dropped into itself or its descendants.
    - A kind not allowed in the target container.
    - A system item dropped where its title is empty.

- [ ] **Step 1: Write failing tests**, using the user fixture and the "File" tree:
  - `outline_move_in_file`: a source move.
  - `outline_move_with_menu_prop_notes`: an entry with `menu=` gets the note.
  - `preview_reorder_user_items_moves_source`.
  - `preview_into_system_menu_sets_placement`: a user item dropped into "Show more options" sets
    `menu='Show more options'` and `pos`.
  - `system_item_new_modify_goes_to_modify_nss`: "Send to" dropped into "Show more options" gives
    `NewModify` in `imports/modify.nss`, with find `'"send to"'`.
  - `system_item_with_rule_edits_rule`.
  - `refusals`: a menu into itself, an `@image` into a menu body, and its own slot.
  - `describe_names_the_rule`: every plan kind gives a non-empty sentence naming what will be
    edited.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN.
- [ ] **Step 5: Commit** with `feat(preview): plan drag-and-drop as source moves, placement edits or modify rules`.

### Task 8: The editor's edit path

**Files:**
- Modify:
  - `crates/nss-model/src/edit.rs` (`map_range`)
  - `crates/nss-editor/src/{document.rs, app.rs}`
- Test:
  - `crates/nss-model/tests/edit.rs`
  - `crates/nss-editor/tests/edit_path.rs`

**Interfaces:**
- Produces:
  - **`nss_model::map_range(range: TextRange, edits: &[TextEdit]) -> Option<TextRange>`:** shifts
    a range through non-overlapping edits. It returns None when an edit replaces text that
    overlaps the range's start.
  - **`Document::apply_as(&mut self, edits: &[TextEdit], kind: EditKind, now: Instant) -> Result<(), EditError>`:**
    `apply` delegates to it with `Other`. Text-field keystrokes use `Typing`, so they coalesce
    within 1 s into one undo step.
  - **`App::edit_file(&mut self, file: &Path, kind: EditKind, plan: impl FnOnce(&Root) -> Vec<TextEdit>) -> Result<(), EditError>`:**
    - The plan runs on the document's **current** parse, `Document::parsed()`.
    - It then applies, calls `ws.edited(now)`, and remaps `selection` through `map_range` when it
      is in that file.
    - Empty edits are a no-op and add no undo step.
  - **`App::edit_two_files(&mut self, mv: FileMove, source: &Path, target: &Path) -> Result<(), EditError>`:**
    - Applies both halves as two undo steps, one per file. This is ruling D5.
    - Sets the status note "moved between files: undo in each file".
  - **`App::current_entry(&mut self) -> Option<(PathBuf, Entry)>`:** the entry at
    `selection.range.start()` in the live parse.
  - **`App::select_after_edit(&mut self, file: &Path, offset: TextSize)`:** selects the entry at
    `offset` in the live parse. Used after add and move.

- [ ] **Step 1: Write failing tests:**
  - `map_range_cases`: an edit before, after, inside and over the start.
  - `form_edit_right_after_typing` (RF2): through the harness, type `item(title='x')\n` at the
    top of `develop.nss`. With no frame step in between, call `edit_file` setting the `Develop`
    menu's title. The text shows both changes correctly.
  - `form_edit_undo_is_exact` (RF3):
    - A `set_property` through `edit_file`, then undo, gives the exact original bytes.
    - Five `Typing` edits within 1 s are one undo step.
  - `selection_follows_entry`: an edit before the selected entry keeps the selection on it.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN.
- [ ] **Step 5: Commit** with `feat(editor): edit path on the live document with selection remap`.

### Task 9: The inspector forms

**Files:**
- Modify: `crates/nss-editor/src/ui/inspector.rs`. Split into `ui/inspector/{mod.rs, fields.rs, widgets.rs}`
  if it grows past about 400 lines.
- Modify: `crates/nss-editor/src/{app.rs, preview_state.rs}` for the field-value cache.
- Test: `crates/nss-editor/tests/ui_inspector.rs`.

**Interfaces:**
- **Consumes:**
  - `form::{fields_for, field_state, field_edits, aliases_of}` (Tasks 3–4).
  - `field_value` (Task 6).
  - `App::{edit_file, current_entry}` (Task 8).
- **Layout for item, menu, separator, modify and remove:**
  - The header shows the kind and label.
  - Each `Section` is a collapsing header, open by default when any of its fields is set.
  - **Each field row** shows:
    - the label (the written alias in weak text, when it differs);
    - a mode selector: `unset` / `flag` (only when `bare`) / `value` / `ƒx`;
    - the widget;
    - the evaluated value at the right: ✓ green, ✗ red, text weak, "can't evaluate: r" orange,
      "side effect skipped" weak.
  - **Widgets:**
    - Text is a single-line edit, committing per change with `Typing`.
    - Number is a `DragValue` clamped to its range.
    - Bool is a checkbox.
    - Choice and ChoiceOrInt are a combo, with an integer box for `pos`.
    - TypeList is a grid of the `TYPE_NAMES` with three states (off / include / exclude), plus
      `*`.
    - Image shows a text field plus the rendered evaluated icon from `IconCache`.
    - ƒx is a monospace single-line edit with the syntax highlighter.
  - **Mode switches:**
    - `unset` → `value` writes the widget's default: Text `''`, Number its min or 0, Bool
      `true`, Choice the first member, TypeList `file`, Image `''`.
    - `value` → `ƒx` writes nothing until edited; the text starts as the literal's source.
    - `ƒx` → `value` is enabled only when the expression is recognised as a literal. Otherwise
      it is disabled, with the tooltip "this expression can't be shown as a value".
  - **Read-only rows:**
    - A `Block` field (`args{…}`) is shown read-only with an "Edit in text" button that selects
      its range.
    - Body command groups (`item(..){ cmd=…, cmd=… }`) are listed the same way. This is
      ruling D6.
  - **Accessibility:** each field row is labelled with its canonical name, for kittest.
- **Other kinds:**
  - **Variable:** the name (read-only), plus a ƒx value field with its evaluated value.
  - **Image declaration:** the names, a ƒx value field and the rendered icon.
  - **Import:** the path and an "Enabled" checkbox (wired in Task 12).
  - **Section and assignment:** the existing read-only grid, plus "Theme and settings forms
    arrive in Plan 5".
- The "In the preview" section stays below the form.
- **Field-value cache:** `field_value` results are cached per (rebuild count, file key, entry
  start, name). The inspector never evaluates per frame.

- [ ] **Step 1: Write failing tests**, with kittest on the user fixture:
  - `inspecting_never_edits` (RF1): select each node of `project_outline` in turn with the
    inspector open. Every document is byte-identical and not dirty, and the undo stacks stay
    empty.
  - `edit_title_keeps_quotes`: select the `Develop` menu and type into `title`. The file has
    `title='…'` with the original quote, and the preview shows the new title after the refresh.
  - `unset_and_flag`: setting `sep` to unset removes it; setting `admin` to `flag` writes a bare
    `admin`.
  - `expr_mode_is_kept`: a `vis=key.shift()` field opens in ƒx, and switching to value is
    disabled.
  - `type_grid_writes_list`.
  - `where_shows_evaluated`: the `file-manage.nss` menu shows ✓ next to `where`.
  - `alias_label_shown`: a `separator=` property shows "sep" with "separator" as its alias.
  - `modify_shows_subset`: no `cmd` field on a modify rule.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN. Do a manual run (launch and screenshot only) on a tempdir copy
  of the user fixture. Report what you could and couldn't verify.
- [ ] **Step 5: Commit** with `feat(editor): inspector forms with unset, flag, value and expression modes`.

### Task 10: Add and delete entries

**Files:**
- Modify: `crates/nss-editor/src/{app.rs, ui/outline.rs, ui/preview.rs, ui/inspector.rs, ui/menu_bar.rs}`.
- Test: `crates/nss-editor/tests/ui_add_delete.rs`.

**Interfaces:**
- **Consumes:** `templates::{entry_template, insertion_point, NewEntry}`,
  `edit_entries::{insert_entry, delete_entry}` and `App::{edit_file, select_after_edit}`.
- **Commands:**
  - `App::add_entry(&mut self, kind: NewEntry)`:
    - The target file is the selection's file, else the active tab, else the root `shell.nss`.
    - It inserts at `insertion_point(selection start)`.
    - It then selects the new entry.
  - `App::delete_selected(&mut self)`:
    - Deletes the selected entry.
    - Moves the selection to the next sibling, else the previous one, else the parent, else
      nothing.
- **Where they appear:**
  - An "Add ▾" button in the inspector header and in the outline header, with Item, Menu,
    Separator, Modify rule, Remove rule, Variable and Image.
  - Each outline row has a right-click menu with "Add after ▸ …" and "Delete".
  - Each preview row from a user entry has the same right-click menu. Into a menu row, "Add
    inside ▸ …".
  - Edit → "Delete entry" (Del) works when the outline or preview has focus. The Del key in the
    text editor stays a text delete.

- [ ] **Step 1: Write failing tests:**
  - `add_item_after_selection`.
  - `add_into_menu`.
  - `add_image_goes_to_root`.
  - `add_without_selection_appends_to_root_file`.
  - `delete_and_undo_exact`: covers the selection moving to a sibling, and undo restoring the
    bytes.
  - `delete_key_in_text_editor_is_text_delete`.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN.
- [ ] **Step 5: Commit** with `feat(editor): add and delete entries from the outline, preview and inspector`.

### Task 11: Drag and drop

**Files:**
- Modify: `crates/nss-editor/src/{ui/outline.rs, ui/preview.rs, app.rs}`.
- Test: `crates/nss-editor/tests/ui_drag.rs`.

**Interfaces:**
- **Consumes:**
  - `plan_drop`, `describe`, `Dragged` and `DropTarget` (Task 7).
  - `edit_entries::{move_entry, move_entry_between, insert_entry}`.
  - `form::field_edits` for `menu` and `pos`.
  - `App::{edit_file, edit_two_files, select_after_edit}`.
- **Outline:**
  - Rows are drag sources (egui `dnd_set_drag_payload` with `Dragged`).
  - The gaps between rows, and the lower half of a menu row ("into, at the end"), are drop slots.
  - While dragging, an insertion line is drawn and the tooltip shows `describe(plan)`.
  - Dropping applies the plan.
- **Preview:**
  - User rows and system rows are drag sources.
  - The gaps between rows in every open panel are drop slots.
  - Hovering a menu row while dragging opens it, after the normal show delay.
  - The tooltip and drop behave as in the outline.
- **Applying a plan:**
  - `Move`: `move_entry` within one file, or `move_entry_between` with `edit_two_files`.
  - `SetPlacement` and `EditRule`: `field_edits` on `menu` and `pos` of that entry. `Keep`
    leaves the field alone, and `Remove` unsets it.
  - `NewModify`: `insert_entry` at the end of that file's root. The text is
    `modify(find=<phrase> menu=<…> pos=<…>)`.
  - `Refused`: no edit; the tooltip shows the reason in red.
  - After applying, the moved or edited entry is selected.
  - Escape cancels a drag.

- [ ] **Step 1: Write failing tests**, with kittest pointer press, move and release:
  - `outline_drag_reorders`.
  - `outline_drag_into_menu`.
  - `preview_drag_into_show_more_options_sets_menu_pos`.
  - `preview_drag_system_item_adds_modify_rule`: a new `modify(...)` appears at the end of
    `imports/modify.nss`.
  - `refused_drops_change_nothing` (RF4).
  - `escape_cancels`.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN. Do a manual run (launch and screenshot only).
- [ ] **Step 5: Commit** with `feat(editor): drag and drop in the outline and preview`.

### Task 12: Import toggles in the UI and the docs

**Files:**
- Modify:
  - `crates/nss-editor/src/{ui/outline.rs, ui/inspector.rs, app.rs}`
  - `docs/todo.md`
- Test: `crates/nss-editor/tests/ui_imports.rs`.

**Interfaces:**
- **Consumes:** `imports::{import_lines, set_import_enabled}` and `App::edit_file`.
- **The outline:**
  - In file mode, an "imports (n)" group lists that file's `import_lines`, each with a checkbox.
  - In project mode, an "imports" group lists them per file.
  - A disabled import shows its path in weak text.
  - Toggling applies `set_import_enabled` as one undo step.
- **The inspector:** an enabled import entry's "Enabled" checkbox does the same.

- [ ] **Step 1: Write failing tests:**
  - `switch_theme_by_toggles`:
    - In the user fixture, uncheck macchiato and check mocha in `shell.nss`.
    - The file has exactly those two lines changed.
    - After the refresh, the preview theme's `item_text.normal` is mocha's `#cdd6f4`.
  - `crlf_bom_actions_keep_encoding` (RF5):
    - On a CRLF and BOM copy of a fixture file, do a form edit, an add, a delete, a move and an
      import toggle.
    - Save.
    - The bytes on disk start with the BOM, and every line ending is CRLF.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN.
- [ ] **Step 5: Update `docs/todo.md`:**
  - Mark Plan 4 done.
  - Add a short "Editing" note: forms, Add, Delete, drag, and import checkboxes.
  - Leave the "Current" line and the review section to the controller.
- [ ] **Step 6: Commit** with `feat(editor): import toggles; docs for Plan 4`.

## Plan decisions

These are decisions this plan makes. Implementers follow them; reviewers may challenge them.

- **D1:** Forms, add, delete and move plan their edits on `Document::parsed()`, the live text.
- **D2:** Text-field keystrokes use `EditKind::Typing`, so they coalesce into one undo step within
  1 s. Discrete widgets use `Other`.
- **D3:** Choice values keep the style they're written in (`label` / `vis.label` / `'label'`). New
  ones use the file's most-used style for that property.
- **D4:** The drop rule is as in Task 7. A `menu=` path for a nested parent joins the titles with
  `/`.
- **D5:** A move between two files is two undo steps, one per file. The spec keeps undo per file.
  The status bar says so.
- **D6:** Body command groups and `args{…}` blocks are read-only in the form, with "Edit in text".
  Editing them in forms is a later plan.
- **D7:** The image field is text or glyph plus expression, with a rendered preview. The full
  picker is Plan 5.
- **D8:** A new `modify` rule from dragging a system item goes to the file holding the most `modify`
  rules (for the user, `imports/modify.nss`), else `shell.nss`.
- **D9:** A disabled import is a whole-line `//` comment whose text parses as exactly one import.
  Toggling adds or removes only `// `.

## Notes for implementers

- **Existing APIs** (read the code for exact signatures):
  - **Edits:**
    - `nss_model::edit::{set_property, remove_property, NewValue, string_literal_styled, preferred_quote, apply_edits, TextEdit}`.
    - `edit_entries::{Container, allowed_in, insert_entry, delete_entry, move_entry, move_entry_between, FileMove, newline_style, indent_unit}`.
  - **Model:**
    - `ast::{Entry, Property, PropValue, entry_at, HasProps, Menu::body, Item::command_groups, Import}`.
    - `literal::{literal_value, string_value, LiteralValue}`.
    - `schema::{prop_spec, prop_specs, EntryKinds, TYPE_NAMES}`.
    - `aliases::{canonical_prop, alias_names}`.
  - **Editor:**
    - `nss_editor::{Document::{apply, set_text, parsed, undo}, Workspace::{doc_mut, edited, parsed, generation}}`.
    - `App::{select, selection, set_system, set_scenario, set_show_delay}`.
    - `PreviewState::{explain, hidden_reason}`.
    - `ui/preview.rs::{hit_row, place}`.
  - **Preview:** `nss_preview::{MenuTree, MenuNode, SourceRef, NodePath, explain, build_menu, PreviewEnv}`.
- **Test helpers:** `crates/nss-editor/tests/common/mod.rs` (`fixture`, `project`, `open_develop`,
  `type_in_editor`, `active_text`, `disk`, `status_text`).
- **egui 0.38 drag and drop:** `Response::dnd_set_drag_payload`, `dnd_hover_payload` and
  `dnd_release_payload`, plus `egui::DragAndDrop`.
- **Ranges** are byte offsets into BOM-stripped text, and `Document` holds that text.
