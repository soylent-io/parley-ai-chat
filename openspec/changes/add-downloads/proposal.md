# Proposal

## Why

Chats produce things worth keeping: code, documents, the attachments themselves, and whole conversations. Since rendered text cannot be selected (see `openspec/references/architecture.md`), saving and exporting are the main ways to get content out besides Copy.

## What Changes

- Save an attachment to disk.
- Save a code block to a file, with the extension taken from the fence language.
- Save a single message as Markdown (copying as Markdown already exists from change 8).
- Export a whole session as Markdown or JSON, with attachments written into a folder next to the export.
- After saving, offer "Reveal in Finder" / "Show in Explorer" / "Show in folder".
- Add a downloads setting: ask where to save each time (dialog opens in the last used folder) or always save to a chosen folder.

## Capabilities

### New Capabilities
- `downloads`: saving attachments, code blocks and messages, exporting sessions, and the downloads folder setting.

### Modified Capabilities
<!-- none -->

## Impact

- `parley-core`: `export` module (Markdown and JSON formatting, file names, language → extension map, collision-free paths).
- `parley-platform`: `FileDialog::save_file`/`pick_folder` (`rfd`), `Opener::reveal`.
- `parley-app`: save buttons on attachments, code blocks and messages; Export entries in the chat header and sidebar context menu; saved toast; Settings section.
- Settings: `downloads.mode`, `downloads.folder`, `downloads.last_folder`.
- New dependency: `serde_json` (if not already present). No HTTP or provider changes.
