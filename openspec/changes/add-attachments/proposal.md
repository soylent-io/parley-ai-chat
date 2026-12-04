# Proposal

## Why

Users want to ask about screenshots, documents and source files. The chat (change 8) is text-only; the first-release providers (change 5) accept images and, on some models, PDFs, so attachments need one UI and a per-protocol mapping.

## What Changes

- Attach files with a + button (native picker), drag-and-drop onto the window, or paste (image or copied files).
- Show pending attachments as chips in the composer, each removable.
- Classify files: image (PNG, JPEG, GIF, WebP), text (known extension or UTF-8 sniff), PDF; everything else is rejected. Enforce size and count limits; downscale large images once at attach time.
- Store files content-addressed (see `openspec/references/architecture.md`).
- Map attachments to genai `Binary` (images, PDFs) and `Text` (text files) parts; genai produces each protocol's format (Gemini `inline_data`, OpenAI-compatible `image_url` data URLs and `file` parts, Ollama `images`; Anthropic `image`/`document` blocks once change 6 lands).
- Check the model's capabilities before sending and explain what is not supported.
- Show attachments in the message history: thumbnails for images, chips for files.

## Capabilities

### New Capabilities
- `attachments`: adding, classifying, storing, sending and displaying message attachments.

### Modified Capabilities
<!-- none -->

## Impact

- `parley-core`: `attachment` module (classification, limits, image downscale, content-addressed write), request building with attachments.
- `parley-providers`: attachment parts → genai parts; capability flags for images and PDFs per preset/model.
- `parley-platform`: `FileDialog::pick_files` (`rfd`), `Clipboard` (`arboard`: image and file list).
- `parley-app`: composer chips, drop overlay, paste handling, history thumbnails.
- New dependencies: `arboard`, `image` (png, jpeg, gif, webp), `sha2`, `base64`; iced `image` feature.
