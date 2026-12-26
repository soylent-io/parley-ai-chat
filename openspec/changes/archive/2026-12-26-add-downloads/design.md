# Design

## Context

Attachments are stored content-addressed (`openspec/references/architecture.md`, change 9); messages and sessions come from the store (change 4). Copy message/code block exists from change 8, which also added the custom `markdown::Viewer` and the `Opener` trait this change extends. Requirements are in `specs/downloads/spec.md`.

## Goals / Non-Goals

**Goals:**
- Every piece of chat content can leave the app as a file in two clicks.
- Exports are readable on their own (Markdown), complete enough for scripts (JSON) and printable/shareable (PDF).
- PDF without a webview, with typeset math, tables and highlighted code.

**Non-Goals:**
- Importing sessions (the JSON format is versioned so import can be added later).
- HTML export, bulk export of all sessions, sync.
- Tagged/accessible PDF and PDF/A (typst-pdf supports both; later).
- Math on screen (separate future change); Typst packages from the network.

## Decisions

### Where files go
Setting `downloads.mode`: `Ask` (default) or `Folder`.
- `Ask`: native save dialog (`FileDialog::save_file`, `rfd`) prefilled with a file name, opened in `downloads.last_folder`, else `downloads.folder`. The OS dialog asks before overwriting. The chosen folder becomes `last_folder`.
- `Folder`: writes straight to `downloads.folder` without a dialog; on a name clash, `name (1).ext`, `name (2).ext`, …
`downloads.folder` defaults to the OS Downloads folder (`directories::UserDirs::download_dir`, else home). Settings get a "Downloads" section with the mode and a folder picker (`FileDialog::pick_folder`).

### What is saved
- **Attachment:** the stored file, under its original name (downscaled images are what was stored, see change 9).
- **Code block:** the code without fences. File name `<session title>.<ext>`; extension from `export::code_file_name(title, language)`: a fixed map (rust→rs, python→py, javascript→js, typescript→ts, shell/bash/sh/zsh→sh, powershell→ps1, yaml/yml→yaml, c++/cpp→cpp, csharp→cs, kotlin→kt, ruby→rb, markdown→md, json, toml, sql, html, css, go, java, swift, xml, …); `dockerfile`/`makefile` give `Dockerfile`/`Makefile`; no or unknown language → `txt`. A Save button sits next to Copy in the code-block viewer.
- **Message:** `<session title> - <role> <yyyy-mm-dd hhmm>.md` with the message text; attachments are referenced by name only. User messages get a Save as Markdown button; finished assistant replies get a ⋯ menu next to Copy: Save as Markdown, Export PDF (`<session title> - reply <yyyy-mm-dd hhmm>.pdf`). `<role>` is `message` or `reply`.
- **Session:** Export menu in the chat header (Markdown, JSON, PDF) and "Export as …" entries in the sidebar context menu.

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

JSON: `{"format":"parley-session","version":1,"exported_at", "session":{title, created_at, updated_at, endpoint_name, model, system_prompt}, "messages":[{role, created_at, status, error, model, text, thinking, usage:{input_tokens, output_tokens}, attachments:[{name, media_type, size, sha256, path}]}]}`. Timestamps RFC 3339 UTC. No endpoint URLs or keys; in every format, URLs in error texts become "…".

### File names and writes (pure where possible)
`export::file_name(stem, extension)` replaces `/ \ : * ? " < > |` and control characters with `-`, trims dots/spaces, caps at 100 chars and 200 bytes, prefixes Windows reserved names (`CON`, `NUL`, `COM1`, …) with `_`, and falls back to "Untitled". In a folder, the first free `name (n)` is taken with an empty file before writing, so parallel saves cannot replace each other. Writes go to a temp file in the target folder, then rename; for session exports the `_files` folder is written before the main file. Formatting functions take messages and return `String`; `export::write_*` use `std::fs`, tested in temporary folders (a filesystem trait would only repeat it).

### PDF export

**Approach: embedded Typst compiler in the new crates `parley-typst` (`World`, fonts, math; shared with on-screen math later) and `parley-pdf` (template, PDF)** (maintainer decision; binary size accepted). Versions verified on crates.io/docs.rs: `typst`, `typst-pdf`, `typst-kit`, `typst-assets` `0.15.1` (Apache-2.0, 2026-07-17), pinned exactly (`=0.15.1`) because Typst breaks APIs in minor releases; upgrades are dedicated changes. Typst gives tables, built-in syntax highlighting for raw blocks, real math, font fallback incl. CJK and color emoji, and searchable text.

Rejected: `krilla` + own layout on `cosmic-text` (smaller, but no math, and our own pagination and table code to maintain); `printpdf` (own layout, weak fallback); `genpdf` (unmaintained since 2021); OS print-to-PDF (no Windows path without a webview, GTK on Linux, untestable in CI).

**Pipeline:**
1. `parley-core::export::pdf_document(session, messages, scope)` (pure) builds the document model: header (title, export date, paper size), per message a role line (You / Assistant · model · time), blocks parsed with `pulldown-cmark` (heading, paragraph with inline spans: text, strong, emphasis, strikethrough, inline code, link, inline math; lists; quote; code block with language; table; rule; display math; image; file reference), and stopped/failed notes. `scope` is the whole session, or one reply plus the prompt it answers. Thinking and token usage are omitted (Markdown/JSON keep thinking). Remote Markdown images are not fetched (offline, privacy): alt text + URL. Raw HTML is shown as code-styled text. Attachments: images as thumbnails (content width at most, ≤ 40% page height), other files as name + size.
2. `parley-pdf` serializes the model to JSON and compiles the bundled template `export.typ` (`include_str!`), which reads it with `json("/data.json")` and renders blocks with recursive Typst functions: `raw(code, lang: …, block: true)` for code (Typst's built-in highlighting, light theme), `table` for tables, `link`, `image("/att/<index>")`, footer `counter(page).display("1 / 1", both: true)`, `set page(paper: "a4" | "us-letter")` (Letter when the OS locale region is US, CA, MX or PH, via `sys-locale`), light colors regardless of the app theme. The single-reply layout shows the prompt in a muted quote block above the reply.
3. `typst::compile::<PagedDocument>(&world)`, then `typst_pdf::pdf(&doc, &PdfOptions { .. })` (title metadata, creator "Parley", timestamp from the model). `parley_typst::run` provides a thread with a 64 MB stack (deep nesting recurses), catches panics and frees Typst's memo caches (`comemo::evict(0)`).

**`World` (minimal):** `main` = `/export.typ`; `source`/`file` serve only `/export.typ`, `/data.json`, `/mitex/*.typ` (bundled) and `/att/<index>` for the images of the model; Typst keeps every path it has seen, so these repeat between exports (bytes from the attachment store); everything else, including package imports (`@preview/…`), returns `FileError::NotFound` (typst-kit's package and system-file features stay off). `today` is unknown; the export date is part of the model, so output is deterministic. `library` is the standard library; `book`/`font` come from the font set below.

**Injection safety (security requirement):** no user or model text is ever placed into Typst source. The template is fixed; all content arrives as JSON strings and is rendered as text content, so `#`, `$`, `[`, `]`, `\`, `<label>`, `@ref`, `= …`, `*`, `_` and similar appear literally and cannot run code or read files. The only place model text becomes code is math, guarded below.

**Math:** inline `$…$` and display `$$…$$` (pulldown-cmark `ENABLE_MATH`) are first brought into one form by `parley_typst::latex`: it accepts only a known set of commands and argument forms, because mitex silently converts others to something wrong (optional arguments, starred forms, rows in groups, text commands, lengths). They are then converted with `mitex::convert_math_no_macro` (`=0.2.4`, Apache-2.0; covers common LaTeX math: `\frac`, `\sqrt`, sub/superscripts, Greek, operators, `aligned`/`matrix`/`cases`, `\color`; no LaTeX packages and, because expanding macros may never end, no `\newcommand`). Its output references the mitex Typst scope (`mitexdisplay`, `textmath`, …), so the files of the mitex Typst package (same release, Apache-2.0) are bundled as `/mitex/*.typ`, and the template renders each formula with `eval(src, mode: "math", scope: …)` (`/mitex/formula.typ`, also used by the test compile). Because `eval` runs code, each converted formula is checked first: parsed with `typst::syntax::parse_math` and rejected on syntax errors, on any code expression (`#…`) that calls something outside an allowlist (mitex scope names and Typst math functions), or above 4 KB; accepted formulas are test-compiled in isolation. Rejected or unconvertible formulas fall back to code-styled LaTeX source, so one bad formula never fails the export. An inline formula breaks at operators; one that is still wider than its line or table cell is shown as source, not set smaller (small print was hard to read, and choosing a size kept causing overlaps). A display formula shrinks to fit the page. mitex panics on some input (`\label`, `tabular`), so it runs under `catch_unwind`. Names that Typst has renamed since are replaced in the converted syntax tree. `mitex-spec-gen` gets the `prebuilt` feature so its build script never runs a local `typst` CLI. Math is PDF-only; on-screen math is a separate future change.

**Fonts:** typst-kit `embedded-fonts` (the typst-assets set: Libertinus Serif for body, New Computer Modern Math for math, DejaVu Sans Mono for code) plus `scan-fonts` system fonts for fallback. The template lists preferred CJK and emoji families after the body font (PingFang SC, Hiragino Sans, Microsoft YaHei, Yu Gothic, Noto Sans CJK SC; Apple Color Emoji, Segoe UI Emoji, Noto Color Emoji), with Typst's `fallback: true` for anything else; unknown-family warnings are ignored. Missing glyphs: before compiling, `parley-pdf::uncovered_chars(text, book)` checks each distinct character against the `FontBook` coverage; if any is uncovered, the PDF is still produced and the saved toast warns "Some characters could not be shown; install a font for them".

Font search: system fonts are scanned once per app session on the first PDF export (on the blocking thread); the `FontBook` and font paths (small) are cached for later exports. Font bytes load lazily during a compile and are dropped with the `World` after each export, so idle RSS returns to normal. Tests build the `World` from embedded fonts plus bundled test fonts with the system scan off.

**Threads, progress, cancel:** the save target is chosen first (dialog or folder mode, same flow as other saves). Then a `spawn_blocking` job converts and checks math (progress per message), compiles ("Typesetting…"; Typst reports no finer progress) and writes the PDF; progress goes over a channel into a task stream. Several exports can run, each with its own toast; quitting cancels them. The toast shows "Exporting PDF… 12 / 80" with Cancel only after 300 ms. Cancel sets an `AtomicBool` checked between messages and phases; Typst's compile cannot be interrupted, so a cancel during typesetting discards the result when it returns. Bytes are written (temp file + rename) only after success, so Cancel or failure leaves no file.

### After saving
A toast at the bottom of the messages (or of Settings; at the top over an opened image, which has Save below): "Saved <name>" with a reveal action, hidden after 6 s (one-shot task, no ticking subscription). Failures (permission, disk full) show the OS error text instead and stay until dismissed or until another save fails; a later success does not hide them.

In the app, `downloads` holds this state. One effect does a whole save: read the chat from the store, ask or take the folder, write.

## Platform differences

| | macOS | Windows | Linux |
|---|---|---|---|
| Reveal label | Reveal in Finder | Show in Explorer | Show in folder |
| Reveal call (`Opener::reveal`, `opener` crate `reveal` feature) | Finder selects the file | Explorer selects the file (`SHOpenFolderAndSelectItems`) | `org.freedesktop.FileManager1.ShowItems` over D-Bus; then the OpenURI portal, then the parent folder |
| Save dialog | `NSSavePanel` | `IFileSaveDialog` | XDG portal |
| Downloads folder | `~/Downloads` | Known folder Downloads | `XDG_DOWNLOAD_DIR`, else home |
| PDF fallback fonts (typst-kit system scan) | CJK and emoji present by default | CJK and emoji present by default | CJK/emoji only if installed → missing-glyph warning |

## Risks / Trade-offs

- [Long titles or odd characters break file names] → sanitizer covers all three platforms' rules; table-driven tests.
- [`Folder` mode silently fills a folder] → toast with reveal after every save; mode is opt-in.
- [Thinking text in exports may be unwanted] → included in a collapsed `<details>` in Markdown and as a separate field in JSON, so it is easy to drop; omitted from PDF.
- [Typst API breaks in minor releases] → exact pins; Typst-facing code confined to `parley-typst` and `parley-pdf`.
- [mitex quiet since mid-2024; its Typst scope targets older Typst] → scope files bundled and patched locally if Typst 0.15 rejects them; covered by the math golden test; fallback to code-styled source keeps exports working.
- [Compiling very long sessions takes seconds and cannot be interrupted] → off the main thread with progress; cancel discards the result.
- [Output differs per machine because fallback fonts are system fonts] → expected; tests use embedded + bundled test fonts with the system scan off, so CI is deterministic.
- [Large sessions with many images] → images passed as stored (≤ 2048 px, change 9), not re-encoded; memory freed after export (`World` dropped, `comemo::evict`).
