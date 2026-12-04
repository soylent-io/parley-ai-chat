# Proposal

## Why

Chats produce things worth keeping: code, documents, the attachments themselves, and whole conversations. Since rendered text cannot be selected (see `openspec/references/architecture.md`), saving and exporting are the main ways to get content out besides Copy.

## What Changes

- Save an attachment to disk.
- Save a code block to a file, with the extension taken from the fence language.
- Save a single message as Markdown (copying as Markdown already exists from change 8).
- Export a whole session as Markdown or JSON, with attachments written into a folder next to the export.
- Export a whole session, or a single assistant reply, as PDF: rendered natively (no webview) with a light layout, page numbers, highlighted code, tables, image thumbnails, CJK and emoji via system fonts; rendered off the main thread with progress and Cancel.
- Add a menu on each assistant reply: Copy, Save as Markdown, Export PDF. The session export menu offers Markdown, JSON and PDF.
- After saving, offer "Reveal in Finder" / "Show in Explorer" / "Show in folder".
- Add a downloads setting: ask where to save each time (dialog opens in the last used folder) or always save to a chosen folder.

## Capabilities

### New Capabilities
- `downloads`: saving attachments, code blocks and messages, exporting sessions (Markdown, JSON, PDF) and single replies (PDF), and the downloads folder setting.

### Modified Capabilities
<!-- none -->

## Impact

- `parley-core`: `export` module (Markdown and JSON formatting, the PDF document model built from messages, file names, language → extension map, collision-free paths).
- New crate `parley-pdf`: lays out the document model with `cosmic-text` (already in the tree via iced) and writes PDF with `krilla`; code highlighting with `two-face` (shared with iced's highlighter).
- `parley-platform`: `FileDialog::save_file`/`pick_folder` (`rfd`), `Opener::reveal`.
- `parley-app`: save buttons on attachments and code blocks; reply menu; Export entries (Markdown, JSON, PDF) in the chat header and sidebar context menu; saved/progress toast; Settings section.
- Settings: `downloads.mode`, `downloads.folder`, `downloads.last_folder`.
- New dependencies: `krilla` (MIT/Apache-2.0, `raster-images`), `sys-locale` (paper size), `serde_json` if not present; direct use of `cosmic-text`, `pulldown-cmark` and `two-face` at the versions iced already pulls in. Dev-only: `lopdf` for PDF text checks. Estimated binary growth ~2–3 MB, measured in the tasks. No HTTP or provider changes.
