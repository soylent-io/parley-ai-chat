# Design

## Context

Chat view, streaming and the custom `markdown::Viewer` come from change 8; Typst, `mitex`, the minimal `World`, fonts and the formula safety check from change 10 (PDF export). Threads and the "never log message content" rule are in `openspec/references/architecture.md`. Requirements are in `specs/math-rendering/spec.md`.

Facts this design relies on. The app has moved to our iced 0.15-dev fork since: check those about iced again before implementing. (Checked against iced 0.14.0 / iced_widget 0.14.2, pulldown-cmark 0.13.6 and the crates on crates.io/docs.rs):
- iced's Markdown parser calls pulldown-cmark with tables, strikethrough, task lists and metadata blocks only; `Options::ENABLE_MATH` is **not** set and cannot be set from outside. So `$x$` stays text, `\(`/`\[` lose their backslash (CommonMark escapes), and `_`/`*` inside formulas become emphasis. Math must be taken out of the text before it reaches `markdown::Content`.
- `markdown::Content::push_str` is append-only (it re-parses only the last top-level item). `Item::Image { url, .. }` is rendered through `Viewer::image(&self, settings, url, title, alt)`, which may return any `Element`. A Markdown image alone in its paragraph (blank lines around it) becomes its own `Item::Image`, also inside list items and quotes. Text before an image in the same paragraph would be swallowed into its alt text, so the image must be alone.
- iced `svg` feature: `svg::Handle::from_memory(bytes)`, `svg(handle).width(..).height(..)`, `svg::Style { color }`; the vello-cpu backend (iced 0.15-dev, checked at our fork's rev `fb26494c`) rasterizes SVG at the window's physical scale and caches rasters for drawn handles only (trimmed each frame).
- `typst-svg` 0.15.1: `typst_svg::svg(&Page, &SvgOptions) -> String`; glyphs become paths, so the output needs no fonts at display time. `typst-render` 0.15.1 would give a `tiny_skia::Pixmap` at a fixed `pixel_per_pt` instead.
- `mitex` 0.2.4 (`convert_math(input, spec) -> Result<String, String>`), Apache-2.0; already used by change 10.

## Goals / Non-Goals

**Goals:**
- Display formulas typeset with the same engine, fonts and safety checks as the PDF.
- Inline formulas readable in running text.
- No effect on streaming smoothness, idle CPU or chats without math; bounded memory.

**Non-Goals:**
- Real inline layout of typeset formulas inside text lines (iced rich text cannot embed widgets).
- Math in user messages (shown as typed, change 8), in thinking text or in tool output.
- Editing/selecting formulas; MathML or accessibility output.
- Binary size measurement (maintainer decision: not measured for this change).

## Decisions

### Engine: Typst (`mitex` + `typst-svg`), shared with PDF

| | Typst + mitex (chosen) | RaTeX (`ratex-svg` 0.1.16, MIT) | `iced_math` 0.5.0 (MIT/Apache-2.0) |
|---|---|---|---|
| Shared with PDF | Same converter, check, fonts, look | Second engine and font set (KaTeX fonts) | Second engine, own font (Latin Modern Math) |
| Quality | Typst math layout, New Computer Modern Math | KaTeX-like, good | Basic |
| Coverage | Common LaTeX math incl. `aligned`, `matrix`, `cases`, `\color`, `\newcommand` (mitex) | KaTeX syntax (what models emit), widest | ~60 commands (pulldown-latex 0.7) |
| Colour | Theme text colour set in the Typst page; `\color` works | Black glyphs; tint via `svg::Style::color` loses `\color` | Theme colour |
| Latency | Compile per formula: cold start (fonts, library) estimated 100–300 ms, then a few ms; off the main thread, cached | Sub-millisecond | Fast |
| Extra binary | `typst-svg` only (Typst already embedded by change 10) | Parser, layout, fonts | Widget, font, pulldown-latex |
| Risk | mitex quiet since 2024-06 (already accepted by change 10); Typst API churn (exact pins) | 0.1.x, frequent releases | Pre-1.0, small coverage |

Typst wins on consistency with the PDF (a formula looks the same on screen and on paper and passes the same checks), quality and zero extra engine; its latency is hidden by a worker thread and a cache. Rendering sits behind a `MathRenderer` trait, so RaTeX could replace it if mitex coverage disappoints (decided by the fixture test in task 2.4, not upfront).

SVG over `typst-render` raster: one SVG per (formula, colour, size) serves every scale factor (macOS Retina 2×, Windows 125/150 %, Wayland fractional scaling) because iced rasterizes it at the physical size; a raster would need the scale factor in the key and re-renders on monitor changes.

### Shared crate `parley-typst`
Change 10 keeps all Typst code in `parley-pdf`. This change moves the parts both users need into `parley-typst` (no UI, no store) and makes `parley-pdf` depend on it:
- `fonts`: embedded typst-assets fonts plus the once-per-app-session system scan (`FontBook` + paths cached), lazily loaded font bytes; `uncovered_chars(text, book)`.
- `world::FixedWorld`: a `World` over a fixed in-memory file map (`main`, JSON data, bundled `/mitex/*.typ`, optional extra files such as attachments); everything else, including packages, `FileError::NotFound`; fixed `today`.
- `math::check(latex) -> Result<CheckedFormula, MathError>`: `mitex::convert_math`, 4 KB cap, `parse_math`, code-call allowlist (change 10's rules unchanged).
- `math::render_svg(&CheckedFormula, &FormulaStyle) -> Result<RenderedFormula, MathError>` (new): compiles the bundled `formula.typ`, which reads `/formula.json` (`{src, color, size_pt, display}`) and renders `math.equation(block: display, eval(src, mode: "math", scope: mitex-scope))` on a page with `width: auto, height: auto, margin: 2pt, fill: none`, text `fill` = theme colour, `size` = chat body size (1 pt ↦ 1 logical px). Returns the SVG string and its size in logical px. `comemo::evict(10)` after each batch. Change 10's "isolated test compile" of a checked formula becomes a call to this function.
No model text ever becomes Typst source except the checked formula through `eval`, exactly as in change 10.

If change 10 already ships `parley-typst`, task 1.1 only adds `render_svg` and the `formula.typ` template.

### Detection (`parley-core::math::scan`, pure)
The scanner walks the assistant Markdown line by line and returns segments `Text`, `Inline{src, delim}`, `Display{src, delim, prefix}`. Rules:
1. **Code is never math**: fenced blocks (```` ``` ````/`~~~`, closed by a fence of the same character at least as long), indented code (≥ 4 spaces or a tab after a blank line, unless the previous non-blank line belongs to a list item; best effort), and inline code spans (a backtick run matched by a run of the same length on the same line; an unmatched run disables math detection for the rest of that line).
2. **Escapes**: a delimiter preceded by an odd number of backslashes is not a delimiter (`\$` is a dollar; `\\(` is a LaTeX line break followed by `(`).
3. **Display** `$$…$$` and `\[…\]`: may span lines; content non-empty; ends at the first matching closer; a blank line before the closer cancels it (text stays as written). At the end of a finished message an unclosed opener is shown as source (code style).
4. **Inline** `\(…\)`: on one line, content non-empty.
5. **Inline** `$…$` (pandoc's rules plus one): the opening `$` is followed by a non-space and not preceded by a letter, digit or `$`; the closing `$` is preceded by a non-space and not followed by a digit; on one line; content non-empty. So "$5 and $10", "$5,000–$10,000", "$5/$10" and "US$5" stay text; "$x$", "$2x+1$", "$\alpha$." are math.
6. Math is detected in paragraphs, headings, list items, quotes and table cells. `|` inside inline math in a table row does not split the cell (the math is replaced before iced sees the row).

Table-driven tests cover each rule with positive and negative cases, including the currency examples, escaped dollars, code spans/blocks containing `$`, and mixed delimiters.

### Feeding iced: `MathStream` (incremental, pure)
Each assistant `MessageView` owns a `MathStream` between the raw text and its `markdown::Content`. `push(delta) -> Vec<Output>` emits append-only Markdown plus new `MathBlock`s; `finish()` flushes at the end of the stream (Done, Stop, Failed) and when a stored message is loaded (whole text at once).
- **Display math** becomes `![formula](parley-math:<n>)` alone in its paragraph: text before it on the same line is ended with a newline and a blank line, text after it starts a new paragraph, each new line carrying the line's container prefix (quote markers kept, list-marker width as spaces), so formulas inside lists and quotes stay there. Block `n` (source, delimiter kind) is stored in `MessageView.math`.
- **Inline math** becomes its Unicode approximation, Markdown-escaped and wrapped in `*…*` (italics); without an approximation, an inline code span of the source (backtick fence longer than any run in it).
- **Hold-back**: text is emitted as soon as it cannot change meaning. Only an unresolved candidate is held: from a `$` / `\(` opener to its closer or the end of the line (one character for a possible closing `$` followed by a digit), and from a display opener to its closer or a blank line. A held display candidate is shown below the message's Markdown as a muted monospace preview of its source ("source until closed"); when it closes the preview is replaced by the formula.
- Invariant (property test): for any split of a text into chunks, `push`×n + `finish` yields the same Markdown and blocks as one `push` + `finish`.
- The raw text is unchanged: message Copy, Save as Markdown and exports keep the original LaTeX (change 8/10 read the raw text, not the converted Markdown).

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
- **View**: change 8's `Viewer::image` checks the URL first: `parley-math:<n>` → the formula view; anything else → change 8's behaviour (`parley-math:` URLs are also skipped wherever `Content::images()` is used). The formula view is a centred `svg` with the rendered size (`width`/`height` in logical px) inside a horizontal `scrollable` for wide formulas, plus a small muted "Copy LaTeX" button (copies the trimmed source without delimiters). While rendering: the muted source preview. On error: the source in the code style of change 8 with a small warning-coloured "!" and a tooltip "Formula could not be rendered: <short reason>".
- **Cache** (`MathCache` in the app): key = (source hash, text colour RGBA8, size, display flag); value = `Rendered{svg::Handle, size, bytes}` or `Failed(MathError)` (failures are cached, so a bad formula is not retried). LRU with limits 256 entries and 4 MB of SVG bytes; the handle is created once (hashing SVG bytes per frame is avoided). Rasters live in iced's renderer cache only while drawn.
- **Worker**: one `std::thread` "math-render", started on the first display formula (chats without math never load Typst or fonts), owning the `parley-typst` fonts and the formula `World`. Jobs arrive over a channel, are de-duplicated by key and run newest-session-first; results return through a `Subscription` into `update`, which fills the cache. Each job is wrapped in `catch_unwind`; a panic becomes `MathError::Internal` and the worker continues. Logging names only the error kind, never the formula (message content).
- **Requests**: `update` enqueues a job when a `MathBlock` is created (stream or load) and when the theme or text size changes (all blocks of the open session, last message first). On a theme change the stale image stays visible until the new one arrives (no layout jump; key for the new colour misses, old entry ages out of the LRU). Recency is updated from `view` (a `RefCell` touch, like iced's span caches), so evicted entries are ones not drawn lately; a miss in `view` (evicted formula scrolled back into sight) shows the source preview and is recorded in a `RefCell` set that `update` drains on the next message (scroll, worker result) and enqueues.
- **System fonts**: the worker uses embedded fonts; only a formula with characters they do not cover (e.g. CJK in `\text{…}`) triggers the shared system font scan (once per app session, as for PDF).

### PDF uses the same detection
`export::pdf_document` (change 10) currently relies on pulldown-cmark `ENABLE_MATH`, which knows only `$`/`$$` and has no currency rule. This change switches it to `math::scan` (math segments are taken out before pulldown-cmark, as on screen), so the PDF and the screen agree on what is a formula. Change 10's checks and fallback are unchanged.

## Platform differences

None in behaviour: fonts for formulas are embedded, SVG is rasterized by iced on all platforms. Scale factors differ (macOS integer Retina, Windows and Wayland fractional); the SVG is rasterized at the physical size on each, so no scale handling is needed. Both wire protocols deliver plain text, so detection is protocol-independent; the `\(…\)`/`\[…\]` support matters mostly for OpenAI-compatible providers (OpenAI, DeepSeek, Qwen), `$` delimiters for Anthropic.

## Risks / Trade-offs

- [False positives with `$` in prose] → conservative rules, table-driven tests; the raw text and Copy are unchanged, so nothing is lost.
- [Display math inside lists/quotes relies on prefix handling] → covered by scanner tests; worst case the formula is shown at the item's start.
- [Cold Typst start delays the first formula] → off the main thread, source preview meanwhile; measured in task 2.4 (target: first formula ≤ 500 ms, warm ≤ 30 ms per formula on the reference Mac).
- [Memory: Typst memo caches, fonts, SVGs] → `comemo::evict` after batches, LRU limits, worker only started when needed; RSS measured with a math-heavy chat in task 4.3.
- [mitex coverage gaps] → fallback to source with error mark; fixture test counts rendered vs. failed formulas; RaTeX as replacement behind `MathRenderer`.
- [Inline approximation is imperfect] → italics signal math; unknown commands fall back to source, never to a wrong-looking result.
- [Moving Typst code into `parley-typst` touches PDF export] → move only, `parley-pdf` tests must stay green unchanged.
