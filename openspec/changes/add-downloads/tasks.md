# Tasks

## 1. Export logic (parley-core)

- [ ] 1.1 Add `export::sanitize_file_name` and `unique_path`; verify table-driven unit tests (forbidden characters, reserved names, length cap, empty → "Untitled", `name (n)` sequence)
- [ ] 1.2 Add `export::extension_for(language)`; verify unit tests for each mapped language, `dockerfile`/`makefile`, missing and unknown
- [ ] 1.3 Add `export::session_markdown` (header, roles, times, thinking `<details>`, stopped/failed notes, angle-bracket attachment links) and `message_markdown`; verify snapshot tests on fixture sessions incl. attachments with clashing names
- [ ] 1.4 Add `export::session_json` (format, version 1, RFC 3339 UTC, no URLs or keys); verify a snapshot test and a test that the output parses back with `serde_json`
- [ ] 1.5 Add the export writer (attachments into `_files` first, temp file + rename, no `_files` without attachments) behind the filesystem trait; verify tempdir tests incl. a read-only target
- [ ] 1.6 Add `export::pdf_document` (document model: header, role lines with model/time, `pulldown-cmark` blocks, thumbnails/file lines, stopped/failed notes, no thinking or usage, remote images as alt + URL, single-reply scope with prompt); verify table-driven unit tests per Markdown construct and both scopes

## 2. PDF rendering (parley-pdf)

- [ ] 2.1 Record the binary size baseline with `cargo xtask footprint`; add crate `parley-pdf` with `krilla` (`raster-images`), `cosmic-text`, `two-face` and `pulldown-cmark` pinned to the versions iced already uses (`cargo tree -d` shows no new duplicates of those); verify the build and record the size delta in `docs/footprint.md` (estimate +2–3 MB; flag to the maintainer if > 4 MB)
- [ ] 2.2 Add bundled test fonts (Latin sans, mono, small CJK subset; OFL) under `crates/parley-pdf/tests/fonts/` and a `FontSystem` constructor that takes either system fonts or a given font list; verify a unit test that tests never load system fonts
- [ ] 2.3 Implement layout (cosmic-text buffers per block, indents, page size A4/Letter from locale region, margins, pagination rules: heading kept with next block, line breaks across pages, unsplit table rows, image move/scale); verify unit tests on the layout output (line counts, page breaks, image placement) and the pure locale → paper size function
- [ ] 2.4 Highlight code with `two-face` InspiredGitHub; verify a unit test that a `rust` block yields more than one span color
- [ ] 2.5 Implement the krilla writer (glyph runs per font face, backgrounds, rules, images, link annotations, metadata, outline per message, "n / N" footer) and the `.notdef` counter; verify golden tests with `lopdf` (dev-dependency): page count of fixture sessions, extracted text contains title, role labels, model, code, CJK text and "1 / N", link annotation URIs present, image XObject count, no thinking text, and missing-glyph count for an emoji without a font
- [ ] 2.6 Add progress reporting per message and cancellation via `AtomicBool`; verify unit tests that progress is monotonic and a cancelled render returns `Cancelled` without output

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
- [ ] 5.2 Document PDF export (contents, light look, fonts, missing-glyph warning) in `docs/downloads.md`; verify manually on macOS, Windows and Linux (`PARLEY_BACKGROUND=1`) that a fixture session with CJK, emoji, code, table and images renders correctly, and record per-platform results in the PR
