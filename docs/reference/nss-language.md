# Nilesoft Shell `.nss` language reference

Compiled 2026-12-07 from https://nilesoft.org/docs (all subpages) and the parser source at
https://github.com/moudey/Shell (`src/dll/src/Parser/*.cpp`). Where docs and parser disagree,
the parser wins and is marked **[src]**. Source is newer than the last tagged release
(v1.9.15); the installed target is **1.9.18** — small differences are possible.
Sections 5 and 5a were checked on 2026-12-22 against the source at commit 81ec1a4 (1.9.19). The
code they describe is older than 1.9.18 in every file's history, so 1.9.18 should behave the same.

## 1. Lexical / syntax
- **Case-insensitive** everywhere. Encoding: UTF-8 (with/without BOM) or UTF-16LE.
- **Comments:** `// …` to EOL, `/* … */` block. Inside `'…'` and `` `…` `` strings, `/* */` is
  still stripped but `//` is kept (URLs survive) [src].
- **Strings:**
  - `"…"`: literal, escapes `\" \\ \0 \n \r \t \v \f \b \xHHHH \uHHHH \UHHHHHHHH`, plus `\q`→`"`,
    `\a`→`'` [src]. No interpolation. No raw newlines.
  - `'…'` and `` `…` ``: interpolated, no escapes, may span lines. Interpolation:
    `@ident.chain(args)`, `@(expr)`, `@{stmts}`, `@"str"`, `@@`→`@`, `%ENV%` expanded
    (left as-is if undefined).
- **`@` outside strings** is an optional prefix: `@sel.path` ≡ `sel.path`; `@(…)` groups.
- **Bare glyph literal** `\uE0F3` is a valid expression term (`image=\uE249`).
- **Numbers:** decimal, `0x` hex, floats (`-2.0`, `.5`). No exponents.
- **Colors:** `#RGB #RGBA #RGBAA #RRGGBB #RRGGBBAA`; methods `.light(n) .dark(n) .invert .opacity(n)`;
  `color.<140 names>`, `color.rgb(r,g,b)`, `color.rgba(...)`.
- **Constants:** `true/yes/ok`, `false/no`, `null/nil`, `auto none default inherit parent top
  bottom before after both hidden remove disable(d) enable(d) normal show visible minimized
  maximized static label`.
- **Arrays** `[a, b, [c, d]]`, indexing `x[i]`.
- **Assignment:** `key=value` **or `key:value`** [src]; dotted `key.sub=value` (≤5 segments);
  block `key { sub=value }`; mixable. Property names may use `-` as segment separator (`cmd-line`).
- **Variables:** `$name = expr` at top level (global) or inside a `menu{}` body (local). Read as
  `$name`, `name`, `@name`, `var.name`, `var(expr)`. Resolution order for bare ident:
  namespace function → constant → variable.
- **Image declarations:** `@id[, alias…] = expr` → used as `icon.id`. `@"Copy as path"` normalises to
  `copy_as_path`.
- **Imports:** `import 'path'` / `"path"` / any path expression; relative to importing file;
  duplicates allowed.
  - Top level → parsed as a whole config.
  - Inside a block (`theme { import 'x' }`, `settings{}`, nested theme/settings blocks, `menu{}`
    body) → parsed as a *partial* (the block's inner content).
  - `import lang 'file'` / `import loc 'file'` → `key="value"` lines read as `loc.key`; inline
    `lang{}` / `loc{}` blocks too.
- **Expression grammar [src]:** C-like; `and or not`; ternary; `= += -=` (assignment!); `{ stmts }`;
  `if(c){…}else{…}`; `for(i=0, cond, body)`; `foreach(var, sel.files, …)`; calls
  `ns.fn(args).member`; unary `+ - ! ~`.
- **Precedence (low→high), each operator its own level [src]:** `,` < `= -= +=` < `?:` < `||` <
  `&&` < `|` < `^` < `&` < `==` < `!=` < `> >= < <=` < `<< >>` < `+` < `-` < `*` < `/` < `%` <
  unary. (Quirk: `a*b%c` = `a*(b%c)`.)

## 2. Top-level entries
Current: `settings{}`/`settings.x=`, `theme{}`/`theme.x=`, `modify(…)` (aliases `set update
change`), `remove(…)`, `item(…)`, `menu(…){…}`, `separator`/`sep` (optional `(…)`), `$var=`,
`@image=`, `import`, `lang{}`/`loc{}`. `modify`/`remove` are also allowed inside `menu{}`.

Legacy, **rejected** by the current parser: `shell{}`, `static{}`, `dynamic{}`, `images{}`,
`variables{}`, `import <section> path`.

## 3. `settings` keys
| Key | Meaning |
|---|---|
| `priority` | number (sample uses 1; effect unclear) |
| `showdelay` | 0–4000 ms submenu delay |
| `exclude` (=`.where`), `exclude.where/.window/.process` | expr / window name(s) / process name(s) where Shell is inactive |
| `tip` (=`.enabled`), `tip.enabled`, `tip.default/.primary/.info/.success/.warning/.danger` (`[bg, text]`) | tooltips |
| `tip.border`, `.width` (200–2000), `.opacity` (0–100), `.radius` (0–3), `.time` (s, float), `.padding` (`[x,y]` or l/t/r/b) | tooltip look |
| `modify` (=`.enabled`), `modify.image` (0/1/2), `.title .visibility .parent .position .separator` (bool), `.auto` | modify processing; `modify=false` turns off every rule and `remove.*`, the others one property of the rules |
| `modify.remove.duplicate`, `.remove.disabled`, `.remove.separator` | cleanup of system items [src] |
| `new.enabled`, `new.image` | new-item processing; off: no entry of the config is shown |
| `screenshot.enabled`, `screenshot.directory` | [src] |

## 4. `theme` keys
- `name`: `auto system classic light dark highcontrast black white modern custom` (also `theme="modern"`)
- `dark`: `true false default auto`
- `view`: `view.auto .compact .small .medium .large .wide`
- `background`: `color`, `opacity` (0–100), `effect` (0 none, 1 transparent, 2 blur, 3 acrylic, or
  `[3, tint, opacity]`; [src] `effect.mica`, `effect.tabbed`), `tintcolor` [src], `image` [src],
  `gradient { enabled, linear=[x1,x2,y1,y2], radial=[cx,cy,r,fx,fy], stop=[offset,color(,opacity)] | [[…],…] }`
- `item`: `opacity`, `radius` (0–3), `prefix` (auto/0/1/2), `text|back|border` each with
  `normal normal.disabled select select.disabled` (direct value sets all; `normal-disabled` spelling
  also used in the wild), `text.align` [src], `padding`, `margin` (l/t/r/b)
- `border`: `enabled`, `size` (0–10), `color`, `opacity`, `radius`, `padding`
- `shadow`: `enabled`, `size` (0–30), `color`, `opacity`, `offset` (0–30)
- `font`: `size` (≥6), `name`, `weight` (1–9), `italic`
- `separator`: `size` (0–40), `color`, `opacity`, `margin`
- `symbol`: `normal normal.disabled select select.disabled`; sub-blocks `chevron`, `checkmark`,
  `bullet` with the same four
- `image`: `enabled`, `color=[c1,c2,c3]` (→ `image.color1/2/3` in SVG), `gap`, `size` [src],
  `glyph` (default glyph font), `scale`, `align`/`display` (0 checkmark, 1 image, 2 both)
- `layout`: `rtl`, `popup` / `popup.align` (−20…20), `width` [src]
- `tip` inside theme (same keys as settings.tip) [src]
- Padding/margin shorthand: `[l,r,t,b]` | `[x,y]` | `n`
- Read-only: `theme.isdark .islight .ishighcontrast .dpi`, `theme.background.opacity`, …

## 5. Item / menu properties (aliases in parens; "bare" = valid without `=value`)
**Validation:** `where` (`condition`) bool expr; `mode` (`sel`) `none single multi_unique
multi_single multiple` / `mode.*`; `type` quoted pipe list — `* file dir|directory drive|root fixed
usb dvd vhd removable remote back back.<x>|<x>.back desktop namespace computer recyclebin taskbar
start edit titlebar`, `~`/`-` excludes; **literal only, no expressions**; default = all except taskbar.

**Filter (modify/remove):** `find` (see below), `in` (`path`, `location`: the submenu's full path),
`clsid`. modify/remove need `find` or `where`; modify needs ≥2 properties; remove ⇒ `vis=0`.

**Menuitem:** `title` (`text`; what follows a real tab is right-aligned: `\t` in a `"…"` string, never a backslash and a `t` in evaluated text), `vis` (`visibility`: normal/enable, disable,
hidden, remove, static, label), `sep` (`separator`: none, before/top, after/bottom, both; bare=both),
`pos` (`position`: auto top middle bottom | int | `indexof(…)`), `image` (`icon`; bare = from cmd; inherit/parent,
cmd, none/null, expr), `image.sel`/`image.select`, `menu` (`parent sub move`: the full path of a submenu), `checked` (0/1/2;
bare=1; items), `default`, `expanded` (menus; bare=true), `col` (`column`; bare=1), `keys` (items),
`tip` (`"text"` | `[text, tip.<kind>, seconds]`), `id` [src].

**Command (items):** `cmd` (`command`; bare = run args via cmd.exe); typed `cmd-line`/`cmd-prompt`,
`cmd-ps`/`cmd-powershell`, `cmd-pwsh`, `cmd-shell`, `cmd-explorer` (value = args; not with `args`);
`args` (`arg arguments`; `args { stmts }` allowed); `dir` (`directory`); `admin` (bare or bool);
`window` (hidden show visible normal minimized maximized); `wait` (bare=1); `invoke` (0/single,
1/multiple); `verb` (open openas runas edit explore properties print find null). Multiple command
groups: `item(…){ cmd='a' args='x', cmd='b' }` or `commands`/`cmds`.

modify allows: `type clsid in where find vis mode title tip menu pos sep image image.sel keys checked invoke`.

## 5a. How rules find, move and place items [src]
From `FindPattern.h`, `MenuItem.h` and `ContextMenu.cpp` (`build_main_system_menuitems`,
`prepare_new_items`, `prepare_system_items2`, `OnInitMenuPopup`).

**Titles** are compared without `&` markers, up to the first tab, without trailing dots, ignoring
case. `find='"customize this folder..."'` never matches; leave the dots out.

**`find`**: alternatives separated by `|`; any match is enough.
| Pattern | Matches |
|---|---|
| `"x"` | exactly the title `x` (the docs say "whole word") |
| `x`, `*x*` | contains `x` |
| `x*`, `*x` | starts, ends with `x` |
| `!"x"`, `!*x`, `x*!` | not; `!` only counts next to `"` or `*`: a plain `!x` looks for the text `!x` |
| `.x`, `:x` | the extension, the path of a selected file |

On an item or menu entry `find` is about the selection: every selected file has to match (its name
without extension, for a plain pattern), and with nothing selected the entry is not shown.

**Rules** run in file order, wherever they are written, first over each submenu, then the top level.
- They see the item's original title, not one an earlier rule gave it.
- `in`: without it (or empty) a rule only sees the **top level**. `*` is anywhere; anything else is
  the whole path from the root (`develop/git`), never a pattern.
- Without `mode` a rule runs for any selection (an entry defaults to `single`). Without `type` it
  skips the taskbar.
- `menu=` takes the full path. `/` is the top level. In a submenu a rule with `menu=` also needs a
  `find`; with only a `where` it is skipped.
- A moved item is out of reach of later rules, except one moved to the top level.
- If no menu has that path the item is not shown: no menu is created.
- `pos` and `sep` come from the last rule that matched; if that one has none they are reset. Other
  properties stay.

**`menu=` on an entry of the config** is split at `/` first, so a slash in a title is written `//`
(`menu='Pin//Unpin'`; a rule writes `menu='Pin/Unpin'`). An empty path does not move it. An entry
written inside a menu's body is only known once that menu was opened, so `menu=` is only reliable on
top-level entries.

**`pos`**: Shell first joins the groups: new `top`, Windows' `top` and `auto`, then new `auto` (in a
submenu at the end; at the top level near a separator), the `bottom`s, and the `middle`s at half.
Then the numbers and `indexof` are inserted one at a time into the list so far, new entries before
Windows' items. A number past the end, or below 0, is the end; -1 to -5 are bottom, top, middle,
auto, none. The entries of an `expanded` menu count one by one. The lines `sep=` draws come last and
don't count.
- `indexof('title'[, offset[, fallback]])` is a place, not a number: no arithmetic. The title is a
  `find` pattern; the first alternative that matches anything wins. The entry goes `offset` rows
  (default 0: right before it) after the match; without a match to `fallback`, of which only `top`
  and `middle` count, else to the end.

The preview differs in one point: at the top level it puts new `auto` entries after the first
separator, as in the user's Windows 11 screenshots; the source looks for the one nearest the middle.

## 6. Expression namespaces (selected; see docs for full)
- `sel`: `(quote,sep)`, `.path(.name .title .quote .length .raw) .short .raw .root .name .title
  .parent/.location .dir .count .back .type .mode .curdir .file(.ext .name .title .quote .len)
  .get(i) .readonly .hidden .paths .files .dirs .names .exts .titles .types … .lnk .meta(..)`
- `this`: `.id` / `this.id(id.a,id.b)`, `.title/.name(.len) .type(0 item,1 menu,2 sep) .pos .count
  .disabled .checked .sys .level .isuwp .clsid .verb .parent(.id .name .title)`
- `window`/`wnd`: `.is_taskbar .is_desktop .is_explorer .is_tree/.is_side/.is_nav .is_edit .is_start
  .is_titlebar .is_contextmenuhandler .handle .name .title .owner .parent .module .instance .id .send .post .command`
- `process`: `.name .id .path .handle .is_explorer .used .is_started(x)`
- `key`/`keys`: `key(key.shift,…)`, `key.shift()`, `keys.shift`, names: shift/lshift/rshift,
  control/ctrl…, alt…, win…, lbutton rbutton mbutton apps f1–f12 arrows enter escape tab space…
- `sys`: `.name .type .is64 .dark .is7…is11 .isorgreater .isorearlier .ver(.major .minor .build)
  .lang .langid .extended .var('X') .expand .datetime(…) .root .dir .bin .bin32 .bin64 .wow .prog
  .prog32 .programdata .appdata .temp .users .templates`
- `user`: `.name .home .desktop .documents .downloads .appdata .localappdata .temp .profile .sendto
  .startmenu .pictures .music .videos …`
- `app`: `.dir .cfg .exe .dll .name .ver .is64 .about .reload .unload`
- `path`, `str`, `io`, `reg`, `msg`, `command`, `clipboard`, `input`, `ini`, `regex`,
  `appx`/`package`/`uwp`, `color`, `font`, `theme`, `tip`, `mode`, `type`, `vis`, `sep`, `pos`,
  `view`, `effect`, `cmd`; globals `if null len quote char var tohex toint equal not greater less shl
  shr indexof eval print random for foreach break continue`.
  (Full member lists: https://nilesoft.org/docs/functions.)

Details that differ from the docs or are easy to get wrong [src]:
- `reg.exists(key[, name])` checks the key, or with a name a value of any type. `reg.get` is null
  for binary and multi-string values, and reads QWORDs. A key without a hive is under HKCU; HKCC is
  not a hive.
- `path.combine` does not restart at an absolute part, and an empty part clears what came before.
- String lengths and indexes count UTF-16 units.
- `regex.match` must match the whole text, and the third argument of `str.find` is ignore-case. The
  editor's evaluator does not follow Shell in these two.

## 7. Built-in `id.*` / `title.*` / `icon.*`
`id.X`, `id.X.title`, `id.X.icon` (= `icon.X`), `title.X`. ~200 ids (cut, copy, paste, rename,
delete, open_with, send_to, share, properties, pin_to_start, … see https://nilesoft.org/docs/functions/id
and `IdentHash.h`). User `@name` declarations add `icon.name`.

## 8. Image forms
`icon.x` / `icon.x(c1,c2,size)`; glyph `\uE0F3`, `[\uE194, #f00]`, `[glyph, color, size, "Font"]`,
`[[g1,c1],[g2,c2],size,font]`; `image.glyph(code,color,size,font)`, `image.segoe/.fluent/.mdl`;
color swatch `#0f0` / `image.rect(c,size)`; file `'C:\x.ico'` / exe / dll with `,index` or `,-resid`,
`image.res(path,idx)`, `image(path,idx)`; SVG string (PlutoSVG), `image.svg('<svg…>')`,
`image.svgf(path)`, `@image.color1/2/3` interpolation; keywords bare `image`, `inherit/parent`,
`cmd`, `none/null`, `image.default`; `image.sel=`.

## 9. shell.exe and reload
Switches (`-` or `/`): `-register` (`-r -e -enable`), `-unregister` (`-u -d -disable`), `-restart`
(restart Explorer), `-treat` (`-t`, disable Win11 menu), `-silent` (`-s`), `-force` (`-f`), `-?`.
No args → manager GUI. Admin required.

**No auto-reload on save.** Reload via Ctrl+right-click (desktop/taskbar), Ctrl+Shift+right-click,
`app.reload`, or Explorer restart. Exception: after a *failed* load, the main `shell.nss` mtime is
re-checked on each open. Config path: registry value `config`, else `shell.nss` beside the DLL.
Errors → `shell.log` in install dir.

## 10. Parser-writer notes
- Whitespace/newline-insensitive; properties separated by whitespace only; `;` is not a token; `,`
  separates command groups only inside an item `{…}` body.
- Bare flags (`admin sep image checked col expanded wait invoke dir args cmd`) → peek for `=`/`:`.
- `type` value has its own literal grammar.
- `title=''` means unset.
- Inside expressions `=` assigns; only `==` compares.
- item/menu need `title` or `image`; duplicate `image` is an error, other duplicates overwrite.
- Docs still show legacy syntax; follow the parser.
