# Architecture

Shared decisions every change builds on. Changes reference this file instead of restating it.

The foundation (workspace, app lifecycle, settings, logging, single instance, footprint tool) was imported from the "Lurky - Sample App" template; see `openspec/changes/archive/2026-12-01-add-lurky-foundation/` and the `app-shell`/`app-settings` specs.

## Stack

| Concern | Choice | Why |
|---|---|---|
| Language | Rust stable (pinned in `rust-toolchain.toml`) | Small native binary, no runtime |
| UI | iced 0.14 (`iced::daemon`; features `tokio`, `tiny-skia`, `crisp`, `x11`, `wayland`; `markdown`, `highlighter`, `image` added by the changes that need them), `tiny-skia` software renderer only (`wgpu` behind a dev feature for measurements) | MIT, Elm architecture (testable `update`), redraws only on change, app keeps running with zero windows (Dock mode); built-in markdown widget with code highlighting |
| Async / HTTP | `tokio` via iced's executor + `reqwest` 0.13 (`rustls`), one shared client injected into genai (`ClientBuilder::with_reqwest`) and rmcp | One runtime; no OpenSSL; one major version in the tree |
| LLM clients | `genai` `=0.7.6` (exact pin; patch releases add enum variants) behind our `ChatProtocol` trait: its Anthropic adapter for Anthropic, its OpenAI adapter with per-endpoint base URL for OpenAI, DeepSeek, Qwen and custom, its Ollama adapter for Ollama | Native protocol per provider without hand-written HTTP/SSE clients; streaming, images/PDF, reasoning, signed thinking and tool calls already covered. Our trait keeps genai types out of core and UI, so it can be replaced or bypassed per provider |
| Local storage | SQLite via `rusqlite` (`bundled`), FTS5 available | Sessions, messages, attachment metadata; single file |
| Attachment files | Content-addressed files (`<sha256>`) in `<data dir>/attachments/` | Deduplicated, DB stays small, GC by reference count |
| Secrets | `keyring` crate (Keychain, Credential Manager, Secret Service) | API keys never in plain files |
| Config | TOML in the platform config dir (`directories` crate), written atomically by the core worker | Human-readable, non-secret settings |
| Theme | iced `Light`/`Dark`; OS mode via `dark-light`, re-read when a window opens or gains focus | No polling while no window is open |
| Single instance | `interprocess` local socket (Unix socket / named pipe) | Forwards `activate` to the running instance |
| File dialogs | `rfd` (async; `xdg-portal` backend on Linux) | Native open/save panels on all three platforms |
| macOS integration | `objc2` + `objc2-app-kit` (versions shared with winit) | Dock reopen and `applicationShouldTerminate:` added to winit's app delegate at runtime; focus hand-back for background launches |
| Clipboard | iced clipboard for text; `arboard` for pasted images and files | iced's clipboard is text-only |
| MCP | `rmcp` 3.x (official Rust MCP SDK; `default-features = false`): `client`, `transport-child-process` (stdio), `transport-streamable-http-client-reqwest` + `reqwest` (HTTP), `auth` (OAuth) | Planned after the first release (M4): tools from local and remote MCP servers usable with every provider |
| PDF export | `krilla` (`raster-images`) for PDF writing; layout with `cosmic-text`, highlighting with `two-face`, Markdown with `pulldown-cmark` (all pinned to the versions iced uses); `sys-locale` for A4/Letter | Native PDF without a webview; ~+2–3 MB instead of ~+15–25 MB for an embedded Typst |
| Logging | `tracing` + rolling file appender in the platform data dir | Diagnostics without a console; never logs message content or keys |

Rejected: Tauri/Electron (webview memory), egui (non-native look, per-frame redraw), Slint (license). Accepted iced trade-offs: pre-1.0 API churn (versions pinned, upgrades are dedicated changes); text widgets are not selectable, so copy is offered through explicit buttons (whole message, code block).

## Workspace layout

```
parley/
├── Cargo.toml                   # workspace
├── crates/
│   ├── parley-core/             # settings, dirs, launch options (env), core worker; later domain model, store (SQLite), attachment store, export
│   ├── parley-providers/        # ChatProtocol implementation on genai, presets, error mapping
│   ├── parley-mcp/              # MCP client: server config, lifecycle, tools, resources, prompts, OAuth (rmcp)
│   ├── parley-pdf/              # PDF export: layout (cosmic-text) and writing (krilla)
│   ├── parley-platform/         # single instance, macOS app hooks, focus hand-back; later keychain, file dialogs
│   └── parley-app/              # binary `parley`: iced UI (src/ui/*.rs), app lifecycle
├── xtask/                       # `cargo xtask footprint` (targets in `footprint-targets.md`, results in `docs/footprint.md`)
├── docs/                        # footprint, troubleshooting
├── packaging/                   # icons, Info.plist, installers
└── .github/workflows/
```

Dependency direction: `parley-app` → everything; `parley-providers` → `parley-core` (the `ChatProtocol` trait and its request/event/capability types live in `parley-core::llm`, so core builds requests without depending on providers); only `parley-providers` depends on `genai`; `parley-mcp` → `parley-core`; `parley-pdf` → `parley-core`; `parley-core` depends on no UI, HTTP or platform crate.

## Threads and data flow

- **Main thread**: iced/winit event loop; `update` and `view` run here (required on macOS). `update` returns `Effect`s that `App::perform` turns into tasks, so lifecycle logic is unit-tested without a window.
- **Core worker**: a `Subscription::run` stream on iced's executor (`parley-core::worker`), commands in, events out, handled in order; the only settings writer; Quit waits for it (5 s timeout).
- **Async work**: provider requests run as `Task::run` streams on iced's tokio executor; each in-flight reply has an abort handle so Stop cancels the HTTP request.
- **Store access**: `rusqlite` is blocking; the store lives behind a `Store` handle whose calls run on `tokio::task::spawn_blocking`. The UI keeps an in-memory view model (session list, open session's messages) and updates it from store results.
- **Streaming**: a reply is a stream of `ChatEvent`s (`TextDelta`, `ThinkingDelta`, `ThinkingSignature`, `ToolCallStart`, `ToolCall`, `Usage`, `Done{stop_reason}`); errors arrive as the stream's `Err` arm (`ProviderError`, with `user_message()` for the UI). The UI appends deltas to the in-memory message and re-parses its markdown incrementally; the store persists the message when the stream ends (and every few seconds while streaming, so a crash loses little).
- **Tool loop**: when a reply ends with tool calls, the app (not the protocol) runs them through the tool registry — after approval where policy requires — appends the results, and sends the next request; the loop stops on a final answer, Stop, or a per-turn tool-call limit. MCP stdio servers are child processes owned by `parley-mcp`; they start on first use and stop on quit (they keep running while the window is closed in Dock mode).
- Windows are opened/closed with `window::open`/`window::close`; closing destroys the window and its renderer surface.

## Domain model (parley-core)

- `Session` — id (UUID), title, `created_at`, `updated_at`, `archived_at` (`None` = active), `endpoint_id`, `model`, optional system prompt.
- `Message` — id, `session_id`, `role` (`User`, `Assistant`, `Tool`), `parts` (text; thinking with signature; `ToolUse{id, name, input}` on assistant messages; `ToolResult{tool_use_id, content, is_error}` on tool messages), `attachments` (ids), `created_at`, `status` (`Complete`, `Streaming`, `Stopped`, `Failed{error}`), token usage (optional), model that produced it.
- `Attachment` — id, `sha256`, file name, media type, byte size, `kind` (`Image`, `Text`, `Pdf`, `Other`).
- `Endpoint` — one configured provider connection: id, display name, `protocol` (`Anthropic` | `OpenAiCompatible`), base URL, preset id, default model, `needs_key`; the key is in the keychain under the endpoint id.
- `McpServer` — id, name, transport (`Stdio{command, args, env, cwd}` | `Http{url, headers, auth: None | OAuth}`), start policy (on first use | on app start), enabled, per-tool settings (enabled, approval: `Ask` | `Always allow`); secret env values, headers and OAuth tokens are in the keychain.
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

| Preset | Wire protocol (genai adapter) | Default base URL | Key |
|---|---|---|---|
| Anthropic | Anthropic Messages (genai Anthropic adapter; `anthropic-version: 2023-06-01` as genai sends it, overridable via extra headers) | `https://api.anthropic.com` | required |
| OpenAI | OpenAI Chat Completions | `https://api.openai.com/v1` | required |
| DeepSeek | OpenAI Chat Completions | `https://api.deepseek.com` | required |
| Qwen (Model Studio) | OpenAI Chat Completions | `https://dashscope-intl.aliyuncs.com/compatible-mode/v1` (region selectable) | required |
| Ollama | Ollama native (genai Ollama adapter) | `http://localhost:11434` | none |
| Custom | OpenAI Chat Completions | user-entered | optional |

## Platform matrix

| Feature | macOS | Windows | Linux |
|---|---|---|---|
| Close last window | App stays running in the Dock (Dock mode); click on Dock icon reopens | App quits | App quits |
| Quit | Cmd-Q, app menu, Dock menu, logout | Window close, Alt-F4, Ctrl-Q | Window close, Ctrl-Q |
| Second launch | Focuses/reopens the running instance | Same | Same |
| File drop onto window | Yes | Yes | X11 and XWayland only (winit 0.30 has no native Wayland drop); picker and paste elsewhere |
| Keychain | Keychain | Credential Manager | Secret Service (fallback: error shown, no plain-text storage) |

## Testing strategy

Unit tests wherever possible; everything below runs in `cargo test` on all three CI runners without a display.

| Layer | How it is tested |
|---|---|
| Domain logic (title derivation, attachment classification, request building, export formatting) | Pure functions with table-driven unit tests |
| Providers | `wiremock` with recorded JSON and SSE fixtures per protocol and preset; live contract tests only as `#[ignore]` tests with keys from `.env` |
| Store | In-memory SQLite; migrations tested from every earlier version |
| PDF export | `lopdf` (dev-only) reads exported PDFs back: page count, extracted text, links, images; bundled OFL test fonts, system fonts off |
| UI | `update()` unit tests (Elm architecture) and `iced_test` headless view tests |
| Platform adapters (keychain, dialogs, Dock hooks, single instance) | Thin adapters behind traits; fakes record calls; pure decision functions unit-tested |
| OS-only behavior (Dock reopen, native dialogs, drag-and-drop) | Manual checklist in the PR, always in addition to unit tests |
