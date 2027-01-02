# Execution Plan

Ordered list of OpenSpec changes. Implement in table order (numbers are stable IDs, not the order); a change starts only when everything in its **Depends on** column is done.

Status legend: ⬜ not started · ⏳ in progress · ✅ done

**Current target: M4** (changes 17–21) and 22, moved by the maintainer on 2027-01-01; M3 is done. Also 6, approved by the maintainer on 2027-01-01 without live tests for now, and 16, added by the maintainer on 2027-01-01: taken from Lurky (`a8e21e1`, with the macOS signing checks of `e4659e1`), starts when 18 is merged. Also 25, added by the maintainer on 2027-01-02. Stop when they are merged; 12 and 23 wait until the maintainer moves the target.

| # | Status | Change | Covers | Depends on |
|---|---|---|---|---|
| 1 | ✅ | [add-app-foundation](../changes/archive/2026-12-25-add-app-foundation/proposal.md) | On the imported Lurky foundation: sidebar + chat pane layout, Settings view, window geometry, Windows background launch, Parley footprint targets and log rule; removes Start at login | — |
| 2 | ✅ | [add-ci-pipeline](../changes/archive/2026-12-25-add-ci-pipeline/proposal.md) | GitHub Actions: fmt, clippy, tests, audit on macOS/Windows/Linux; manual contract tests. Open: cache check on a second run, a PR with a formatting error, manual contract run (after 5) | 1 |
| 3 | ✅ | [add-dock-mode](../changes/archive/2026-12-25-add-dock-mode/proposal.md) | Close quits on Windows/Linux; macOS "Keep running in the Dock" setting and Cmd-W; in-flight work survives close; quit stops it via shutdown hooks | 1 |
| 4 | ✅ | [add-session-store](../changes/archive/2026-12-25-add-session-store/proposal.md) | SQLite store for sessions, messages, attachments; migrations; archive, delete, attachment GC | 1 |
| 5 | ✅ | [add-provider-framework](../changes/archive/2026-12-25-add-provider-framework/proposal.md) | `ChatProtocol` on `genai`, keychain, free-tier presets (Ollama, Gemini, OpenRouter with sign-in, Groq, custom), error mapping, endpoint settings UI. Open: live provider tests (need keys), keychain and OpenRouter sign-in on macOS, Windows and Linux | 1 |
| 7 | ✅ | [add-session-sidebar](../changes/archive/2026-12-25-add-session-sidebar/proposal.md) | Session history on the left: new, select, rename, archive/unarchive, archived view, delete. Open: manual check of the sidebar on macOS, Windows and Linux | 4 |
| 8 | ✅ | [add-chat-view](../changes/archive/2026-12-25-add-chat-view/proposal.md) | Text chat per session: markdown rendering, composer, streaming replies, stop, retry, copy, auto title, code colours that follow light/dark theme. Open: a link click on macOS, Windows and Linux, auto-scroll by hand on one of them, a walk-through of `docs/chat.md` | 3, 5, 7 |
| 9 | ✅ | [add-attachments](../changes/archive/2026-12-25-add-attachments/proposal.md) | Attach files (picker, drag-and-drop, paste), mapping via genai, capability checks, display in history. Open: manual checks of picker, drop and paste on macOS, Windows and Linux (X11 and Wayland); an image and a PDF sent to real models; a walk-through of `docs/attachments.md` | 5, 8 |
| 10 | ✅ | [add-downloads](../changes/archive/2026-12-26-add-downloads/proposal.md) | Save attachments and code blocks; export a whole chat or a single reply as Markdown, JSON or PDF. Open: save dialogs and reveal, a Markdown export in a viewer and a PDF with CJK, emoji, images and math on macOS (PDF: done), Windows and Linux | 9 |
| 11 | ✅ | [add-model-switching](../changes/archive/2026-12-25-add-model-switching/proposal.md) | Per-session endpoint/model picker, model list cache, temperature/max tokens/reasoning effort. Open: a walk-through of `docs/models.md`; parameters with a live provider | 8 |
| 13 | ✅ | [add-message-editing](../changes/archive/2026-12-25-add-message-editing/proposal.md) | Edit and resend a user message, regenerate a reply. Open: a walk-through of "Edit and regenerate" in `docs/chat.md` | 8 |
| 14 | ✅ | [add-session-search](../changes/archive/2026-12-25-add-session-search/proposal.md) | Full-text search over sessions (FTS5) in the sidebar. Open: a walk-through of "Search" in `docs/sessions.md` | 7, 8 |
| 15 | ✅ | [add-installers](../changes/archive/2026-12-25-add-installers/proposal.md) | `.dmg` (signed, notarized), `.msi`, `.deb`, `.rpm`; tag-driven release workflow; adapts Lurky's packaging and release scripts. Open: launch on Apple Silicon, `.msi` build and install on Windows, signing and notarization, release dry run on a tag, clean macOS account check | 2, 3 |
| 24 | ✅ | [add-tray](../changes/archive/2026-12-25-add-tray/proposal.md) | Tray icon on macOS, Windows and Linux with Open Parley, Settings…, About Parley, Quit; closing the window keeps the app running in the tray; from Lurky. Open: icon, menu and clicks on macOS (light and dark menu bar), Windows 11 (also no dead icon after quit), KDE, GNOME with and without the AppIndicator extension | 3 |
| 16 | ✅ | [add-auto-update](../changes/archive/2027-01-01-add-auto-update/proposal.md) | Signed update manifest, periodic check, install per platform; signature checks of macOS releases; from Lurky. Open: the real update key and its secrets (without it builds offer no updates), a release candidate with a signed manifest, updates between two releases on macOS, Windows (also a failed one), Ubuntu and Fedora | 15 |
| 12 | ⬜ | [add-system-prompts](../changes/add-system-prompts/proposal.md) | Prompt library, default prompt, per-session system prompt | 8 |
| 22 | ✅ | [add-math-rendering](../changes/archive/2027-01-01-add-math-rendering/proposal.md) | LaTeX math in replies on screen: display math as typeset images, inline math as Unicode approximation; light/dark aware; shared `parley-typst` with PDF export. Open: a look at formulas in both themes on macOS (Retina) and on Windows or Linux at 150 % scaling | 8, 10 |
| 6 | ✅ | [add-anthropic-provider](../changes/archive/2027-01-01-add-anthropic-provider/proposal.md) | Anthropic preset via genai: API version, thinking/effort, signed thinking, errors, tool calls. Open: live contract tests, also of tool calls (need `ANTHROPIC_API_KEY`) | 5; 17 for group 4 only |
| 23 | ⬜ | [add-paid-presets](../changes/add-paid-presets/proposal.md) | OpenAI, DeepSeek and Qwen presets (paid APIs), with tool calls | 5, 17 |
| 17 | ✅ | [add-tool-calling](../changes/archive/2027-01-01-add-tool-calling/proposal.md) | Tool definitions and tool calls via genai for Gemini, OpenRouter, Groq, Ollama and Custom, tool messages in the store, tool loop with approval and limits, tool call display in the chat. Open: live tests with OpenRouter and Ollama (Gemini, Groq: done); a walk-through of `docs/tools.md` in the running app | 8, 11, 13 |
| 18 | ✅ | [add-mcp-servers](../changes/archive/2027-01-01-add-mcp-servers/proposal.md) | MCP client (`rmcp`): stdio and streamable HTTP servers, settings UI, lifecycle, tool registry, per-session and per-tool enablement and approval. Open: run the tests on Windows; manually: Cmd-Q on macOS and Alt-F4 on Windows leave no server, a walk-through of `docs/mcp.md` with the filesystem server on macOS | 17 |
| 19 | ✅ | [add-mcp-oauth](../changes/archive/2027-01-02-add-mcp-oauth/proposal.md) | OAuth for remote MCP servers: browser sign-in, loopback redirect, token refresh, tokens in the keychain. Open: by hand a sign-in to a real server on macOS, Windows and Linux (X11 and Wayland); the live tests (need `MCP_OAUTH_*`); a hosted client metadata document for `CLIENT_METADATA_URL` | 18 |
| 20 | ✅ | [add-mcp-resources-prompts](../changes/archive/2027-01-01-add-mcp-resources-prompts/proposal.md) | MCP resources (browse, templates, attach as context) and prompts (slash menu, argument form, insert messages). Open: a walk-through of resources and prompts in `docs/mcp.md` in the running app with the test server | 9, 18 |
| 21 | ✅ | [add-mcp-sampling-elicitation](../changes/archive/2027-01-01-add-mcp-sampling-elicitation/proposal.md) | MCP sampling (server asks the model, with user approval and model choice) and elicitation (server asks the user: form and URL modes). Open: by hand the Dock bounce (macOS) and the taskbar flash (Windows) for a request while the window is closed or behind, and a walk-through of "Requests of servers" in `docs/mcp.md` | 18 |
| 25 | ✅ | [add-pinned-chats](../changes/archive/2027-01-02-add-pinned-chats/proposal.md) | Pin chats to the top of the sidebar, as in the Gemini app. Asked for by the maintainer on 2027-01-02 | 4, 7 |

## Parallel lanes

After 1, three lanes can run independently:

- **Delivery lane:** 2 → 15 (15 also needs 3); 16 after the first release
- **Data lane:** 4 → 7 (14 follows once 8 is done)
- **Provider lane:** 5, plus 3 any time

Lanes join at 8 (needs 3, 5 and 7). After 8: **attachments lane** 9 → 10, and 11 and 13 any time. After the first release: 12 and 22 any time, **MCP lane** 17 → 18 → 19, 20 (also needs 9) and 21.

## Milestones

- **M1 — Basic chat (1, 3–5, 7–10):** session history on the left, archive/delete, markdown chat with free-tier providers only (Ollama, Gemini, OpenRouter, Groq, custom), photo and document attachments, downloads and PDF export, Dock mode.
- **M2 — Power user (11, 13, 14):** model switching, edit/regenerate, search.
- **M3 — Shippable (2, 15, 24):** CI, signed installers, tray. The first release has no MCP and no auto-update.
- **After the first release:** 16 auto-update; 12 system prompts; 22 math rendering on screen; 25 pinned chats; M4; paid providers 6 (Anthropic; its tool calls after 17) and 23 (OpenAI, DeepSeek, Qwen) after 17.
- **M4 — MCP (17–21), after the first release:** tool calling with every provider the app has, local (stdio) and remote (HTTP, OAuth) MCP servers, MCP resources, prompts, sampling and elicitation. Change 17 then also extends editing (13) to tool turns and the model picker (11) with a tools mark.

## Later ideas (not planned yet)

Image generation output, prompt caching controls, conversation branching, local model management through the native Ollama API.

## Workflow per change

Each change is implemented in its own session (see `CLAUDE.md`): apply → fmt, clippy and tests green → group commits by topic (squash fixups) → `/simplify` → `/code-review` and fix loop until no findings → archive → report to the coordinating session, which merges into local `main`.

Linux builds and tests run remotely: `acola acola-builder-linux -- cargo …` from the checkout.

Set a change to ⏳ when its session starts and to ✅ when it is archived (`/opsx:archive`).
