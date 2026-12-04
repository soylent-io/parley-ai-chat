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

First release (free tiers):

| Provider | Notes |
|---|---|
| Ollama | Local models (Qwen, DeepSeek, Gemma, Llama, GLM…), no account |
| Google Gemini | Free API tier, Google AI Studio key |
| OpenRouter | Free models, API key or "Sign in with OpenRouter" |
| Groq | Free tier, API key |
| Any OpenAI-compatible endpoint | e.g. LM Studio, llama.cpp |

Planned later: Anthropic (Claude), OpenAI, DeepSeek, Qwen.

## Contributing

Changes are planned as [OpenSpec](https://github.com/Fission-AI/OpenSpec) changes under [`openspec/changes/`](openspec/changes/).

## License

[MIT](LICENSE)
