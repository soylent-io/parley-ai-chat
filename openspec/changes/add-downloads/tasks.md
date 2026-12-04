# Tasks

## 1. Export logic (parley-core)

- [ ] 1.1 Add `export::sanitize_file_name` and `unique_path`; verify table-driven unit tests (forbidden characters, reserved names, length cap, empty → "Untitled", `name (n)` sequence)
- [ ] 1.2 Add `export::extension_for(language)`; verify unit tests for each mapped language, `dockerfile`/`makefile`, missing and unknown
- [ ] 1.3 Add `export::session_markdown` (header, roles, times, thinking `<details>`, stopped/failed notes, angle-bracket attachment links) and `message_markdown`; verify snapshot tests on fixture sessions incl. attachments with clashing names
- [ ] 1.4 Add `export::session_json` (format, version 1, RFC 3339 UTC, no URLs or keys); verify a snapshot test and a test that the output parses back with `serde_json`
- [ ] 1.5 Add the export writer (attachments into `_files` first, temp file + rename, no `_files` without attachments) behind the filesystem trait; verify tempdir tests incl. a read-only target
- [ ] 1.6 Add `export::pdf_document` (model: header with export date and paper size, role lines with model/time, `pulldown-cmark` blocks with `ENABLE_MATH`, thumbnails/file lines, stopped/failed notes, no thinking or usage, remote images as alt + URL, session and single-reply scopes) and the pure locale-region → paper size function; verify table-driven unit tests per Markdown construct, both scopes and the paper rule

## 2. PDF rendering (parley-pdf)

- [ ] 2.1 Add crate `parley-pdf` with `typst`, `typst-pdf`, `typst-kit` (`embedded-fonts`, `scan-fonts`) pinned `=0.15.1`, `mitex` `=0.2.4` and `mitex-spec-gen` (`prebuilt`); implement the minimal `World` (main `/export.typ`, `/data.json`, `/mitex/*.typ`, `/att/<sha256>` from the model, fixed `today`, everything else `NotFound`); verify unit tests that allowed paths resolve and other paths and package imports fail
- [ ] 2.2 Write the bundled template `export.typ` rendering the JSON model (title, date, labels, model/time, headings, inline styles, lists, quotes, `raw` code, tables, links, images, file lines, prompt quote block, "n / N" footer, A4/Letter, light colors); verify golden tests (below) for every block type
- [ ] 2.3 Add math: `mitex::convert_math`, bundled mitex scope files, pre-check (`parse_math`, code-call allowlist, 4 KB cap, isolated test compile) and code-style fallback; verify unit tests for accepted, rejected-by-allowlist, oversized and unconvertible formulas, and confirm the bundled scope compiles under Typst 0.15
- [ ] 2.4 Add fonts: embedded set plus system scan cached per app session (lazy, blocking thread), font bytes dropped after export, `uncovered_chars` check; test constructor with embedded + bundled test fonts (small CJK subset, OFL) and the scan off; verify unit tests for coverage detection and that tests never scan system fonts
- [ ] 2.5 Compile and export (`typst::compile`, `typst_pdf::pdf` with title/creator/timestamp, `comemo::evict` afterwards, warnings logged without content); verify golden tests with `lopdf` (dev-dependency): page count of fixture sessions, extracted text contains title, role labels, model, code, table cells, CJK text and "1 / N", link URIs present, image XObject count, no thinking text, a formula yields math glyphs (not its LaTeX source) and a rejected formula yields its source
- [ ] 2.6 Add injection tests: messages, titles and file names containing `#read(…)`, `#import "@preview/…"`, `#let`, `$`, `[`, `]`, `\`, `<label>`, `@ref`, `= heading`, `*`, `_` render literally (extracted text equals input) and the `World` records no file request outside the allowed set
- [ ] 2.7 Add progress per message and phase plus cancellation via `AtomicBool` (checked between messages and phases, result discarded after compile); verify unit tests that progress is monotonic and a cancelled job returns `Cancelled` without output

## 3. Platform adapters and settings

- [ ] 3.1 Add `FileDialog::save_file` and `pick_folder` (`rfd`) with fakes; verify app tests with the fake; manual dialog check per platform (PR checklist)
- [ ] 3.2 Add `Opener::reveal` (`opener` `reveal` feature; Linux fallback to opening the parent folder) and per-platform labels; verify unit tests of the label function and fallback decision with a fake; manual reveal per platform (PR checklist)
- [ ] 3.3 Add `downloads.mode`, `downloads.folder` (default OS Downloads), `downloads.last_folder` to settings and a Settings section; verify settings round-trip tests and the default-folder fallback with a fake `UserDirs`
- [ ] 3.4 Add the save target resolver (ask → dialog start folder; folder → unique path, no dialog); verify unit tests for both modes

## 4. UI actions

- [ ] 4.1 Add Save on attachments (thumbnail preview and chips); verify an `update()` test writing the stored bytes via the fakes
- [ ] 4.2 Add Save next to Copy in the code-block viewer; verify an `iced_test` test that the suggested name uses the session title and fence extension
- [ ] 4.3 Add "Save as Markdown" on user messages and the reply menu (Copy, Save as Markdown, Export PDF) on assistant replies; verify `iced_test` tests for the menu entries and an `update()` test of the written Markdown
- [ ] 4.4 Add Export → Markdown/JSON/PDF in the chat header menu and sidebar context menu; verify `update()` tests for both entry points and all three formats
- [ ] 4.5 Run PDF export after the save target is chosen, on `spawn_blocking`, with the progress toast after 300 ms and Cancel; verify `update()` tests with a fake renderer for fast, slow, cancelled and failed exports (no file written on cancel/failure)
- [ ] 4.6 Add the saved/failed toast with reveal action and 6 s one-shot hide; verify `update()` tests for success, failure and hide

## 5. Docs

- [ ] 5.1 Document saving, export layout, JSON format and the downloads setting in `docs/downloads.md`; verify an exported session with attachments opens correctly in a Markdown viewer
- [ ] 5.2 Document PDF export (contents, light look, math support and fallback, fonts, missing-glyph warning) in `docs/downloads.md`; verify manually on macOS, Windows and Linux (`PARLEY_BACKGROUND=1`) that a fixture session with CJK, emoji, code, table and images renders correctly (incl. math), and record per-platform results in the PR
