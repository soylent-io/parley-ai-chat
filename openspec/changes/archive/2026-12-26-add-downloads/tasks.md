# Tasks

## 1. Export logic (parley-core)

- [x] 1.1 Add `export::file_name` and free names in a folder; verify table-driven unit tests (forbidden characters, reserved names, length cap, empty → "Untitled", `name (n)` sequence)
- [x] 1.2 Add `export::code_file_name(title, language)`; verify unit tests for each mapped language, `dockerfile`/`makefile`, missing and unknown
- [x] 1.3 Add `export::session_markdown` (header, roles, times, thinking `<details>`, stopped/failed notes, angle-bracket attachment links) and `message_markdown`; verify snapshot tests on fixture sessions incl. attachments with clashing names
- [x] 1.4 Add `export::session_json` (format, version 1, RFC 3339 UTC, no URLs or keys); verify a snapshot test and a test that the output parses back with `serde_json`
- [x] 1.5 Add the export writer (attachments into `_files` first, temp file + rename, no `_files` without attachments) on `std::fs`; verify tempdir tests incl. a read-only target
- [x] 1.6 Add `export::pdf_document` (model: header with export date and paper size, role lines with model/time, `pulldown-cmark` blocks with `ENABLE_MATH`, thumbnails/file lines, stopped/failed notes, no thinking or usage, remote images as alt + URL, session and single-reply scopes) and the pure locale-region → paper size function; verify table-driven unit tests per Markdown construct, both scopes and the paper rule

## 2. PDF rendering (parley-pdf)

- [x] 2.1 Add crates `parley-typst` and `parley-pdf` with `typst`, `typst-pdf`, `typst-kit` (`embedded-fonts`, `scan-fonts`) pinned `=0.15.1`, `mitex` `=0.2.4` and `mitex-spec-gen` (`prebuilt`); implement the minimal `World` (main `/export.typ`, `/data.json`, `/mitex/*.typ`, `/att/<index>` from the model, everything else `NotFound`); verify unit tests that allowed paths resolve and other paths and package imports fail
- [x] 2.2 Write the bundled template `export.typ` rendering the JSON model (title, date, labels, model/time, headings, inline styles, lists, quotes, `raw` code, tables, links, images, file lines, prompt quote block, "n / N" footer, A4/Letter, light colors); verify golden tests (below) for every block type
- [x] 2.3 Add math: `mitex::convert_math`, bundled mitex scope files, pre-check (`parse_math`, code-call allowlist, 4 KB cap, isolated test compile) and code-style fallback; verify unit tests for accepted, rejected-by-allowlist, oversized and unconvertible formulas, and confirm the bundled scope compiles under Typst 0.15
- [x] 2.4 Add fonts: embedded set plus system scan cached per app session (lazy, blocking thread), font bytes dropped after export, `uncovered_chars` check; test constructor with embedded + bundled test fonts (small CJK subset, OFL) and the scan off; verify unit tests for coverage detection and that tests never scan system fonts
- [x] 2.5 Compile and export (`typst::compile`, `typst_pdf::pdf` with title/creator/timestamp, `comemo::evict` afterwards, warnings logged without content); verify golden tests with `lopdf` (dev-dependency): page count of fixture sessions, extracted text contains title, role labels, model, code, table cells, CJK text and "1 / N", link URIs present, image XObject count, no thinking text, a formula yields math glyphs (not its LaTeX source) and a rejected formula yields its source
- [x] 2.6 Add injection tests: messages, titles and file names containing `#read(…)`, `#import "@preview/…"`, `#let`, `$`, `[`, `]`, `\`, `<label>`, `@ref`, `= heading`, `*`, `_` render literally (extracted text equals input) and the `World` records no file request outside the allowed set
- [x] 2.7 Add progress per message and phase plus cancellation via `AtomicBool` (checked between messages and phases, result discarded after compile); verify unit tests that progress is monotonic and a cancelled job returns `Cancelled` without output

## 3. Platform adapters and settings

- [x] 3.1 Add `FileDialog::save_file` and `pick_folder` (`rfd`) with fakes; verify app tests with the fake; manual dialog check per platform (see 5.2)
- [x] 3.2 Add `Opener::reveal` (`opener` `reveal` feature, which falls back to the parent folder on Linux) and per-platform labels; verify unit tests of the label function and an app test with the fake; manual reveal per platform (see 5.2)
- [x] 3.3 Add `downloads.mode`, `downloads.folder` (default OS Downloads), `downloads.last_folder` to settings and a Settings section; verify settings round-trip tests and the default-folder fallback
- [x] 3.4 Add the save target resolver (ask → dialog start folder; folder → unique path, no dialog); verify unit tests for both modes

## 4. UI actions

- [x] 4.1 Add Save on attachments (thumbnail preview and chips); verify an `update()` test writing the stored bytes via the fakes
- [x] 4.2 Add Save next to Copy in the code-block viewer; verify an `iced_test` test that the suggested name uses the session title and fence extension
- [x] 4.3 Add "Save as Markdown" on user messages and the reply menu (Save as Markdown, Export PDF) on finished assistant replies; verify `iced_test` tests for the menu entries and an `update()` test of the written Markdown
- [x] 4.4 Add Export → Markdown/JSON/PDF in the chat header menu and sidebar context menu; verify `update()` tests for both entry points and all three formats
- [x] 4.5 Run PDF export after the save target is chosen, on `spawn_blocking`, with the progress toast after 300 ms and Cancel; verify `update()` tests with a fake renderer for fast, slow, cancelled and failed exports, and that quitting cancels (no file written on cancel/failure)
- [x] 4.6 Add the saved/failed toast with reveal action and 6 s one-shot hide; verify `update()` tests for success, failure and hide

## 5. Docs

- [x] 5.1 Document saving, export layout, JSON format and the downloads setting in `docs/downloads.md`; verify the documented JSON fields against the snapshot test
- [ ] 5.2 Document PDF export (contents, light look, math support and fallback, fonts, missing-glyph warning) in `docs/downloads.md`; verify manually on macOS, Windows and Linux that the save dialogs and reveal work that a Markdown export with attachments opens in a Markdown viewer, and that a PDF with CJK, emoji, code, table, images and math looks right (macOS PDF: done)
