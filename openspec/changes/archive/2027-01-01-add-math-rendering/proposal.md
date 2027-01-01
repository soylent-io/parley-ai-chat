# Proposal

## Why

Models answer maths, physics and statistics questions with LaTeX (`$…$`, `$$…$$`, and from DeepSeek, Qwen and OpenAI models often `\(…\)`, `\[…\]`). The chat view (change 8) shows that source as plain text, and iced's Markdown parser even eats the backslashes of `\(`/`\[`. PDF export (change 10) already typesets math with an embedded Typst; the screen should show formulas too.

## What Changes

- Detect LaTeX math in assistant Markdown: `$…$`, `\(…\)` inline; `$$…$$`, `\[…\]` display; never inside code spans or code blocks; rules that keep currency such as "$5 and $10" as text. Detection works incrementally while a reply streams and gives the same result as for the finished text.
- Display math: typeset with the Typst engine change 10 embeds (LaTeX → Typst via `mitex`, SVG via `typst-svg`), shown as an SVG between Markdown blocks, in the theme's text colour, rendered off the main thread and cached (LRU). Each display formula has a "Copy LaTeX" button while the mouse is over it. Unclosed display math shows its source while streaming.
- Inline math: shown as a Unicode approximation (superscripts, subscripts, Greek letters, operators, `\frac` → a/b, …) in italics; formulas that cannot be approximated show their source as inline code. Real inline layout is a non-goal (iced rich text cannot embed images mid-line).
- Invalid or rejected formulas show their source in code style with a subtle error mark; streaming and the rest of the reply are never affected.
- Formulas re-render when the app theme changes.
- PDF export uses the same math detection as the screen; its rules for prices and shell variables move to the shared scanner.
- Selecting text across a formula copies its LaTeX.

## Capabilities

### New Capabilities
- `math-rendering`: detecting LaTeX math in assistant replies and showing it on screen (display math typeset, inline math approximated), with errors, copy and theme handling.

### Modified Capabilities
- `downloads`: PDF math uses the shared math detection, so `\(…\)`/`\[…\]` are typeset and currency is not mistaken for math, the same as on screen.

## Impact

Shared decisions: `openspec/references/architecture.md` (threads, iced markdown, PDF export).

- `parley-core`: `math` module (pure): delimiter scanner, conversion to Markdown iced can show, Unicode approximation.
- `parley-typst` (exists since change 10): new `render_svg` and `MathRenderer`.
- `parley-app`: `src/chat/math.rs` (worker, LRU cache), `src/ui/chat/formula.rs` (view), `Viewer::image` shows `parley-math:` URLs, `MessageView` keeps its formulas, `selectable::Picture`; depends on `parley-typst`.
- New dependency: `typst-svg` `=0.15.1` (Apache-2.0) and iced's `svg` feature (resvg); both are already in the dependency tree through Typst. Binary size is not measured for this change (maintainer decision).
