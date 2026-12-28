# Plan 3: Evaluator and live preview (implementation plan)

> This is a record of the work as it was done. What holds now is in the [status](../status.md).

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A live, theme-styled preview of the context menu that the user's real config would produce,
for a chosen simulated right-click ("scenario"). Hovering opens submenus. Clicking an item selects
its source entry everywhere.

**Architecture:**
- **`nss-eval` (new crate, no GUI):**
  - `Value`, and an `Evaluator` over Plan 1's expression CST.
  - String interpolation.
  - All namespaces.
  - A `Scenario` (the simulated right-click) and a `System` trait for read-only real-system
    queries.
  - Step and time caps.
  - Side-effecting functions never run.
- **`nss-preview` (new crate, no GUI):**
  - The system-items table (TOML data).
  - `type`/`mode`/`find`/`in` matching.
  - The menu pipeline (spec §7.3): a `MenuTree`.
  - Theme resolution (`ResolvedTheme`).
  - Layout into an egui-free `DrawList`, measured through a `TextMeasure` trait.
  - Mapping image values to `IconSource`.
- **`nss-editor`:**
  - Platform pieces: system font lookup, SVG rasterising, exe/ico icon extraction, a texture cache.
  - The preview panel: scenario bar, painter, hover submenus, click-to-select.
  - Outline greying with reasons.
  - An inspector "Preview" section.

**Tech Stack:**
- From Plans 1–2: Rust 2024, toolchain 1.100 `x86_64-pc-windows-gnu`, rowan 0.16, eframe, egui
  and egui_kittest 0.38, linking with `rust-lld`.
- New: `toml`, `serde` (derive), `regex`, `resvg` (with its `tiny-skia`/`usvg`), `ttf-parser`,
  `image` (features `png` and `ico` only) and `windows-sys`.
  - For `windows-sys`, use the version already in `Cargo.lock` from winit, with features
    `Win32_UI_Shell`, `Win32_UI_WindowsAndMessaging`, `Win32_Graphics_Gdi`, `Win32_System_Registry`
    and `Win32_Foundation`.
- Pick the newest version of each new crate that builds on GNU, and record it in the task report.

**Spec:** `docs/superpowers/specs/2026-12-07-nss-editor-design.md`.
- Sections: §6 (preview and outline), §7.1–§7.4, §10 (evaluator and pipeline tests), §11.
- Language reference: `docs/reference/nss-language.md` (§1 grammar and precedence, §3–§8).
- APIs this plan builds on:
  - Plan 1 (`nss-syntax`, `nss-model`).
  - Plan 2 (`nss_model::{literal, schema, flatten_project, outline}`, `nss_editor::{App, Workspace}`).

## Global Constraints

- Everything builds and tests on the GNU toolchain. Never set `RUSTFLAGS`; keep
  `.cargo/config.toml`.
- **Nothing is ever executed.**
  - Side-effecting functions (`io.copy/move/delete/rename/write/…create`, `reg.set/delete`, `msg*`,
    `command.*`, `clipboard.set`, `input*`, `ini.set`, `app.reload/unload`, `eval` of side
    effects) return `Value::Null`. They mark the outcome `side_effect = true`.
  - No process is spawned and no file or registry value is written.
- **Read-only real-system queries go only through the `System` trait:** `path.exists`,
  `io.file.exists`, `io.dir.exists`, `io.attribute*`, `package.exists/path`, `reg.get/exists`,
  `font.exists`, `sys.var`, `user.*`/`sys.*` folders.
  - Tests use a fake `System`.
  - Path functions see a scenario path on the real disk only when `Scenario::use_real_paths` is
    true.
- **Caps:**
  - Every evaluation is capped at **100,000 steps** and **50 ms**. Exceeding either makes the
    outcome `Undetermined("evaluation limit")`.
  - Recursion depth is capped at **128**.
- **An undetermined expression never hides an item.**
  - An unknown function, wrong argument types or a runtime error make that one expression
    `Undetermined(reason)`.
  - The item is shown with `undetermined = Some(reason)`, drawn as a dashed outline.
- **The language is case-insensitive.** Identifiers, namespace members, ids, constants and `type`
  names compare with ASCII case folding.
  - Plan decision: string `==` and `!=` also compare **case-insensitively**, like `str.equals`.
- **The preview logic is GUI-free.** `nss-eval` and `nss-preview` must not depend on egui, eframe
  or windows-sys. Platform work lives in `nss-editor`.
- **Text stays the single source of truth.** The preview is derived from the project after each
  debounced refresh (150 ms), and never writes files.
- **Nothing on the UI thread may panic.**
  - Clamp ranges, and use `get` instead of indexing on user data.
  - Malformed numbers, colors and images become `Undetermined` or a placeholder.
- **Install-relative paths:** `app.dir` resolves to the detected install folder (default
  `C:\Program Files\Nilesoft Shell`). Paths in configs are never rewritten.

## Review Focus

These are failure modes the spec implies but feature tests don't exercise. Each gets a test in the
named task.

1. **Runaway expressions.** Examples: `for(i=0, 1, i+=1)`, a string doubling in a loop, deep
   nesting. Each must end within the caps with `Undetermined("evaluation limit")`, and the rest of
   the menu still renders. Covered in Task 2 (`runaway_expressions_are_capped`).
2. **One bad expression must not hide items or break other items.** Example: an item whose `where`
   calls an unknown function. It must render with a dashed outline and the reason, and siblings
   must be unaffected. Covered in Task 7 (`undetermined_where_shows_item_dashed`).
3. **Fake scenario paths must never touch the disk.** With "use real path" off, `path.exists(sel.path)`
   on a fake or non-ASCII path is false and makes no filesystem call. With it on, it reaches the
   `System`. Covered in Task 5 (`fake_paths_never_reach_system`).
4. **Typing a syntax error must not blank the preview.** A file with parse errors makes the preview
   use that file's last error-free text, with a "showing last good version" note. Covered in
   Task 11 (`parse_error_keeps_last_good_preview`).
5. **The theme font isn't installed, or is named differently.** `font.name = "JetBrainsMono NF"`
   must match installed families by family, typographic family or full name. A missing font falls
   back to Segoe UI with a note, never a panic or tofu-only text. Covered in Task 10
   (`font_lookup_matches_family_aliases_and_falls_back`).

---

### Task 1: Standalone expression parsing and interpolation segments (`nss-syntax`)

The evaluator needs to parse expression text that comes from inside strings, and to split strings
on exactly the boundaries the lexer used.

**Files:**
- Modify: `crates/nss-syntax/src/lib.rs`, `crates/nss-syntax/src/lexer.rs`,
  `crates/nss-syntax/src/parser/mod.rs`, `crates/nss-syntax/src/parser/expr.rs`.
- Test: `crates/nss-syntax/tests/interp.rs`.

**Interfaces:**
- Produces:
  - `pub fn parse_expression(text: &str) -> (SyntaxNode, Vec<SyntaxError>)`.
    - Root kind `ROOT`, holding one expression parsed with assignment allowed (statement context).
    - Trailing tokens make an `ERROR` node and an error.
    - Lossless: `node.to_string() == text`.
  - `pub fn parse_statements(text: &str) -> (SyntaxNode, Vec<SyntaxError>)`: the contents of an
    `@{…}` block, as if wrapped in `{ }`. Returns a `ROOT` whose single child is a `BLOCK_EXPR`
    synthesised without braces. Lossless.
  - `pub enum InterpSegment { Text(Range<usize>), At, Expr(Range<usize>), Block(Range<usize>), Str(Range<usize>) }`:
    - `Text` is a run of literal text.
    - `At` is the escaped `@@`.
    - `Expr` covers `@name.chain(args)[i]`, the range excluding the `@`, and also `@(expr)`, the
      range of the inner `expr`.
    - `Block` is `@{stmts}`, the inner range.
    - `Str` is the inside of `@"…"`.
    - All ranges are byte offsets into the token's text, quotes excluded.
  - `pub fn interp_segments(token_text: &str) -> Vec<InterpSegment>`: for `SQ_STRING`/`BT_STRING`
    token text. It uses the same `interpolation_len`/`group_len` scan as the lexer, shared rather
    than copied.
  - `/* */` comments inside strings are reported as `Text`; the evaluator strips them.
  - A lone `@` not followed by `@ " ( {` or an identifier is `Text`.

- [ ] **Step 1: Write failing tests** in `tests/interp.rs`:
  - `parse_expression_round_trips`: for `a.b(1)+2`, `x = y ? 1 : 2`, `sel.path.quote`, `''` and `(`,
    `to_string()` equals the input.
  - `parse_expression("1+")` has errors and does not panic.
  - `segments_cover_text`. For `'a @sel.path b @@ @(x+1) @{y=2} @"q" @ end'` the kinds are
    `[Text, Expr, Text, At, Text, Expr, Text, Block, Text, Str, Text]`.
    - Slicing the token at each range gives `"sel.path"`, `"x+1"`, `"y=2"` and `"q"`.
    - The concatenation of every range plus the `@`/`@@`/`@(`/`)`/`@{`/`}`/`@"`/`"` delimiters
      rebuilds the inner text.
  - `segments_match_lexer`. For every `SQ_STRING`/`BT_STRING` token in the 21 fixtures,
    `interp_segments` never panics. The `Expr` ranges, parsed with `parse_expression`, have no
    errors in 100% of the user fixtures. Upstream fixtures may have errors only inside
    `/* … */`-stripped text; list them in the test's allowlist.
  - `'@(dt).txt'` gives `[Expr("dt"), Text(".txt")]`, and `'@sel.path.quote'` gives one `Expr`.
- [ ] **Step 2:** `cargo test -p nss-syntax --test interp` fails (unresolved functions).
- [ ] **Step 3: Implement.**
  - Expose the expression entry on `Parser` with a `ROOT` wrapper.
  - Make the lexer's interpolation scanner return segment boundaries. The lexer itself calls the
    same function for string length, so the two cannot drift.
- [ ] **Step 4:** Run the task's tests and the whole `nss-syntax` suite, round-trip tests included.
  All pass.
- [ ] **Step 5: Commit** with `feat(syntax): standalone expression parsing and string interpolation segments`.

### Task 2: `nss-eval` core: values, operators, control flow, caps

**Files:**
- Create: `crates/nss-eval/Cargo.toml` (deps: `nss-syntax`, `nss-model`) and `src/lib.rs`,
  `src/value.rs`, `src/eval.rs`.
- Test: `crates/nss-eval/tests/core.rs`.

**Interfaces:**
- **`Value`:**
  ```rust
  pub enum Value { Null, Bool(bool), Number(f64), Str(String), Color(Rgba),
                   Array(Vec<Value>), Glyph(char), Id(String) /* lowercase id name */,
                   Icon(IconRef) }
  pub struct Rgba { pub r: u8, pub g: u8, pub b: u8, pub a: u8 }
  pub struct IconRef { pub name: String, pub args: Vec<Value> } // icon.x / icon.x(c1,c2,size)
  ```
  - Methods: `truthy(&self) -> bool` (Null, false, 0, "" and empty arrays are false),
    `as_number(&self) -> Option<f64>` (Bool → 0/1, numeric strings parse), and
    `to_text(&self) -> String`.
  - `to_text` formats numbers integral → no decimal point, a color as `#RRGGBB` or `#RRGGBBAA`, an
    array joined with `", "`, and Null as "".
  - `Rgba::parse(text: &str) -> Option<Rgba>` handles `#RGB #RGBA #RGBAA #RRGGBB #RRGGBBAA`.
- **Outcome and errors:**
  - `pub struct Outcome { pub value: Value, pub undetermined: Option<String>, pub side_effect: bool }`.
  - `pub enum EvalError { Undetermined(String), Limit }`. It is internal; `Limit` maps to the
    reason `"evaluation limit"`.
- **`Context`:** what the namespaces need. Task 2 only uses vars and functions.
  ```rust
  pub trait Context {
      fn call(&self, ev: &mut Evaluator, name: &[String], args: &[Value]) -> Result<Value, EvalError>;
      fn member(&self, ev: &mut Evaluator, name: &[String]) -> Result<Value, EvalError>; // dotted name, no args
  }
  ```
  - `name` holds lowercased segments, e.g. `["sel","file","ext"]`.
  - Return `Err(Undetermined(format!("unknown: {}", name.join("."))))` when the name is unknown.
- **`Evaluator`:**
  - `pub struct Evaluator<'c> { … }` with `new(ctx: &'c dyn Context) -> Self`.
  - `set_var(&mut self, name: &str, v: Value)` and `var(&self, name: &str) -> Option<&Value>`.
    Names are case-insensitive.
  - `mark_side_effect(&mut self)`.
  - `eval(&mut self, node: &SyntaxNode) -> Outcome`: the public entry point. It resets the step
    counter and deadline per call.
  - `eval_text(&mut self, text: &str) -> Outcome`: uses `parse_expression`. Parse errors make the
    outcome `Undetermined("syntax")`.
  - `pub(crate) fn value(&mut self, node) -> Result<Value, EvalError>`: recursive. It counts one
    step per node visited and checks the 50 ms deadline every 1,024 steps.
- **Constants:**
  - `pub const MAX_STEPS: u32 = 100_000`, `pub const TIME_LIMIT: Duration = 50 ms`,
    `pub const MAX_DEPTH: u32 = 128`.
- **Semantics:**
  - `NAME_REF` resolution order follows reference §1:
    1. A `$` sigil means a variable.
    2. Otherwise a single segment tries a **constant** (§1 list: `true/yes/ok → Bool(true)`,
       `false/no → false`, `null/nil → Null`; other words like `auto`, `none` and `bottom` →
       `Str(word)`), then a variable, then `ctx.member`.
    3. Multiple segments: if the first is `var`, read the variable. Otherwise call `ctx.member`.
  - `@` sigils and `INTERP_EXPR` are transparent.
  - `CALL_EXPR`:
    - `if(c, a, b)` is lazy: it evaluates only the taken branch, and a missing `b` gives Null.
    - `for(init, cond, body)` and `foreach(var, array, body)` run lazily with the caps.
    - `len(x)`/`length(x)` give the string length (chars) or array length.
    - `var(expr)` is a dynamic variable read.
    - `eval(str)` parses and evaluates a string.
    - Anything else evaluates its args, then calls `ctx.call`.
    - Block-statement form: a `CALL_EXPR` named `if` followed by a sibling `BLOCK_EXPR` and
      optional `ELSE_CLAUSE` inside a `BLOCK_EXPR` is an if-statement.
  - `MEMBER_EXPR` on a `Color` supports `.light(n)`, `.dark(n)`, `.invert` and `.opacity(n)`;
    `n` is a percentage 0–100. On a string, `.length` and `.len`. Anything else → Undetermined.
  - `INDEX_EXPR` works on arrays and strings (as chars). Out of range gives Null.
  - **`BIN_EXPR`:**
    - `+` concatenates if either side is a `Str`, otherwise adds numbers.
    - `- * / %` are numeric. Division or modulo by zero → Undetermined.
    - `== !=`: case-insensitive for strings, numeric for numbers, by name for Ids, and an `Id`
      compares equal to a `Str` of the same name.
    - `< <= > >=` are numeric.
    - `&& || and or` short-circuit and return a `Bool`.
    - `& | ^ << >>` work on integer-truncated numbers.
  - `PREFIX_EXPR`: `! not` → Bool, `-`, `+`, and `~` (bitwise not on i64).
  - `TERNARY_EXPR` is lazy.
  - `ASSIGN_EXPR` with `= += -=` sets the variable and returns the value.
  - `BLOCK_EXPR` evaluates its statements in order and returns the last value.
  - `ARRAY_EXPR` builds an `Array`.
  - `LITERAL`:
    - Numbers go through `literal_value`.
    - Colors go through `Rgba::parse`, and fall back to `Str` as written.
    - Glyphs become `Glyph`.
    - `DQ` strings are unescaped. Interpolated strings are handled in Task 3; until then they are
      `Undetermined("interpolation")`.

- [ ] **Step 1: Write failing tests** in `tests/core.rs`. They use a `NoCtx` whose `call`/`member`
  return unknown.
  - **Precedence quirks:**
    - `2*7%4` → `2*(7%4)` = 6.
    - `10-2-3` = 5. A repeated operator stays left-associative.
    - `10+5-3` = `10+(5-3)` = 12. `-` binds tighter than `+` (reference §1); the value is the same
      either way, so assert the tree shape too: the `BIN_EXPR(+)` has a `BIN_EXPR(-)` right child.
    - `1==1!=0` → `1==(1!=0)` → true.
  - **`=` versus `==`:**
    - `(x = 3) + x` → 6, and the variable `x` is set.
    - `x == 3` after that → true.
    - `if(x==3, 'a', 'b')` → "a".
  - **Strings and colors:**
    - `'a' == 'A'` → true.
    - `"1" + 2` → "12".
    - `#f00.opacity(50)` → `Rgba{255,0,0,128}`.
    - `#fff.dark(100)` → black.
  - **Arrays:** `[1,[2,3]][1][0]` → 2, and `len([1,2])` → 2.
  - **Short-circuit:** `false && unknown.fn()` → false, not undetermined.
  - **Unknowns:** `unknown.fn()` → undetermined, with a reason containing `unknown.fn`.
  - **Loops:** `for(i=0, i<5, s+=i)` with `s=0` gives `s` = 10.
  - `runaway_expressions_are_capped` (Review Focus 1). Each of these ends in under 500 ms with
    undetermined `"evaluation limit"`:
    - `for(i=0, 1, i+=1)`
    - `for(s='a', 1, s+=s)`
    - a 200-deep `((((…))))` nest
  - `eval_text("1+")` → undetermined "syntax".
- [ ] **Step 2:** Confirm RED (crate missing).
- [ ] **Step 3: Implement.**
  - Add the crate to the workspace.
  - String growth: `+` refuses results over 1 MiB with `Limit`.
- [ ] **Step 4:** `cargo test -p nss-eval` is GREEN. Clippy and fmt are clean.
- [ ] **Step 5: Commit** with `feat(eval): values, operators, control flow and evaluation caps`.

### Task 3: Interpolation and pure built-ins (`str`, `path`, `regex`, `color`, globals)

**Files:**
- Create: `crates/nss-eval/src/interp.rs` and `src/builtins.rs` (with `pub fn call_builtin`).
- Test: `crates/nss-eval/tests/builtins.rs`.

**Interfaces:**
- `pub(crate) fn interpolate(ev: &mut Evaluator, token_text: &str) -> Result<Value, EvalError>`. It
  walks `interp_segments`:
  - `Text` has `/* */` stripped.
  - `At` becomes `@`.
  - `Expr`/`Block`/`Str` are evaluated and joined with `to_text`.
  - `%NAME%` in `Text` is expanded through the context, via `ctx.member(&["sys","var",name])`.
    It is left as is when that returns Null or undetermined.
- `pub fn call_builtin(ev: &mut Evaluator, name: &[String], args: &[Value]) -> Option<Result<Value, EvalError>>`
  returns `None` when the name is not a pure built-in. Namespace contexts call it first.
- **Pure functions to implement** (pure means no system access):
  - **Globals:** `quote char tohex toint equal not greater less shl shr indexof random`.
    - `random` is deterministic in tests: it is seeded from 0 and documented.
    - `print` is a side effect.
    - `indexof(str, n)` returns the `pos` value Shell expects: the 1-based position of the item
      with that title. The evaluator returns `Value::Str(format!("indexof:{n}:{title}"))`, a tagged
      form the preview's `pos` resolution understands. Document this in a code comment, citing user
      `develop.nss:9`.
  - **`str.`:** `len length lower upper trim trimstart trimend start end contains equals`
    (case-insensitive; the second argument may be an array, true if any element matches)
    `find findlast replace remove sub left right padleft padright split join format repeat guid`
    (fixed GUID string in tests) `res` (→ `Undetermined("resource string")`) `null empty`.
  - **`path.`:** `name title ext parent root combine join full short quote isabsolute
    isrelative`. These are pure string operations on `\`-separated paths. `exists`, `isdir` and
    `isfile` go to `System` (Task 5).
  - **`regex.`:** `match matches replace split` via the `regex` crate, case-insensitive by
    default. An invalid pattern gives Undetermined.
  - **`color.`:** the 140 CSS names (`color.red`, …), `rgb(r,g,b)`, `rgba(r,g,b,a)`,
    `opacity(c,n)`, `lighten`/`light` and `darken`/`dark`.
  - **`image.`:**
    - `glyph(code, color, size, font)` → `Array([Glyph, Color, Number, Str])`.
    - `svg(text)` → `Str(text)`.
    - `svgf(path)` → `Str("svgf:"+path)`.
    - `rect(c, size)` → `Array([Color, Number])`.
    - `res(path, idx)` → `Str(path+","+idx)`.
    - `segoe/fluent/mdl(code, …)` → a `Glyph` array with the font name set.
- Interpolated `SQ`/`BT` literals in Task 2's evaluator now call `interpolate`.

- [ ] **Step 1: Write failing tests:**
  - With variables `a=1` and `n='x'`, `'v=@a @@ @(a+1) @{b=2} @"s" %NOPE%'` evaluates to
    `"v=1 @ 2 2 s %NOPE%"`.
  - The 8 `@if(theme.islight, …)` forms from `images.nss` evaluate to the light or dark branch,
    using a test context where `theme.islight` is a member.
  - `str.equals('Open in Terminal', ["open in terminal", "x"])` → true.
  - `path.ext('C:\a\b.txt')` → `".txt"`. Plan decision: extensions include the dot, like
    Nilesoft's documented `sel.file.ext == ".exe"`.
  - `path.parent('C:\a\b.txt')` → `C:\a`.
  - `regex.match('abc', 'B')` → true.
  - `color.rgb(255,0,0)` → `#FF0000`.
  - `indexof('Open with VSCodium', 1)` gives the tagged form.
  - Every user-fixture `'…'` string that contains `@` is evaluated with a context that answers
    every member with `Str("x")`. None of them may end with reason `"syntax"` or `"interpolation"`.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN.
- [ ] **Step 5: Commit** with `feat(eval): string interpolation and pure built-in namespaces`.

### Task 4: Scenario, the id table and scenario-backed namespaces

**Files:**
- Create:
  - `crates/nss-eval/src/scenario.rs` and `src/ids.rs`.
  - `crates/nss-eval/data/ids.toml`, the single source of the id table.
  - `src/ctx.rs`, holding `ScenarioCtx`, the `Context` implementation.
- Test: `crates/nss-eval/tests/scenario.rs`.

**Interfaces:**
- **`Scenario`** (serde):
  ```rust
  pub struct Scenario {
      pub name: String,
      pub target: Target,
      pub paths: Vec<String>,             // selected items, first = sel.path
      pub use_real_paths: bool,
      pub keys: Keys,                     // shift ctrl alt win lbutton rbutton: bool
      pub dark: bool,
      pub windows_build: u32,             // 22631 = Win11 23H2; is11 = build >= 22000
      pub process: String,                // "explorer"
      pub install_dir: String,            // app.dir, default C:\Program Files\Nilesoft Shell
  }
  pub enum Target { File, Dir, Drive(DriveKind), Back(BackOf), Desktop, Taskbar, RecycleBin,
                    Namespace, Computer, TitleBar, Edit, Start }
  pub enum DriveKind { Fixed, Usb, Dvd, Vhd, Removable, Remote }
  pub enum BackOf { Dir, Drive, Desktop, Namespace }
  ```
  - `pub fn builtin_scenarios() -> Vec<Scenario>`: "File" (`C:\Users\Public\Documents\report.txt`),
    "Folder" (`C:\Users\Public\Documents`), "Folder background" (`Back(Dir)`, path = the folder),
    "Desktop" (`Back(Desktop)`) and "Taskbar" (no paths).
  - `Target::type_names(&self) -> &'static [&'static str]`: the `type=` names that match the
    target. For example, `Back(Dir)` → `["back", "back.dir", "dir.back"]`, and
    `Drive(Usb)` → `["drive", "root", "usb"]`.
  - `Scenario::sel_count(&self) -> usize`. Plan decision (cost if wrong: modes slightly off;
    revisit with real behaviour):
    - background and desktop count 1, the folder itself;
    - taskbar, start, titlebar and edit count 0;
    - otherwise the number of `paths`.
- **The id table**, `ids.toml`: `[[id]] name = "copy_as_path" title = "Copy as path" glyph = "E8C8"`.
  - It must contain every id in reference §7 that the system-items table uses, every `id.*` in the
    fixtures (the 19 listed in the survey below), and every `icon.*`/`title.*` the fixtures use.
    That includes `more_options`, `pin`, `settings`, `task_manager`, `copy_path`, `properties`,
    `show_hidden_files`, `show_file_extensions`, `run_with_powershell`, `go_to`, `control_panel`,
    `terminal`, `command_prompt`, `windows_powershell`, `windows_terminal`, `taskbar_settings`,
    `exit_explorer`, `select_all`, `invert_selection`, `select_none`, `new_folder`, `new_file`,
    `folder_options`, `desktop`, `select` and `run`.
  - `glyph` is a Segoe Fluent Icons code point, used as the built-in icon fallback.
  - `pub fn id_info(name: &str) -> Option<&'static IdInfo>` with
    `IdInfo { name, title, glyph: Option<char> }`. It is loaded once, with `include_str!` plus
    `OnceLock`.
- **`ThisItem`:** the item under evaluation.
  - `pub struct ThisItem { pub id: Option<String>, pub title: String, pub kind: u8 /* 0 item 1 menu 2 sep */, pub pos: i32, pub count: usize, pub level: u32, pub parent_title: Option<String>, pub sys: bool }`.
- **`ScenarioCtx`:**
  - `pub struct ScenarioCtx<'a> { pub scenario: &'a Scenario, pub system: &'a dyn System, pub this: Option<ThisItem>, pub loc: &'a HashMap<String,String>, pub theme_dark: bool, pub image_colors: [Rgba; 3] }`.
  - `image.color1/2/3` are members answered from `image_colors`. The SVG image declarations
    interpolate them.
  - `System` is introduced in Task 5. For this task, define the trait with the Task 5 signatures
    and a `NoSystem` that returns false or None.
  - `impl Context for ScenarioCtx`. It tries `call_builtin` first, then:
    - **`sel`/`sel(quote, sep)`:**
      - `sel.path` (the first path), `.paths` (array), `.count`, `.name`, `.title`, `.dir`,
        `.parent`, `.root`, `.type`, `.mode`, `.back`, `.curdir`, `.short`, `.raw`.
      - `sel.file.(name title ext len)`, with `ext` including the dot (`.txt`).
      - `sel.path.(quote name title length len)`, and `.get(i)`.
      - `sel.lnk`, `sel.readonly` and `sel.hidden` go through `System` only when `use_real_paths`
        is on, and are false otherwise.
      - `.len` and `.length` work on any string member.
    - **`this`:** `.id` (an `Id`), `this.id(id.a, id.b, …)` (true if any equals), `.title`,
      `.name` (same as title, with `&` removed), `.type`, `.pos`, `.count`, `.level`,
      `.parent(.title)`, `.sys` and `.disabled`. Without a `this`, they are Undetermined.
    - **`id.X`** → `Id(x)`. `id.X.title` / `title.X` → `Str(title)`, falling back to
      `Undetermined("unknown id")`. `icon.X` → `Icon(IconRef{name:x, args})`, with or without
      arguments.
    - **`window`/`wnd`:** `.is_taskbar`, `.is_desktop` (`Back(Desktop)` or Desktop),
      `.is_explorer` (File, Dir, Drive or Back), `.is_edit`, `.is_start`, `.is_titlebar`,
      `.is_tree`/`.is_side`/`.is_nav` (false) and `.name` (`"CabinetWClass"`, or
      `"Shell_TrayWnd"` on the taskbar). Unknown members → Undetermined.
    - **`process`:** `.name`, `.is_explorer` (`process == "explorer"`), `.id` (0) and `.path`.
    - **`key`/`keys`:** `key.shift()`, `keys.shift` and `key(key.shift, …)` (true if all are held).
      The names `shift`, `ctrl`/`control`, `alt`, `win`, `lbutton` and `rbutton` come from the
      scenario. Any other key is false.
    - **`sys`:**
      - `.is7`…`.is11`, `.isorgreater(v)`, `.ver.(major minor build)` (10 / 0 / build) and
        `.dark` (`scenario.dark`).
      - `.name` (the computer name, through `System::env("COMPUTERNAME")`) and `.lang` (`"en-US"`).
      - `.var('X')` (through `System`) and `.is64` (true).
      - Folders: `.root .dir .bin .bin32 .bin64 .prog .prog32 .programdata .appdata .temp .users
        .templates`, through `System::known_folder(name)`.
      - `sys.datetime(fmt)` → `Undetermined("time")`.
    - **`user`:** `.name` and the folders `home desktop documents downloads pictures music videos
      appdata localappdata temp profile sendto startmenu dir`, through `System::known_folder`.
    - **`app`:** `.dir` (`install_dir`), `.cfg` (`install_dir + "\shell.nss"`), `.exe`, `.dll`,
      `.name` ("Shell"), `.ver` ("1.9.18") and `.is64`.
    - **`theme`:** `.isdark`/`.islight` (from `theme_dark`), `.dpi` (96) and `.ishighcontrast`.
    - **`loc.X`:** a lookup in `loc`, falling back to `Str(x)` with underscores replaced by spaces.
    - **Constant namespaces:**
      - `mode.*` → Str (`multiple`, …), `vis.*` → Str (`remove`, `hidden`, …), `sep.*` → Str
        (`top` → `before`, `bottom` → `after`), `pos.*` → Str and `view.*` → Str.
      - `tip.*` → Str (`warning`, …), `type.*` → Str and `effect.*` → Number per reference §4.
    - **The `System` and side-effect namespaces** come in Task 5. Until then they are
      Undetermined.

- [ ] **Step 1: Write failing tests** with the "File" scenario and `NoSystem`:
  - `sel.file.ext` → ".txt" and `sel.count` → 1.
  - `image.color2` → the `image_colors[1]` passed in.
  - `sel.parent.len > 3` → true.
  - `this.id(id.send_to, id.share)` is true when `this.id = "share"`.
  - `title.more_options` → "Show more options".
  - `key.shift()` follows `scenario.keys.shift`.
  - `window.is_taskbar||sel.count` on "Taskbar" → false (count 0).
  - `sys.ver.major >= 10` → true.
  - `@(this.count == 0)` with `count = 0` → true.
  - `str.equals(this.name, ["open in terminal"]) || this.id==id.open_powershell_window_here` works
    for both kinds of `this`.
  - **The fixture `where`/`vis` census:** every `where=` and `vis=` value in the user fixtures (the
    list in Task 7's notes) evaluates on each built-in scenario without `"unknown: …"`. System-only
    calls are allowed to stay undetermined until Task 5.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN.
- [ ] **Step 5: Commit** with `feat(eval): scenarios, id table and scenario namespaces`.

### Task 5: `System` queries, side-effect stubs, saved scenarios

**Files:**
- Create: `crates/nss-eval/src/system.rs` and `src/store.rs`.
- Modify: `src/ctx.rs`.
- Create: `crates/nss-editor/src/real_system.rs`, holding `RealSystem`, the windows-sys
  implementation.
- Test: `crates/nss-eval/tests/system.rs` and `crates/nss-editor/tests/real_system.rs`.

**Interfaces:**
- **`System`:**
  ```rust
  pub trait System {
      fn path_exists(&self, p: &str) -> bool;
      fn is_dir(&self, p: &str) -> bool;
      fn attributes(&self, p: &str) -> Option<u32>;      // FILE_ATTRIBUTE_* bits
      fn package_path(&self, name: &str) -> Option<String>;
      fn reg_get(&self, key: &str, value: &str) -> Option<Value>;
      fn font_exists(&self, family: &str) -> bool;
      fn env(&self, name: &str) -> Option<String>;
      fn known_folder(&self, name: &str) -> Option<String>; // "desktop", "prog32", "sendto", …
  }
  ```
  - `pub struct FakeSystem` (pub for tests) uses builder setters. Every call it receives is logged
    in a `RefCell<Vec<String>>`, so tests can assert "no call".
- **`ScenarioCtx` namespaces added:**
  - `path.exists/isdir/isfile`, `io.file.exists`, `io.dir.exists` and `io.exists`.
  - `io.attributes(p)` and `io.attribute.(hidden system readonly archive)(p)`.
  - `package.exists(name)` and `package.path(name)` (aliases `appx`, `uwp`), `reg.get(key, value)`
    and `reg.exists`, `font.exists(name)`, `sys.var(name)`, and the `user.*`/`sys.*` folders.
  - **Real-path rule:** a path argument that equals one of `scenario.paths`, or is derived from
    one (its parent, dir or root), reaches `System` **only if** `use_real_paths`. Otherwise:
    - `exists` → true for the scenario's own paths and false for others;
    - `attributes` → 0.
  - **Side effects** return Null and set `side_effect`. The functions:
    - `io.copy/move/delete/rename/write/…create/dir.create/file.create`, `io.dt.*` setters;
    - `reg.set/delete`, `msg`/`msg.*`, `command.*` (bare `command.copy` too, including in
      interpolation), `clipboard.set`, `input`/`input.*`, `ini.set`, `app.reload/unload`, `print`.
  - Getters such as `clipboard.get`, `ini.get` and `io.dt.created(p)` (a getter) → Undetermined.
- **`RealSystem` in `nss-editor`:** read-only.
  - `std::fs::metadata` and `GetFileAttributesW` for files and attributes.
  - `known_folder` through `SHGetKnownFolderPath`.
  - `reg_get` through `RegGetValueW`, for REG_SZ, REG_EXPAND_SZ and REG_DWORD only.
  - `package_path`: first match, case-insensitive, of a folder name under
    `%LOCALAPPDATA%\Packages` or `%ProgramFiles%\WindowsApps` (unreadable is fine). It returns
    `%ProgramFiles%\WindowsApps\<dir>` when found there, else the Packages path.
  - `font_exists` through Task 10's font index. Until then it is false.
- **Saved scenarios:**
  - `pub fn load_scenarios(project_root: &Path) -> Vec<Scenario>`: built-ins first, then the
    contents of `.nss-editor/scenarios.toml` (`[[scenario]]` tables). A user scenario with the same
    name as a built-in replaces it. A broken file gives built-ins only plus a `log::warn`-style
    message, returned as a `(Vec<Scenario>, Option<String>)` tuple.
  - `pub fn save_scenarios(project_root: &Path, list: &[Scenario]) -> io::Result<()>`: writes
    non-builtin entries only, atomically (temp file plus rename), and creates `.nss-editor/`.

- [ ] **Step 1: Write failing tests:**
  - `fake_paths_never_reach_system` (Review Focus 3):
    - With `use_real_paths = false` and paths `C:\Users\Public\Ünïcödé\fake.txt`,
      `path.exists(sel.path)` → true (the scenario's own path), `path.exists(sel.dir + '\x.txt')`
      → false, `io.attribute.hidden(sel.path)` → false, and `FakeSystem`'s call log is empty.
    - With `use_real_paths = true`, the log shows the calls.
  - `command.copy(sel.path)` → Null, with `side_effect` true, and nothing logged.
  - `'@command.togglehidden'` in an interpolated string → `side_effect` true.
  - `package.exists("WindowsTerminal")` follows the fake.
  - `scenarios_round_trip`: save then load in a tempdir gives the same list, and a broken TOML
    gives built-ins plus a message.
  - `real_system_smoke` (in `nss-editor`, Windows only):
    - `known_folder("desktop")` is an existing directory.
    - `path_exists("C:\\Windows")` is true.
    - `reg_get("HKLM\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", "CurrentBuildNumber")` is
      a number-like string.
    - Nothing is written. Assert no new files in a watched tempdir.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN.
- [ ] **Step 5: Commit** with `feat(eval): read-only system queries, side-effect stubs, saved scenarios`.

### Task 6: `nss-preview`: system items and matchers

**Files:**
- Create: `crates/nss-preview/Cargo.toml` (deps: `nss-model`, `nss-eval`, `serde`, `toml`),
  `src/lib.rs`, `src/system_items.rs`, `src/matchers.rs` and `data/system-items.toml`.
- Test: `crates/nss-preview/tests/matchers.rs`.

**Interfaces:**
- **`system-items.toml` format:**
  - The format:
    ```toml
    [[menu]]
    target = ["file"]     # Target::type_names-style keys
    [[menu.item]]
    id = "open"
    [[menu.item]]
    id = "send_to"
    sub = ["documents_folder", "desktop_create_shortcut"]
    [[menu.item]]
    sep = true
    ```
  - Titles and glyphs come from `ids.toml`, with an optional `title` override.
  - **Required contents:** each built-in scenario gets a plausible Windows 11 classic menu ("Show
    more options" items).
    - **file:** open, open_with (sub), edit, print, cast_to_device, share, give_access_to,
      restore_previous_versions, send_to (sub), cut, copy, copy_as_path, create_shortcut, delete,
      rename, properties, pin_to_start, pin_to_taskbar, set_as_desktop_background, rotate_left,
      rotate_right, open_powershell_window_here.
    - **dir:** open, open_in_new_window, pin_to_quick_access, give_access_to,
      restore_previous_versions, include_in_library, pin_to_start, send_to, cut, copy,
      copy_as_path, create_shortcut, delete, rename, properties, map_network_drive,
      disconnect_network_drive.
    - **drive:** open, format, eject, properties.
    - **back.dir:** view (sub), sort_by (sub), group_by (sub), refresh, customize_this_folder,
      paste, undo, open_in_terminal, give_access_to, new (sub), properties.
    - **desktop:** view, sort_by, refresh, paste, undo, new, display_settings, personalize.
    - **taskbar:** toolbars (sub), search (sub), show_task_view_button, task_manager,
      lock_all_taskbars, taskbar_settings.
    - **recyclebin:** empty_recycle_bin, properties.
  - Every id used must exist in `ids.toml`. A test enforces it.
- **System items API:**
  - `pub struct SysItem { pub id: Option<String>, pub title: String, pub glyph: Option<char>, pub sep: bool, pub sub: Vec<SysItem> }`.
  - `pub fn system_items(target: &Target) -> Vec<SysItem>`: the first table whose keys intersect
    `target.type_names()`.
- **`pub struct TypeFilter`:**
  - `pub fn parse(text: &str) -> TypeFilter` takes the literal `type` value. It is pipe-separated
    and case-insensitive.
    - `*` means all.
    - `~x` / `-x` excludes.
    - `dir`/`directory` and `drive`/`root` are synonyms.
    - `back.x` and `x.back` are equivalent.
  - `pub fn matches(&self, target: &Target) -> bool`.
  - `impl Default` gives "all except taskbar".
- **`mode`:** `pub fn mode_matches(mode: Option<&str>, scenario: &Scenario) -> bool`.
  - Plan decision (cost if wrong: an item shows or hides in a multi-select scenario):
    - Default (None) = `single`.
    - `none`: count 0.
    - `single`: count ≤ 1.
    - `multi_unique`: count ≥ 2 with all paths of one type (all files with the same extension, or
      all dirs).
    - `multi_single`: count ≥ 2 with all paths of one kind (all files or all dirs).
    - `multiple`: count ≥ 1, or the target is the taskbar.
- **`find`:** `pub struct FindPattern` with `parse(text)` and `matches(&self, title: &str) -> bool`.
  - Titles are compared with `&` removed and lowercased.
  - `|` separates alternatives; any match wins.
  - `!` negates the alternative that follows.
  - `*` is a wildcard anywhere.
  - Without `*`, the pattern is a substring match.
  - `"word"` in quotes means a whole word.
  - `.ext` is a substring match.
- **`in`:** `pub fn in_matches(pattern: &str, parent_title: Option<&str>) -> bool`.
  - It uses the same `FindPattern` against the parent submenu's title.
  - With no parent (top level), it matches only an empty pattern.

- [ ] **Step 1: Write failing tests:**
  - `system_items_ids_exist`.
  - **`type`:**
    - `'file|dir|back.dir|drive'` matches File, Dir, `Back(Dir)` and `Drive(Fixed)`, but not
      Desktop or Taskbar.
    - `"dir.back|drive.back"` matches `Back(Dir)`.
    - `'*'` matches Taskbar.
    - The default doesn't match Taskbar.
    - `'~file'` doesn't match File but matches Dir.
  - **`mode`:**
    - None with 2 paths → false.
    - `"multiple"` with 2 paths → true.
    - The default on "Folder background" → true.
  - **`find`:**
    - `"unpin*"` matches "Unpin from taskbar" but not "Pin to taskbar".
    - `"pin*"` matches "Pin to Start".
    - `"Open with Code"` matches "Open w&ith Code".
    - `'.dll|.ocx'` matches "x.ocx".
    - `"!copy"` doesn't match "Copy".
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN.
- [ ] **Step 5: Commit** with `feat(preview): system items table and type, mode, find matchers`.

### Task 7: The menu pipeline

**Files:**
- Create: `crates/nss-preview/src/pipeline.rs` and `src/tree.rs`.
- Test: `crates/nss-preview/tests/pipeline.rs`.

**Interfaces:**
- **The tree types:**
  ```rust
  pub struct SourceRef { pub file: PathBuf, pub range: TextRange }
  pub struct MenuNode {
      pub kind: NodeKind,                 // Item | Menu | Separator
      pub title: String,                  // after evaluation; '&' kept for rendering
      pub keys: Option<String>,
      pub image: Option<nss_eval::Value>, // raw evaluated image value; icon mapping is Task 10
      pub image_from_cmd: bool,           // bare `image`
      pub checked: u8,                    // 0 none 1 check 2 radio
      pub state: VisState,                // Normal | Disabled | Label
      pub default: bool,
      pub tip: Option<String>,
      pub col: bool,                      // starts a new column
      pub expanded: bool,
      pub source: Option<SourceRef>,      // the item/menu entry, or None for a system item
      pub modified_by: Vec<SourceRef>,    // modify rules that changed it
      pub sys_id: Option<String>,
      pub undetermined: Vec<String>,      // reasons; non-empty ⇒ dashed outline
      pub side_effect: bool,
      pub children: Vec<MenuNode>,
  }
  pub struct Hidden { pub source: SourceRef, pub reason: String }
  pub struct MenuTree { pub root: Vec<MenuNode>, pub hidden: Vec<Hidden>, pub notes: Vec<String> }
  ```
- `pub struct PreviewEnv<'a> { pub scenario: &'a Scenario, pub system: &'a dyn System, pub theme_dark: bool, pub image_colors: [Rgba; 3] }`.
  - Task 11 fills `theme_dark` and `image_colors` from `resolve_theme` (Task 8). Tests may pass
    constants.
- `pub fn build_menu(project: &Project, env: &PreviewEnv) -> MenuTree`.
  - It collects `loc` itself from `import lang` files and `lang{}`/`loc{}` sections, in import
    order, as `key → text`.
- **The pipeline**, spec §7.3:
  1. Global variables: walk the project in import order (reuse the
     `nss_model::flatten::walk_imports` traversal through a new `pub fn walk_entries(project, visit)`
     in `nss-model`, which visits every top-level entry and every menu-body entry with its file).
     Set each `$var` into one shared `Evaluator`. Image declarations
     (`@name = expr`) are stored **unevaluated** as `name → (file, SyntaxNode)` and evaluated
     lazily when an `icon.name` is rendered. Menu-body `$var`s are scoped to that menu's subtree.
  2. Start from `system_items(&scenario.target)`. Each becomes a `MenuNode` with `sys_id`.
  3. `settings.modify.remove.duplicate|disabled|separator`, read with `flatten_project(project, "settings")`:
     - `duplicate` drops repeated titles in one menu.
     - `separator` collapses double, leading and trailing separators.
     - `disabled` drops disabled items.
  4. `modify`/`remove` rules, in source order, top-level and inside menu bodies, over every node
     recursively. A rule applies when its `type`, `mode`, `find`, `in` and `where` all match. `where`
     is evaluated with `this` = that node.
     - **`remove`:** the node goes to `hidden`, with reason ``removed by `remove` (file:line)``.
     - **`modify`:** apply `title`, `image`, `tip`, `keys`, `checked` and `vis`.
       - `vis=remove` or `hidden` → hidden, with reason ``hidden by modify (file:line)``.
       - `disable` → `VisState::Disabled`.
       - `static` / `label` → `VisState::Label`.
     - `pos`, `menu` and `sep` are recorded on the node as pending placement.
     - Append the rule to `modified_by`.
     - A rule whose `where` is undetermined adds the reason to the node, and the rule is **not**
       applied.
  5. New entries (`item`, `menu`, `separator`) in source order, each filtered by `type`
     (`TypeFilter`, literal only), `mode` and `where` with `this` = the entry being added
     (`count` = the current menu length).
     - A false filter sends the entry to `hidden` with the failing condition as the reason, e.g.
       ``where: sel.count>0 is false`` or ``type 'taskbar' doesn't match File``.
     - An undetermined filter keeps the entry, adds the reason, and the entry shows dashed
       (Review Focus 2).
     - A menu's body is processed recursively.
  6. Placement:
     - `menu=`/`parent=` names a destination submenu by title, or by an evaluated value such as
       `title.more_options`. Matching is case-insensitive with `&` stripped, searching the whole
       tree breadth-first.
     - Plan decision (cost if wrong: one extra submenu): a missing destination is created as a
       new submenu, appended at the end of the top level.
     - Then `pos`:
       - `top` / `bottom` / `middle` / `auto` (= the current place);
       - an integer = a 0-based index, clamped;
       - the `indexof:n:title` tag = right after the item with that title, or the current place
         if none is found.
     - Then `sep`: insert separators before, after or both (`top` = before, `bottom` = after, bare
       = both). `col` and `expanded` are kept on the node; `expanded` menus are spliced inline at
       layout time.
  7. Evaluate `title`, `image`, `checked`, `vis` (`disabled` / `hidden` / `label` / Bool),
     `keys`, `tip` and `default` for every remaining node.
     - Undetermined title → show the raw source text of the expression.
     - Undetermined vis → shown normally, plus the reason.
     - `title=''` means unset.
     - An item with no title and no image after evaluation goes to `hidden` with the reason
       "no title or image".
     - A `\t` in a title splits it: `title` is the left part and `keys` the right.
- Determinism: the same inputs always give the same tree.

- [ ] **Step 1: Write failing tests**, each a small project in a tempdir unless noted:
  - `new_items_follow_type_and_where`:
    - `item(title='a' type='file')` and `item(title='b' type='dir')`, on "File", give `[a]`.
    - `b` is in `hidden` with a reason containing `type`.
  - `undetermined_where_shows_item_dashed` (Review Focus 2): `item(title='x' where=nope.fn())`
    is shown with `undetermined` non-empty, and its sibling `item(title='y')` has none.
  - `remove_and_modify_rules`: `remove(find='cut')` and
    `modify(find='copy' title='Kopie' pos=top)` on "File" give `Kopie` first, `Cut` hidden, and
    `modified_by` set.
  - `menu_move_creates_missing_destination`: `modify(find='share' menu='More')` creates `More`
    containing `Share`.
  - **`user_file_scenario` (user fixtures):**
    - On "File", the top level contains the user's `&Develop` menu, a `Terminal` menu and
      `Pin/Unpin`.
    - `send_to` and `share` sit inside the submenu titled `title.more_options` ("Show more
      options").
    - `restore_previous_versions` and `cast_to_device` are hidden, with a reason naming
      `modify.nss`.
    - Assert by titles. Write the expected list into the test after running once, then review it by
      hand against the fixture's rules, and comment each expectation with the rule that causes it.
  - `user_taskbar_scenario`: on "Taskbar", the user's taskbar items appear, and the `Taskbar`
    menu's `vis=key.shift() or key.lbutton()` hides it when no key is held. With Shift held in the
    scenario it shows.
  - `variables_scope`: a global `$a='g'` plus a menu-local `$a='l'` gives the item titles
    `@a` → `g` outside and `l` inside.
  - `deterministic`: building twice gives equal trees.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement. Add `walk_entries` to `nss-model` with its own unit test there.
- [ ] **Step 4:** All tests GREEN, and the `nss-model` suite still passes.
- [ ] **Step 5: Commit** with `feat(preview): menu pipeline with modify/remove rules, placement and hidden reasons`.

### Task 8: Theme resolution

**Files:**
- Create: `crates/nss-preview/src/theme.rs`.
- Test: `crates/nss-preview/tests/theme.rs`.

**Interfaces:**
- `pub struct ResolvedTheme`, all plain data. Colors are `Rgba` with opacity applied.
  ```rust
  pub struct StateColors { pub normal: Rgba, pub normal_disabled: Rgba, pub select: Rgba, pub select_disabled: Rgba }
  pub struct ResolvedTheme {
      pub dark: bool, pub view: View /* Compact Small Medium Large Wide */,
      pub background: Rgba, pub background_effect: u8,
      pub item_text: StateColors, pub item_back: StateColors, pub item_border: StateColors,
      pub item_radius: f32, pub item_padding: Sides, pub item_margin: Sides, pub item_prefix: u8,
      pub border: Option<Border /* size color radius */>, pub shadow: Option<Shadow /* size color offset */>,
      pub font_name: String, pub font_size: f32, pub font_weight: u16, pub font_italic: bool,
      pub separator: SeparatorStyle /* size color margin */,
      pub symbol: StateColors, pub chevron: StateColors, pub checkmark: StateColors, pub bullet: StateColors,
      pub image_enabled: bool, pub image_colors: [Rgba; 3], pub image_gap: f32, pub image_size: f32,
      pub image_align: u8, pub glyph_font: Option<String>,
      pub rtl: bool, pub popup_align: i8,
      pub tip: TipStyle, pub sources: HashMap<String, SourceRef>, // dotted key → where it was set
  }
  ```
- `pub fn resolve_theme(project: &Project, scenario: &Scenario, system: &dyn System) -> ResolvedTheme`.
  - **Base:** Windows 11 defaults, chosen by `name` and `dark`:
    - `dark` = the `theme.dark` value if set, else `scenario.dark`;
    - `modern`/`auto` follow `dark`; `light` / `dark` force it.
    - Write the default constants into a single `defaults(dark)` function. Tuned values are
      allowed (spec §11).
  - **Overrides:** every `flatten_project(project, "theme")` assign in order. Later wins.
    - Values are evaluated with `ScenarioCtx`.
    - A direct state value (`item.text = #fff`) sets all four states.
    - `normal-disabled` and `normal.disabled` are the same key.
    - `opacity` keys (0–100) multiply into the related color alpha:
      - `background.opacity` → background;
      - `item.opacity` → item back;
      - `border.opacity` → border;
      - `shadow.opacity` → shadow;
      - `separator.opacity` → separator.
    - `default` / `auto` / undetermined values keep the base value.
    - `sources` records each key's `SourceRef`, for Plan 5's form.
  - **Settings tooltips:** `tip` comes from the settings `tip.*` keys, then theme `tip` keys.
  - **Padding and margin shorthand:** `n`, `[x,y]` and `[l,r,t,b]`, the last per reference §4.
  - **Metrics per `View`:** the row height and paddings come from one `metrics(view)` table.

- [ ] **Step 1: Write failing tests:**
  - `macchiato_theme`, on the user fixture with "File" in dark mode:
    - `background` = `#24273a` at alpha `65*255/100`;
    - `item_text.normal` = `#cad3f5` and `item_back.select` = `#494d64` (alpha from
      `item.opacity` 65);
    - `border` is None (`enabled = false`);
    - `shadow` is Some, with size 5;
    - `font_name` = "JetBrainsMono NF" and `font_size` = 15 (from `imports/theme.nss`, imported
      after the theme file);
    - `image_colors[1]` = `#8aadf4`, and `view` = Small.
  - `sources_point_at_lines`: `sources["background.color"]` is in the catppuccin file at the line
    of `color = #24273a`.
  - `undetermined_value_keeps_default`.
  - `opacity_expression`: `opacity = sys.is11 ? default : 65` with a build of 22631 keeps the
    default.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN.
- [ ] **Step 5: Commit** with `feat(preview): resolved theme from theme and settings sections`.

### Task 9: Layout into a draw list

**Files:**
- Create: `crates/nss-preview/src/layout.rs`.
- Test: `crates/nss-preview/tests/layout.rs`.

**Interfaces:**
- **The draw-list types:**
  ```rust
  pub trait TextMeasure { fn width(&self, text: &str, font: &FontSpec) -> f32; fn line_height(&self, font: &FontSpec) -> f32; }
  pub struct FontSpec { pub family: String, pub size: f32, pub weight: u16, pub italic: bool }
  pub struct PRect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
  pub struct NodePath(pub Vec<usize>);   // indices from MenuTree.root
  pub struct Panel { pub rect: PRect, pub rows: Vec<Row>, pub path: NodePath /* the menu it shows; empty = root */ }
  pub struct Row {
      pub rect: PRect, pub path: NodePath, pub kind: NodeKind,
      pub text: String, pub mnemonic: Option<usize> /* char index to underline */, pub keys: Option<String>,
      pub icon: Option<IconSource>, pub icon_rect: Option<PRect>, pub chevron: bool, pub check: u8,
      pub state: VisState, pub dashed: bool, pub side_effect: bool,
  }
  pub struct DrawList { pub panels: Vec<Panel>, pub theme: ResolvedTheme }
  ```
- `pub fn layout(tree: &MenuTree, theme: &ResolvedTheme, open: &[NodePath], origin: (f32, f32), measure: &dyn TextMeasure) -> DrawList`.
  - The root panel sits at `origin`. Each path in `open` (a chain: root → submenu → …) adds a
    panel placed to the right of its parent row, or to the left when `rtl`. Columns (`col`) start a
    new column.
  - `expanded` menus are spliced inline.
  - `&x` marks the mnemonic, and `&&` stands for a literal `&`.
  - Width = max(text) + gap + icon + keys + chevron + paddings, with a minimum width from metrics.
  - Separators use `separator.size` and `separator.margin`.
- `pub fn hit(list: &DrawList, x: f32, y: f32) -> Option<&Row>`: topmost panel first.
- The icon mapping (`IconSource`) is filled in Task 10. In this task `icon` is always None, but
  `icon_rect` is reserved when the theme's `image_enabled` is true and the node has an image.

- [ ] **Step 1: Write failing tests** with a fixed-width `MonoMeasure` (8 px per char, 16 px line):
  - `rows_stack_and_size`: three items and a separator give rows at increasing `y`, with the
    separator height from the theme. The panel width equals the formula for the longest title.
  - `submenu_opens_right_of_row`: with `open = [path]`, the second panel's `x` equals the first
    panel's right edge minus the overlap from metrics, and its top aligns with the row. With
    `rtl`, it opens to the left.
  - `mnemonic_and_tab_keys`: `'&Develop'` → text "Develop" with mnemonic 0;
    `'Copy\tCtrl+C'` → keys "Ctrl+C".
  - `columns`: `col` starts a second column.
  - `hit_finds_row`.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN.
- [ ] **Step 5: Commit** with `feat(preview): egui-free menu layout with submenus, columns and hit testing`.

### Task 10: Icons and fonts

**Files:**
- Create: `crates/nss-preview/src/icons.rs`, which is pure.
- Create in `nss-editor`: `src/fonts.rs`, `src/icons.rs` (rasterising and the cache) and
  `src/winicon.rs` (windows-sys extraction).
- Test: `crates/nss-preview/tests/icons.rs` and `crates/nss-editor/tests/fonts_icons.rs`.

**Interfaces:**
- **Pure (`nss-preview`):**
  - `pub enum IconSource { Glyph { ch: char, color: Option<Rgba>, size: Option<f32>, font: Option<String> }, Svg(String), File { path: String, index: i32 }, Swatch(Rgba), Builtin(String) /* id name */, Placeholder(String) }`.
  - `pub fn icon_source(value: &Value, images: &mut dyn FnMut(&str) -> Option<Value>, theme: &ResolvedTheme) -> IconSource`:
    - `Glyph` → Glyph.
    - `Array([Glyph, Color, size?, font?])` → Glyph.
    - `Array([[g1,c1],[g2,c2],size,font])` → the first layer, with a note.
    - `Color` → Swatch.
    - `Str` starting with `<svg` → Svg.
    - `Str` `path[,idx]` ending in `.exe/.dll/.ico/.png/.bmp` → File.
    - `Icon(IconRef{name, args})` → look up `images(name)`:
      - the project's `@name` declaration, evaluated lazily by the caller, gives its Svg or Glyph;
      - otherwise `Builtin(name)`.
    - `Str("svgf:path")` → File.
    - Anything else → Placeholder(reason).
  - `pub fn substitute_svg_colors(svg: &str, colors: [Rgba;3]) -> String`. Interpolation has
    already replaced `@image.color1` in the declaration's string, because `image.color1/2/3` are
    `ScenarioCtx` members fed from the theme. This function is for SVG text that still contains
    literal `@image.colorN`.
  - Task 9's `Row.icon` is now filled in `layout` from `MenuNode.image`, through an `images` lookup.
  - The lookup comes from a new `MenuTree::image_decl(name) -> Option<Value>`, which evaluates the
    project's `@name` declaration lazily on first use (memoised) with the tree's `PreviewEnv`
    colors. Only icons that are actually shown are ever evaluated, not all 100 in `images.nss`.
- **Editor side:**
  - `pub struct FontIndex`:
    - `scan()` reads `C:\Windows\Fonts` and `%LOCALAPPDATA%\Microsoft\Windows\Fonts` with
      `ttf-parser`, collecting name IDs 1, 4 and 16 per file. It is cached per process.
    - `find(&self, family: &str) -> Option<PathBuf>` matches case-insensitively on family,
      typographic family or full name, then on a normalised form where whitespace is removed and
      ` nf`/` nerd font` are equivalent.
    - `glyph_font(&self) -> Option<PathBuf>` returns Segoe Fluent Icons (`SegoeIcons.ttf`), then
      Segoe MDL2 (`segmdl2.ttf`).
  - `pub fn ensure_font(ctx: &egui::Context, index: &FontIndex, family: &str) -> (egui::FontFamily, Option<String> /* note */)`
    registers a font with egui **once** per family, under `FontFamily::Name(family)`, using a
    `HashSet` guard. A missing font gives `FontFamily::Proportional` (Segoe UI from Plan 2) plus
    the note `"font 'X' not found, using Segoe UI"`.
  - `pub struct IconCache`, with `get(&mut self, ctx, src: &IconSource, size_px: u32, index: &FontIndex) -> Option<egui::TextureHandle>`, keyed by (source, size):
    - Svg → `resvg`.
    - File:
      - `.png`/`.ico` → `image`;
      - `.exe/.dll` → `winicon::extract(path, index, size)`, using `ExtractIconExW` +
        `GetIconInfo` + `GetDIBits` into RGBA, with `DestroyIcon` always called.
    - Swatch → a filled square texture.
    - Glyph and Builtin glyphs are drawn as text in the glyph font, not as textures. `get` returns
      None and the painter draws text.
    - `Builtin(name)` uses the `ids.toml` `glyph`, or a placeholder square.
    - Failures are cached as None, so they are not retried every frame.

- [ ] **Step 1: Write failing tests:**
  - **Pure:**
    - `\uE0F3` gives a Glyph.
    - `[\uE194, #f00]` gives a Glyph with a color.
    - `#0f0` gives a Swatch.
    - `'C:\x.dll,-12'` gives `File{index:-12}`.
    - `icon.copy` with no declaration gives `Builtin("copy")`.
    - With a declaration `@copy = '<svg …>'` it gives Svg.
    - With `images.nss`, the user fixture's `icon.settings` → its declared SVG, with
      `@image.color1` already substituted by the macchiato color.
  - **Editor:**
    - `font_lookup_matches_family_aliases_and_falls_back` (Review Focus 5):
      - "JetBrainsMono NF" finds the installed JetBrainsMono Nerd Font file;
      - "Segoe UI" is found;
      - "No Such Font 123" gives the fallback and a note.
      - Skip with a printed note only if `C:\Windows\Fonts` is unreadable.
    - `svg_rasterises`: the declared `copy` SVG from `images.nss`, rendered at 16 px, has
      non-transparent pixels.
    - `exe_icon_extracts`: `C:\Windows\explorer.exe,0` at 16 px gives a 16×16 texture with
      non-transparent pixels.
    - `bad_icon_is_none_and_cached`.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement. `RealSystem::font_exists` now uses `FontIndex`.
- [ ] **Step 4:** All tests GREEN.
- [ ] **Step 5: Commit** with `feat(preview,editor): icon sources, font lookup, SVG and exe icon rendering`.

### Task 11: The preview panel in the editor

**Files:**
- Modify:
  - `crates/nss-editor/src/workspace.rs` (`pub fn project(&self) -> &Project`, `last_good`).
  - `src/app.rs` (preview state, recompute on refresh).
  - `src/ui/mod.rs` and `src/ui/menu_bar.rs` (View → Preview toggle).
- Create: `src/ui/preview.rs`, `src/ui/scenario_bar.rs` and `src/preview_state.rs`.
- Test: `crates/nss-editor/tests/ui_preview.rs`.

**Interfaces:**
- **`Workspace` additions:**
  - `pub fn project(&self) -> &Project`.
  - `pub fn preview_project(&self) -> Cow<'_, Project>`: the project where every file that
    currently has parse errors is replaced by its last error-free text. The last error-free text is
    tracked per file in `refresh()`.
  - `pub fn stale_files(&self) -> Vec<PathBuf>`: the files being shown from last-good text.
- **`PreviewState`:**
  - `pub struct PreviewState { pub scenarios: Vec<Scenario>, pub current: usize, pub tree: Option<MenuTree>, pub theme: Option<ResolvedTheme>, pub open: Vec<NodePath>, pub hover: Option<NodePath>, pub notes: Vec<String>, pub built_for: u64 }`.
  - `built_for` is the refresh generation, so the preview rebuilds only after a refresh or a
    scenario change, never per frame.
  - `pub fn rebuild(&mut self, ws: &Workspace, system: &dyn System)`.
- **Layout:** a center-top area with a resizable split. The preview sits on top, and Plan 2's tabs,
  editor and problems sit below. Both remain visible. The View menu gains a "Preview" checkbox,
  default on.
- **The scenario bar** has an accessibility label of "Scenario" and holds:
  - a scenario dropdown (built-ins and saved) and a target dropdown;
  - a text field for the first path, and a count;
  - toggles for Shift, Ctrl, Alt and Win;
  - a Dark/Light toggle and a "use real paths" checkbox;
  - "Save scenario as…", a small name prompt that writes through `save_scenarios`.
- **The painter** (`ui/preview.rs`):
  - Draws the `DrawList` with egui shapes, following the theme:
    - panel background over a checker sample when `background_effect > 0` and alpha < 255;
    - border, shadow (a few expanded semi-transparent rects), radius and rows;
    - the hover background (`item_back.select`) and text colors per state;
    - icons from `IconCache`, or glyph text in the glyph font;
    - keys right-aligned, the chevron `\uE76C` in the glyph font, the checkmark, and the mnemonic
      underline;
    - a dashed outline for `dashed` rows;
    - a small `⚠` marker for `side_effect` rows, with a hover tooltip ("side effect skipped").
  - `tip` shows on hover using the tip colors.
  - `TextMeasure` is implemented with egui fonts (`ctx.fonts(|f| f.layout_no_wrap(...))`).
  - The painter's frame has an accessibility label of "Preview", and each row gets a hover/click
    `Response` labelled with its text, for kittest.
- **Hover submenus:**
  - Hovering a `Menu` row for `settings.showdelay` ms opens it (`open` = the chain up to it). The
    default delay is 200 ms; tests set 0.
  - Moving to a sibling closes deeper panels.
  - When the current selection is inside a submenu, that chain stays open, the spec's "pinned".
- **Click-to-select:**
  - Clicking a row with `source` calls `App::select(Selection{ file, range })`.
  - A system row with `modified_by` selects the **last** modifying rule.
  - A bare system row shows "system item: <id>" in the status bar.
  - The selected entry's row is drawn with the select colors plus a focus ring.
  - App selection → preview: find the row whose `source` contains the selection range start, and
    open its chain.
- **Notes:** `notes`, plus "showing last good version of X" for stale files, plus font notes, are
  shown as small text under the preview.

- [ ] **Step 1: Write failing tests** with `common::fixture()` plus a `PreviewState` built with a
  `FakeSystem`. Add a test-only `App::set_system(Box<dyn System>)` and `App::set_scenario(name)`.
  - `preview_shows_user_menu`: on "File", the "Preview" region contains the labels "Develop",
    "Terminal" and "Show more options".
  - `hover_opens_submenu`: hover "Develop", step, and "git" becomes visible.
  - `click_selects_source`: click "Develop" and `app.selection().file` ends in `develop.nss`.
    The text editor's cursor sits at the menu entry, verified with `cursor_byte()` and `entry_at`.
  - `selection_opens_preview_chain`: select the `git` menu entry through `App::select`, and the
    "git" panel is open in the preview.
  - `scenario_switch_rebuilds`: switching to "Taskbar" makes "Develop" disappear.
  - `parse_error_keeps_last_good_preview` (Review Focus 4): type `item(` at the end of develop.nss
    and wait out the refresh. The preview still shows "Develop", and the notes contain
    "last good version".
  - `preview_rebuilds_only_on_change`: 10 frames without edits give the same `built_for`, with no
    rebuild.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN. Do a manual run on a tempdir copy of the user fixture with
  `APPDATA` pointed at a temp dir. Report what you could and could not verify.
- [ ] **Step 5: Commit** with `feat(editor): live menu preview with scenarios, hover submenus and click-to-select`.

### Task 12: Outline greying, the inspector "Preview" section and the docs

**Files:**
- Modify: `crates/nss-editor/src/ui/outline.rs`, `src/ui/inspector.rs`, `docs/todo.md`.
- Test: `crates/nss-editor/tests/ui_preview.rs`, extended.

**Interfaces:**
- **Outline greying:**
  - Outline rows whose `(file, range)` match an entry in `MenuTree.hidden` are drawn greyed. Their
    hover tooltip shows the `reason`.
  - Rows for entries shown with `undetermined` reasons get a `?` suffix, with the reasons in the
    tooltip.
  - Matching is by equal `file` plus range start, using `norm`-style path comparison.
- **The inspector "Preview" section**, under the existing placeholder, for the selected entry:
  - "Shown" / "Hidden: <reason>";
  - each evaluated filter (`where`, `vis`, `checked`), with ✓/✗/value or `can't evaluate: <reason>`;
  - "side effect skipped" when relevant.
  - Data comes from a new `pub fn explain(tree: &MenuTree, source: &SourceRef) -> Option<Explain>`
    in `nss-preview`, with `Explain { shown: bool, reasons: Vec<String>, evaluated: Vec<(String, String)>, side_effect: bool }`.
    The pipeline records the evaluated filter values on the nodes it builds and in `hidden`.
- **`docs/todo.md`:** mark Plan 3 done, add the run instructions for the preview, and keep the
  review section for the controller.

- [ ] **Step 1: Write failing tests:**
  - `hidden_items_grey_in_outline_with_reason`: on "File", the outline row for a `type='dir'`-only
    item in `file-manage.nss` is greyed, and its tooltip contains "type".
  - `inspector_explains_where`: select the `file-manage.nss:1` menu (`where=sel.count>0`), and the
    inspector shows `where` with ✓.
  - `explain_unknown_fn`: an item with `where=nope.fn()` gives "can't evaluate" in the inspector.
- [ ] **Step 2:** Confirm RED.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** All tests GREEN. The full workspace check passes: tests, `clippy -D warnings` and
  `fmt --check`.
- [ ] **Step 5: Commit** with `feat(editor): outline shows hidden entries and reasons; inspector explains evaluation`.

---

## Notes for implementers

**User-fixture `where`/`vis` census** (`crates/nss-syntax/tests/fixtures/user`; used by Tasks 4 and 7):
- `sel.count>0`, `sel.count > 1`, `@sel.parent.len>3`, `sel.file.len != sel.file.title.len` and
  `sel.file.ext.len>0`.
- `window.is_taskbar||sel.count` and `sys.ver.major >= 10`.
- `this.id(id.restore_previous_versions,id.cast_to_device)`.
- `window.is_desktop and this.id==id.empty_recycle_bin`.
- `this.id==id.copy_as_path` and `this.id==id.customize_this_folder`.
- `str.equals(this.name, ["open in terminal", "open linux shell here"]) || this.id==id.open_powershell_window_here`.
- `this.id(id.send_to, id.share, id.create_shortcut, id.set_as_desktop_background, id.rotate_left, id.rotate_right, id.map_network_drive, id.disconnect_network_drive, id.format, id.eject, id.give_access_to, id.include_in_library, id.print)`.
- `@(this.count == 0)`, `(sel.count or wnd.is_taskbar or wnd.is_edit)` and
  `package.exists("WindowsTerminal")`.
- `vis` values: `key.shift() or key.lbutton()`, `key.shift()`, `label` and `vis.remove`.
- Settings: `exclude.where = !process.is_explorer` (the preview ignores `exclude`, since the
  scenario is always Explorer), `showdelay = 200` and `modify.remove.duplicate=1`.

**Ids referenced in the fixtures:** restore_previous_versions, cast_to_device, empty_recycle_bin,
copy_as_path, customize_this_folder, open_powershell_window_here, send_to, share, create_shortcut,
set_as_desktop_background, rotate_left, rotate_right, map_network_drive, disconnect_network_drive,
format, eject, give_access_to, include_in_library, print.

**CST facts** (from `nss-syntax`):
- A dotted name `a.b.c` is one flat `NAME_REF` (`[DOLLAR|AT]? IDENT (DOT IDENT)*`).
- `a.b(x)` is `CALL_EXPR[NAME_REF, ARG_LIST]`.
- `MEMBER_EXPR` appears only after a non-NAME_REF primary, e.g. `#f00.light(2)`, `f().x`.
- `if`/`for`/`foreach` are ordinary `CALL_EXPR`s.
- A block statement `if(c){…}else{…}` is `CALL_EXPR`, `BLOCK_EXPR` and `ELSE_CLAUSE` as
  **siblings** inside the enclosing `BLOCK_EXPR`.
- `and`/`or`/`not` are `IDENT` tokens.
- Precedence is already encoded, one level per operator, so the evaluator just recurses.
- Strings are single tokens.
