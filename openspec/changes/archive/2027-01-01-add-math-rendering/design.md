# Design

## Context

Chat view, streaming and the custom `markdown::Viewer` come from change 8; the crate `parley-typst` (closed `World`, fonts, `mitex` conversion and the formula safety check) from change 10 (PDF export). Threads and the "never log message content" rule are in `openspec/references/architecture.md`. Requirements are in `specs/math-rendering/spec.md`.

Facts this design relies on, checked on 2027-01-01 against our iced fork at `eedfbc04`, Typst 0.15.1 and the code of 26.12.0-rc3:
- iced parses Markdown with pulldown-cmark 0.12, without `ENABLE_MATH`, and that cannot be set from outside. So `$x$` stays text, `\(`/`\[` lose their backslash, and `_`/`*` inside formulas become emphasis. Math must be taken out before the text reaches `markdown::Content`.
- `Content::push_str` is append-only. An image becomes its own `Item::Image` beside its paragraph's other text, whose order is lost, so a formula's image must be alone in its paragraph. This works at the top level, in list items and in quotes. `Viewer::image(&self, settings, url, title, alt)` returns any widget. The app shows images as their description and uses `Content::images()` nowhere.
- All messages are built on every redraw, also those out of view, so `view` does not tell what is seen. iced's `sensor` does: its `on_show` fires when a widget comes near the viewport, and again when its key changes.
- iced `svg` feature: the vello-cpu backend rasterizes an SVG at the physical size, truncated to whole pixels, draws it with nearest-neighbour sampling, and keeps rasters only while they are drawn. So a picture is sharp only if its physical size is whole and it starts on a physical pixel.
- Selecting text goes through `ui/selectable.rs`. Only widgets with its state take part.
- The chat font is the generic `fonts::CHAT`, and message text always uses advanced shaping, so characters it lacks come from other fonts.
- `parley-typst` has everything task 2.1 wanted to move. Its check refuses macros (`\newcommand`, `\def`): expanding them may never end.
- The PDF export already tells prices and shell variables from math (`is_formula`), better than this design's first rules: `3$\times$3` and `H$_2$O` are math.
- `typst-svg` 0.15.1: `typst_svg::svg(&Page, &SvgOptions) -> String`; glyphs become paths, so the output needs no fonts.

## Goals / Non-Goals

**Goals:**
- Display formulas typeset with the same engine, fonts and safety checks as the PDF.
- Inline formulas readable in running text.
- No effect on streaming smoothness, idle CPU or chats without math; bounded memory.

**Non-Goals:**
- Real inline layout of typeset formulas inside text lines (iced rich text cannot embed widgets).
- Math in user messages (shown as typed, change 8), in thinking text or in tool output.
- Editing formulas, selecting a part of a typeset one; MathML or accessibility output.
- Macros (`\newcommand`, `\def`): refused by the check of change 10.
- Binary size measurement (maintainer decision: not measured for this change).

## Decisions

### Engine: Typst (`mitex` + `typst-svg`), shared with PDF

| | Typst + mitex (chosen) | RaTeX (`ratex-svg` 0.1.16, MIT) | `iced_math` 0.5.0 (MIT/Apache-2.0) |
|---|---|---|---|
| Shared with PDF | Same converter, check, fonts, look | Second engine and font set (KaTeX fonts) | Second engine, own font (Latin Modern Math) |
| Quality | Typst math layout, New Computer Modern Math | KaTeX-like, good | Basic |
| Coverage | Common LaTeX math incl. `aligned`, `matrix`, `cases`, `\color` (mitex); no macros | KaTeX syntax (what models emit), widest | ~60 commands (pulldown-latex 0.7) |
| Colour | Theme text colour set in the Typst page; `\color` works | Black glyphs; tint via `svg::Style::color` loses `\color` | Theme colour |
| Latency | Compile per formula: cold start (fonts, library) estimated 100–300 ms, then a few ms; off the main thread, cached | Sub-millisecond | Fast |
| Extra binary | `typst-svg` only (Typst already embedded by change 10) | Parser, layout, fonts | Widget, font, pulldown-latex |
| Risk | mitex quiet since 2024-06 (already accepted by change 10); Typst API churn (exact pins) | 0.1.x, frequent releases | Pre-1.0, small coverage |

Typst wins on consistency with the PDF (a formula looks the same on screen and on paper and passes the same checks), quality and zero extra engine; its latency is hidden by a worker thread and a cache. Rendering sits behind a `MathRenderer` trait, so RaTeX could replace it if mitex coverage disappoints (decided by the fixture test in task 2.4, not upfront).

SVG over `typst-render` raster: one SVG per (formula, colour, size) serves every scale factor (macOS Retina 2×, Windows 125/150 %, Wayland fractional scaling) because iced rasterizes it at the physical size; a raster would need the scale factor in the key and re-renders on monitor changes.

### `parley-typst`
The crate exists. New in `math`:
- `render_svg(&CheckedFormula, FormulaStyle, &Arc<Fonts>) -> Result<RenderedFormula, MathError>`: compiles the bundled `formula.typ` with `{src, display, size, color}` from `/formula.json` on a page of the formula's size without a fill, and returns the SVG and its size (1 pt ↦ 1 logical px). Width and height are rounded up to multiples of 4, so they are whole at every scale factor in steps of 25 %. A picture of more than 2 million square pixels, which iced could only draw with tens of MB, is refused.
- `MathRenderer`, the trait the app uses, and `Typesetter`, its implementation: checks, renders, and searches the system's fonts only for a formula with characters the embedded ones lack.
- `MathRenderer::rest` frees Typst's caches and the system fonts. `STACK_SIZE` is for the app's worker thread: deep formulas recurse.
No model text becomes Typst source except the checked formula through `eval`, as in change 10.

### Detection (`parley-core::math::scan`, pure)
`scan(text, is_complete)` returns the text cut into `Text` and `Formula { source, raw, display, .. }` segments and, while streaming, what is held back. Where code, HTML and link targets are comes from pulldown-cmark, the parser iced uses too, so both agree. Rules:
1. **Code is never math**: fenced and indented code, code spans, HTML, link targets and autolinks.
2. **Escapes**: a delimiter after an odd number of backslashes is none.
3. **Display** `$$…$$` and `\[…\]`: may span lines; not empty; a blank line before the closer cancels it. Runs of three or more dollars are text. `\[1\]` (only digits, commas and the like) and `\[…\](` are escaped brackets, not math. At the end of a finished reply an unclosed opener is shown as source.
4. **Inline** `\(…\)`: on one line, not empty.
5. **Inline** `$…$`, on one line: no space after the opening and before the closing `$`; the next unescaped `$` closes or the first one is text. Next to a letter or digit before it, or a digit after it, only if the source is clearly LaTeX (a command, `^`, `{` or a leading `_`). Shell variables (`$HOME:$PATH`, `${A}/${B}`) are text. These are the rules of the PDF export, moved here.
6. Math is found in paragraphs, headings, list items, quotes and table cells. `|` inside inline math in a table row does not split the cell.

### Feeding iced: `math::to_markdown` (pure)
`to_markdown(text, is_complete) -> Converted { markdown, formulas, pending }` converts the whole text each time; that takes well under a millisecond for usual replies, and nothing at all without a delimiter. Instead of an incremental `MathStream` with its own state, the message view pushes only what is new if the Markdown before it is unchanged, and else parses it again. A finished reply is always parsed as a whole, as today, so it never depends on the pieces.
- **Display math** becomes `![formula](parley-math:<n>)` alone in its paragraph, with the prefix of the quotes and list items it is in. Inside a heading, a table or emphasis it is treated as inline math.
- **Inline math** becomes its Unicode approximation, escaped and in italics, or its source as inline code.
- **Hold-back**: text from an unresolved opener on is not emitted. For a display formula it is shown below the reply as a muted source preview. For an inline one it is held until the line ends or 64 bytes came (256 after `\(`), so prices do not stall the text.
- Property test: for texts without an inline formula longer than that or one in emphasis, every prefix gives Markdown that the longer text's Markdown starts with.
- The raw text is unchanged: Copy, Save as Markdown and the exports keep the LaTeX.

### Inline approximation (`parley-core::math::unicode::approximate(src) -> Option<String>`, pure)
Token-based converter over a small LaTeX subset; any unknown command or environment returns `None`.
- Letters, digits and `+ - = < > ( ) [ ] , . / | ! '` as is; `\{ \}` → braces; `{}` grouping dropped; spacing commands (`\, \; \: \! \quad \qquad`, `\ `) → space or nothing.
- Greek lower/upper case and variants (`\alpha` → α, `\Gamma` → Γ, `\varepsilon` → ε, `\varphi` → φ, …).
- Operators and relations: `\times` ×, `\cdot` ⋅, `\pm` ±, `\mp` ∓, `\div` ÷, `\le(q)` ≤, `\ge(q)` ≥, `\ne(q)` ≠, `\approx` ≈, `\equiv` ≡, `\sim` ∼, `\propto` ∝, `\infty` ∞, `\partial` ∂, `\nabla` ∇, `\sum` ∑, `\prod` ∏, `\int` ∫, `\oint` ∮, `\to`/`\rightarrow` →, `\leftarrow` ←, `\Rightarrow` ⇒, `\Leftrightarrow`/`\iff` ⇔, `\mapsto` ↦, `\in` ∈, `\notin` ∉, `\subset` ⊂, `\subseteq` ⊆, `\cup` ∪, `\cap` ∩, `\emptyset` ∅, `\forall` ∀, `\exists` ∃, `\neg` ¬, `\land` ∧, `\lor` ∨, `\ldots`/`\dots` …, `\cdots` ⋯, `\circ` ∘, `\angle` ∠, `\perp` ⊥, `\parallel` ∥, `\ll` ≪, `\gg` ≫, `\hbar` ℏ, `\ell` ℓ, `\prime` ′, `^\circ` °.
- `\mathbb{N Z Q R C}` → ℕ ℤ ℚ ℝ ℂ; `\text`, `\mathrm`, `\mathit`, `\mathbf`, `\operatorname` → their content; `\sin \cos \tan \log \ln \exp \lim \max \min \det` → names; `\left`/`\right` dropped.
- `^x`/`^{…}` and `_x`/`_{…}`: Unicode super-/subscripts when every character has one (digits, `+ - = ( )`, and the letters that exist, e.g. ⁿ ⁱ ₐ ₑ ᵢ ⱼ ₖ ₙ ₓ); otherwise `^(…)`/`_(…)`.
- `\frac{a}{b}`, `\dfrac`, `\tfrac` → `a/b`, parts with more than one token in parentheses (`(a+b)/(c+d)`); `\sqrt{x}` → √x / √(x+1); `\sqrt[3]` → ∛, `\sqrt[4]` → ∜.
- `\hat \bar \vec \dot \tilde` on one character → combining marks (x̂ x̄ x⃗ ẋ x̃).
- Result longer than 3× the source or containing a lone `\` → `None`.

### Display view and worker
- **View**: `Viewer::image` shows `parley-math:<n>` as the formula, anything else as before. A formula is a centred picture in a horizontal `scrollable`, with a "Copy LaTeX" icon button beside it while the mouse is over it (as the buttons of messages). Before it is rendered: the source, muted. On error: the source in code style with a "!" and a tooltip with the reason.
- **Picture** (`selectable::Picture`): draws the SVG on whole physical pixels. It takes part in selecting as one unit and is copied as its source with delimiters, so a selection across formulas pastes as Markdown. Inline formulas are copied as they are shown.
- **Cache** (`Formulas` in `Chat`): key = source and text colour; the text size is constant, and only displayed formulas are typeset. Value = handle and size, or the error (also cached). LRU with 256 entries and 4 MB of SVG.
- **When**: after each update, the formulas of the open chat never asked for are requested, so their sizes are known, the last message first, while the main window is open. Those that come near the viewport (`sensor`) are requested again if they were evicted or have another colour, before all others. Only these count as used: a formula rendered ahead enters the LRU at its old end, so a long chat does not evict what is seen.
- **Size**: each formula in a message remembers its size, so one that was evicted leaves its space and nothing moves.
- **Theme change**: the old colour's picture stays until the new one is there.
- **Scrolling**: while the view follows the end, it stays at the end when formulas arrive; a match of a search that is being shown is scrolled to again.
- **Worker**: one thread, started with the first formula, with the stack `parley-typst` needs. Jobs come through a queue, the newest first, which another chat empties; results return through the `Task` that asked (no `Subscription` needed). Each job is in `catch_unwind`. Answers of 50 ms are shown together, as each time all messages are laid out. After 5 s without a job the renderer rests. Only the kind of an error is logged.

### PDF uses the same detection
`export::pdf` used pulldown-cmark's `ENABLE_MATH` with rules of its own on top. It now takes the formulas out with `math::scan` and leaves a placeholder (a noncharacter with the formula's number) for each. Checks and fallback are unchanged.

## Platform differences

None in behaviour: fonts for formulas are embedded, SVG is rasterized by iced on all platforms. Scale factors differ (macOS integer Retina, Windows and Wayland fractional); the SVG is rasterized at the physical size on each, so no scale handling is needed. Both wire protocols deliver plain text, so detection is protocol-independent; the `\(…\)`/`\[…\]` support matters mostly for OpenAI-compatible providers (OpenAI, DeepSeek, Qwen), `$` delimiters for Anthropic.

## Risks / Trade-offs

- [False positives with `$` in prose] → the rules above, table-driven tests; the raw text and Copy are unchanged, so nothing is lost.
- [Display math inside lists/quotes relies on prefixes] → tests through iced's own parser.
- [Cold Typst start delays the first formula] → off the main thread, source meanwhile; measured in task 2.4 (targets: first formula ≤ 500 ms, warm ≤ 30 ms on the reference Mac).
- [Memory: Typst caches, fonts, SVGs] → trimmed caches, LRU limits, worker only when needed; measured in task 4.3.
- [Formulas above the viewport change their height once when a chat is opened] → rendered at once, last message first; following and search matches are corrected, free scrolling during that moment is not.
- [mitex coverage gaps] → source with error mark; the fixture test counts them; RaTeX could replace it behind `MathRenderer`.
- [Inline approximation is imperfect] → italics signal math; unknown commands fall back to source, never to a wrong-looking result.
