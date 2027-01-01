# Tasks

## 1. Request routing

- [ ] 1.1 Add `InputBroker` and the MRTR driver (`*_once`, input requests to the broker, retry with `inputResponses` and `requestState`, 10-round cap) for tool calls and change 20's reads and prompt runs, or adopt `rmcp`'s driver if it routes to `ClientHandler`; verify integration tests against change 18's test server in 2026-07-28 mode for elicitation and sampling, and the round cap
  - Done for tool calls. Open: reads and prompt runs of change 20, which was not merged yet; they have to use `Broker::ask`.
- [x] 1.2 Implement `ClientHandler::create_message` / `create_elicitation` forwarding to the broker with `ct` cancellation; verify integration tests against the test server in 2025-11-25 mode, incl. a server-side cancel
- [x] 1.3 Declare capabilities per server from settings (sampling unless Off, elicitation form + URL when on; reconnect older servers on change); pause change 18's call timeout while waiting for the user; verify unit tests for the capability builder and a paused-time test of the timeout
- [ ] 1.4 Resolve the request origin (MRTR call, single running call of the server, change 20 sheets, none); verify unit tests for each case
  - Done for calls. Open: the sheets of change 20 as origin.

## 2. Sampling

- [x] 2.1 Add settings fields (`sampling`, `sampling_model`, `sampling_max_tokens`, `elicitation`) and their Settings → MCP Servers controls; verify serde round-trip and `update()` tests
- [x] 2.2 Implement pure `select_model` (fixed, hints in order, origin session, default); verify table-driven tests
- [x] 2.3 Implement request mapping (system, messages with text and images, max tokens clamp, temperature gating, unsupported content errors) and result mapping (text, model id, stop reason); verify table-driven tests
- [x] 2.4 Implement rate limits (10/min/server, 5/call) and run through `ChatProtocol` without tools, cancellable; verify paused-time tests and an `update()` test with a fake protocol
- [x] 2.5 Build the sampling card (request editing, model picker, Approve once / Always allow / Deny, result review with Send / Discard, usage line) and store `ToolResult.inputs`; verify `update()` tests per scenario in `specs/mcp-sampling-elicitation/spec.md` and `iced_test` views

## 3. Elicitation

- [x] 3.1 Implement pure `form_spec` and `validate` for the schema subset; verify table-driven tests for each type, format, bound, titled and multi-select enums, defaults, and unsupported schemas
- [x] 3.2 Build the form card (widgets, errors, secrets note and sensitive-field warning, Accept / Decline / Cancel, Esc and Stop as cancel); verify `update()` tests and `iced_test` views
- [x] 3.3 Build the URL card (full URL, emphasized host, non-HTTPS and Punycode warnings via `idna`, Open in browser via `Opener`, Continue / Cancel after opening, no request before consent); verify `update()` tests with a fake `Opener` and a test that no HTTP request is made before consent

## 4. Placement and docs

- [ ] 4.1 Show requests on their origin, else in the "Server requests" sheet; Dock attention when the window is closed (`requestUserAttention` in `parley-platform`) and `window::request_user_attention` when unfocused; verify `update()` tests with a fake platform hook; manually verify the Dock bounce on macOS and the taskbar flash on Windows (PR checklist)
  - Done and tested with a fake. Open: the manual checks of the Dock bounce (macOS) and the taskbar flash (Windows).
- [x] 4.2 Assert no form content, sampling prompt or reply text in logs; verify a test capturing `tracing` output across both request kinds
- [ ] 4.3 Document sampling, model choice, limits, forms, URL requests and the security notes in `docs/mcp.md`; verify against the running app with the test server
  - Written. The app was run against a fake server of 2025-11-25: it gets the requests and logs no content. Open: a walk-through of "Requests of servers" in the window.
