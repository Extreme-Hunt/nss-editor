# Lessons

> This is a record of the work as it was done. What holds now is in the [status](status.md).

## 2026-12-09: the preview was never checked against the real menu

**What happened:** Plans 3–5 built and tested the preview against the evaluator's own idea of Shell
(tables, fonts, icons), but never against a screenshot of the real menu for the user's config. The
user found bold text (wrong font face), tofu icons (Shell's own glyph font not used), Windows 10
taskbar items with duplicates on Windows 11, and no way to judge translucency.

**Rules:**
- For anything that simulates an external program, get ground truth first: screenshots of the real
  thing for the user's own config and OS version, and turn them into golden tests.
- Font lookup by family name must use the typographic family (name ID 16) and the weight/italic
  fields; subfamily "Regular" (ID 2) is not a weight.
- Model OS-version differences explicitly (Windows 10 vs 11) instead of one table.
- When a program ships its own resources (fonts, icons), use them (read-only) instead of the closest
  system substitute.

## 2026-12-27: a wall-clock limit made tests fail under load

**What happened:** tests of the preview failed now and then with many running at once, in hovering, scrolling and
rebuilding, which looked like timing in the tests. The theme had a time limit of its own that the tests didn't switch
off; when it ran out, the menu had other sizes and a click missed its row.

**Rules:**
- Print what the failing test sees before changing how long it waits. Raise the load until it fails every time.
- One switch turns off every wall-clock limit of a build. A new limit goes through it.

## 2026-12-27: numbers from a setup that wasn't the same

**What happened:** the first comparison said an edit had become 60 % slower. The new version had one of Windows' entries
selected at that point, which the old one can't.

**Rule:** before looking for a cause in the code, check that both versions are measured in the same state.

## 2026-12-28: a measurement of nothing

**What happened:** the scroll was timed over 200 frames, but the menu had reached its end after a few: 24 of them moved.

**Rule:** a measurement asserts that what it measures happens, in every frame it counts.
