# Design

## Context

Server lifecycle, settings, the registry and tool calls come from change 18; the tool loop, approvals, cards and Stop from change 17; endpoints, `ChatProtocol` (genai-based) and capabilities from changes 5 and 6; the `Opener` from change 8; Dock mode from change 3. Change 20's resource reads and prompt runs use the same request path. Architecture in `openspec/references/architecture.md`. Requirements are in `specs/mcp-sampling-elicitation/spec.md`.

Facts relied on (MCP 2026-07-28 / 2025-11-25, `rmcp` 3.17.1, checked 2027-01):
- 2026-07-28 removes server-initiated requests: servers return `{resultType: "input_required", inputRequests: {key: {method, params}}, requestState?}` on `tools/call`, `prompts/get` or `resources/read`; the client retries the original request with `inputResponses` (same keys) and the unchanged `requestState`. Servers must not ask for undeclared capabilities. Earlier revisions send `sampling/createMessage` and `elicitation/create` as server requests.
- Sampling is deprecated in 2026-07-28 (still supported for at least 12 months; servers of 2025-11-25 use it). `maxTokens` is required and must be respected; `systemPrompt`, `temperature`, `stopSequences` may be modified or ignored; `includeContext` other than `none` needs `sampling.context`; tool use in sampling needs `sampling.tools`. Human in the loop: users should be able to review and edit the request and review the response.
- Elicitation is core. Form mode: flat object schema of string (`minLength`, `maxLength`, `format` email/uri/date/date-time), number/integer (`minimum`, `maximum`), boolean, single enum (`enum` or titled `oneOf`), multi-select (array with `items.enum`/`items.anyOf`, `minItems`, `maxItems`), each with `title`, `description`, `default`. Response `accept` (with `content`) / `decline` / `cancel`. Servers must not ask for passwords, keys, tokens or payment data in form mode. URL mode (`mode: "url"`, `url`, `message`): clients must show the full URL, must not prefetch it, must not open it without explicit consent, should highlight the domain and warn on Punycode; `accept` means consent, the outcome is learned by retrying.
- Roots are deprecated in 2026-07-28 (`roots/list_changed` removed).
- `rmcp`: `ClientHandler::create_message(CreateMessageRequestParams, RequestContext)`, `create_elicitation(ElicitRequestParams::{Form, Url}, ..)` → `ElicitResult { action, content }`; `RequestContext.ct` is cancelled on `notifications/cancelled`; `ClientCapabilities::builder().enable_sampling().enable_elicitation_with(ElicitationCapability::new().with_form(..).with_url(..))`; `call_tool_once` / `get_prompt_once` / `read_resource_once` return a final result or `InputRequiredResult`; `CallToolRequestParams::with_input_responses` / `with_request_state`.

## Goals / Non-Goals

**Goals:**
- A server never gets a model completion or user data without the user seeing it, unless the user chose "Always allow" for sampling on that server.
- One UI and one code path for both protocol generations.

**Non-Goals:**
- Roots (deprecated; servers take folders as arguments or config).
- Sampling with tools (`sampling.tools`) or context inclusion (`sampling.context`): not declared, so servers do not send them. A nested tool loop inside a tool call would need its own approvals and limits; revisit if servers need it.
- Audio in sampling; OS notifications (no notification dependency; Dock attention instead).

## Decisions

### Request routing (`parley-mcp::input`)
- **One path:** both generations give raw `{method, params}` JSON to the `Broker`, so a form `rmcp` cannot parse is declined with a notice instead of failing the connection.
- **MRTR driver:** ours, not that of `rmcp` (3.17: no time limits, no cancellation, no origin). `tools/call`, `resources/read` and `prompts/get` share it; the answers to `inputRequests` go back with `inputResponses` and the unchanged `requestState`, at most 10 rounds (then the call fails with "Server asked for input too many times").
- **Errors under MRTR:** an `inputResponses` entry cannot be an error. A refused or failed sampling request, and anything undeclared (roots), therefore ends the tool call with that error.
- **Legacy requests:** `ClientHandler` forwards to the broker. `notifications/cancelled` closes the card with "The server cancelled the request"; the end of the call closes its requests, too.
- **Broker:** sends `Event::Input(InputRequest { id, server, session, kind })`; the app answers with `Mcp::answer_input(id, answer)`. `session` is that of the tool call (MRTR: the call that returned it; legacy: the only running call of the connection), else none. At most 10 open requests per server, texts of 20 KB and URLs of 8 KB. A form has at most 50 fields, 1000 options and 100 KB of text in all; a larger one is declined as unsupported. A sampling request has at most 100 parts. A server gets at most 30 requests of any kind per minute, so that it cannot keep the window covered. The app, not the broker, declines unsupported forms, so that the card tells it before the call ends.
- **Change 20:** its reads and prompt runs use the same rounds (`Caller::rounds`) with an origin without a chat, so their requests are in the "Server requests" sheet, over the picker or prompt sheet; that keeps what the user entered there. Their time limit, and that of lists and suggestions, stands still while a server waits for the user. If the user gives one up (closes the sheet or preview, removes the chip, leaves the chat), it is cancelled, and with it what its server asks for.
- **Accepted:** files that a cancelled read or prompt run had stored already stay until the sweep of unlinked attachments at a later start. Lists of resources and prompts are not cancelled when the user closes them: only older servers could ask meanwhile, and that is unusual.
- **Several calls at once of an older server:** which one made it ask is unknown, so the request is in the sheet, without the limit per call, and ends when all of them have ended.
- **Capabilities per server:** sampling is declared unless `sampling` is `Off`, elicitation (form and URL) if `elicitation` is on. Changing what is offered reconnects the server. The broker also refuses what is off.
- **Timeouts:** the limit of a call counts server time only. It stands still while a request waits (legacy: for all running calls of that server); each MRTR round has its own limit, and the 30 minutes cover all rounds. A request that waits for the user has no limit of its own.

### Where requests appear
- On the running tool card of their chat, whether it is folded or not. If another chat is open they wait there, like approvals.
- Without a chat: the "Server requests" sheet over the main window, below the confirm dialog and the question whether to run a command.
- Buttons ignore presses for 500 ms after they appear or move, as on the approval card.
- No window: the request waits for the next one. macOS: `requestUserAttention` (Dock bounce). Windows and Linux with a tray (change 24): nothing to flash, so nothing is shown until the window is opened.
- Window open: `iced::window::request_user_attention` (taskbar flash on Windows, urgency hint on X11; Wayland may ignore it). Without effect if the app is active.
- An update does not restart the app while a request is open or a reply runs (`App::restart_hold`).

### Sampling
1. **Policy:** per server `sampling: Off | Ask | AlwaysAllow` (default `Ask`). `Off` → not declared. Rate limit: 10 requests per minute per server; max 5 sampling requests per tool call; exceeding → error to the server ("Rate limit exceeded").
2. **Model selection** (pure `select_model`): `Fixed` setting wins, and if its endpoint is gone no model is proposed (another one could cost more); else each `hints[].name` in order is matched as a substring against cached model ids (change 11's cache when present, else each endpoint's default model), preferring the origin session's endpoint; no match → the origin session's model, else the default endpoint and model. Priorities (`cost`, `speed`, `intelligence`) are shown on the card but not used (no reliable model metadata). The user can change endpoint and model on the card.
3. **Request card** (Ask): server name, "wants to use <endpoint · model>", system prompt (editable), messages (role and text editable; images as thumbnails), max tokens (editable, ≤ requested and ≤ `sampling_max_tokens`, default 4096), temperature if given. Hidden characters in the texts are pointed out. **Approve once / Always allow for this server / Deny**. Deny → JSON-RPC error "User rejected sampling request".
4. **Run:** `ChatRequest { model, system, messages, tools: [] , params { max_tokens, temperature if the model supports it } }` through `ChatProtocol::stream`, collected; thinking is not returned; `stopSequences` are dropped (not supported by our request type). Content mapping: text and images map to parts; audio or tool content → error "Unsupported content". A failed request shows `ProviderError::user_message` on the card, where the user can try again, choose another model or deny, also with `AlwaysAllow`; the server never gets the provider's words.
5. **Result review** (Ask): the reply text (editable) with **Send** / **Discard** (Discard → error "User rejected sampling result"). `AlwaysAllow` skips both reviews; limits still apply.
6. **Result:** `CreateMessageResult { role: assistant, content: text, model: <model id>, stop_reason }` (`EndTurn` → `endTurn`, `MaxTokens` → `maxTokens`, other → raw).
7. **Usage:** shown on the origin tool card ("Sampling · model · 1.2k in · 300 out") and stored in `ToolResult.inputs`; without an origin only logged (counts, never content). Also if the reply is discarded: it was paid for.
8. Stop on the turn or Cancel on the card drops the stream and answers with an error ("Cancelled").

### Elicitation form mode
- Pure `form_spec(schema) -> Result<FormSpec, Unsupported>` and `validate(&FormSpec, &Values) -> Result<Value, FieldErrors>`. Widgets: string → `text_input` (format email/uri/date/date-time validated; date as `YYYY-MM-DD`), number/integer → `text_input` with numeric parse and bounds, boolean → `checkbox`, single enum → `pick_list` (titles from `oneOf`), multi-select → checkbox list with item bounds. Defaults prefilled, required marked, errors under fields.
- A schema outside the subset (nested objects, other arrays) → the card says "This server asked for a form Parley cannot show" and answers `decline`.
- Card: server name, message, form, a fixed note "Never enter passwords, API keys or payment details here." and an extra warning on fields whose name or title looks sensitive (`password|token|secret|api key|card`). **Accept** (enabled when valid) / **Decline** / **Cancel** (also Esc and Stop; in the message field Esc is Stop).
- Content is sent only on Accept and never logged. `rmcp` logs whole messages at DEBUG and TRACE, so the log filter drops its lines of these levels whatever `RUST_LOG` says. Its lines with an `error` field are dropped, too: they can quote the answer of an HTTP server, which may repeat what it was sent.

### Elicitation URL mode
- Card: server name, message, the full URL, the host emphasized; non-`https` → warning; IDN hosts shown as both Unicode and Punycode (`idna`) with a warning; the URL text is not a link. Only `http` and `https`; the URL is shown as it is opened (normalized). No request is made to the URL before consent.
- **Open in browser** (explicit consent) → `Opener::open_url`, answer `accept`; then (MRTR) the card shows "Finished in the browser?" with **Continue** (retries the original request) and **Cancel**; legacy servers continue on their own. **Decline** / **Cancel** answer accordingly.

### Security
- **Prompt injection via sampling:** the server controls the prompt; the default `Ask` shows the full request and lets the user edit or deny it; no tools and no chat context are available to the request; replies are reviewed before return; rate and token limits bound cost. "Always allow" is per server and visible in settings.
- **Data exfiltration via elicitation:** forms show which server asks; content leaves only on Accept; secrets warning; servers that ask for secrets in forms violate the spec and the warning says so.
- **Phishing via URL elicitation:** full URL and highlighted host, Punycode warning, no auto-open, no prefetch, no clickable rendering.
- Requests are tied to the server that sent them; a request cannot appear on another server's card.

### Settings
Settings → MCP Servers (change 18) per server: Sampling (Off / Ask / Always allow), sampling model (Auto / endpoint + model), max tokens per sampling request, "Allow input requests" (elicitation).

## Risks / Trade-offs

- [Two protocol generations] → one broker; integration tests run the test server in both protocol generations.
- [Sampling deprecated in the spec] → implemented for existing servers; isolated in `parley-mcp::sampling` for later removal.
- [Users approve without reading] → defaults to Ask, edits visible, limits enforced even with Always allow.
- [Waiting requests block a turn] → Stop always works; the requests sheet lists everything pending.

## Resolved questions

- "Always allow" for sampling also skips the result review.
- Roots stay a non-goal.

## Later

- 2025-11-25's `URLElicitationRequiredError` (-32042) and `notifications/elicitation/complete`: the call fails with the server's message.
