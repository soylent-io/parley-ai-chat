# Design

## Context

Attachments are stored content-addressed (`openspec/references/architecture.md`, change 9); messages and sessions come from the store (change 4). Copy message/code block exists from change 8, which also added the custom `markdown::Viewer` and the `Opener` trait this change extends. Requirements are in `specs/downloads/spec.md`.

## Goals / Non-Goals

**Goals:**
- Every piece of chat content can leave the app as a file in two clicks.
- Exports are readable on their own (Markdown) and complete enough for scripts (JSON).

**Non-Goals:**
- Importing sessions (the JSON format is versioned so import can be added later).
- PDF/HTML export, bulk export of all sessions, sync.

## Decisions

### Where files go
Setting `downloads.mode`: `Ask` (default) or `Folder`.
- `Ask`: native save dialog (`FileDialog::save_file`, `rfd`) prefilled with a file name, opened in `downloads.last_folder`, else `downloads.folder`. The OS dialog asks before overwriting. The chosen folder becomes `last_folder`.
- `Folder`: writes straight to `downloads.folder` without a dialog; on a name clash, `name (1).ext`, `name (2).ext`, …
`downloads.folder` defaults to the OS Downloads folder (`directories::UserDirs::download_dir`, else home). Settings get a "Downloads" section with the mode and a folder picker (`FileDialog::pick_folder`).

### What is saved
- **Attachment:** the stored file, under its original name (downscaled images are what was stored, see change 9).
- **Code block:** the code without fences. File name `<session title>.<ext>`; extension from `export::extension_for(language)`: a fixed map (rust→rs, python→py, javascript→js, typescript→ts, shell/bash/sh/zsh→sh, powershell→ps1, yaml/yml→yaml, c++/cpp→cpp, csharp→cs, kotlin→kt, ruby→rb, markdown→md, json, toml, sql, html, css, go, java, swift, xml, …); `dockerfile`/`makefile` give `Dockerfile`/`Makefile`; no or unknown language → `txt`. A Save button sits next to Copy in the code-block viewer.
- **Message:** `<session title> - <role> <yyyy-mm-dd hhmm>.md` with the message text; attachments are referenced by name only.
- **Session:** Export menu (chat header ⋯ and sidebar context menu) → "Markdown…" or "JSON…".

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

### After saving
A toast at the bottom of the chat pane: "Saved <name>" with a reveal action, hidden after 6 s (one-shot task, no ticking subscription). Failures (permission, disk full) show the OS error text instead.

## Platform differences

| | macOS | Windows | Linux |
|---|---|---|---|
| Reveal label | Reveal in Finder | Show in Explorer | Show in folder |
| Reveal call (`Opener::reveal`, `opener` crate `reveal` feature) | Finder selects the file | `explorer /select,` | `org.freedesktop.FileManager1.ShowItems` over D-Bus; fallback: open the parent folder |
| Save dialog | `NSSavePanel` | `IFileSaveDialog` | XDG portal |
| Downloads folder | `~/Downloads` | Known folder Downloads | `XDG_DOWNLOAD_DIR`, else `~/Downloads` |

## Risks / Trade-offs

- [Long titles or odd characters break file names] → sanitizer covers all three platforms' rules; table-driven tests.
- [`Folder` mode silently fills a folder] → toast with reveal after every save; mode is opt-in.
- [Thinking text in exports may be unwanted] → included in a collapsed `<details>` in Markdown and as a separate field in JSON, so it is easy to drop.
