# Proposal

## Why

Chats produce things worth keeping: code, documents, the attachments themselves, and whole conversations. Since rendered text cannot be selected (see `openspec/references/architecture.md`), saving and exporting are the main ways to get content out besides Copy.

## What Changes

- Save an attachment to disk.
- Save a code block to a file, with the extension taken from the fence language.
- Save a single message as Markdown (copying as Markdown already exists from change 8).
- Export a whole session as Markdown or JSON, with attachments written into a folder next to the export.
- Export a whole session, or a single assistant reply, as PDF, typeset by the embedded Typst compiler (no webview): light layout, page numbers, highlighted code, tables, real math from `$…$`/`$$…$$`, image thumbnails, CJK and emoji via system fonts; rendered off the main thread with progress and Cancel.
- Add a menu on each assistant reply: Save as Markdown, Export PDF (Copy stays a button). The session export menu offers Markdown, JSON and PDF.
- After saving, offer "Reveal in Finder" / "Show in Explorer" / "Show in folder".
- Add a downloads setting: ask where to save each time (dialog opens in the last used folder) or always save to a chosen folder.

## Capabilities

### New Capabilities
- `downloads`: saving attachments, code blocks and messages, exporting sessions (Markdown, JSON, PDF) and single replies (PDF), and the downloads folder setting.

### Modified Capabilities
- `session-sidebar`: the menu of a session also exports it.

## Impact

- `parley-core`: `export` module (Markdown and JSON formatting, the PDF document model built from messages, file names, language → extension map, collision-free paths).
- New crate `parley-typst`: Typst with a minimal `World`, fonts, and LaTeX math converted with `mitex` and checked.
- New crate `parley-pdf`: renders the document model through a bundled Typst template (model passed as data, never as Typst source), writes PDF with `typst-pdf`.
- `parley-platform`: `FileDialog::save_file`/`pick_folder` (`rfd`), `Opener::reveal`.
- `parley-app`: save buttons on attachments and code blocks; reply menu; Export entries (Markdown, JSON, PDF) in the chat header and sidebar context menu; saved/progress toast; Settings section.
- Settings: `downloads.mode`, `downloads.folder`, `downloads.last_folder`.
- New dependencies (exact pins): `typst`, `typst-pdf`, `typst-kit` (`embedded-fonts`, `scan-fonts`) `=0.15.1` (Apache-2.0); `mitex` `=0.2.4` (Apache-2.0) with `mitex-spec-gen` `prebuilt`; `sys-locale` (paper size); `serde_json` if not present; `pulldown-cmark` at the version iced uses. Dev-only: `lopdf`. The binary-size increase of embedding Typst is accepted by the maintainer. No HTTP or provider changes.
