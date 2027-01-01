# Architecture

Shared decisions every change builds on. Changes reference this file instead of restating it.

The foundation (workspace, app lifecycle, settings, logging, single instance, footprint tool) was imported from the "Lurky - Sample App" template; see `openspec/changes/archive/2026-12-01-add-lurky-foundation/` and the `app-shell`/`app-settings` specs.

## Stack

| Concern | Choice | Why |
|---|---|---|
| Language | Rust stable (pinned in `rust-toolchain.toml`) | Small native binary, no runtime |
| UI | iced 0.15-dev from the soylent-io fork, pinned by revision (`iced::daemon`; features `advanced`, `tokio`, `vello-cpu`, `crisp`, `x11`, `wayland`, `markdown`, `image-without-codecs` (`parley-core` decodes with the `image` crate); `svg` added by the change that needs it; code colours with `iced_highlighter` directly, not iced's `highlighter` feature), `vello-cpu` software renderer only (`wgpu` behind a dev feature for measurements) | MIT, Elm architecture (testable `update`), redraws only on change, app keeps running with zero windows; built-in markdown widget with code highlighting |
| Async / HTTP | `tokio` via iced's executor + `reqwest` 0.13 (`rustls`), one shared client injected into genai (`ClientBuilder::with_reqwest`) and rmcp | One runtime; no OpenSSL; one major version in the tree |
| LLM clients | `genai` `=0.7.6` (exact pin; patch releases add enum variants) behind our `ChatProtocol` trait: its Gemini, OpenRouter, Groq and Ollama adapters for those presets; its OpenAI adapter with per-endpoint base URL for Custom (and, after the first release, OpenAI, DeepSeek, Qwen); its Anthropic adapter for Anthropic (after the first release) | Native protocol per provider without hand-written HTTP/SSE clients; streaming, images/PDF, reasoning, signed thinking and tool calls already covered. Our trait keeps genai types out of core and UI, so it can be replaced or bypassed per provider |
| Local storage | SQLite via `rusqlite` (`bundled`), FTS5 available | Sessions, messages, attachment metadata; single file |
| Attachment files | Content-addressed files (`<sha256>`) in `<data dir>/attachments/` | Deduplicated, DB stays small, GC by reference count |
| Secrets | `keyring` crate (Keychain, Credential Manager, Secret Service) | API keys never in plain files |
| Dates | `jiff` (system time zone; bundled zone data on Windows) | Local days across DST for the chat list; std has no time zones |
| Config | TOML in the platform config dir (`directories` crate), written atomically by the core worker | Human-readable, non-secret settings |
| Theme | iced `Light`/`Dark`; OS mode via `dark-light`, re-read when a window opens or gains focus | No polling while no window is open |
| Single instance | `interprocess` local socket (Unix socket / named pipe) | Forwards `activate` to the running instance |
| File dialogs | `rfd` (async; `xdg-portal` backend on Linux) | Native open/save panels on all three platforms |
| Tray icon | `tray-icon` (macOS, Windows), `ksni` (Linux, D-Bus) behind the `Tray` trait | Native icon and menu on each platform without GTK; no timers |
| App updates | `latest.json` on GitHub Releases, signed with minisign (`minisign-verify`); own installer steps (see `docs/updates.md`). A restart waits for everything in `App::restart_hold` | Trust in a key built into the app, no helper program |
| macOS integration | `objc2` + `objc2-app-kit` (versions shared with winit) | Dock reopen and `applicationShouldTerminate:` added to winit's app delegate at runtime; focus hand-back for background launches |
| Clipboard | iced clipboard for text; `arboard` for pasted images and files | iced's clipboard is text-only |
| MCP | `rmcp` 3.x (official Rust MCP SDK; `default-features = false`): `client`, `transport-async-rw` (stdio, over our own child process), `transport-streamable-http-client-reqwest` + `reqwest` (HTTP), `auth` (OAuth) | Planned after the first release (M4): tools from local and remote MCP servers usable with every provider |
| PDF export, math on screen | `typst`, `typst-pdf`, `typst-svg`, `typst-kit` (`embedded-fonts`, `scan-fonts`) `=0.15.1`; `mitex` `=0.2.4` (`mitex-spec-gen` `prebuilt`); `sys-locale` for A4/Letter | Native typesetting without a webview: tables, highlighted code, LaTeX math via mitex, CJK/emoji fallback to system fonts; content passed as JSON data, never as Typst source; binary size accepted |
| Logging | `tracing` + rolling file appender in the platform data dir | Diagnostics without a console; never logs message content or keys |

Rejected: Tauri/Electron (webview memory), egui (non-native look, per-frame redraw), Slint (license). Accepted iced trade-offs: iced's Markdown parser has no math support, so math is split out first and display formulas go through the image hook; pre-1.0 API churn (versions pinned, upgrades are dedicated changes); iced's text widgets are not selectable, so message content uses the app's own (`parley-app/src/ui/selectable.rs`); new kinds of content must use it too, to take part in selecting and copying.

## Workspace layout

```
parley/
├── Cargo.toml                   # workspace
├── crates/
│   ├── parley-core/             # settings, dirs, launch options (env), core worker, domain model, store (SQLite, attachment files, search), export
│   ├── parley-providers/        # ChatProtocol implementation on genai, presets, error mapping
│   ├── parley-mcp/              # MCP client: server config, lifecycle, tools, resources, prompts, OAuth (rmcp)
│   ├── parley-typst/            # Typst without UI: closed World, fonts, mitex conversion and checks of formulas and their pictures for the chat view
│   ├── parley-pdf/              # PDF export: bundled template, compile to PDF; the document model is parley-core::export
│   ├── parley-platform/         # single instance (per-user pipe on Windows), tray icon, macOS app hooks, focus hand-back, keychain, URL opener, OAuth loopback listener, file dialogs, clipboard files and images
│   ├── parley-update/           # app updates: manifest, minisign signatures, download, install steps per OS (behind a `Host` trait)
│   └── parley-app/              # binary `parley`: iced UI (src/ui/*.rs), app lifecycle
├── xtask/                       # `cargo xtask footprint` (targets in `footprint-targets.md`, results in `docs/footprint.md`), `update-manifest` (signs releases)
├── docs/                        # chat, footprint, providers, troubleshooting, tray
├── packaging/                   # icons, Info.plist, installers
├── scripts/                     # packaging, icon rendering, signing settings
└── .github/workflows/
```

Dependency direction: `parley-app` → everything; `parley-providers` → `parley-core` and `parley-platform` (loopback listener) (the `ChatProtocol` trait and its request/event/capability types live in `parley-core::llm`, so core builds requests without depending on providers); only `parley-providers` depends on `genai`; `parley-mcp` → `parley-core` and `parley-platform` (loopback listener); `parley-pdf` → `parley-typst` and `parley-core`; `parley-app` → `parley-typst` (math on screen); `parley-update` → `parley-core`; `parley-typst` depends on no UI, HTTP or platform crate; `parley-core` depends on no UI, HTTP or platform crate.

## Threads and data flow

- **Main thread**: iced/winit event loop; `update` and `view` run here (required on macOS). `update` returns `Effect`s that `App::perform` turns into tasks, so lifecycle logic is unit-tested without a window.
- **Core worker**: a `Subscription::run` stream on iced's executor (`parley-core::worker`), commands in, events out, handled in order; the only settings writer; Quit waits for it and for the shutdown hooks (5 s timeout).
- **Async work**: provider requests run as `Task::run` streams on iced's tokio executor; each in-flight reply has an abort handle so Stop cancels the HTTP request.
- **Store access**: `rusqlite` is blocking; the store lives on its own thread behind a `Store` handle. Calls run in the order the methods are called, also if the returned future is dropped; Quit waits for them through a shutdown hook. The UI keeps an in-memory view model (session list, open session's messages) and updates it from store results.
- **Search**: triggers keep an FTS5 trigram index of the message text. It only tells which messages may match; `parley-core::search` checks, ranks and highlights them. A change that writes messages needs nothing extra.
- **Streaming**: a reply is a stream of `ChatEvent`s (`TextDelta`, `ThinkingDelta`, `ThinkingSignature`, `ToolCallStart`, `ToolCall`, `Blocks` (Anthropic: the order of it all), `Usage`, `Done{stop_reason}`); errors arrive as the stream's `Err` arm (`ProviderError`, with `user_message()` for the UI). The UI appends deltas to the in-memory message and re-parses its markdown incrementally; the store persists the message when the stream ends (and every few seconds while streaming, so a crash loses little).
- **Math worker**: a thread started on the first display formula renders SVGs via `parley-typst`, the newest request first, and answers through the `Task` that asked.
- **Tool loop**: when a reply ends with tool calls, the app (not the protocol) runs them through the tool registry — after approval where policy requires — appends the results, and sends the next request; the loop stops on a final answer, Stop, or a per-turn tool-call limit. MCP stdio servers are child processes owned by `parley-mcp`; they start on first use and stop on quit (they keep running while the window is closed).
- **Tray**: the icon is created on the main thread after boot; clicks and menu picks arrive through a channel as `Message::Tray`. On Linux `ksni` runs on its own D-Bus thread.
- Windows are opened/closed with `window::open`/`window::close`; closing destroys the window and its renderer surface.

## Domain model (parley-core)

- `Session` — id (UUID), title, `created_at`, `updated_at`, `archived_at` (`None` = active), `endpoint_id`, `model`, `params` (`llm::Params`; unset = the provider's default), optional system prompt.
- `Message` — id, `session_id`, `role` (`User`, `Assistant`, `Tool`), `parts` (text; thinking with signature, or redacted; `ToolUse{id, name, input}` on assistant messages; `ToolResult{tool_use_id, content, is_error}` on tool messages), `attachments` (ids), `created_at`, `status` (`Complete`, `Streaming`, `Stopped`, `Failed{error}`), token usage (optional), model that produced it.
- `Attachment` — id, `sha256`, file name, media type, byte size, `kind` (`Image`, `Text`, `Pdf`, `Other`).
- `ModelList` — an endpoint's models with their capabilities and when they were fetched; cached in the store, refreshed after 24 hours.
- `Endpoint` — one configured provider connection: id, display name, `protocol` (`Ollama` | `Gemini` | `Anthropic` | `OpenAiCompatible`), base URL, preset id, default model, `needs_key`; the key is in the keychain under the endpoint id.
- `McpServer` — id, name, transport (`Stdio{command, args, env, cwd}` | `Http{url, headers, client: {id, has_secret, scopes}}`, the last for an OAuth sign-in), start policy (on first use | on app start), enabled, per-tool settings (enabled, approval: `Ask` | `Always allow`, tied to the command or URL it was given for); secret env values, headers and the client secret are in the keychain item `mcp:<id>`, OAuth tokens in `mcp-oauth:<id>`.
- `Session` additionally holds the set of enabled MCP servers/tools for that chat (defaults from settings).
- Deleting a session deletes its messages and drops attachment references; files with no references are removed.

## Provider protocol (sketch, in `parley-core::llm`; implemented in `parley-providers` with genai)

```rust
#[async_trait]                                                    // dyn-compatible: Arc<dyn ChatProtocol>
trait ChatProtocol: Send + Sync {
    fn capabilities(&self, model: &str) -> Capabilities;          // images, pdf, thinking/reasoning levels, temperature, max output tokens (from cached model list)
    async fn verify(&self) -> Result<(), ProviderError>;          // cheapest authenticated call
    async fn models(&self) -> Result<Vec<ModelInfo>, ProviderError>;
    fn stream(&self, req: ChatRequest) -> BoxStream<'static, Result<ChatEvent, ProviderError>>;
}
```

`ChatRequest` carries the model, optional system prompt, the full message history with resolved attachment contents, tool definitions (name, description, JSON Schema), and parameters. `ChatEvent` additionally has `ToolCall{id, name, input}` (assembled from streamed argument deltas by the protocol). genai maps each provider's native format (Anthropic `tools`/`tool_use`/`tool_result` blocks; OpenAI `tools`/`tool_calls`/`role: tool` messages); `Capabilities` reports tool support per model. genai maps attachments to each provider's format (e.g. Anthropic `image`/`document` blocks, OpenAI `image_url` data URLs; text files become text parts). Unsupported attachment kinds are rejected before sending with a clear message.

First release: Gemini, OpenRouter, Groq, Ollama, Custom (free tiers). After the first release: Anthropic (change 6), OpenAI, DeepSeek, Qwen (change 23).

| Preset | Wire protocol (genai adapter) | Default base URL | Key |
|---|---|---|---|
| Anthropic | Anthropic Messages (genai Anthropic adapter; `anthropic-version: 2023-06-01`, sent by Parley via extra headers) | `https://api.anthropic.com` | required |
| Gemini | Gemini API (genai Gemini adapter) | `https://generativelanguage.googleapis.com/v1beta/` | required (Google AI Studio key) |
| OpenRouter | OpenAI-compatible (genai OpenRouter adapter) | `https://openrouter.ai/api/v1/` | required, or "Sign in with OpenRouter" (OAuth PKCE, `parley-providers::openrouter_auth`) |
| Groq | OpenAI-compatible (genai Groq adapter) | `https://api.groq.com/openai/v1/` | required |
| OpenAI | OpenAI Chat Completions | `https://api.openai.com/v1` | required |
| DeepSeek | OpenAI Chat Completions | `https://api.deepseek.com` | required |
| Qwen (Model Studio) | OpenAI Chat Completions | `https://dashscope-intl.aliyuncs.com/compatible-mode/v1` (region selectable) | required |
| Ollama | Ollama native (genai Ollama adapter) | `http://localhost:11434` | none |
| Custom | OpenAI Chat Completions | user-entered | optional |

## Platform matrix

| Feature | macOS | Windows | Linux |
|---|---|---|---|
| Close main window ("Keep running" on) | App stays running in the Dock and menu bar; Dock icon or tray menu reopens | App stays running in the tray; without a tray icon it quits | Same as Windows |
| Tray icon | `tray-icon`; any click opens the menu | `tray-icon`; primary click opens the window, secondary the menu | `ksni` (StatusNotifierItem); as Windows; GNOME needs the AppIndicator extension |
| Quit | Cmd-Q, app menu, Dock menu, tray menu, logout | Tray menu, Ctrl-Q | Tray menu, Ctrl-Q |
| Second launch | Focuses/reopens the running instance | Same | Same |
| File drop onto window | Yes | Yes | X11 and XWayland only (winit 0.30 has no native Wayland drop); picker and paste elsewhere |
| Keychain | Keychain | Credential Manager | Secret Service (fallback: error shown, no plain-text storage) |

## Testing strategy

Unit tests wherever possible; everything below runs in `cargo test` on all three CI runners without a display.

| Layer | How it is tested |
|---|---|
| Domain logic (title derivation, attachment classification, request building, export formatting) | Pure functions with table-driven unit tests |
| Providers | `wiremock` with recorded JSON and SSE fixtures per protocol and preset; live contract tests only as `#[ignore]` tests in `tests/live.rs` with keys from `.env` |
| Store | In-memory SQLite; migrations tested from every earlier version |
| Math | Table-driven detection (currency, code spans) and Unicode-approximation tests; property test that any chunk split of a streamed reply gives the same result |
| PDF export | Golden tests with bundled fonts only (system scan off): page count, extracted text, links and images via `lopdf` (dev-only); injection tests (Typst syntax in messages renders literally, no file access outside the allowed set); math conversion and fallback tests |
| UI | `update()` unit tests (Elm architecture) and `iced_test` headless view tests |
| Platform adapters (keychain, dialogs, Dock hooks, single instance) | Thin adapters behind traits; fakes record calls; pure decision functions unit-tested |
| OS-only behavior (Dock reopen, native dialogs, drag-and-drop) | Manual checklist in the PR, always in addition to unit tests |
