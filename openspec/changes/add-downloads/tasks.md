# Tasks

## 1. Export logic (parley-core)

- [ ] 1.1 Add `export::sanitize_file_name` and `unique_path`; verify table-driven unit tests (forbidden characters, reserved names, length cap, empty → "Untitled", `name (n)` sequence)
- [ ] 1.2 Add `export::extension_for(language)`; verify unit tests for each mapped language, `dockerfile`/`makefile`, missing and unknown
- [ ] 1.3 Add `export::session_markdown` (header, roles, times, thinking `<details>`, stopped/failed notes, angle-bracket attachment links) and `message_markdown`; verify snapshot tests on fixture sessions incl. attachments with clashing names
- [ ] 1.4 Add `export::session_json` (format, version 1, RFC 3339 UTC, no URLs or keys); verify a snapshot test and a test that the output parses back with `serde_json`
- [ ] 1.5 Add the export writer (attachments into `_files` first, temp file + rename, no `_files` without attachments) behind the filesystem trait; verify tempdir tests incl. a read-only target

## 2. Platform adapters and settings

- [ ] 2.1 Add `FileDialog::save_file` and `pick_folder` (`rfd`) with fakes; verify app tests with the fake; manual dialog check per platform (PR checklist)
- [ ] 2.2 Add `Opener::reveal` (`opener` `reveal` feature; Linux fallback to opening the parent folder) and per-platform labels; verify unit tests of the label function and fallback decision with a fake; manual reveal per platform (PR checklist)
- [ ] 2.3 Add `downloads.mode`, `downloads.folder` (default OS Downloads), `downloads.last_folder` to settings and a Settings section; verify settings round-trip tests and the default-folder fallback with a fake `UserDirs`
- [ ] 2.4 Add the save target resolver (ask → dialog start folder; folder → unique path, no dialog); verify unit tests for both modes

## 3. UI actions

- [ ] 3.1 Add Save on attachments (thumbnail preview and chips); verify an `update()` test writing the stored bytes via the fakes
- [ ] 3.2 Add Save next to Copy in the code-block viewer; verify an `iced_test` test that the suggested name uses the session title and fence extension
- [ ] 3.3 Add "Save as Markdown" on messages; verify an `update()` test of the written content
- [ ] 3.4 Add Export → Markdown/JSON in the chat header menu and sidebar context menu; verify `update()` tests for both entry points
- [ ] 3.5 Add the saved/failed toast with reveal action and 6 s one-shot hide; verify `update()` tests for success, failure and hide

## 4. Docs

- [ ] 4.1 Document saving, export layout, JSON format and the downloads setting in `docs/downloads.md`; verify an exported session with attachments opens correctly in a Markdown viewer
