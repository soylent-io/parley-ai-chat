# Design

## Context

Attachment storage, the `Attachment` model and `ChatProtocol::capabilities` are in `openspec/references/architecture.md`. The composer and request building come from change 8; the genai-based protocols come from changes 5 and 6 (`Part::Attachment` → genai `Binary`/`Text` parts in `parley-providers`). Requirements are in `specs/attachments/spec.md`.

iced 0.14 / winit 0.30 facts (checked against the sources):
- Drops arrive as `window::Event::FileHovered(PathBuf)` / `FileDropped(PathBuf)` (one event per file) and `FilesHoveredLeft`, via `event::listen_with`.
- winit 0.30 implements file drag-and-drop on macOS, Windows and X11 only; native Wayland windows get no drop events.
- `iced::clipboard` reads text only; images and file lists need `arboard` (3.x: `get().image()`, `get().file_list()`).
- Thumbnails need iced's `image` feature (`image::Handle::from_rgba`).

## Goals / Non-Goals

**Goals:**
- Same attach experience on every input path; one classification and limit check.
- Clear, early rejection (at attach time for file problems, at send time for model capability problems).

**Non-Goals:**
- Saving attachments back to disk (change 10).
- Audio, video, Office documents, archives; OCR or PDF text extraction.
- Provider file-upload APIs (Files API); everything is sent inline.

## Decisions

### Input paths
- **Picker:** + button → `FileDialog::pick_files` (multi-select, `rfd` async) in `parley-platform`; a fake returns fixed paths in tests.
- **Drag-and-drop:** `FileHovered` shows a "Drop files to attach" overlay over the chat pane; `FileDropped` attaches each path to the open session's composer; `FilesHoveredLeft` hides the overlay. No session open → drop ignored.
- **Paste:** the composer's `key_binding` maps Cmd-V (macOS) / Ctrl-V to `Binding::Custom(Paste)`. The handler asks `Clipboard` on a blocking task, in order: file list → attach those files; image → encode PNG as `pasted-image-<yyyymmdd-hhmmss>.png`; otherwise text → insert into the editor via `Edit::Paste`. This replaces iced's built-in paste only in the composer.

### Classification and limits (pure, in `parley-core::attachment`)
1. Magic bytes: PNG, JPEG, GIF, WebP → `Image`; `%PDF-` → `Pdf`.
2. Otherwise `Text` if the extension is on a known list (md, txt, rs, py, js, ts, json, toml, yaml, csv, html, css, sh, sql, …) or the first 64 KB are valid UTF-8 (a cut code point at the end allowed) with no NUL byte. Media type from extension, default `text/plain`.
3. Everything else → rejected: "Parley can attach images, PDFs and text files."

Limits: image input ≤ 30 MB and ≤ 40 megapixels (decode guarded by `image::Limits`); text ≤ 1 MB; PDF ≤ 32 MB; ≤ 20 attachments and ≤ 30 MB encoded total per message. Images with a long edge > 2048 px or > 5 MB are downscaled once at attach time to 2048 px (JPEG q85, PNG when the image has alpha; animated GIF keeps its first frame). The stored attachment is what the model gets; the original is not kept. Reason: 2048 px is within both protocols' useful resolution, keeps Anthropic's 5 MB per-image limit, and avoids re-encoding on every send.

### Storage
Bytes are hashed (SHA-256) while written to a temp file in `<data dir>/attachments/`, then renamed to `<sha256>` unless it already exists. Chips hold the stored file's metadata in memory; the `Attachment` row and message reference are written when the message is sent. Blobs of removed chips have no rows and are removed by the store's GC (change 4) at the next start.

All input paths end in one entry point, `attachment::ingest_bytes(bytes, file_name, media_type) -> Result<PendingAttachment, AttachError>`: classification, limits, downscaling and the content-addressed write. Picked and dropped files are size-checked, read and passed to it; pasted images and MCP resource blobs (change 20) pass their bytes directly. `PendingAttachment` (the chip's data) has an optional `source` (e.g. a resource URI) shown on the chip.

### Protocol mapping
Order inside a user message: attachments first, then the typed text. Parley builds genai content parts; genai's adapters produce the wire format (genai 0.7.6, checked in its source; wiremock body tests pin it):

| Kind | genai part | Anthropic Messages (genai) | OpenAI Chat Completions (genai) | Ollama native (genai) |
|---|---|---|---|---|
| Image | `ContentPart::Binary(Binary::from_base64(media_type, b64, Some(name)))` | `{"type":"image","source":{"type":"base64","media_type","data"}}` | `{"type":"image_url","image_url":{"url":"data:<mt>;base64,…"}}` | base64 in the message's `images` array |
| PDF | same, `application/pdf` | `{"type":"document","source":{"type":"base64",…}}` | `{"type":"file","file":{"filename","file_data":"data:application/pdf;base64,…"}}` | not supported (rejected before sending) |
| Text | `ContentPart::Text("<file name=\"x.rs\">…</file>")` | text block | text part | joined into `content` |

genai sends an OpenAI-compatible user message as a plain string when all its parts are text, and as a content array otherwise, which is what DeepSeek and some local servers need. Parley never builds wire JSON for attachments; if a provider needs a shape genai does not produce, the fix is a `Custom` part or an upstream change, decided then.

### PDFs on OpenAI-compatible endpoints
Native `file` parts only where capabilities say `pdf: true` (OpenAI preset, vision-capable GPT models); everywhere else PDFs are rejected before sending. No local text extraction: a PDF parser (`pdf-extract`/`lopdf`) adds binary size, fails on scans and loses tables silently, so a clear rejection is more honest. The rejection suggests an endpoint that supports PDFs.

### Capability check before send
`attachment::check(capabilities, new_message, history)` (pure):
- New message with an image or PDF the model does not accept → send blocked; inline message names the files and the reason ("deepseek-chat does not accept images"). Chips stay so the user can remove them.
- Earlier messages with unsupported attachments (e.g. after a model switch in change 11) → replaced in the request by a text part `[Attachment "x.png" omitted: model does not accept images]`, and a one-line notice is shown above the composer. Blocking the whole conversation would be worse.

Capabilities come from `ChatProtocol::capabilities(model)`: Anthropic: `image_input`/`pdf_input` from the models list (change 6). OpenAI preset: images and PDFs for vision models (`gpt-4o*`, `gpt-4.1*`, `gpt-5*`, `o3`, `o4-mini`), text-only otherwise. DeepSeek: text only. Qwen: images for `qwen-vl*`/`qwen*-vl*`/`qvq*`, no PDFs. Ollama: images where `/api/show` reports `vision` (change 5), no PDFs. Custom: images allowed (server rejects if the model cannot), no PDFs. The table lives in providers as data and is unit-tested.

### History display
Image attachments show a 160 px thumbnail (decoded and downscaled on a blocking task, cached in memory per open session, dropped on session switch). Text and PDF attachments show a chip with icon, name and size. Clicking a thumbnail opens a larger preview overlay; save actions come in change 10.

## Platform differences

| | macOS | Windows | Linux |
|---|---|---|---|
| Drag-and-drop | Yes | Yes | X11 (incl. XWayland) yes; native Wayland: no drop events in winit 0.30 — picker and paste instead |
| Paste image/files | Pasteboard via `arboard` | Clipboard via `arboard` (`CF_DIBV5`, `CF_HDROP`) | X11; Wayland via `arboard`'s `wayland-data-control` feature (compositors with `wlr-data-control`/`ext-data-control`), otherwise text paste only |
| Picker | `NSOpenPanel` | `IFileOpenDialog` | XDG portal (rfd `xdg-portal` backend) |

## Risks / Trade-offs

- [Wayland users cannot drop files] → picker and paste work; documented in `docs/attachments.md`.
- [Capability table goes stale as providers add models] → unknown models on Ollama/Custom default to "try and let the server answer"; table update is a small data change.
- [Large base64 payloads in memory while sending] → 30 MB per-message cap; contents read from disk only when the request is built.
- [Original image not kept after downscale] → stated in the docs; the user still has the source file.
