# Plan 1: Lossless `.nss` parser and model (implementation plan)

> This is a record of the work as it was done. What holds now is in the [status](../status.md).

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Two library crates.
- `nss-syntax` parses any `.nss` text into a lossless concrete syntax tree.
- `nss-model` puts typed accessors, minimal text-edit operations and multi-file project loading on
  top of that tree.

**Architecture:**
- **Lexing:** a hand-written lexer produces `(kind, len)` tokens.
- **Parsing:** a recursive-descent parser with a Pratt expression parser builds a `rowan` green tree.
  - Every byte, including whitespace, comments and the BOM, ends up in the tree.
  - Malformed input becomes `ERROR` nodes rather than being dropped.
- **Typed views:** `nss-model` wraps tree nodes in typed AST views.
- **Editing:** every edit is returned as a list of `TextEdit`s against the original text. Callers
  apply the edits and reparse; the text is the single source of truth.

**Tech Stack:**
- Rust 2024 edition, toolchain 1.100 `x86_64-pc-windows-gnu`.
- `rowan 0.16`, `encoding_rs 0.8`.
- Dev-only: `insta 1` and `proptest 1`.

**Spec:** `docs/superpowers/specs/2026-12-07-nss-editor-design.md` (§5, §5.1, §5.2, §10).
Language reference: `docs/reference/nss-language.md`.

## Global Constraints

- Everything must build and test with the GNU toolchain. No crate may require MSVC or a C++ build.
- **The losslessness invariant:** `parse(text).syntax().to_string() == text` holds for *every*
  input string, including invalid ones.
- An unmodified file saves back byte-for-byte, BOM included. An edit changes only the text it
  touches.
- Unknown or unparseable text is never dropped. It stays in the tree as an `ERROR` node.
- The language is **case-insensitive**. Keyword and property-name comparisons use
  `eq_ignore_ascii_case`.
- `=` and `:` are both assignment operators in properties and section keys (reference §1).
- Property names may contain `.` and `-` segments (`cmd-line`, `image.sel`) with no spaces between
  the pieces.
- Inside an expression, `=` is assignment. Only `==` compares.
- Text offsets are byte offsets (`rowan::TextSize`). Never slice through a UTF-8 character.

## Review Focus

These failure modes are implied by the spec but not exercised by the feature tests. Each one gets a
test in the task named.

1. **Half-typed or garbage input** (the user mid-edit in the text editor). It must never panic and
   must stay lossless. Covered by the proptest in Task 2.
2. **Unterminated `/*` comment or string** (users comment out whole menus). The rest of the file
   stays in the tree, an error is reported, and the result round-trips. Covered in Task 4.
3. **CRLF line endings and tab vs. space indentation.** Inserted entries and properties use the
   file's own newline style and indentation unit. Covered in Task 8.
4. **Non-ASCII text before an edit point and BOM files.** Edits land on the right bytes, and
   BOM/no-BOM/UTF-16 files save back identically. Covered in Tasks 7 and 9.
5. **Values containing quotes or `@`.** Setting a title like `it's @home` must produce a literal
   that Shell reads back as exactly that text. Covered in Task 7.

---

## File structure

```
Cargo.toml                                  workspace (members = ["crates/*"])
crates/nss-syntax/
  Cargo.toml
  src/lib.rs            pub API: parse, Parse, SyntaxError, re-exports
  src/kind.rs           SyntaxKind enum, NssLang (rowan::Language), type aliases
  src/lexer.rs          lex(&str) -> Vec<Token>
  src/parser/mod.rs     Parser struct (cursor, builder, trivia handling, errors)
  src/parser/entries.rs entry-level grammar (item/menu/sep/modify/remove/section/assign/var/image/import)
  src/parser/props.rs   property lists, property names, item/menu bodies
  src/parser/expr.rs    Pratt expression parser
  tests/lexer.rs
  tests/parse.rs        construct-level snapshot tests (insta)
  tests/roundtrip.rs    proptest + fixture round-trip
  tests/fixtures/{user,upstream}/**.nss   (already committed; byte-exact, .gitattributes `* -text`)
crates/nss-model/
  Cargo.toml
  src/lib.rs
  src/ast.rs            AstNode trait, Root, Entry, Item, Menu, ..., Property, PropValue
  src/aliases.rs        canonical property names
  src/flatten.rs        flatten settings/theme assignments into key paths
  src/edit.rs           TextEdit, apply_edits, property edits, string literal quoting
  src/edit_entries.rs   insert/delete/move entry, indentation and newline detection
  src/project.rs        SourceFile (encoding), Project (folder scan + import graph)
  tests/ast.rs  tests/edit.rs  tests/edit_entries.rs  tests/project.rs
```

---

### Task 1: Workspace and lexer

**Files:**
- Create: `Cargo.toml`, `crates/nss-syntax/Cargo.toml`, `crates/nss-syntax/src/lib.rs`, `src/kind.rs`, `src/lexer.rs`
- Test: `crates/nss-syntax/tests/lexer.rs`

**Interfaces:**
- Produces: `nss_syntax::SyntaxKind` (`#[repr(u16)]`, derives `Copy, Clone, PartialEq, Eq, Hash, Debug, PartialOrd, Ord`), `SyntaxKind::is_trivia(self) -> bool`, `nss_syntax::lexer::{lex, Token}` with `pub struct Token { pub kind: SyntaxKind, pub len: rowan::TextSize }`, `pub fn lex(text: &str) -> Vec<Token>`.

The token kinds are:
- **Trivia:** `WHITESPACE` (spaces, tabs, `\r`, `\n` and U+FEFF, merged into one run), `LINE_COMMENT`
  (`//` up to but not including `\n`), `BLOCK_COMMENT` (`/*` through `*/`, or to EOF if unterminated).
- **Literals:**
  - `SQ_STRING` is `'…'`. It may span lines, has no escapes, and ends at the next `'`, or at EOF if
    unterminated.
  - `BT_STRING` is the same, delimited by backticks.
  - `DQ_STRING` is `"…"`. A backslash escapes the next character. It ends at an unescaped `"`, or
    *before* a newline or EOF if unterminated.
  - `NUMBER`: decimal digits with an optional `.digits` part, or `0x`/`0X` followed by hex digits.
  - `COLOR`: `#` followed by the longest run of hex digits. A `#` with no hex digits is `ERROR_TOKEN`.
  - `GLYPH`: `\u`, `\U` or `\x` followed by hex digits. Any other `\` is `ERROR_TOKEN`.
- **`IDENT`:** `[A-Za-z_][A-Za-z0-9_]*`. Keywords are not distinguished here.
- **Punctuation:** `L_PAREN R_PAREN L_BRACE R_BRACE L_BRACK R_BRACK COMMA DOT EQ COLON QUESTION DOLLAR AT`.
- **Operators:** `EQ2 NEQ LT LE GT GE AMP2 PIPE2 AMP PIPE CARET BANG TILDE PLUS MINUS STAR SLASH PERCENT SHL SHR PLUS_EQ MINUS_EQ`.
- **`ERROR_TOKEN`:** one unrecognized `char`.

Node kinds (used from Task 2 on; declare them all now):
- **Entries:** `ROOT ITEM MENU SEPARATOR MODIFY REMOVE`.
- **Property structure:** `PROP_LIST PROPERTY PROP_NAME ITEM_BODY MENU_BODY`.
- **Sections:** `SECTION KEY_PATH BLOCK ASSIGN`.
- **Declarations:** `VAR_DECL IMAGE_DECL IMAGE_NAMES IMPORT`.
- **Expressions:** `LITERAL NAME_REF CALL_EXPR ARG_LIST MEMBER_EXPR INDEX_EXPR PAREN_EXPR INTERP_EXPR ARRAY_EXPR PREFIX_EXPR BIN_EXPR TERNARY_EXPR ASSIGN_EXPR BLOCK_EXPR ELSE_CLAUSE`.
- **Errors:** `ERROR`.

- [ ] **Step 1: Write the failing tests** in `tests/lexer.rs`. Use a helper
  `fn kinds(s: &str) -> Vec<(SyntaxKind, String)>` that pairs each token with its text and drops
  `WHITESPACE`.

```rust
#[test] fn lexes_item_line() {
    assert_eq!(kinds("item(title='x' image=\\uE115 cmd-line='/C \"a\"')"), vec![
        (IDENT,"item".into()),(L_PAREN,"(".into()),(IDENT,"title".into()),(EQ,"=".into()),
        (SQ_STRING,"'x'".into()),(IDENT,"image".into()),(EQ,"=".into()),(GLYPH,"\\uE115".into()),
        (IDENT,"cmd".into()),(MINUS,"-".into()),(IDENT,"line".into()),(EQ,"=".into()),
        (SQ_STRING,"'/C \"a\"'".into()),(R_PAREN,")".into())]);
}
#[test] fn multiline_single_quoted_string_is_one_token() { assert_eq!(kinds("'<svg>\n</svg>'").len(), 1); }
#[test] fn dq_string_stops_before_newline() { assert_eq!(kinds("\"abc\nx")[0], (DQ_STRING, "\"abc".into())); }
#[test] fn dq_escape_quote() { assert_eq!(kinds(r#""a\"b""#), vec![(DQ_STRING, r#""a\"b""#.into())]); }
#[test] fn colors_numbers_ops() {
    assert_eq!(kinds("#24273a 0x1F 2.5 >= && || << += !="), vec![(COLOR,"#24273a".into()),(NUMBER,"0x1F".into()),
        (NUMBER,"2.5".into()),(GE,">=".into()),(AMP2,"&&".into()),(PIPE2,"||".into()),(SHL,"<<".into()),
        (PLUS_EQ,"+=".into()),(NEQ,"!=".into())]);
}
#[test] fn comments_and_unterminated_block() {
    assert_eq!(kinds("// a\n/* b"), vec![(LINE_COMMENT,"// a".into()),(BLOCK_COMMENT,"/* b".into())]);
}
#[test] fn bom_is_whitespace() { assert_eq!(lex("\u{FEFF}x")[0].kind, WHITESPACE); }
#[test] fn token_lengths_cover_input() {
    let s = "menu(title='é' ∆) { $x = [1,#f00] }";
    let total: u32 = lex(s).iter().map(|t| u32::from(t.len)).sum();
    assert_eq!(total as usize, s.len());
}
```

- [ ] **Step 2: Run `cargo test -p nss-syntax --test lexer`.** Expected: compile failure, because
  `lex` is not defined yet.
- [ ] **Step 3: Create the workspace.**
  - Root `Cargo.toml`: `[workspace] resolver = "3"`, `members = ["crates/*"]`, plus
    `[workspace.package] edition = "2024"`.
  - `nss-syntax` dependencies: `rowan = "0.16"`; dev-dependencies `insta = "1"` and `proptest = "1"`.
  - Implement `SyntaxKind`, and `NssLang` with `impl rowan::Language`.
  - Add the aliases `pub type SyntaxNode = rowan::SyntaxNode<NssLang>`, plus the same for
    `SyntaxToken` and `SyntaxElement`.
  - Write `lex` as a `char_indices` loop.
- [ ] **Step 4: Run `cargo test -p nss-syntax --test lexer`.** Expected: all tests pass.
- [ ] **Step 5: Commit** with `git commit -m "feat(syntax): workspace, SyntaxKind and lossless lexer"`.

---

### Task 2: Parser core: entries, properties, bodies

**Files:**
- Create: `src/parser/mod.rs`, `src/parser/props.rs`, `src/parser/entries.rs`
- Create: `src/parser/expr.rs`. For now its stub parses only a single primary token: a literal, a
  `NAME_REF` path, or a `GLYPH`.
- Modify: `src/lib.rs`
- Test: `tests/parse.rs`, `tests/roundtrip.rs`

**Interfaces:**
- Consumes: `lex`, `Token`, `SyntaxKind` (Task 1).
- Produces:
  - `pub fn parse(text: &str) -> Parse`.
  - `pub struct Parse` with `fn syntax(&self) -> SyntaxNode`, `fn errors(&self) -> &[SyntaxError]`
    and `fn debug_tree(&self) -> String` (`format!("{:#?}", self.syntax())`).
  - `pub struct SyntaxError { pub message: String, pub range: rowan::TextRange }`.
  - Inside `parser/mod.rs`, the `Parser` helpers `current()`, `nth(n)`, `at_ident(&str)`, `bump()`,
    `start_node(kind)`, `finish_node()`, `checkpoint()`, `start_node_at(cp, kind)`, `error(msg)` and
    `adjacent()`. `adjacent()` is true when no trivia separates the previous token from the current
    one. Tasks 3 and 4 use these.

**Trivia placement** (the edit operations in Tasks 7 and 8 depend on it):
- Before peeking or bumping a significant token, the parser emits all pending trivia into the
  *currently open* node.
- When it is about to *start* an entry node, it emits pending trivia first. Comments and blank lines
  between entries therefore sit at the container level, never inside an entry.
- At EOF, leftover trivia goes into `ROOT`.

**Grammar** (keywords are compared case-insensitively):
- **Entry heads:**
  - `item` → `ITEM`.
  - `menu` → `MENU`.
  - `separator` or `sep` → `SEPARATOR`.
  - `modify`, `set`, `update` or `change` → `MODIFY`.
  - `remove` → `REMOVE`.
  - Each head is followed by an optional `PROP_LIST` (`(` PROPERTY* `)`).
  - `MENU` then requires a `MENU_BODY` (`{` menu-entries `}`). A missing body is an error.
  - `ITEM` has an optional `ITEM_BODY`: `{` followed by PROPERTY or COMMA tokens, then `}`. These
    are command groups.
  - `SEPARATOR` takes the prop list only if `(` follows directly.
- **`PROPERTY`:**
  - A `PROP_NAME`: an `IDENT` followed by any number of (`DOT`|`MINUS`, `IDENT`) pairs, each piece
    `adjacent()`.
  - Then optionally `EQ`/`COLON` and a value. The value is a `BLOCK_EXPR` if `{` follows, otherwise
    an expression.
  - With no `=`/`:`, the property is bare.
- **Menu-body entries:** the same as top-level entries.

- [ ] **Step 1: Write the failing tests.**

In `tests/parse.rs`, use `insta::assert_snapshot!(parse(src).debug_tree())` for each of these:
- `item(title='x' admin image cmd='a')`. This gives bare `admin` and bare `image`.
- `separator\nitem(title='y')`.
- `menu(title='m'){ item(title='a') sep(sep=both) }`.
- `item(mode="single" title='t'){ cmd='a' args='x', cmd='b' }`.
- `modify(find="pin*" pos="top" menu="Pin/Unpin")`.
- `item(title='x' cmd-line='/C a' image.sel=\uE001)`. The `PROP_NAME` must contain `cmd`, `MINUS`,
  `line`.

Also add one non-snapshot test:

```rust
#[test] fn bare_prop_then_next_prop() {
    let p = parse("item(admin cmd='a')");
    assert!(p.errors().is_empty());
    let props: Vec<_> = p.syntax().descendants().filter(|n| n.kind()==PROPERTY).map(|n| n.to_string()).collect();
    assert_eq!(props, vec!["admin", "cmd='a'"]);
}
```

In `tests/roundtrip.rs`:

```rust
proptest! {
  #![proptest_config(ProptestConfig::with_cases(2000))]
  #[test] fn any_input_is_lossless(s in "\\PC*") { prop_assert_eq!(parse(&s).syntax().to_string(), s); }
  #[test] fn nss_alphabet_is_lossless(s in "[a-z(){}\\[\\]='\"`@$#.,:\\-+*/!<>&|?\\\\ \n\t0-9]{0,200}") {
      prop_assert_eq!(parse(&s).syntax().to_string(), s);
  }
}
```

- [ ] **Step 2: Run `cargo test -p nss-syntax`.** Expected: compile failure, because `parse` is not
  defined yet.
- [ ] **Step 3: Implement the parser core.** Error recovery has two cases:
  - **At entry level:** an unexpected token opens an `ERROR` node. That node consumes tokens until it
    reaches one that starts an entry (an entry-head `IDENT`, `$`, `@`, or `import`), or `}`, or EOF.
  - **Inside a prop list:** an unexpected token is wrapped in a single-token `ERROR`, and parsing
    continues.

  Either way the parser must always make progress. Assert this in debug builds: if a loop iteration
  bumps nothing, panic in tests.
- [ ] **Step 4: Run `cargo test -p nss-syntax`, then `cargo insta review`.** Review the snapshots and
  accept them only if the tree shapes match the grammar above. Expected: all tests pass.
- [ ] **Step 5: Commit** with `git commit -m "feat(syntax): entry/property parser with lossless recovery"`.

---

### Task 3: Expressions

**Files:**
- Modify: `src/parser/expr.rs`
- Test: `tests/parse.rs` (add cases)

**Interfaces:**
- Consumes: the `Parser` helpers (Task 2).
- Produces: `pub(crate) fn expr(p: &mut Parser)`, used for property values, args and array elements.
  Also `pub(crate) fn block_expr(p: &mut Parser)`, which Task 4 uses for `args { … }`.

**Grammar:**
- **Primary expressions:**
  - **Literals:** `SQ_STRING`, `BT_STRING`, `DQ_STRING`, `NUMBER`, `COLOR`, `GLYPH`. These become
    `LITERAL`.
  - **Leading-dot number:** a `DOT` that is `adjacent()` to a following `NUMBER` (as in `.5`) becomes
    a `LITERAL` holding both tokens.
  - **`NAME_REF`:** an optional `$` or `@` (adjacent), then `IDENT`, then any number of
    (`DOT` `IDENT`) pairs.
  - **`INTERP_EXPR`:** `@(` expr `)`.
  - **`PAREN_EXPR`:** `(` expr `)`.
  - **`ARRAY_EXPR`:** `[` expressions separated by commas `]`.
  - **`BLOCK_EXPR`:** `{` statements `}`. A statement is an expression. Inside a block, a `CALL_EXPR`
    may be followed by a `BLOCK_EXPR`, and then by `else` plus another `BLOCK_EXPR`. Wrap the `else`
    part in an `ELSE_CLAUSE`.
- **Postfix:**
  - `(` args `)` gives `CALL_EXPR` with an `ARG_LIST`, but only when `adjacent()`. In
    `image cmd=…` and similar, a `(` after whitespace is not a call.
  - `.IDENT` gives `MEMBER_EXPR` (as in `#f00.light(2)` and `foo().bar`).
  - `[expr]` gives `INDEX_EXPR`, again only when adjacent.
- **Prefix (`PREFIX_EXPR`):** `! ~ - +` and the keyword `not`.
- **Binary (`BIN_EXPR`):** left-associative, using the binding powers below (higher binds tighter).
  The keywords `or` and `and` are aliases for `||` and `&&`.

  | Power | Operators |
  |---|---|
  | 3 | `\|\|`, `or` |
  | 4 | `&&`, `and` |
  | 5 | `\|` |
  | 6 | `^` |
  | 7 | `&` |
  | 8 | `==` |
  | 9 | `!=` |
  | 10 | `> >= < <=` |
  | 11 | `<< >>` |
  | 12 | `+` |
  | 13 | `-` |
  | 14 | `*` |
  | 15 | `/` |
  | 16 | `%` |

- **Ternary (power 2, right-associative):** `c ? a : b` gives `TERNARY_EXPR`.
- **Assignment (power 1, right-associative):** `=`, `+=` and `-=` give `ASSIGN_EXPR`.

  > ⚠️ **Assignment is only allowed inside `BLOCK_EXPR`, `PAREN_EXPR`, `INTERP_EXPR` and arg lists.**
  > In a property value, a following `=` must end the expression. Otherwise
  > `title='a' image=…` would never break apart.

- **When the expression stops:** it ends at the first token that cannot continue it. The next bare
  `IDENT` (the next property) is that kind of token.

- [ ] **Step 1: Write the failing tests.** Add one snapshot test for each of these:
  - `where=sel.count or wnd.is_taskbar or wnd.is_edit`
  - `vis=key.shift() or key.lbutton() pos=0`. There must be two properties.
  - `image=[\uE194,#f00]`
  - `where=@(this.count == 0)`
  - `pos=indexof('Open with VSCodium', 1)`
  - `image=icon.settings(auto, image.color1)`
  - `where=str.equals(this.name, ["a","b"]) || this.id==id.x`
  - `x=a*b%c`. It must parse as `a*(b%c)`.
  - `x=c ? 1 : 2`
  - `args { if(a){ x=1 } else { x=2 } }`

  Then add one non-snapshot test:

```rust
#[test] fn space_before_paren_is_not_call() {
    let p = parse("item(image (title='x'))"); // not a call: `image` bare, then an error for the stray `(`
    assert!(p.syntax().descendants().all(|n| n.kind() != CALL_EXPR));
}
```

- [ ] **Step 2: Run `cargo test -p nss-syntax --test parse`.** Expected: the new snapshots fail.
- [ ] **Step 3: Implement the Pratt parser** using `checkpoint()` and `start_node_at()`.
- [ ] **Step 4: Run `cargo test -p nss-syntax`, then `cargo insta review`.** Check that the
  precedence trees are right. Expected: all tests pass, and the proptests still pass.
- [ ] **Step 5: Commit** with `git commit -m "feat(syntax): Pratt expression parser"`.

---

### Task 4: Sections, declarations, imports, and error cases

**Files:**
- Modify: `src/parser/entries.rs`
- Test: `tests/parse.rs`

**Interfaces:**
- Consumes: `expr` and `block_expr` (Task 3).
- Produces: the node shapes Task 6 relies on:
  - `SECTION{KEY_PATH BLOCK}`
  - `ASSIGN{KEY_PATH (EQ|COLON) expr}`
  - `VAR_DECL{DOLLAR IDENT EQ expr}`
  - `IMAGE_DECL{AT IMAGE_NAMES EQ expr}`. `IMAGE_NAMES` holds the names (`IDENT` or `DQ_STRING`),
    separated by commas.
  - `IMPORT{IDENT("import") [IDENT("lang"|"loc")] expr}`

**Grammar:**
- **Top level:**
  - `$` gives `VAR_DECL`.
  - `@` followed by an `IDENT` or `DQ_STRING`, then `,` or `=`, gives `IMAGE_DECL`.
  - `import` gives `IMPORT`.
  - Any other `IDENT` that is not an entry head starts a `KEY_PATH` (`IDENT` (`DOT` `IDENT`)*). If
    `{` follows, the result is a `SECTION`; if `=` or `:` follows, it is an `ASSIGN`. This covers
    `settings{}`, `theme.x=…` and the legacy `static{}`, which a later diagnostic flags.
- **Inside a `BLOCK`:** `ASSIGN`, `SECTION` and `IMPORT`. Key paths there may contain `-` pieces,
  for example `normal-disabled`; reuse the `PROP_NAME` adjacency rule.
- **Menu bodies:** these additionally allow `VAR_DECL` and `IMPORT`.

- [ ] **Step 1: Write the failing tests.** Add one snapshot test for each:
  - `settings{ priority=1 exclude.where = !process.is_explorer tip.enabled=true }`
  - `theme{ background{ color=#24273a effect=2 } item{ text{ normal-disabled = #a5adcb } } }`
  - `theme.name = "modern"`
  - `$color3 = @if(theme.islight,image.color3,'none')`
  - `@move_to, move_here='<svg/>'`
  - `@"Copy as path" = icon.copy`
  - `import 'imports/theme.nss' // trailing`
  - `theme{ import 'x.nss' }`
  - `import lang 'en.nss'`
  - `menu(title='t'){ $atrr = io.attributes(sel.path) item(title='h' checked=io.attribute.hidden(atrr)) }`

  Then add the non-snapshot tests:

```rust
#[test] fn unterminated_block_comment_keeps_everything() {
    let src = "item(title='a')\n/*\nmenu(title='b'){ item(title='c') }\n";
    let p = parse(src);
    assert_eq!(p.syntax().to_string(), src);
    assert!(p.errors().iter().any(|e| e.message.contains("unterminated")));
    assert_eq!(p.syntax().children().filter(|n| n.kind()==ITEM).count(), 1);
}
#[test] fn unterminated_string_reports_error() {
    let src = "item(title='abc cmd='x')\nitem(title='ok')";
    let p = parse(src);
    assert_eq!(p.syntax().to_string(), src);
    assert!(!p.errors().is_empty());
}
#[test] fn stray_tokens_become_error_and_parsing_resumes() {
    let p = parse("item(title='a') ))) item(title='b')");
    assert_eq!(p.syntax().children().filter(|n| n.kind()==ITEM).count(), 2);
    assert_eq!(p.syntax().children().filter(|n| n.kind()==ERROR).count(), 1);
}
```

- [ ] **Step 2: Run `cargo test -p nss-syntax --test parse`.** Expected: these tests fail.
- [ ] **Step 3: Implement the grammar.**
  - The parser reports unterminated tokens. A `BLOCK_COMMENT` that doesn't end with `*/` gives
    "unterminated block comment". `SQ`/`BT`/`DQ` strings that don't close give
    "unterminated string".
  - Both are reported at the token's range.
- [ ] **Step 4: Run `cargo test -p nss-syntax`, then `cargo insta review`.** Expected: all tests
  pass.
- [ ] **Step 5: Commit** with `git commit -m "feat(syntax): sections, declarations, imports, recovery"`.

---

### Task 5: Real-world fixtures

**Files:**
- Test: `tests/roundtrip.rs`. Add the fixture walk; the fixtures already exist under
  `tests/fixtures/`.
- Create: `crates/nss-syntax/examples/dump.rs`, which prints the tree and errors for a path given as
  an argument.

**Interfaces:**
- Consumes: `parse`.
- Produces: nothing new. This task is the acceptance gate for the parser.

- [ ] **Step 1: Write the test.**

```rust
#[test] fn fixtures_round_trip_without_errors() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut n = 0;
    for path in walk(&dir).filter(|p| p.extension().is_some_and(|e| e == "nss")) {
        let bytes = std::fs::read(&path).unwrap();
        let text = String::from_utf8(bytes).unwrap();  // all 21 fixtures are UTF-8 (some with BOM)
        let p = parse(&text);
        assert_eq!(p.syntax().to_string(), text, "{}", path.display());
        assert!(p.errors().is_empty(), "{}: {:?}", path.display(), p.errors());
        n += 1;
    }
    assert_eq!(n, 21);
}
```

  Also add `insta::assert_snapshot!(parse(develop_nss).debug_tree())` for `user/imports/develop.nss`
  and `user/imports/terminal.nss`.

- [ ] **Step 2: Run `cargo test -p nss-syntax --test roundtrip`.** Expected: this likely *fails* on
  real-world constructs the earlier tasks missed.
- [ ] **Step 3: Fix the grammar** until the test passes. For each failure, add a minimal case to
  `tests/parse.rs` first, so the fix carries its own test. Do not loosen the "no errors" assertion.
- [ ] **Step 4: Run `cargo test -p nss-syntax`.** Expected: all tests pass. Also run
  `cargo run -p nss-syntax --example dump -- crates/nss-syntax/tests/fixtures/user/shell.nss`
  and check that it prints a tree and "0 errors".
- [ ] **Step 5: Commit** with `git commit -m "test(syntax): real config fixtures round-trip with zero errors"`.

---

### Task 6: Typed AST views

**Files:**
- Create: `crates/nss-model/Cargo.toml` (dependency: `nss-syntax`, by path), `src/lib.rs`,
  `src/ast.rs`, `src/aliases.rs`, `src/flatten.rs`
- Test: `crates/nss-model/tests/ast.rs`

**Interfaces:**
- Consumes: `nss_syntax::{parse, SyntaxNode, SyntaxKind}`.
- Produces:
  - `pub trait AstNode: Sized { fn cast(node: SyntaxNode) -> Option<Self>; fn syntax(&self) -> &SyntaxNode; }`
  - `pub struct Root`, with `Root::parse(text) -> (Root, Vec<SyntaxError>)` and
    `fn entries(&self) -> impl Iterator<Item = Entry>`.
  - `pub enum Entry { Item(Item), Menu(Menu), Separator(Separator), Modify(Modify), Remove(Remove), Section(Section), Assign(Assign), VarDecl(VarDecl), ImageDecl(ImageDecl), Import(Import), Error(SyntaxNode) }`
    with `fn syntax(&self) -> &SyntaxNode`.
  - `pub trait HasProps: AstNode`, implemented by `Item`, `Menu`, `Separator`, `Modify` and `Remove`:
    - `fn props(&self) -> Vec<Property>`
    - `fn prop(&self, canonical: &str) -> Option<Property>`, which returns the *last* match
      because duplicates overwrite.
  - `Menu::body(&self) -> Vec<Entry>`.
  - `Item::command_groups(&self) -> Vec<Vec<Property>>`. This is the body split on commas, and is
    empty if there is no body.
  - `Property`:
    - `fn name_text(&self) -> String`, the name as written, e.g. `"cmd-line"`.
    - `fn canonical(&self) -> &'static str`.
    - `fn value(&self) -> PropValue`.
    - `fn value_text(&self) -> Option<String>`.
  - `pub enum PropValue { Bare, Expr(SyntaxNode), Block(SyntaxNode) }`.
  - `Section`: `fn key(&self) -> Vec<String>` (lowercased) and `fn children(&self) -> Vec<Entry>`.
  - `Assign`: `fn key(&self) -> Vec<String>` and `fn value(&self) -> Option<SyntaxNode>`.
  - `VarDecl`: `fn name(&self) -> String` and `fn value(&self) -> Option<SyntaxNode>`.
  - `ImageDecl`: `fn names(&self) -> Vec<String>`, normalised so that `"Copy as path"` becomes
    `copy_as_path`, plus `fn value(&self) -> Option<SyntaxNode>`.
  - `Import`:
    - `fn is_lang(&self) -> bool`
    - `fn path_literal(&self) -> Option<String>`, the string content without quotes, or `None` if
      the path isn't a plain string literal.
    - `fn is_partial(&self) -> bool`, true when the import sits inside a `BLOCK` or `MENU_BODY`.
  - `aliases::canonical_prop(name: &str) -> &'static str`. Unknown names are returned lowercased and
    leaked through a small interner, or use `Cow`; the implementer chooses. The alias table comes
    from reference §5:

    | Canonical | Aliases |
    |---|---|
    | `title` | `text` |
    | `vis` | `visibility` |
    | `sep` | `separator` |
    | `pos` | `position` |
    | `image` | `icon` |
    | `image.sel` | `image.select`, `image-sel`, `image-select` |
    | `menu` | `parent`, `sub`, `move` |
    | `col` | `column` |
    | `where` | `condition` |
    | `mode` | `sel` |
    | `in` | `path`, `location` |
    | `cmd` | `command` |
    | `args` | `arg`, `arguments` |
    | `dir` | `directory` |
    | `cmd-line` | `cmd-prompt`, `cmd.line`, `cmd.prompt` |
    | `cmd-ps` | `cmd-powershell`, `cmd.ps`, `cmd.powershell` |
    | `cmd-pwsh` | `cmd.pwsh` |
    | `cmd-shell` | `cmd.shell` |
    | `cmd-explorer` | `cmd.explorer` |
    | `commands` | `cmds` |

  - `flatten::flatten(root: &Root, section: &str) -> Vec<FlatAssign>`, where
    `pub struct FlatAssign { pub path: Vec<String>, pub value: SyntaxNode, pub range: TextRange }`
    and `path` excludes the section name. It merges `section{a{b=1}}`, `section.a.b=1` and
    `section{a.b=1}` into the same path `["a","b"]`, in source order. Partial imports are ignored
    here; Plan 2 resolves them across files.

- [ ] **Step 1: Write the failing tests** (against `include_str!` of the fixtures).

```rust
#[test] fn develop_menu_children() {
    let (root, _) = Root::parse(include_str!("../../nss-syntax/tests/fixtures/user/imports/develop.nss"));
    let menus: Vec<Menu> = root.entries().filter_map(|e| match e { Entry::Menu(m) => Some(m), _ => None }).collect();
    assert_eq!(menus.len(), 1);
    assert_eq!(menus[0].prop("title").unwrap().value_text().as_deref(), Some("'&Develop'"));
    let sub_titles: Vec<String> = menus[0].body().into_iter().filter_map(|e| match e {
        Entry::Menu(m) => m.prop("title").and_then(|p| p.value_text()), _ => None }).collect();
    assert_eq!(sub_titles, vec!["'editors'", "'git'", "'npm'", "'Uv'"]);   // hugo/nvm are inside /* */
}
#[test] fn alias_and_bare() {
    let (root, _) = Root::parse("item(text='a' separator admin cmd-prompt='/K x')");
    let Entry::Item(i) = root.entries().next().unwrap() else { panic!() };
    assert_eq!(i.prop("title").unwrap().name_text(), "text");
    assert!(matches!(i.prop("admin").unwrap().value(), PropValue::Bare));
    assert_eq!(i.prop("cmd-line").unwrap().canonical(), "cmd-line");
}
#[test] fn flatten_theme_mixed_forms() {
    let (root, _) = Root::parse("theme{ background{ color=#111 } background.opacity=65 } theme.font.size=15");
    let paths: Vec<String> = flatten(&root, "theme").iter().map(|f| f.path.join(".")).collect();
    assert_eq!(paths, vec!["background.color", "background.opacity", "font.size"]);
}
#[test] fn image_decl_names() {
    let (root, _) = Root::parse("@move_to, move_here='<svg/>' @\"Copy as path\"=icon.copy");
    let names: Vec<Vec<String>> = root.entries().filter_map(|e| match e { Entry::ImageDecl(d) => Some(d.names()), _ => None }).collect();
    assert_eq!(names, vec![vec!["move_to".to_string(), "move_here".into()], vec!["copy_as_path".into()]]);
}
#[test] fn import_kinds() {
    let (root, _) = Root::parse("import 'imports/a.nss'\ntheme{ import 'b.nss' }\nimport lang 'en.nss'");
    let imports: Vec<Import> = root.syntax().descendants().filter_map(Import::cast).collect();
    assert_eq!(imports.iter().map(|i| (i.path_literal().unwrap(), i.is_partial(), i.is_lang())).collect::<Vec<_>>(),
        vec![("imports/a.nss".into(), false, false), ("b.nss".into(), true, false), ("en.nss".into(), false, true)]);
}
```

- [ ] **Step 2: Run `cargo test -p nss-model --test ast`.** Expected: compile failure.
- [ ] **Step 3: Implement the views.**
- [ ] **Step 4: Run `cargo test -p nss-model --test ast`.** Expected: all tests pass.
- [ ] **Step 5: Commit** with `git commit -m "feat(model): typed AST views, alias table, section flattening"`.

---

### Task 7: Property edits and string literals

**Files:**
- Create: `crates/nss-model/src/edit.rs`
- Test: `crates/nss-model/tests/edit.rs`

**Interfaces:**
- Consumes: `HasProps` and `Property` (Task 6).
- Produces:
  - `pub struct TextEdit { pub range: TextRange, pub insert: String }`.
  - `pub fn apply_edits(text: &str, edits: &[TextEdit]) -> String`. Edits must not overlap; apply
    them in descending order of start position.
  - `pub enum NewValue { Bare, Raw(String) }`. `Raw` is expression source text, inserted verbatim.
  - `pub fn set_property(entry: &impl HasProps, canonical: &str, value: NewValue) -> Vec<TextEdit>`
  - `pub fn remove_property(entry: &impl HasProps, canonical: &str) -> Vec<TextEdit>`
  - `pub fn string_literal(s: &str) -> String`
  - `pub enum QuoteStyle { Single, Backtick, Double }` with
    `pub fn string_literal_styled(s: &str, preferred: QuoteStyle) -> String`
  - `pub fn preferred_quote(root: &Root, canonical: &str) -> QuoteStyle`. It returns the most common
    quote used for that property in the file, and `Single` by default.

**Rules:**
- **`set_property` on an existing property (alias included):** replace only the value span.
  - Bare → `name=value`: insert `=value` after the name.
  - Valued → `NewValue::Bare`: delete from the `=` through the end of the value.
  - Keep the name as written.
- **`set_property` on a missing property:** append it, using the canonical name.
  - If the entry has no `PROP_LIST` (bare `separator`), insert `(name=value)` directly after the head.
  - If the existing props sit on one line, insert ` name=value` before `)`.
  - If they span lines, insert a newline, the indentation of the last property's line, then
    `name=value`, after the last property.
- **`remove_property`:**
  - If the property is the only significant token on its line, delete the whole line, including
    its newline.
  - Otherwise, delete the property and the whitespace before it.
  - If no property is left, also remove `()`. The only exception is `separator`, where removing the
    list is fine either way.
- **`string_literal`:**
  - Prefer `'…'`, with `@` written as `@@`.
  - If the text contains `'`, use backticks (also with `@@`).
  - If it contains both `'` and a backtick, use `"…"` with `\"` and `\\` escapes. Double-quoted
    strings don't interpolate, so `@` stays as it is.
  - Newlines are only possible in `'` or backtick strings. A string containing `'`, a backtick
    *and* a newline uses `"` with `\n`.

- [ ] **Step 1: Write the failing tests.**

```rust
fn first_item(src: &str) -> Item { /* Root::parse, take first Entry::Item */ }
#[test] fn replace_value_keeps_everything_else() {
    let src = "// c\nitem(title='a'  image=\\uE115 /* keep */ cmd='x') // tail\n";
    let out = apply_edits(src, &set_property(&first_item(src), "title", NewValue::Raw("'b'".into())));
    assert_eq!(out, "// c\nitem(title='b'  image=\\uE115 /* keep */ cmd='x') // tail\n");
}
#[test] fn alias_name_preserved() {
    let src = "item(text='a')";
    assert_eq!(apply_edits(src, &set_property(&first_item(src), "title", NewValue::Raw("'b'".into()))), "item(text='b')");
}
#[test] fn bare_to_valued_and_back() {
    let src = "item(title='a' admin)";
    let s1 = apply_edits(src, &set_property(&first_item(src), "admin", NewValue::Raw("key.shift()".into())));
    assert_eq!(s1, "item(title='a' admin=key.shift())");
    assert_eq!(apply_edits(&s1, &set_property(&first_item(&s1), "admin", NewValue::Bare)), src);
}
#[test] fn add_to_single_line() {
    let src = "item(title='a')";
    assert_eq!(apply_edits(src, &set_property(&first_item(src), "tip", NewValue::Raw("'t'".into()))), "item(title='a' tip='t')");
}
#[test] fn add_to_multiline_matches_indent() {
    let src = "item(title='a'\n\t\tcmd='x')";
    assert_eq!(apply_edits(src, &set_property(&first_item(src), "admin", NewValue::Bare)), "item(title='a'\n\t\tcmd='x'\n\t\tadmin)");
}
#[test] fn remove_own_line_and_inline() {
    let src = "item(title='a'\n\tcmd='x'\n\tadmin)";
    assert_eq!(apply_edits(src, &remove_property(&first_item(src), "cmd")), "item(title='a'\n\tadmin)");
    let src2 = "item(title='a' admin cmd='x')";
    assert_eq!(apply_edits(src2, &remove_property(&first_item(src2), "admin")), "item(title='a' cmd='x')");
}
#[test] fn multibyte_before_edit_point() {
    let src = "item(title='héllo ✓' tip='a')";
    assert_eq!(apply_edits(src, &set_property(&first_item(src), "tip", NewValue::Raw("'b'".into()))), "item(title='héllo ✓' tip='b')");
}
#[test] fn literal_quoting() {
    assert_eq!(string_literal("Open"), "'Open'");
    assert_eq!(string_literal("me@home"), "'me@@home'");
    assert_eq!(string_literal("it's"), "`it's`");
    assert_eq!(string_literal("it's `x` @y"), r#""it's `x` @y""#);
    assert_eq!(string_literal(r#"C:\a "b""#), r#"'C:\a "b"'"#);
}
#[test] fn literal_round_trips_through_parser() {
    for s in ["a", "it's @home", "x'y`z\"w\\"] {
        let src = format!("item(title={})", string_literal(s));
        assert!(nss_syntax::parse(&src).errors().is_empty(), "{src}");
    }
}
```

- [ ] **Step 2: Run `cargo test -p nss-model --test edit`.** Expected: compile failure.
- [ ] **Step 3: Implement** `edit.rs` following the rules above.
- [ ] **Step 4: Run `cargo test -p nss-model --test edit`.** Expected: all tests pass.
- [ ] **Step 5: Commit** with `git commit -m "feat(model): minimal property edits and string literal quoting"`.

---

### Task 8: Entry insert, delete and move

**Files:**
- Create: `crates/nss-model/src/edit_entries.rs`
- Test: `crates/nss-model/tests/edit_entries.rs`

**Interfaces:**
- Consumes: `TextEdit`, `apply_edits` (Task 7); `Entry`, `Menu`, `Root` (Task 6).
- Produces:
  - `pub enum Container { Root(Root), Menu(Menu) }`. It is the target of insert and move; the
    `MENU_BODY` is the menu's.
  - `pub fn insert_entry(c: &Container, index: usize, entry_src: &str) -> Vec<TextEdit>`.
    `entry_src` is single-line or multi-line text with no leading indentation.
  - `pub fn delete_entry(e: &Entry) -> Vec<TextEdit>`.
  - `pub fn move_entry(e: &Entry, target: &Container, index: usize) -> Vec<TextEdit>`. This returns
    the delete and insert edits together. When the target lies inside `e` itself, it returns an
    empty list.
  - `pub fn newline_style(text: &str) -> &'static str` returns `"\r\n"` if the first newline in the
    file is CRLF, and `"\n"` otherwise.
  - `pub fn indent_unit(text: &str) -> String` returns `"\t"` if any line starts with a tab, and
    otherwise the smallest non-zero run of leading spaces. The default is 4 spaces.

**Rules:**
- **Index:** `index` counts the container's `Entry` children. Pass `len` to append.
- **Insert position:** at the start of the line holding entry `index`. To append, insert before the
  closing `}` line, or at EOF for `Root`.
- **Insert text:**
  - Indentation: the indentation of the sibling entry at `index` (or the previous sibling). With no
    siblings, the parent's indentation plus one `indent_unit`.
  - Each line of `entry_src` gets that indentation.
  - Line endings use the file's `newline_style`.
  - If `{` and `}` share a line (`menu(…){ }`), first split them onto separate lines.
- **Delete:**
  - If the entry occupies whole lines, remove from the start of its first line through the newline
    at the end of its last line. A trailing `// comment` on that last line goes with it.
  - Otherwise, remove just the node and one adjacent space.
  - Comments on the lines *above* are never removed.
- **Move:** take the entry's text, from the start of its node to the end of its node, and re-indent
  it. Strip the original first line's indentation from every line, then apply the target
  indentation. Insert it at the target and delete the original.

- [ ] **Step 1: Write the failing tests.**

```rust
#[test] fn insert_into_menu_matches_tabs() {
    let src = "menu(title='m'){\n\titem(title='a')\n}\n";
    let out = apply_edits(src, &insert_entry(&menu_container(src), 1, "item(title='b')"));
    assert_eq!(out, "menu(title='m'){\n\titem(title='a')\n\titem(title='b')\n}\n");
}
#[test] fn insert_preserves_crlf() {
    let src = "menu(title='m'){\r\n    item(title='a')\r\n}\r\n";
    let out = apply_edits(src, &insert_entry(&menu_container(src), 0, "separator"));
    assert_eq!(out, "menu(title='m'){\r\n    separator\r\n    item(title='a')\r\n}\r\n");
}
#[test] fn insert_into_empty_inline_body() {
    let src = "menu(title='m'){ }\n";
    let out = apply_edits(src, &insert_entry(&menu_container(src), 0, "item(title='a')"));
    assert_eq!(out, "menu(title='m'){\n    item(title='a')\n}\n");
}
#[test] fn delete_keeps_comment_above() {
    let src = "// Git Bash\nitem(title='a') // gone\nitem(title='b')\n";
    let (root, _) = Root::parse(src);
    let first = root.entries().next().unwrap();
    assert_eq!(apply_edits(src, &delete_entry(&first)), "// Git Bash\nitem(title='b')\n");
}
#[test] fn move_into_submenu_reindents() {
    let src = "item(title='x'\n\tcmd='y')\nmenu(title='m'){\n\titem(title='a')\n}\n";
    // move item x to end of menu m
    let out = /* move_entry(first entry, menu m, 1) */;
    assert_eq!(out, "menu(title='m'){\n\titem(title='a')\n\titem(title='x'\n\t\tcmd='y')\n}\n");
}
#[test] fn move_into_itself_is_noop() { /* menu moved into its own body → empty Vec */ }
#[test] fn develop_fixture_edit_is_local() {
    // Insert an item into the 'git' submenu of develop.nss.
    // Diff old vs new: exactly one added line, nothing else changed.
}
```

- [ ] **Step 2: Run `cargo test -p nss-model --test edit_entries`.** Expected: compile failure.
- [ ] **Step 3: Implement** `edit_entries.rs`.
- [ ] **Step 4: Run `cargo test -p nss-model`.** Expected: all tests pass.
- [ ] **Step 5: Commit** with `git commit -m "feat(model): insert/delete/move entries with indent and newline matching"`.

---

### Task 9: Source files and project loading

**Files:**
- Create: `crates/nss-model/src/project.rs`. New dependencies: `encoding_rs = "0.8"`; dev-dependency
  `tempfile = "3"`.
- Test: `crates/nss-model/tests/project.rs`

**Interfaces:**
- Consumes: `Root`, `Import` (Task 6).
- Produces:
  - `pub enum Encoding { Utf8, Utf8Bom, Utf16LeBom }`
  - `pub struct SourceFile { pub path: PathBuf, pub text: String, pub encoding: Encoding }`
    - `SourceFile::load(path: &Path) -> io::Result<SourceFile>`. The BOM is stripped from `text` and
      recorded in `encoding`. Invalid UTF-8 is an `io::ErrorKind::InvalidData` error, never a lossy
      decode.
    - `SourceFile::save(&self) -> io::Result<()>`. It re-adds the BOM and writes to a temp file in the
      same folder, then renames it over the original. Write *through* symlinks: resolve the link with
      `std::fs::canonicalize` first, and never replace the link itself.
  - `pub struct ImportEdge { pub from: PathBuf, pub to: PathBuf, pub range: TextRange, pub partial: bool, pub lang: bool, pub exists: bool }`
  - `pub struct Project { pub root: PathBuf, pub files: BTreeMap<PathBuf, SourceFile>, pub imports: Vec<ImportEdge>, pub unresolved: Vec<(PathBuf, TextRange)> }`
    - `Project::open(root: &Path) -> io::Result<Project>`. It loads every `*.nss` under `root`
      recursively, skipping `.nss-editor/` and `.git/`, then builds the import edges from each
      file's `Import` nodes. Paths are relative to the importing file's directory, and `%VAR%` is
      expanded from the environment.
      - An import whose path isn't a plain literal, or contains `@`, goes into `unresolved`.
      - An import of a file that doesn't exist becomes an edge with `exists=false`.
      - It is an error if `root/shell.nss` is missing (`io::ErrorKind::NotFound`).
    - `Project::reachable(&self) -> BTreeSet<PathBuf>`: the files reachable from `root/shell.nss`
      through existing edges. A visited set makes this cycle-safe.
  - All paths in `Project` are absolute and come from `root.join(relative)` without canonicalising.
    This keeps symlinked project folders displayed as the user opened them.

- [ ] **Step 1: Write the failing tests.**

```rust
#[test] fn user_fixture_project() {
    let p = Project::open(&fixtures().join("user")).unwrap();
    assert_eq!(p.files.len(), 12);
    let reach = p.reachable();
    assert_eq!(reach.len(), 10);                                     // 2 of 3 themes are commented out
    assert!(reach.iter().any(|f| f.ends_with("catppuccin-macchiato-blue.nss")));
    assert!(!reach.iter().any(|f| f.ends_with("catppuccin-mocha-blue.nss")));
}
#[test] fn bom_and_no_bom_save_identically() {
    for name in ["imports/develop.nss" /* BOM */, "imports/goto.nss" /* no BOM */] {
        let tmp = copy_fixture_to_temp("user", name);
        let before = std::fs::read(&tmp).unwrap();
        SourceFile::load(&tmp).unwrap().save().unwrap();
        assert_eq!(std::fs::read(&tmp).unwrap(), before, "{name}");
    }
}
#[test] fn utf16_round_trip() { /* write "\u{FEFF}item(title='ü')" as UTF-16LE with BOM; load → text has no BOM, encoding Utf16LeBom; save → identical bytes */ }
#[test] fn import_cycle_and_missing() {
    // shell.nss imports a.nss; a.nss imports shell.nss and missing.nss
    // → reachable = {shell, a}; one edge with exists=false; no hang
}
#[test] fn partial_import_flagged() { /* theme{ import 'x.nss' } → edge.partial == true */ }
#[cfg(windows)] #[test] fn save_writes_through_symlink_when_permitted() {
    // Create a file symlink (skip the test if std::os::windows::fs::symlink_file fails: no privilege);
    // save via link path → target updated, link still a symlink.
}
```

- [ ] **Step 2: Run `cargo test -p nss-model --test project`.** Expected: compile failure.
- [ ] **Step 3: Implement** `project.rs`.
- [ ] **Step 4: Run `cargo test --workspace`.** Expected: all tests pass. Also run
  `cargo clippy --workspace -- -D warnings`, which must be clean.
- [ ] **Step 5: Commit** with `git commit -m "feat(model): encoding-preserving source files and project import graph"`.

---

## Done when

All three of these hold on the GNU toolchain:
- `cargo test --workspace` passes.
- `cargo clippy --workspace -- -D warnings` is clean.
- The dump example prints 0 errors for every fixture.

Plan 2 builds the app shell (outline, text editor, file watching, diagnostics) on these APIs.
