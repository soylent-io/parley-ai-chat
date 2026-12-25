# Tasks

## 1. Classification, limits and storage

- [x] 1.1 Add `parley-core::attachment::classify` (magic bytes, extension list, UTF-8/NUL sniff, media type); verify table-driven unit tests with small fixture files per kind, a cut UTF-8 code point and a binary file
- [x] 1.2 Add limit checks (per kind, count, per-message total) returning user-facing errors; verify unit tests at and just above each limit
- [x] 1.3 Add image downscaling (2048 px long edge, JPEG q85 / PNG with alpha, first GIF frame, 40 MP decode limit); verify unit tests on generated images for size, format and the megapixel rejection
- [x] 1.4 Store attachments with the store's content-addressed write (exists since change 4, with tempdir tests for new, duplicate and interrupted writes) and add `Store::discard_attachments` for removed chips; verify a store test; document storage in `docs/attachments.md`
- [x] 1.5 Add `attachment::ingest_bytes(bytes, file_name, media_type) -> Result<PendingAttachment, AttachError>` (classification, limits, downscaling, storage for in-memory bytes; file paths go through it after reading) and an optional `source` on `PendingAttachment`; verify unit tests for an image, a PDF, a text blob, a rejected kind and an over-limit blob

## 2. Protocol mapping and capabilities

- [x] 2.1 Extend request building to load attachment bytes and order attachments before text; verify unit tests on `ChatRequest` output
- [x] 2.2 Map `Part::Attachment` to genai parts in `parley-providers` (images and PDFs as `Binary::from_base64` with name, text files as wrapped `Text`); verify unit tests on the genai `ChatRequest` and a wiremock test asserting the Gemini body genai sends (`inline_data` image and PDF, text)
- [x] 2.3 Assert the bodies genai sends for the other first-release presets (`image_url`, `file`, wrapped text, plain string when no image/file part; Ollama `images`); verify wiremock tests for OpenRouter, Groq, Custom and Ollama presets
- [x] 2.4 Add the capability table per preset/model (images, PDFs) as data and read Gemini/OpenRouter/Ollama flags from their model lists; verify unit tests for each first-release preset incl. unknown models
- [x] 2.5 Add `attachment::refusals` and `attachment::load` (block new unsupported attachments, replace earlier ones with a note); verify unit tests for each rule and the message texts

## 3. Input paths

- [x] 3.1 Add `FileDialog::pick_files` to `parley-platform` (`rfd` async, `xdg-portal` on Linux) with a fake; verify an `update()` test that picked paths become chips
- [x] 3.2 Handle `FileHovered`/`FileDropped`/`FilesHoveredLeft` with a drop overlay; verify `update()` tests with synthetic window events
- [x] 3.3 Add `Clipboard` trait (`arboard`: file list, image) with a fake; route Cmd/Ctrl-V in the composer to file list → image (PNG) → text; verify `update()` tests for all three branches
- [x] 3.4 Build composer chips (icon, name, size, remove) and the rejection/capability messages; verify `iced_test` tests for add, remove and blocked send

## 4. History display and docs

- [x] 4.1 Store `Attachment` rows on attach and message references on send; verify tests that removed chips leave no rows
- [x] 4.2 Show thumbnails (160 px, blocking decode, per-session cache) and file chips in messages, with a preview overlay on click; verify `iced_test` tests for both kinds and a unit test that the cache is cleared on session switch
- [x] 4.3 Document attaching, limits, per-provider support and the Wayland drop limitation in `docs/attachments.md`
- [x] 4.4 Measure RSS with a session holding 10 images (`PARLEY_BACKGROUND=1`); record the numbers in `docs/footprint.md`

## 5. Manual checks (need the maintainer)

- [ ] 5.1 Pick two files with + on macOS, Windows and Linux
- [ ] 5.2 Drop a file on macOS, Windows and X11; confirm that native Wayland shows no overlay
- [ ] 5.3 Paste a screenshot and copied files on macOS, Windows, X11 and Wayland
- [ ] 5.4 Send an image and a PDF to real models (no API keys here) and go through `docs/attachments.md`
