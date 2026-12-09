# Lessons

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
