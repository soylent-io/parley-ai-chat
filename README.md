# Parley - AI Chat

A small, native AI chat app for macOS, Windows and Linux, built with Rust and [iced](https://iced.rs) (no Electron or web view).

> **Status:** early development. The features below are planned; see [`openspec/references/execution-plan.md`](openspec/references/execution-plan.md) for progress.

## Features

- Chat history on the left; archive or delete chats
- Markdown rendering with code highlighting, streaming replies
- Attachments (images, text files, PDFs) and downloads (attachments, code blocks, Markdown/JSON export)
- Dock mode on macOS: closing the window keeps the app in the Dock
- Per-chat model switching, system prompts, edit and regenerate, search
- API keys stored in the OS keychain; chats stay on this computer

## Supported providers

| Provider | Protocol |
|---|---|
| Anthropic (Claude) | Anthropic Messages |
| OpenAI | OpenAI Chat Completions |
| DeepSeek | OpenAI-compatible |
| Qwen (Alibaba Model Studio) | OpenAI-compatible |
| Ollama (local models, incl. DeepSeek and Qwen open weights) | OpenAI-compatible |
| Any other OpenAI-compatible endpoint | OpenAI-compatible |

## Contributing

Changes are planned as [OpenSpec](https://github.com/Fission-AI/OpenSpec) changes under [`openspec/changes/`](openspec/changes/).

## License

[MIT](LICENSE)
