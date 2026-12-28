# Plan 2: App shell, text editor and diagnostics (implementation plan)

> This is a record of the work as it was done. What holds now is in the [status](../status.md).

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A usable `.nss` editor. It opens a project folder and shows a file tree, a project outline,
a syntax-highlighted text editor with per-file undo, save and external-change handling, and a
problems list driven by a schema of every `settings`/`theme` key and item property.

**Architecture:**
- **`nss-model` (no GUI):**
  - New modules: `literal`, `schema`, `diagnostics`, `outline`.
  - Live-update and cross-file flatten methods on `Project`.
  - The edit-safety items carried over from Plan 1's final review.
- **`nss-editor` (new crate): a library plus a thin binary.**
  - Non-GUI state, all unit-tested: `Document` (text, undo, save, reload), `Workspace` (project,
    debounced refresh, conflicts), the file watcher, recent projects, highlighting.
  - The GUI: `App::show(&mut self, ui)`, drawn with egui and smoke-tested with `egui_kittest`.
  - Text stays the single source of truth. Every UI action becomes text, either typed or as
    `TextEdit`s, and the model is re-derived from it.

**Tech Stack:**
- From Plan 1: Rust 2024, toolchain 1.100 `x86_64-pc-windows-gnu`, `rowan 0.16`.
- New:
  - `eframe`/`egui 0.38` and `egui_kittest 0.38` (`default-features = false`).
  - `notify 9`, `rfd 0.18`, `strsim 0.11`, `similar 3`, `serde 1` and `serde_json 1`.
- GUI build note: the workspace links with the toolchain's bundled `rust-lld` (`.cargo/config.toml`,
  committed with this plan).
  - The bundled GNU `ld` 2.44 mis-links rustc `raw-dylib` imports when two crates (`windows` and
    `windows-sys`, both pulled in by eframe/winit) import from the same DLL.
  - Every eframe or kittest binary then crashes with `0xc0000005` before `main`.

**Spec:** `docs/superpowers/specs/2026-12-07-nss-editor-design.md`.
- Sections: §5 (architecture), §5.1, §5.2 (external changes), §6 (layout), §6.2 (text editor), §8
  (diagnostics), §10.
- Language reference: `docs/reference/nss-language.md` (§1–§5 are the schema source).
- Plan 1 (APIs this plan builds on): `docs/plans/2026-12-07-plan-1-syntax-and-model.md`.

## Global Constraints

- Everything builds and tests on the GNU toolchain. No crate may require MSVC.
- **Linking:** keep `.cargo/config.toml`'s `linker = "rust-lld"` and its `rustflags`, and never
  set `RUSTFLAGS`, which would replace them.
  - If an exe or test binary dies with `0xc0000005` before any output, check the linker first.
- **Lossless:** an unmodified file saves back byte-for-byte, BOM and encoding included (Plan 1's
  `SourceFile::save`). The editor writes files **only** on an explicit Save.
- **Text is the single source of truth.** Typing, undo, reload and form edits all produce new text,
  and the parse, diagnostics and outline are re-derived from it.
- **Nothing on the UI thread may panic or hang:**
  - Edits use the `Result`-returning APIs.
  - Stale ranges are clamped.
  - Reparse and diagnostics are debounced at **150 ms**.
- **Undo/redo is per file** and shared by typing, form edits and external reloads. A reload is
  itself an undoable step (spec §5.2).
- **External changes:**
  - A file with no unsaved edits reloads silently.
  - A file with unsaved edits gets a prompt: **Reload**, **Keep mine** or **View diff**.
  - The editor's own save must never trigger a reload or a prompt.
- **Diagnostics never block saving.**
  - Severities: `Error` for parse errors and duplicate `image`; `Warning` for everything else;
    `Info` for imports that can't be followed.
- **Case-insensitive language:** names, keys, keywords and `type` names compare with
  `eq_ignore_ascii_case` or are lowercased.
- Byte offsets (`TextSize`) everywhere in the model. egui's char indices are converted only at the
  UI boundary, by `highlight::byte_to_char` and `highlight::char_to_byte`.
- **Never run `cmd`, never touch the install folder, never replace a symlink with a file.** Save
  goes through `SourceFile::save`, which writes through links.

## Review Focus

These failure modes are implied by the spec but not exercised by the feature tests. Each one gets a
test in the task named.

1. **The editor's own save echoed by the file watcher.** Saving must not reload, prompt or add an
   undo step. Covered in Task 9 (`own_save_is_not_an_external_change`).
2. **Linked projects: project folders reached through a directory link (junction).** Changes
   to a file inside one must still be detected, and saving writes through the link. Covered in
   Task 9 (`watcher_sees_change_through_junction`).
3. **Stale diagnostics while typing.** Diagnostic ranges from the last refresh may point past the
   end of the text or into the middle of a UTF-8 character. Highlighting must clamp them and never
   panic. Covered in Task 10 (`stale_diagnostic_ranges_are_clamped`).
4. **Non-ASCII text, BOM and CRLF in selection sync.** A click in the outline must put the cursor on
   the entry's first character in a file with umlauts or emoji before the entry. Covered in Task 10
   (`byte_char_round_trip`) and Task 12 (`outline_click_places_cursor_after_non_ascii`).
5. **No false positives on the user's real config.** The 10 reachable user files and the upstream
   configs must produce **no** `UnknownKey`, `UnknownProperty`, `NotAllowedOnEntry` or Error
   diagnostics. Covered in Task 6 (`real_configs_have_no_false_positives`).

---

## File structure

```
crates/nss-syntax/src/parser/props.rs        T1: prop-list recovery at entry keywords
crates/nss-model/src/
  literal.rs        T2  literal_value / string_value decoder
  ast.rs            T2  Entry::props/prop/kind_name, entry_at; Import::path_literal → string_value
  edit.rs           T3  EditError, apply_edits -> Result
  edit_entries.rs   T3  Result returns, container-kind checks, identity check, move_entry_between
  project.rs        T4  set_text / insert_file / remove_file / file
  flatten.rs        T4  flatten_project (cross-file, partial imports)
  schema.rs         T5  property + section-key tables
  diagnostics.rs    T6  check_file / check_project
  outline.rs        T7  file_outline / project_outline
crates/nss-editor/
  Cargo.toml        lib + [[bin]] nss-editor
  src/lib.rs
  src/document.rs   T8  Document, History
  src/workspace.rs  T9  Workspace, FsChange, Conflict
  src/watcher.rs    T9  Watcher (notify), watch_dirs
  src/recent.rs     T9  recent-projects list
  src/highlight.rs  T10 classify, layout_job, Highlighter, offset conversion
  src/app.rs        T11 App (state + show)
  src/ui/{menu_bar,file_tree,tabs,editor,status}.rs    T11
  src/ui/{outline,problems,inspector,conflict}.rs     T12
  src/main.rs       T11 eframe entry point
  tests/{document,workspace,highlight,ui_shell,ui_sync}.rs
```

---

### Task 1: Prop-list recovery at entry keywords

An unclosed `item(` while typing must not swallow the rest of the file.

**Files:**
- Modify: `crates/nss-syntax/src/parser/props.rs` (the prop-list loop), `crates/nss-syntax/src/parser/mod.rs` (helper).
- Test: `crates/nss-syntax/tests/parse.rs`.

**Interfaces:**
- Consumes: `Parser` helpers (`current`, `nth`, `at_ident`, `error`).
- Produces: no API change. Trees for unclosed prop lists now end at the next line-leading entry.

- [ ] **Step 1: Write the failing tests** (`crates/nss-syntax/tests/parse.rs`)

```rust
#[test]
fn unclosed_prop_list_stops_at_next_entry() {
    let src = "item(title='a'\nitem(title='b')\n  menu(title='m'){}\n";
    let p = parse(src);
    assert_eq!(p.syntax().to_string(), src);
    let kinds: Vec<_> = p.syntax().children().map(|n| n.kind()).collect();
    assert_eq!(kinds, [SyntaxKind::ITEM, SyntaxKind::ITEM, SyntaxKind::MENU]);
    assert_eq!(p.errors().len(), 1);
    assert_eq!(p.errors()[0].message, "expected `)`");
}

#[test]
fn keyword_props_are_not_entries() {
    // `menu=`, a bare `sep` on its own line, and same-line `item(` stay inside the list.
    for src in ["item(title='a' menu='x')", "item(title='a'\n  sep\n  image=x)", "item(title='a' item(x))"] {
        let p = parse(src);
        let kinds: Vec<_> = p.syntax().children().map(|n| n.kind()).collect();
        assert_eq!(kinds, [SyntaxKind::ITEM], "{src}");
    }
}
```

- [ ] **Step 2: Run them to make sure they fail.** `cargo test -p nss-syntax --test parse unclosed_prop_list` → FAIL (one ITEM swallows the rest).

- [ ] **Step 3: Implement.** Add `fn at_line_start(&self) -> bool` to `Parser`. It is true when every
  byte between the previous `\n` (or the start of the file) and the current token is space or tab.
  The prop-list loop stops before the token, without consuming it, when all of these hold:
  - the current token is an IDENT matching one of `item menu separator sep modify set update
    change remove` (case-insensitive);
  - `at_line_start()` is true;
  - the next non-trivia token is `(`.

  It records `expected \`)\`` and closes the list. Trivia stays in the container, following Plan 1's
  trivia rule.

- [ ] **Step 4: Run all `nss-syntax` tests.** `cargo test -p nss-syntax` → all pass. The 21 fixtures
  still have zero errors, and the insta snapshots are unchanged.

- [ ] **Step 5: Commit** — `fix(syntax): end unclosed prop lists at a line-leading entry keyword`.

---

### Task 2: Literal decoder, entry accessors, `entry_at`

**Files:**
- Create: `crates/nss-model/src/literal.rs`.
- Modify: `crates/nss-model/src/ast.rs`, `crates/nss-model/src/lib.rs`, `crates/nss-model/Cargo.toml`
  (dev-dependency `proptest = "1"`).
- Test: `crates/nss-model/tests/literal.rs`, `crates/nss-model/tests/ast.rs`.

**Interfaces:**
- Consumes: `edit::string_literal`, `edit::string_literal_styled`, `edit::QuoteStyle` (Plan 1).
- Produces:
  ```rust
  // literal.rs
  #[derive(Debug, Clone, PartialEq)]
  pub enum LiteralValue { Str(String), Number(f64), Color(String), Glyph(char) }
  pub fn literal_value(expr: &SyntaxNode) -> Option<LiteralValue>
  pub fn string_value(token_text: &str) -> Option<String>
  // ast.rs
  impl Entry {
      pub fn props(&self) -> Vec<Property>
      pub fn prop(&self, canonical: &str) -> Option<Property>
      pub fn kind_name(&self) -> &'static str
  }
  pub fn entry_at(root: &Root, offset: TextSize) -> Option<Entry>
  ```

- [ ] **Step 1: Write the failing tests.**
  - `crates/nss-model/tests/literal.rs`:
    - **`string_value` decoding:**
      - `"'a@@b'"` → `"a@b"`.
      - `"'x/*c*/y'"` → `"xy"`.
      - `"\"q\\\"\\n\\x0041\\u00e9\\q\\a\""` → `"q\"\nAé\"'"`.
      - `` "`b`" `` → `"b"`.
      - `"'@sel.name'"` and `"'@(1)'"` → `None`.
    - **`literal_value`** on the value of `x=…`:
      - `x=12` → `Number(12.0)`; `x=-2.5` → `Number(-2.5)`; `x=0x10` → `Number(16.0)`.
      - `x=#fff` → `Color("#fff")`.
      - `x=\uE0F3` → `Glyph('\u{E0F3}')`.
      - `x=sel.name` → `None`.
    - **Proptest `string_literal_round_trips`:** for `s` drawn from both `any::<String>()` and
      `"[@%/*'\"`\\\\\r\n\t a-z]{0,24}"` (the dense-specials strategy), and each `QuoteStyle`:
      - `string_value(&string_literal_styled(&s, style)) == Some(s)`;
      - parsing `x=<literal>` yields a single `LITERAL` value with no errors.
  - `crates/nss-model/tests/ast.rs`:
    - **`entry_props_and_kind_name`:**
      - `Entry::Item(..).prop("text")` finds `title=`.
      - `Entry::Section(..).props()` is empty.
      - `kind_name()` returns `"item" "menu" "separator" "modify" "remove" "section" "assign"
        "variable" "image" "import" "error"`.
    - **`entry_at_finds_deepest`:** in `menu(title='m'){\n  item(title='i')\n}\n`:
      - the offset of `i` gives the inner item;
      - offset 0 gives the menu;
      - the offset right after the item's `)` still gives the item;
      - the offset of the final `\n` gives `None`.

- [ ] **Step 2: Run them to make sure they fail.** `cargo test -p nss-model --test literal --test ast` → FAIL (unresolved imports).

- [ ] **Step 3: Implement `literal.rs`.**
  - **Escapes:** `"…"` decodes the escapes in reference §1. An unknown escape `\z` decodes to the
    two characters `\z` as written.
  - **`'…'` and `` `…` ``:**
    - strip `/* … */`; an unterminated `/*` strips to the end;
    - `@@` → `@`;
    - any other `@` that `lexer.rs` treats as the start of an interpolation makes the value
      non-literal (`None`). Mirror the lexer's `@` dispatch; don't re-derive it;
    - `%VAR%` stays as written.
  - **`Number`:** a `LITERAL` number, or `PREFIX_EXPR` `-`/`+` applied to one.
  - **Rewire `Import::path_literal`** to `string_value`, and delete the old `unquote`.

- [ ] **Step 4: Implement the `Entry` methods and `entry_at`** in `ast.rs`.
  - `props`/`prop` delegate to `HasProps` for Item/Menu/Separator/Modify/Remove; other kinds have no
    props. The variable kind name is `"variable"` and the image declaration is `"image"`.
  - `entry_at` returns the deepest entry whose range satisfies `start <= offset < end`. If none does,
    it returns the deepest entry with `end == offset`.

- [ ] **Step 5: Run the `nss-model` tests.** `cargo test -p nss-model` → all pass, including Plan 1's project tests (`path_literal` is unchanged in behaviour).

- [ ] **Step 6: Commit** — `feat(model): literal decoder, Entry prop accessors, entry_at`.

---

### Task 3: Edit safety (`Result` returns, container checks, file identity)

**Files:**
- Modify: `crates/nss-model/src/edit.rs`, `crates/nss-model/src/edit_entries.rs`.
- Modify tests: `crates/nss-model/tests/{edit,edit_entries,review_fixes,stress}.rs`. Add a mechanical
  `.unwrap()` at call sites. Rewrite the 6 move tests that parse the same text twice so they take
  the entry and the target from **one** parse.
- Test: `crates/nss-model/tests/edit_safety.rs`.

**Interfaces:**
- Produces (changed signatures):
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum EditError {
      Overlap,                       // two edits overlap
      OutOfRange,                    // range past the text or not on a char boundary
      NotAllowedHere { entry: &'static str, container: &'static str },
      InvalidSource,                 // entry_src is not exactly one entry
      DifferentFiles,                // move_entry across trees
      SameFile,                      // move_entry_between within one tree
  }
  pub fn apply_edits(text: &str, edits: &[TextEdit]) -> Result<String, EditError>
  pub fn insert_entry(c: &Container, index: usize, entry_src: &str) -> Result<Vec<TextEdit>, EditError>
  pub fn move_entry(e: &Entry, target: &Container, index: usize) -> Result<Vec<TextEdit>, EditError>
  pub struct FileMove { pub source: Vec<TextEdit>, pub target: Vec<TextEdit> }
  pub fn move_entry_between(e: &Entry, target: &Container, index: usize) -> Result<FileMove, EditError>
  pub fn allowed_in(entry_kind: &'static str, container: &Container) -> bool
  ```
  `delete_entry` keeps returning `Vec<TextEdit>`.

- [ ] **Step 1: Write the failing tests** (`edit_safety.rs`).
  - **`overlapping_edits_are_rejected`:** edits `0..3` and `2..4` → `Err(Overlap)`.
  - **`same_offset_inserts_apply_in_given_order`:** two inserts at 0, `"a"` then `"b"` → `"ab…"`.
  - **`out_of_range_edit_is_rejected`:** an edit past the end, and one splitting `é`, both →
    `Err(OutOfRange)`.
  - **`sections_cannot_go_into_menus`:**
    - `insert_entry(menu, 0, "theme{ x=1 }")` → `Err(NotAllowedHere{entry:"section", container:"menu"})`;
    - the same for `@img = x` (`"image"`) and `theme.x = 1` (`"assign"`);
    - `item(..)`, `menu(..){}`, `separator`, `modify(..)`, `remove(..)`, `$v = 1` and `import 'x'`
      are allowed in a menu;
    - everything is allowed in `Root`.
  - **`invalid_source_is_rejected`:** `""`, `"item(a) item(b)"` → `Err(InvalidSource)`.
  - **`move_requires_same_tree`:** the same text parsed twice; moving between the two parses →
    `Err(DifferentFiles)`.
  - **`move_between_files`:**
    - Moving `item(title='x')` with its attached `// c` line from file A into a menu in file B.
    - `source` deletes exactly that block from A. `target` inserts it re-indented into B.
    - Both results reparse with no new errors.
    - Same tree → `Err(SameFile)`.

- [ ] **Step 2: Run them to make sure they fail.** `cargo test -p nss-model --test edit_safety` → FAIL.

- [ ] **Step 3: Implement.**
  - **`apply_edits`:**
    - Validate first: in range, on char boundaries, sorted by start, `prev.end <= next.start`.
    - Pure inserts at the same offset are allowed and keep the given order.
    - Then apply.
  - **Same-tree check:** compare the two nodes' root ancestors (`ancestors().last()`; rowan
    equality is identity). This replaces the text-equality check in `move_entry`.
  - **`allowed_in`:** `Root` allows all kinds. `Menu` rejects `section`, `assign`, `image` and
    `error`.
  - **`insert_entry`** parses `entry_src` with `Root::parse` and needs exactly one entry (and no
    `ERROR` entry).
  - **`move_entry_between`** reuses `delete_entry` for the source and the insert path, including
    the attached comment block (Ruling R8), for the target.

- [ ] **Step 4: Update existing tests.** Add the mechanical `.unwrap()`, and make the 6 move tests use
  a single parse. Run `cargo test -p nss-model` → all pass, and stress still has zero failures.

- [ ] **Step 5: Commit** — `feat(model): Result-returning edits with overlap, container and file-identity checks`.

---

### Task 4: Live project updates and cross-file flatten

**Files:**
- Modify: `crates/nss-model/src/project.rs`, `crates/nss-model/src/flatten.rs`, `crates/nss-model/src/lib.rs`.
- Test: `crates/nss-model/tests/project_live.rs`.

**Interfaces:**
- Produces:
  ```rust
  impl Project {
      pub fn file(&self, path: &Path) -> Option<&SourceFile>          // case-insensitive on Windows
      pub fn set_text(&mut self, path: &Path, text: String) -> bool   // false if unknown path
      pub fn insert_file(&mut self, sf: SourceFile)
      pub fn remove_file(&mut self, path: &Path) -> Option<SourceFile>
  }
  #[derive(Debug, Clone)]
  pub struct ProjectAssign { pub file: PathBuf, pub assign: FlatAssign }
  pub fn flatten_project(project: &Project, section: &str) -> Vec<ProjectAssign>
  ```

- [ ] **Step 1: Write the failing tests** (`tempfile` projects).
  - **`set_text_updates_import_edges`:** add `import 'b.nss'` to `shell.nss` via `set_text` →
    there is an edge to `b.nss` with `exists`. Remove it → the edge is gone.
  - **`insert_and_remove_file_update_exists`:** an edge to the missing `c.nss` has
    `exists == false`. After `insert_file(c)` it is true. After `remove_file(c)` it is false again.
  - **`flatten_project_follows_imports_in_order`:**
    - `shell.nss` is `theme{ font.size=1 }\nimport 'a.nss'\ntheme{ import 'p.nss' }\n`.
    - `a.nss` is `theme.font.size = 2`. `p.nss` is `item.radius = 3`.
    - The result paths are `[font,size]` (shell), `[font,size]` (a.nss), `[item,radius]` (p.nss),
      in that order, each with its `file`.
  - **`flatten_project_survives_cycles`:** `a` imports `b`, `b` imports `a` → it terminates, and each
    file's assignments appear once per non-cyclic visit.
  - **`flatten_project_on_user_fixture`:**
    - On a copy of `crates/nss-syntax/tests/fixtures/user`, `flatten_project(.., "theme")` contains
      `[background, color]` from `themes/catppuccin-macchiato-blue.nss`.
    - It contains nothing from `catppuccin-mocha-blue.nss` (that import is commented out).
    - It contains `[font, name]` from `imports/theme.nss`.

- [ ] **Step 2: Run them to make sure they fail.** `cargo test -p nss-model --test project_live` → FAIL.

- [ ] **Step 3: Implement.**
  - **Edge derivation:** extract `fn edges_of(path, text, lookup) -> (Vec<ImportEdge>,
    Vec<(PathBuf, TextRange)>)` from `open`.
    - `set_text`, `insert_file` and `remove_file` replace that file's edges and recompute `exists`
      for every edge.
    - `set_text` keeps the file's `encoding`.
  - **`flatten_project`:**
    - Refactor `flatten`'s walk to take a resolver `&mut dyn FnMut(&Import) -> Option<(PathBuf, Root)>`.
    - Start at `root/shell.nss`. A top-level import walks the target file as a whole config. An
      import inside a section walks the target's top-level entries with the current path prefix.
    - Skip missing targets.
    - Cycle guard: skip a file already on the current walk stack. Depth cap 32.
    - `flatten` keeps its signature (no resolver).

- [ ] **Step 4: Run the `nss-model` tests.** `cargo test -p nss-model` → all pass.

- [ ] **Step 5: Commit** — `feat(model): live project updates and cross-file flatten with partial imports`.

---

### Task 5: Schema of properties and section keys

**Files:**
- Create: `crates/nss-model/src/schema.rs`.
- Modify: `crates/nss-model/src/lib.rs`, `crates/nss-model/Cargo.toml` (`strsim = "0.11"`).
- Test: `crates/nss-model/tests/schema.rs`.

**Interfaces:**
- Produces:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq)]
  pub enum ValueKind {
      Bool, Number { min: Option<f64>, max: Option<f64> }, Color, Str, Enum(&'static [&'static str]),
      TypeList, Image, Expr, BoxSides, Array, Any,
  }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct EntryKinds(u8);   // consts ITEM MENU SEPARATOR MODIFY REMOVE; fn contains(self, kind_name: &str) -> bool
  #[derive(Debug)]
  pub struct PropSpec { pub name: &'static str, pub value: ValueKind, pub bare: bool, pub on: EntryKinds }
  pub fn prop_spec(canonical: &str) -> Option<&'static PropSpec>
  pub fn prop_specs() -> &'static [PropSpec]
  #[derive(Debug)]
  pub struct KeySpec { pub path: &'static str, pub value: ValueKind }   // "tip.opacity", lowercase
  pub enum KeyLookup { Known(&'static KeySpec), Group, Unknown { suggestion: Option<String> } }
  pub fn section_key(section: &str, path: &[String]) -> KeyLookup     // section: "settings" | "theme"
  pub fn suggest<'a>(word: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<String>
  pub const TYPE_NAMES: &[&str];   // reference §5 `type` names, lowercase, without ~/-
  ```

- [ ] **Step 1: Write the failing tests.**
  - **`props_follow_reference`:**
    - `prop_spec("cmd")`: on ITEM only, `bare`.
    - `prop_spec("title")`: on ITEM, MENU and MODIFY.
    - `prop_spec("checked").value == Number{min:Some(0.0),max:Some(2.0)}`.
    - `prop_spec("find")` is on MODIFY and REMOVE, not ITEM.
    - `prop_spec("nope")` is `None`.
  - **`modify_allowed_set_is_exact`:** the set of canonical names with `on.contains("modify")` is
    exactly `type clsid in where find vis mode title tip menu pos sep image image.sel keys checked
    invoke` (reference §5).
  - **`theme_keys`:**
    - `section_key("theme", ["item","radius"])` → `Known(Number{0..3})`.
    - `["item","text","normal-disabled"]` → Known.
    - `["item","text","normal","disabled"]` → Known.
    - `["item","text"]` → Known (a direct value sets all states).
    - `["background"]` → Group.
    - `["font","size"]` → `Number{min:Some(6.0),max:None}`.
  - **`settings_keys_and_typos`:**
    - `section_key("settings", ["tip","opactiy"])` → `Unknown{suggestion:Some("opacity")}`.
    - `["showdelay"]` → `Number{0..4000}`.
    - `["modify","remove","duplicate"]` → Known.
    - `["exclude","where"]` → Known (Expr).
  - **`suggest_threshold`:**
    - `suggest("opactiy", ["opacity","radius"])` → `Some("opacity")`.
    - `suggest("xyz", ["opacity"])` → `None`.

- [ ] **Step 2: Run them to make sure they fail.** `cargo test -p nss-model --test schema` → FAIL.

- [ ] **Step 3: Implement `schema.rs`** as `static` tables transcribed from reference §3 (settings),
  §4 (theme) and §5 (properties).
  - **Theme states:** each state family (`item.text|back|border`, `symbol`, `symbol.chevron|
    checkmark|bullet`) is listed with `normal`, `normal.disabled`, `normal-disabled`, `select`,
    `select.disabled` and `select-disabled`. The family key itself is also a value.
  - **Ranges** are inclusive.
  - **Expressions:** keys taking expressions use `Expr`; keys whose reference type is unclear use
    `Any`.
  - **Groups:** a path that is a strict prefix of a known path, and not itself a value, is `Group`.
  - **`suggest`:** `strsim::damerau_levenshtein`, accepting distance ≤ 2 and < half the word's length.
    Ties go to the first candidate.
  - **Separators** accept `where mode type vis pos menu col`.

- [ ] **Step 4: Run the tests.** `cargo test -p nss-model --test schema` → PASS.

- [ ] **Step 5: Commit** — `feat(model): property and section-key schema from the reference`.

---

### Task 6: Diagnostics

**Files:**
- Create: `crates/nss-model/src/diagnostics.rs`.
- Modify: `crates/nss-model/src/lib.rs`.
- Test: `crates/nss-model/tests/diagnostics.rs`.

**Interfaces:**
- Consumes: `schema::*`, `literal::literal_value`, `flatten_project`, `Project`, `Entry::props`.
- Produces:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
  pub enum Severity { Error, Warning, Info }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum DiagCode { Parse, UnknownProperty, UnknownKey, NotAllowedOnEntry, OutOfRange, MissingRequired,
                      BadTypeList, DuplicateImage, Legacy, MissingImport, UnresolvedImport }
  #[derive(Debug, Clone)]
  pub struct Diagnostic { pub file: PathBuf, pub range: TextRange, pub severity: Severity,
                          pub code: DiagCode, pub message: String, pub suggestion: Option<String> }
  pub fn check_file(path: &Path, root: &Root, errors: &[SyntaxError]) -> Vec<Diagnostic>
  pub fn check_project(project: &Project) -> Vec<Diagnostic>   // sorted by (file, range.start)
  ```

- [ ] **Step 1: Write the failing tests.** Each case is one small source string and the expected
  `(code, severity, message substring, suggestion)`:
  - `item(titel='a')` → `UnknownProperty`, Warning, `unknown property 'titel'`, `Some("title")`.
  - `modify(find='x' cmd='y')` → `NotAllowedOnEntry`, Warning, `'cmd' is not allowed on modify`.
  - `item(cmd='x')` → `MissingRequired`, Warning, `item needs title or image`.
  - `modify(title='x')` → `MissingRequired` (`needs find or where`).
  - `remove(title='x')` → `MissingRequired` (`needs find or where`).
  - `modify(find='x')` → `MissingRequired`, `modify needs a change besides find/where`. Reference §5
    says modify needs ≥2 properties.
  - `item(title='a' image=x image=y)` → `DuplicateImage`, Error, on the second `image`.
  - `item(title='a' type='file|dirr')` → `BadTypeList`, `Some("dir")`.
  - `item(title='a' type=sel.type)` → `BadTypeList`, `type must be a literal`.
  - `item(title='a' checked=5)` → `OutOfRange`, `checked must be 0–2`.
  - `static{ }` → `Legacy`, Warning, `legacy 'static' block is ignored by Shell 1.9.18`.
  - `import theme 'x.nss'` → `Legacy`.
  - `item(title='a'` → `Parse`, Error.
  - Project-level (tempdir):
    - **`missing_import`:** `import 'nope.nss'` → `MissingImport`, Warning, at the import's range.
    - **`theme_typo_in_partial`:** `theme{ import 'p.nss' }` with `p.nss` = `item.radios = 1` →
      `UnknownKey`, reported in **p.nss**, with `Some("radius")`.
    - **`theme_range`:** `theme.item.radius = 9` → `OutOfRange`.
    - **`unreachable_file_still_checked`:** a non-imported `x.nss` with `item(titel='a')` →
      `UnknownProperty`.
    - **`real_configs_have_no_false_positives`:** `check_project` on copies of the `user` and
      `upstream` fixtures has no diagnostic with code `UnknownKey`, `UnknownProperty` or
      `NotAllowedOnEntry`, and none with severity Error. The test prints every diagnostic on
      failure.

- [ ] **Step 2: Run them to make sure they fail.** `cargo test -p nss-model --test diagnostics` → FAIL.

- [ ] **Step 3: Implement `check_file`.**
  - Parse errors → `Parse`.
  - **Per entry** (recursively, through menu bodies):
    - unknown props, with a suggestion over all canonical names and aliases;
    - props not allowed on the entry kind;
    - required props;
    - duplicate `image`;
    - the `type` literal grammar (`|`-separated names with an optional `~`/`-` prefix, checked
      against `TYPE_NAMES`);
    - numeric ranges, only when `literal_value` is `Number`.
  - **Legacy:** a `Section` whose first key piece is `shell static dynamic images variables`, or an
    `import` followed by an identifier other than `lang`/`loc`.

- [ ] **Step 4: Implement `check_project`.**
  - `check_file` for every file.
  - `MissingImport` for each edge with `!exists`; `UnresolvedImport` (Info) for each unresolved
    import.
  - Section keys for `settings` and `theme`, via `flatten_project` for reachable files and via
    `flatten` on the file alone for unreachable files. Each `UnknownKey`/`OutOfRange` is reported
    in the assignment's own file, at its range.
  - Sort the result.

- [ ] **Step 5: Run the `nss-model` tests.** `cargo test -p nss-model` → all pass. If the
  false-positive test fails, fix the schema; don't loosen the test.

- [ ] **Step 6: Commit** — `feat(model): schema-driven diagnostics with typo suggestions`.

---

### Task 7: Outline

**Files:**
- Create: `crates/nss-model/src/outline.rs`.
- Modify: `crates/nss-model/src/lib.rs`.
- Test: `crates/nss-model/tests/outline.rs`.

**Interfaces:**
- Produces:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum OutlineKind { Item, Menu, Separator, Modify, Remove, Section, Assign, Variable, Image, Import, Error }
  #[derive(Debug, Clone)]
  pub struct OutlineNode { pub kind: OutlineKind, pub label: String, pub file: PathBuf,
                           pub range: TextRange, pub children: Vec<OutlineNode> }
  #[derive(Debug, Clone, Default)]
  pub struct ProjectOutline { pub menus: Vec<OutlineNode>, pub rules: Vec<OutlineNode>,
                              pub variables: Vec<OutlineNode>, pub images: Vec<OutlineNode>,
                              pub theme: Vec<OutlineNode>, pub settings: Vec<OutlineNode> }
  pub fn file_outline(path: &Path, root: &Root) -> Vec<OutlineNode>
  pub fn project_outline(project: &Project) -> ProjectOutline
  ```

- [ ] **Step 1: Write the failing tests.**
  - **`labels`:**
    - `item(title='&Copy')` → `"&Copy"`.
    - `item(title=title.more_options)` → `"title.more_options"`.
    - `item(image=\uE10F)` → `"\uE10F"`. With no title, the image text is used.
    - `separator` → `"separator"`.
    - `modify(find='send to' menu=…)` → `"modify: send to"`.
    - `remove(where=sel.count>1)` → `"remove: sel.count>1"`.
    - `$x = 1` → `"$x"`.
    - `@a, b = …` → `"@a, b"`.
    - `theme{…}` → `"theme"`.
    - `settings.tip.enabled = 1` → `"settings.tip.enabled"`.
    - `import 'imports/x.nss'` → `"import imports/x.nss"`.
    - Labels longer than 60 characters end with `…`.
  - **`menu_children_and_ranges`:** a menu's `children` are its body entries. Each `range` is the
    entry's syntax range, without attached comments.
  - **`project_outline_on_user_fixture`:**
    - `menus` contains a node labelled `&Develop` from `imports/develop.nss`, whose children
      include `editors` and `git`.
    - `rules` is non-empty, and every rule node's `file` ends with `modify.nss` or the file that
      declares it.
    - `theme` includes nodes from `imports/theme.nss` and `themes/catppuccin-macchiato-blue.nss`,
      and none from `catppuccin-mocha-blue.nss`.

- [ ] **Step 2: Run them to make sure they fail.** `cargo test -p nss-model --test outline` → FAIL.

- [ ] **Step 3: Implement.**
  - **Labels:** use `literal_value` for strings. Otherwise use the value text with whitespace
    collapsed.
  - **`project_outline`:**
    - Walks from `shell.nss` in import order, using the same resolver and cycle guard as
      `flatten_project`.
    - A top-level import splices the target file's nodes in place. An import inside a menu body
      splices them as children of that menu.
    - Files not reachable are not in the project outline; `file_outline` still shows them.

- [ ] **Step 4: Run the tests.** `cargo test -p nss-model --test outline` → PASS.

- [ ] **Step 5: Commit** — `feat(model): file and project outline`.

---

### Task 8: `nss-editor` crate, `Document` and undo history

**Files:**
- Create: `crates/nss-editor/Cargo.toml`, `crates/nss-editor/src/lib.rs`,
  `crates/nss-editor/src/document.rs`, `crates/nss-editor/src/main.rs` (a placeholder `fn main`;
  Task 11 replaces it).
- Test: `crates/nss-editor/tests/document.rs`.

**Interfaces:**
- Consumes: `SourceFile`, `Encoding`, `Root::parse`, `TextEdit`, `apply_edits`, `EditError`.
- Produces:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum EditKind { Typing, Other }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum DiskChange { Unchanged, Reloaded, Conflict }
  pub struct Parsed { pub root: Root, pub errors: Vec<SyntaxError>, pub version: u64 }
  pub struct Document { /* path, encoding, text, saved, history, version, parsed */ }
  impl Document {
      pub fn from_source(sf: &SourceFile) -> Self
      pub fn path(&self) -> &Path
      pub fn text(&self) -> &str
      pub fn version(&self) -> u64                  // +1 on every text change
      pub fn is_dirty(&self) -> bool                // text != saved
      pub fn set_text(&mut self, new: String, kind: EditKind, now: Instant)
      pub fn apply(&mut self, edits: &[TextEdit], now: Instant) -> Result<(), EditError>
      pub fn undo(&mut self) -> bool
      pub fn redo(&mut self) -> bool
      pub fn save(&mut self) -> io::Result<()>
      pub fn on_disk_change(&mut self, disk: String) -> DiskChange
      pub fn reload(&mut self, disk: String)
      pub fn parsed(&mut self) -> &Parsed           // reparses only if version changed
  }
  ```
  Cargo: `[lib]` plus `[[bin]] name = "nss-editor"`. Dependencies: `nss-syntax`, `nss-model`,
  `eframe = "0.38"`, `notify = "9"`, `rfd = "0.18"`, `similar = "3"`, `serde = { version = "1",
  features = ["derive"] }`, `serde_json = "1"`. Dev-dependencies: `tempfile = "3"` and
  `egui_kittest = { version = "0.38", default-features = false }`.

- [ ] **Step 1: Write the failing tests** (`tests/document.rs`, with `Instant`s built from a fixed
  base plus offsets).
  - **`typing_coalesces_within_one_second`:**
    - `set_text` "a", "ab", "abc" at 0/300/600 ms, Typing.
    - One `undo` gets back the original. `redo` gets back "abc".
  - **`typing_after_pause_is_new_step`:** edits at 0 ms and 1500 ms → two undo steps.
  - **`apply_is_its_own_step`:** Typing then `apply` → undo removes only the applied edit.
  - **`dirty_tracks_saved_text`:** an edit makes it dirty, and undoing back to the saved text makes
    it clean.
  - **`save_preserves_bom_and_clears_dirty`:**
    - Load a BOM fixture copy, edit and save.
    - The bytes start with `EF BB BF`, and `is_dirty()` is false.
  - **`own_save_echo_is_unchanged`:** after `save`, `on_disk_change(<saved text>)` → `Unchanged`, with
    no new undo step.
  - **`clean_file_reloads_silently_and_undo_restores`:**
    - On a clean doc, `on_disk_change("new")` → `Reloaded`, and the text is "new".
    - `undo` → the previous text (now dirty).
  - **`dirty_file_conflicts`:** on a dirty doc, `on_disk_change("other")` → `Conflict`, and the text is
    unchanged.
  - **`parsed_is_lazy`:** two `parsed()` calls without an edit return the same `version`.
  - **`history_is_bounded`:** 600 `Other` edits → at most 500 undo steps.

- [ ] **Step 2: Run them to make sure they fail.** `cargo test -p nss-editor --test document` → FAIL.

- [ ] **Step 3: Implement `document.rs`.**
  - History is snapshot-based: undo and redo stacks of full `String`s, capped at 500 steps
    (oldest dropped).
  - Typing coalesces with the previous step when both are `Typing` and less than 1000 ms apart.
  - `reload` pushes an undo step and sets `saved = disk`.
  - **`on_disk_change`:**
    - `disk == saved` → `Unchanged`.
    - `disk == text` → `saved = disk`, `Unchanged`.
    - Clean → `reload` → `Reloaded`.
    - Otherwise → `Conflict`.

- [ ] **Step 4: Run the tests and build the workspace.** `cargo test -p nss-editor` → PASS. `cargo build --workspace` links.

- [ ] **Step 5: Commit** — `feat(editor): Document with snapshot undo, save and disk-change rules`.

---

### Task 9: Workspace, file watching, recent projects

**Files:**
- Create: `crates/nss-editor/src/workspace.rs`, `src/watcher.rs`, `src/recent.rs`.
- Test: `crates/nss-editor/tests/workspace.rs`.

**Interfaces:**
- Consumes: `Document`, `Project::{open,set_text,insert_file,remove_file}`, `check_project`, `project_outline`.
- Produces:
  ```rust
  // workspace.rs
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum FsChange { Modified(PathBuf), Created(PathBuf), Removed(PathBuf) }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum ConflictKind { Modified, Deleted }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Resolution { Reload, KeepMine }
  pub const REFRESH_DELAY: Duration = Duration::from_millis(150);
  pub struct Workspace { /* project, docs: BTreeMap<PathBuf, Document>, diagnostics, outline, pending */ }
  impl Workspace {
      pub fn open(root: &Path) -> io::Result<Workspace>
      pub fn root(&self) -> &Path
      pub fn files(&self) -> impl Iterator<Item = &Path>
      pub fn is_reachable(&self, path: &Path) -> bool
      pub fn doc(&self, path: &Path) -> Option<&Document>
      pub fn doc_mut(&mut self, path: &Path) -> Option<&mut Document>
      pub fn edited(&mut self, now: Instant)                 // call after any doc text change
      pub fn tick(&mut self, now: Instant) -> bool           // refresh if pending and ≥150 ms quiet
      pub fn refresh(&mut self)                              // sync texts → project, recompute diags + outline
      pub fn diagnostics(&self) -> &[Diagnostic]
      pub fn outline(&self) -> &ProjectOutline
      pub fn save(&mut self, path: &Path) -> io::Result<()>
      pub fn save_all(&mut self) -> Vec<(PathBuf, io::Error)>
      pub fn dirty_files(&self) -> Vec<PathBuf>
      pub fn handle_fs_change(&mut self, change: FsChange)   // reads disk; may queue a conflict
      pub fn conflicts(&self) -> &[(PathBuf, ConflictKind)]
      pub fn resolve(&mut self, path: &Path, r: Resolution)
  }
  // watcher.rs
  pub fn watch_dirs(ws: &Workspace) -> BTreeSet<PathBuf>
  pub struct Watcher { /* notify::RecommendedWatcher + Receiver */ }
  impl Watcher {
      pub fn new(dirs: &BTreeSet<PathBuf>, wake: impl Fn() + Send + Sync + 'static) -> notify::Result<Watcher>
      pub fn poll(&self) -> Vec<FsChange>                    // drained, deduplicated, *.nss only
  }
  // recent.rs
  pub fn config_dir() -> Option<PathBuf>                     // %APPDATA%\nss-editor
  pub fn load_recent(dir: &Path) -> Vec<PathBuf>
  pub fn push_recent(dir: &Path, project: &Path) -> io::Result<Vec<PathBuf>>   // most recent first, max 10, deduped case-insensitively
  ```

- [ ] **Step 1: Write the failing tests** (`tempfile` copies of the user fixture).
  - **`tick_debounces`:** `edited(t0)`; `tick(t0+100ms)` → false; `tick(t0+150ms)` → true; the
    diagnostics reflect the edit (introduce `item(titel='x')` → one `UnknownProperty`).
  - **`own_save_is_not_an_external_change`:** edit, `save`, then
    `handle_fs_change(Modified(path))` → no conflict; the text is unchanged; undo depth is unchanged.
  - **`external_change_on_clean_file_reloads`:** write to disk, then `handle_fs_change(Modified)` →
    the doc text equals the disk; no conflict.
  - **`external_change_on_dirty_file_conflicts`:**
    - edit, then write different text to disk, then `handle_fs_change` →
      `conflicts() == [(path, Modified)]`;
    - `resolve(KeepMine)` → the text is kept and still dirty;
    - repeat, then `resolve(Reload)` → the text equals the disk, and undo restores mine.
  - **`deleted_file`:**
    - clean + `Removed` → the doc is closed, and the file is gone from `files()`;
    - dirty + `Removed` → conflict `Deleted`; `KeepMine` keeps it (a save recreates the file).
  - **`created_file_joins_project`:** create `imports/new.nss` and `Created(path)` → in `files()`.
    After `import 'imports/new.nss'` is added to `shell.nss` and a refresh, `is_reachable` is true.
  - **`watcher_reports_modification`:** a real `Watcher` on the temp project; modify `shell.nss` →
    `poll()` (retried for up to 2 s) contains `Modified(<that path>)`.
  - **`watcher_sees_change_through_junction`:**
    - Real files live in `dots/imports/`, and `proj/imports` is a junction to them (`mklink /J`, no
      privilege needed; the approach of Plan 1's junction test).
    - Modifying `dots/imports/x.nss` yields `Modified(proj/imports/x.nss)`.
    - `Workspace::save` of that doc writes through the junction, which remains a junction.
  - **`recent_list`:** push A, B, then A → `[A, B]`. Pushing 12 projects keeps 10.

- [ ] **Step 2: Run them to make sure they fail.** `cargo test -p nss-editor --test workspace` → FAIL.

- [ ] **Step 3: Implement.**
  - **`refresh`:**
    - Copy every dirty-or-changed doc text into the project with `Project::set_text`, then run
      `check_project` and `project_outline`.
    - Parse diagnostics come from each doc's `parsed()`, so they are not computed twice.
  - **`handle_fs_change`:**
    - Reads the file with `SourceFile::load`. An unreadable file is ignored; the next event retries.
    - Routes the text through `Document::on_disk_change` and queues a refresh.
  - **`watch_dirs`:** the root plus the parent directory of every file, as listed paths (not
    canonicalised), so events come back under project paths.
  - **`Watcher`:**
    - One non-recursive watch per directory.
    - Events are mapped to `FsChange`: create, modify and remove, with a rename becoming remove plus
      create. `.nss` files only.
    - Each event calls `wake`.

- [ ] **Step 4: Run the tests.** `cargo test -p nss-editor` → PASS.

- [ ] **Step 5: Commit** — `feat(editor): workspace with debounced refresh, external changes and file watching`.

---

### Task 10: Syntax highlighting and offset conversion

**Files:**
- Create: `crates/nss-editor/src/highlight.rs`.
- Test: `crates/nss-editor/tests/highlight.rs`.

**Interfaces:**
- Produces:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum TokenClass { Plain, Comment, String, Number, Color, Keyword, Property, Key, Variable, Operator, Punct, Error }
  pub fn classify(root: &Root) -> Vec<(TextRange, TokenClass)>   // one per token, in order, covers every byte
  pub struct HighlightTheme { /* egui::Color32 per class + underline colors */ }
  impl HighlightTheme { pub fn dark() -> Self; pub fn light() -> Self }
  pub fn layout_job(text: &str, classes: &[(TextRange, TokenClass)], diags: &[(TextRange, Severity)],
                    theme: &HighlightTheme, font: egui::FontId) -> egui::text::LayoutJob
  pub struct Highlighter { /* last (text hash, diag hash) → LayoutJob */ pub computations: usize }
  impl Highlighter { pub fn job(&mut self, text: &str, diags: &[(TextRange, Severity)],
                                theme: &HighlightTheme, font: egui::FontId) -> egui::text::LayoutJob }
  pub fn byte_to_char(text: &str, byte: usize) -> usize   // clamps to text.len(), floors to a boundary
  pub fn char_to_byte(text: &str, ch: usize) -> usize     // clamps to text.len()
  ```

- [ ] **Step 1: Write the failing tests.**
  - **`classes_cover_every_byte`:** for every fixture, the class ranges are contiguous from 0 to
    `text.len()`.
  - **`classes_by_role`** in `item(title='a' cmd=x) // c\nsettings{ tip.enabled=1 }\n$v=@sel.name`:
    - `item` and `settings` → Keyword;
    - `title` and `cmd` → Property;
    - `tip`, `.` and `enabled` inside `KEY_PATH` → Key;
    - `'a'` → String;
    - `// c` → Comment;
    - `1` → Number;
    - `$v` → Variable.
  - **`stale_diagnostic_ranges_are_clamped`:** `layout_job` with diagnostics `10..999` on a
    5-byte text, and one splitting `é`, does not panic. The job's text equals the input.
  - **`underline_marks_diagnostic`:** the section covering a Warning range has a non-empty
    `underline` stroke; other sections have none.
  - **`highlighter_caches`:**
    - `job` twice with the same text and diagnostics → `computations == 1`.
    - Changed text → 2.
  - **`byte_char_round_trip`:** in `"äö😀x"`:
    - `char_to_byte(byte_to_char(b)) == b` for every char boundary `b`;
    - `byte_to_char(5)` (inside the emoji) floors to the emoji's start.

- [ ] **Step 2: Run them to make sure they fail.** `cargo test -p nss-editor --test highlight` → FAIL.

- [ ] **Step 3: Implement.**
  - **`classify`** walks `root.syntax().descendants_with_tokens()` tokens and classifies by token
    kind plus parent node kind:
    - IDENT as the first token of an entry node, `import`, `if/else/for/foreach`, and the constants
      in reference §1 → Keyword;
    - IDENT in `PROP_NAME` → Property;
    - tokens in `KEY_PATH` → Key;
    - `$`/`@` names in `VAR_DECL`/`IMAGE_NAMES`/`NAME_REF` with a sigil → Variable.
  - **`layout_job`:**
    - Splits sections at both class and clamped diagnostic boundaries.
    - Underlines are `Stroke(1.5, red)` for Error, `amber` for Warning and `blue` for Info.
  - **`Highlighter`** hashes the text and diagnostics with `std::hash`, and recomputes (parse +
    classify + layout) only on a change.

- [ ] **Step 4: Run the tests.** `cargo test -p nss-editor --test highlight` → PASS.

- [ ] **Step 5: Commit** — `feat(editor): token classification, highlighted layout jobs, offset conversion`.

---

### Task 11: App shell: panels, tabs, editor, save, close

**Files:**
- Create: `crates/nss-editor/src/app.rs`, `src/ui/{mod,menu_bar,file_tree,tabs,editor,status}.rs`;
  replace `src/main.rs`.
- Test: `crates/nss-editor/tests/ui_shell.rs`.

**Interfaces:**
- Consumes: `Workspace`, `Watcher`, `watch_dirs`, `recent::*`, `Highlighter`, `byte_to_char`/`char_to_byte`.
- Produces:
  ```rust
  pub struct App { /* ws: Option<Workspace>, watcher, tabs: Vec<PathBuf>, active: Option<PathBuf>,
                      selection: Option<Selection>, pending_cursor: Option<(PathBuf, usize)>, dialogs, recent, highlighter */ }
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct Selection { pub file: PathBuf, pub range: TextRange }
  impl App {
      pub fn new(project: Option<PathBuf>, config_dir: Option<PathBuf>) -> App
      pub fn open_project(&mut self, root: &Path) -> io::Result<()>
      pub fn open_file(&mut self, path: &Path)              // opens/activates a tab
      pub fn active(&self) -> Option<&Path>
      pub fn workspace(&self) -> Option<&Workspace>
      pub fn selection(&self) -> Option<&Selection>
      pub fn cursor_byte(&self) -> Option<usize>            // active tab's cursor, as a byte offset
      pub fn set_cursor_byte(&mut self, byte: usize)        // active tab; applied on the next frame
      pub fn show(&mut self, ui: &mut egui::Ui)             // the whole UI; no eframe::Frame needed
  }
  impl eframe::App for App { fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) { self.show(ui) } }
  ```

- [ ] **Step 1: Write the failing UI smoke tests** (`tests/ui_shell.rs`, `egui_kittest::Harness::new_ui_state(|ui, app: &mut App| app.show(ui), app)` on a tempdir copy of the user fixture).
  - **`file_tree_opens_tab`:** clicking the label `develop.nss` in the tree → `app.active()` ends
    with `develop.nss`, and a tab labelled `develop.nss` exists.
  - **`typing_marks_dirty_and_ctrl_s_saves`:**
    - Focus the editor and type `x`. The tab label becomes `develop.nss ●`.
    - Ctrl+S → the file on disk contains the edit, and the label has no `●`.
  - **`ctrl_z_uses_document_history`:** type, then Ctrl+Z → the text equals the original. egui's
    internal TextEdit undo is not used.
  - **`close_with_dirty_asks`:**
    - A viewport close request with a dirty doc shows a dialog with the buttons `Save all`,
      `Discard` and `Cancel`.
    - `Cancel` keeps the app open.
  - **`unknown_folder_shows_error`:** `open_project` on a folder without `shell.nss` → `Err`, and
    the UI shows the error text in the status bar.

- [ ] **Step 2: Run them to make sure they fail.** `cargo test -p nss-editor --test ui_shell` → FAIL.

- [ ] **Step 3: Implement the layout** (spec §6, without the preview, which is Plan 3).
  - **Menu bar:**
    - File: Open folder… (rfd), Recent ▸, Save Ctrl+S, Save all Ctrl+Shift+S, Exit.
    - Edit: Undo Ctrl+Z, Redo Ctrl+Y / Ctrl+Shift+Z.
    - View: toggle the left, right and bottom panels.
  - **Left `SidePanel`:**
    - The file tree, grouped by folder.
    - Files not reachable from `shell.nss` are greyed, and dirty files carry `●`.
    - The outline goes in a slot that Task 12 fills.
  - **`CentralPanel`:**
    - A tab bar.
    - A `TextEdit::multiline` with `code_editor()` and a layouter backed by `Highlighter`.
  - **Bottom:** a status bar showing the project path, `●` count and last error.
  - **Shortcuts:**
    - Consume Ctrl+Z, Ctrl+Y and Ctrl+Shift+Z with `ui.input_mut(|i| i.consume_shortcut(..))`
      **before** drawing the TextEdit, and route them to `Document::undo`/`redo`.
    - Every frame, after the TextEdit changes the buffer: `Document::set_text(.., Typing, now)`,
      then `ws.edited(now)`.
  - **Each frame:** `ws.tick(now)`; drain `watcher.poll()` into `handle_fs_change`. While a refresh is
    pending, call `request_repaint_after(REFRESH_DELAY)`.
  - **Close:** on `ui.ctx().input(|i| i.viewport().close_requested())` with dirty docs, send
    `ViewportCommand::CancelClose` and show the dialog.
  - **`main.rs`:** `eframe::run_native("NSS Editor", …, Box::new(|_cc| Ok(Box::new(App::new(arg1,
    recent::config_dir())))))`, where `arg1` is the first CLI argument (an optional project folder).
    On open, push to the recent list.

- [ ] **Step 4: Run the tests.** `cargo test -p nss-editor` → PASS.

- [ ] **Step 5: Run the app by hand.** `cargo run -p nss-editor -- crates/nss-syntax/tests/fixtures/user`
  (on a copy). Check:
  - the window opens and the tree lists 12 files;
  - typing in `images.nss` (110 KB) is responsive in `--release`;
  - the commented-out themes are greyed.

  Record what you observed in the report.

- [ ] **Step 6: Commit** — `feat(editor): app shell with file tree, highlighted editor tabs, save and close prompt`.

---

### Task 12: Outline, problems, inspector placeholder, selection sync, conflict prompt

**Files:**
- Create: `crates/nss-editor/src/ui/{outline,problems,inspector,conflict}.rs`.
- Modify: `crates/nss-editor/src/app.rs`.
- Test: `crates/nss-editor/tests/ui_sync.rs`.

**Interfaces:**
- Consumes: `Workspace::{outline, diagnostics, conflicts, resolve}`, `entry_at`, `Entry::props`, `similar::TextDiff`.
- Produces:
  ```rust
  impl App {
      pub fn select(&mut self, sel: Selection)   // opens the file, sets pending_cursor = range.start, scrolls
  }
  ```

- [ ] **Step 1: Write the failing UI tests** (`tests/ui_sync.rs`).
  - **`outline_click_selects_and_moves_cursor`:**
    - Click the outline label `&Develop`.
    - `app.active()` ends with `develop.nss`.
    - `app.selection().range` equals the menu's range.
    - `app.cursor_byte() == Some(range.start)`.
  - **`cursor_selects_outline_entry`:**
    - `select` the `&Develop` menu, then `set_cursor_byte` to the byte offset of the `g` in
      `title='git'`, then run a frame.
    - The outline row `git` is rendered selected (`Harness` query for a selected node), and the
      inspector header shows `menu  "git"`.
  - **`problem_click_jumps`:**
    - Write `item(titel='x')` into `shell.nss` and wait out the debounce.
    - The problems panel shows `unknown property 'titel'`.
    - Clicking it → the cursor is at that property.
  - **`outline_click_places_cursor_after_non_ascii`:**
    - A file whose first line is `// äöü 😀`, followed by `item(title='x')`.
    - Selecting the item puts `cursor_byte()` exactly on `i`.
  - **`conflict_prompt_reload_keep_diff`:**
    - Dirty a doc, change the file on disk, call `handle_fs_change`.
    - A dialog shows `Reload`, `Keep mine` and `View diff`.
    - `View diff` shows a unified diff containing the disk line.
    - `Keep mine` closes the dialog and keeps the text.

- [ ] **Step 2: Run them to make sure they fail.** `cargo test -p nss-editor --test ui_sync` → FAIL.

- [ ] **Step 3: Implement.**
  - **Outline (left, under the tree):**
    - A Project/File toggle.
    - Project mode shows the `ProjectOutline` groups ("menus", "modify rules (N)", "variables (N)",
      "images (N)", "theme", "settings") as `CollapsingHeader`s.
    - File mode shows `file_outline` of the active doc.
    - Clicking a row → `select`. The row whose range equals the selection is highlighted, and its
      parents are opened.
  - **Text → selection:** when the cursor byte changes, `entry_at(parsed root, cursor)` sets the
    selection (file and range) without moving the cursor.
  - **Problems (bottom panel above the status bar):** rows `file:line:col  severity  message
    (did you mean 'x'?)`. Clicking a row → `select` on the diagnostic range.
  - **Inspector (right panel):** a read-only placeholder until Plan 4.
    - The selected entry's `kind_name`, label and a `name = value` grid of its props, with bare
      props shown as `name` (flag).
    - The line "Forms arrive in Plan 4."
  - **Conflict prompt:** a modal for the first queued conflict, with the buttons `Reload`, `Keep
    mine` and `View diff`. The diff is `similar::TextDiff::from_lines(mine, disk).unified_diff()`
    in a scroll area.
  - **Diagnostic hover:** on the editor's response, when hovered, map the pointer to a char with
    the galley's `cursor_from_pos`, convert it to bytes, and show `on_hover_text` with the messages
    of the diagnostics covering that byte. Checked by hand in Step 5.
  - **Cursor placement:** convert `pending_cursor` bytes → chars with `byte_to_char`, then set it
    with `TextEditState::cursor.set_char_range` and `scroll_to_rect` before the TextEdit is drawn.

- [ ] **Step 4: Run the whole workspace.** `cargo test --workspace` → all pass;
  `cargo clippy --workspace --all-targets -- -D warnings` → clean; `cargo fmt --check` → clean.

- [ ] **Step 5: Run the app by hand.** Using the user fixture copy, check:
  - clicking `git` in the outline jumps to `develop.nss` line 26;
  - typing `titel=` shows a problem within about 150 ms;
  - editing the file in another editor while it's dirty shows the conflict prompt.

  Record what you observed.

- [ ] **Step 6: Commit** — `feat(editor): outline, problems, inspector placeholder, selection sync, conflict prompt`.

---

## Self-review notes

- **Spec coverage:**
  - §5.1 undo shared by form and text: Tasks 8 and 11.
  - §5.2 external changes: Tasks 8 and 9 (logic) and 12 (prompt).
  - §5.2 imports and missing imports: Tasks 4 and 6.
  - §6 left, center and right panels and selection everywhere: Tasks 11 and 12. The preview canvas
    is Plan 3.
  - §6.2 highlighting, underlines and the 150 ms debounce: Tasks 10 and 11. Diagnostic hover: Task 12.
  - §8 diagnostics: Task 6, except missing *image files*. Those need the evaluator to resolve
    `@app.dir` and similar, so they move to Plan 3.
  - The recent-projects list (§5.2): Task 9.
  - New and copy project, active project, export and Apply: Plan 6.
- **Carried from Plan 1:**
  - `literal_value` and the round-trip property: Task 2.
  - `Entry::prop`/`props` and `entry_at`: Task 2.
  - Container checks: Task 3.
  - `prop_list` recovery: Task 1.
  - `apply_edits` overlap guard: Task 3.
  - The two-file move with an identity check: Task 3.
