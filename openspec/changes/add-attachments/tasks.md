# Tasks

## 1. Classification, limits and storage

- [ ] 1.1 Add `parley-core::attachment::classify` (magic bytes, extension list, UTF-8/NUL sniff, media type); verify table-driven unit tests with small fixture files per kind, a cut UTF-8 code point and a binary file
- [ ] 1.2 Add limit checks (per kind, count, per-message total) returning user-facing errors; verify unit tests at and just above each limit
- [ ] 1.3 Add image downscaling (2048 px long edge, JPEG q85 / PNG with alpha, first GIF frame, 40 MP decode limit); verify unit tests on generated images for size, format and the megapixel rejection
- [ ] 1.4 Add the content-addressed write (hash while writing temp file, rename, dedupe) behind the filesystem trait; verify tempdir tests for new, duplicate and interrupted writes; document storage in `docs/attachments.md`
- [ ] 1.5 Add `attachment::ingest_bytes(bytes, file_name, media_type) -> Result<PendingAttachment, AttachError>` (classification, limits, downscaling, storage for in-memory bytes; file paths go through it after reading) and an optional `source` on `PendingAttachment`; verify unit tests for an image, a PDF, a text blob, a rejected kind and an over-limit blob

## 2. Protocol mapping and capabilities

- [ ] 2.1 Extend request building to load attachment bytes and order attachments before text; verify unit tests on `ChatRequest` output
- [ ] 2.2 Map `Part::Attachment` to genai parts in `parley-providers` (images and PDFs as `Binary::from_base64` with name, text files as wrapped `Text`); verify unit tests on the genai `ChatRequest` and a wiremock test asserting the Gemini body genai sends (`inline_data` image and PDF, text)
- [ ] 2.3 Assert the bodies genai sends for the other first-release presets (`image_url`, `file`, wrapped text, plain string when no image/file part; Ollama `images`); verify wiremock tests for OpenRouter, Groq, Custom and Ollama presets
- [ ] 2.4 Add the capability table per preset/model (images, PDFs) as data and read Gemini/OpenRouter/Ollama flags from their model lists; verify unit tests for each first-release preset incl. unknown models
- [ ] 2.5 Add `attachment::check` (block new unsupported attachments, replace earlier ones with a note); verify unit tests for each rule and the message texts

## 3. Input paths

- [ ] 3.1 Add `FileDialog::pick_files` to `parley-platform` (`rfd` async, `xdg-portal` on Linux) with a fake; verify an `update()` test that picked paths become chips; manual picker check per platform (PR checklist)
- [ ] 3.2 Handle `FileHovered`/`FileDropped`/`FilesHoveredLeft` with a drop overlay; verify `update()` tests with synthetic window events; manual drop check on macOS, Windows and X11, and confirm no drop on native Wayland (PR checklist)
- [ ] 3.3 Add `Clipboard` trait (`arboard`: file list, image) with a fake; route Cmd/Ctrl-V in the composer to file list → image (PNG) → text; verify `update()` tests for all three branches; manual paste of a screenshot per platform (PR checklist)
- [ ] 3.4 Build composer chips (icon, name, size, remove) and the rejection/capability messages; verify `iced_test` tests for add, remove and blocked send

## 4. History display and docs

- [ ] 4.1 Store `Attachment` rows and message references on send; verify in-memory SQLite tests that removed chips leave no rows
- [ ] 4.2 Show thumbnails (160 px, blocking decode, per-session cache) and file chips in messages, with a preview overlay on click; verify `iced_test` tests for both kinds and a unit test that the cache is cleared on session switch
- [ ] 4.3 Document attaching, limits, per-provider support and the Wayland drop limitation in `docs/attachments.md`; verify each step against the running app
- [ ] 4.4 Measure RSS with a session holding 10 images (`PARLEY_BACKGROUND=1`); verify and record the numbers in the PR
