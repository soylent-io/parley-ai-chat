# Parley - AI Chat

A small, native AI chat app for macOS, Windows and Linux, built with Rust and [iced](https://iced.rs) (no Electron or web view).

> **Status:** early development. The features below are planned; see [`openspec/references/execution-plan.md`](openspec/references/execution-plan.md) for progress.

## Features

- Chat history on the left; pin, archive or delete chats (see [docs/sessions.md](docs/sessions.md))
- Markdown rendering with code highlighting, streaming replies (see [docs/chat.md](docs/chat.md))
- Save code, attachments and messages; export chats as Markdown, JSON or PDF (see [docs/downloads.md](docs/downloads.md))
- Attachments: images, text files, PDFs (see [docs/attachments.md](docs/attachments.md))
- Tray icon; closing the window keeps the app running in the Dock (macOS) or the tray
- Per-chat model and parameters (see [docs/models.md](docs/models.md))
- Tool calls that ask before they run (see [docs/tools.md](docs/tools.md))
- Tools, resources and prompts from MCP servers, local or over HTTP, with a sign-in in the browser if they need one (see [docs/mcp.md](docs/mcp.md))
- Edit and regenerate, search
- Signed updates from inside the app (see [docs/updates.md](docs/updates.md))
- API keys stored in the OS keychain; chats stay on this computer (see [docs/data.md](docs/data.md))

## Install

Installers for macOS (`.dmg`), Windows (`.msi`) and Linux (`.deb`, `.rpm`): see [docs/install.md](docs/install.md). Building and releasing them: [docs/release.md](docs/release.md).

## Closing and quitting

| | macOS | Windows, Linux |
|---|---|---|
| Close the main window | Keeps running in the Dock and the menu bar | Keeps running in the tray; without a tray icon quits |
| Reopen | Dock icon, tray menu, second launch | Tray icon, second launch |
| Close shortcut | Cmd-W | Alt-F4 (Windows); that of the desktop (Linux) |
| Quit | Cmd-Q, app menu, Dock menu, tray menu, logout | Tray menu, Ctrl-Q |

While the app runs without a window, replies continue. Turn off Settings → Window → "Keep running when the window is closed" to quit when the main window, or the last one, is closed. Quitting stops replies in progress and everything the app started; it takes at most 5 seconds. On GNOME the tray icon needs an extension: see [docs/tray.md](docs/tray.md).

## Supported providers

First release (free tiers):

| Provider | Notes |
|---|---|
| Ollama | Local models (Qwen, DeepSeek, Gemma, Llama, GLM…), no account |
| Google Gemini | Free API tier, Google AI Studio key |
| OpenRouter | Free models, API key or "Sign in with OpenRouter" |
| Groq | Free tier, API key |
| Any OpenAI-compatible endpoint | e.g. LM Studio, llama.cpp |

Paid: Anthropic (Claude), API key.

Setup, free-tier notes and key storage: [docs/providers.md](docs/providers.md). Planned later: OpenAI, DeepSeek, Qwen.

## Build from source

Rust 1.100 is pinned in `rust-toolchain.toml`. Install it with [rustup](https://rustup.rs); the pinned toolchain then installs automatically on the first `cargo` command in the repository:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

If another Rust is installed too (Homebrew, MacPorts, a distribution package), `~/.cargo/bin` must come first in `PATH`, e.g. as the last line of `~/.zprofile` or `~/.bashrc`:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
```

Tools used by the checks and CI (see [docs/ci.md](docs/ci.md)):

```bash
cargo install --locked cargo-nextest cargo-deny
```

Optional: [actionlint](https://github.com/rhysd/actionlint) to lint the GitHub workflows, and the other platforms' targets to run clippy for them from any OS (check only; building and testing needs that OS or CI). Run it in the repository so the targets go to the pinned toolchain:

```bash
rustup target add x86_64-pc-windows-msvc x86_64-unknown-linux-gnu aarch64-apple-darwin x86_64-apple-darwin
```

System packages per OS:

- **macOS**: Xcode Command Line Tools (`xcode-select --install`).
- **Windows**: Visual Studio Build Tools with the "Desktop development with C++" workload.
- **Linux**: `sudo apt install build-essential pkg-config libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-dev`; CI installs the full list in `.github/actions/linux-deps/action.yml`.

Build, run and test:

```bash
cargo run -p parley-app
```

```bash
cargo test --workspace
```

Measure memory and idle CPU of the release build against the [targets](footprint-targets.md) (see [docs/footprint.md](docs/footprint.md)):

```bash
cargo xtask footprint
```

## Contributing

Changes are planned as [OpenSpec](https://github.com/Fission-AI/OpenSpec) changes under [`openspec/changes/`](openspec/changes/).

## License

[MIT](LICENSE)
