# Design

## Context

Attachments are stored content-addressed (`openspec/references/architecture.md`, change 9); messages and sessions come from the store (change 4). Copy message/code block exists from change 8, which also added the custom `markdown::Viewer` and the `Opener` trait this change extends. Requirements are in `specs/downloads/spec.md`.

## Goals / Non-Goals

**Goals:**
- Every piece of chat content can leave the app as a file in two clicks.
- Exports are readable on their own (Markdown), complete enough for scripts (JSON) and printable/shareable (PDF).
- PDF without a webview and with little binary growth (target ~25 MB total, see `footprint-targets.md`).

**Non-Goals:**
- Importing sessions (the JSON format is versioned so import can be added later).
- HTML export, bulk export of all sessions, sync.
- Tagged/accessible PDF and PDF/A (krilla supports both; later).
- LaTeX math typesetting in PDF (math is shown as code text).

## Decisions

### Where files go
Setting `downloads.mode`: `Ask` (default) or `Folder`.
- `Ask`: native save dialog (`FileDialog::save_file`, `rfd`) prefilled with a file name, opened in `downloads.last_folder`, else `downloads.folder`. The OS dialog asks before overwriting. The chosen folder becomes `last_folder`.
- `Folder`: writes straight to `downloads.folder` without a dialog; on a name clash, `name (1).ext`, `name (2).ext`, …
`downloads.folder` defaults to the OS Downloads folder (`directories::UserDirs::download_dir`, else home). Settings get a "Downloads" section with the mode and a folder picker (`FileDialog::pick_folder`).

### What is saved
- **Attachment:** the stored file, under its original name (downscaled images are what was stored, see change 9).
- **Code block:** the code without fences. File name `<session title>.<ext>`; extension from `export::extension_for(language)`: a fixed map (rust→rs, python→py, javascript→js, typescript→ts, shell/bash/sh/zsh→sh, powershell→ps1, yaml/yml→yaml, c++/cpp→cpp, csharp→cs, kotlin→kt, ruby→rb, markdown→md, json, toml, sql, html, css, go, java, swift, xml, …); `dockerfile`/`makefile` give `Dockerfile`/`Makefile`; no or unknown language → `txt`. A Save button sits next to Copy in the code-block viewer.
- **Message:** `<session title> - <role> <yyyy-mm-dd hhmm>.md` with the message text; attachments are referenced by name only. User messages get a Save as Markdown button; assistant replies get a ⋯ menu: Copy, Save as Markdown, Export PDF (`<session title> - reply <yyyy-mm-dd hhmm>.pdf`).
- **Session:** Export menu (chat header ⋯ and sidebar context menu) → "Markdown…", "JSON…" or "PDF…".

### Session export layout
`<title>.md` or `<title>.json`, plus `<title>_files/` only if the session has attachments. Inside `_files`, attachments keep their names; same name with different content → `name (2).ext`.

Markdown:
```
# <title>
Exported from Parley on <date> · <model(s)>

## You · 2026-12-01 10:02
<text>
![screenshot.png](<Title_files/screenshot.png>)

## Assistant · claude-sonnet-4-5 · 10:02
<details><summary>Thinking</summary>…</details>
<text>
_Stopped_ / _Failed: <error>_ when applicable
```
Links use CommonMark angle-bracket destinations so spaces need no escaping; images use `![]`, other files `[]()`.

JSON: `{"format":"parley-session","version":1,"exported_at", "session":{title, created_at, updated_at, endpoint_name, model, system_prompt}, "messages":[{role, created_at, status, error, model, text, thinking, usage:{input_tokens, output_tokens}, attachments:[{name, media_type, size, sha256, path}]}]}`. Timestamps RFC 3339 UTC. No endpoint URLs or keys.

### File names and writes (pure where possible)
`export::sanitize_file_name` replaces `/ \ : * ? " < > |` and control characters with `-`, trims dots/spaces, caps at 100 chars, prefixes Windows reserved names (`CON`, `NUL`, `COM1`, …) with `_`, and falls back to "Untitled". `export::unique_path(dir, name, exists)` returns the first free `name (n)`. Writes go to a temp file in the target folder, then rename; for session exports the `_files` folder is written before the main file. Formatting functions take messages and return `String`; the filesystem trait does the I/O.

### PDF export

**Approach: own layout on `cosmic-text` + `krilla` writer, in a new crate `parley-pdf`.** Verified: `krilla` 0.8.2 (MIT OR Apache-2.0) writes PDF from positioned glyphs (low-level text API), subsets TrueType/CFF fonts, supports color fonts, PNG/JPEG/GIF/WebP images, link annotations and outlines, and does no layout. `cosmic-text` 0.15 is already linked by `iced_graphics`; it shapes (harfrust), wraps, handles bidi and falls back across system fonts (fontdb), and exposes per-glyph `font_id`, `glyph_id`, positions and the font data, which is what krilla needs.

Rejected:
- **`typst` as a library** (0.15.1, Apache-2.0): best typesetting (tables, math, hyphenation), but `typst-library` brings hyphenation and ICU data, CSL styles, a WASM plugin runtime and its own font stack; estimated +15–25 MB, about doubling the ~25 MB target. Also a `World` implementation and Markdown → Typst escaping to maintain, and its yearly breaking releases.
- **`printpdf`**: own layout still needed (its HTML layout pulls in azul's layout engine); weaker font fallback than cosmic-text.
- **`genpdf`**: unmaintained since 2021, old printpdf, no font fallback or color emoji.
- **OS print-to-PDF**: macOS `NSPrintOperation` works, but Windows has no rich-text-to-PDF path without a webview or the print dialog, and Linux needs GTK; three different outputs, not testable in CI.

**Pipeline:**
1. `parley-core::export::pdf_document(session, messages, scope)` (pure) builds a document model: header (title, export date), per message a role line (You / Assistant · model · time), blocks parsed with `pulldown-cmark` (heading, paragraph with inline styles and links, ordered/unordered lists, quote, code block with language, table, rule, image, file reference), and stopped/failed notes. Thinking is omitted (PDF is for reading answers; Markdown/JSON keep it). Token usage is omitted. Markdown images with remote URLs are not fetched (offline, privacy): shown as alt text + URL. Math and raw HTML are shown as code-styled text. Attachments: images as thumbnails (fit to content width, at most 40% of the page height), other files as a name + size line.
2. `parley-pdf::layout` turns blocks into lines with `cosmic-text` `Buffer`s (rich spans, width = content width − indent) and paginates: headings stay with the next block; paragraphs, lists and code blocks break between lines (code background drawn per page part); table rows are not split unless a row is taller than a page; images move to the next page if they do not fit. Code is highlighted with `two-face` (same version as iced's highlighter, so no second copy) using a light theme (InspiredGitHub).
3. `parley-pdf::write` emits pages with krilla: glyph runs per font (krilla `Font` created once per fontdb face from the font data and face index), backgrounds and rules as paths, images, link annotations, PDF metadata (title, creator "Parley", date), an outline entry per message, and a footer "n / N" (known after layout).

**Look:** always light (white page, near-black text) regardless of the app theme. A4, Letter when the OS locale region is US, CA, MX or PH (`sys-locale`); 18 mm margins; body 10.5 pt sans-serif, code 9 pt monospace. Single-reply PDF: title, "Reply · model · date", the prompt it answers in a muted quote block (text + attachment names), then the reply.

**Fonts:** system fonts only, nothing bundled (CJK fonts are 15–20 MB each). Generic families `sans-serif`/`monospace` via fontdb; cosmic-text falls back per character to installed CJK (PingFang/Hiragino, Microsoft YaHei/Yu Gothic, Noto CJK) and emoji fonts (Apple Color Emoji, Segoe UI Emoji, Noto Color Emoji). Glyphs that fall back to `.notdef` are counted; the saved toast then warns "Some characters could not be shown; install a font for them" (Linux without Noto CJK is the usual case). A `FontSystem` is created per export on the worker thread and dropped afterwards (keeps idle RSS down; first export pays a few hundred ms of font scanning).

**Threads and progress:** the save target is chosen first (dialog or folder mode, same flow as other saves), then rendering runs on `spawn_blocking`, reporting progress per message over a channel into a `Task::run` stream. The toast shows "Exporting PDF… 12 / 80" with Cancel (an `AtomicBool` checked between messages) only if rendering takes longer than 300 ms. The finished bytes are written with the temp file + rename path; then the usual saved toast with Reveal.

### After saving
A toast at the bottom of the chat pane: "Saved <name>" with a reveal action, hidden after 6 s (one-shot task, no ticking subscription). Failures (permission, disk full) show the OS error text instead.

## Platform differences

| | macOS | Windows | Linux |
|---|---|---|---|
| Reveal label | Reveal in Finder | Show in Explorer | Show in folder |
| Reveal call (`Opener::reveal`, `opener` crate `reveal` feature) | Finder selects the file | `explorer /select,` | `org.freedesktop.FileManager1.ShowItems` over D-Bus; fallback: open the parent folder |
| Save dialog | `NSSavePanel` | `IFileSaveDialog` | XDG portal |
| Downloads folder | `~/Downloads` | Known folder Downloads | `XDG_DOWNLOAD_DIR`, else `~/Downloads` |
| PDF fonts (via fontdb) | System fonts dirs; CJK and emoji present by default | `C:\Windows\Fonts` (+ per-user); CJK and emoji present by default | fontconfig dirs; CJK/emoji only if installed → missing-glyph warning |

## Risks / Trade-offs

- [Long titles or odd characters break file names] → sanitizer covers all three platforms' rules; table-driven tests.
- [`Folder` mode silently fills a folder] → toast with reveal after every save; mode is opt-in.
- [Thinking text in exports may be unwanted] → included in a collapsed `<details>` in Markdown and as a separate field in JSON, so it is easy to drop; omitted from PDF.
- [Own layout is simpler than a typesetter] → no hyphenation, justification or math; ragged-right text is fine for chat content. Revisit typst only if users need math or print-grade output.
- [PDF output differs per machine because fonts are system fonts] → expected; tests use bundled test fonts with system fonts disabled, so CI is deterministic.
- [Large sessions with many images] → PDF bytes built in memory; images are embedded as stored (≤ 2048 px, change 9), not re-encoded.
- [Binary size] → estimate +2–3 MB (krilla, pdf-writer, subsetter; shaping, fonts, images, Markdown and highlighting are already in the tree); measured with `cargo xtask footprint` before and after.
