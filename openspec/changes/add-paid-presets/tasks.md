# Tasks

## 1. Presets and request mapping

- [ ] 1.1 Add the OpenAI, DeepSeek and Qwen rows to the preset table (adapter kind incl. `from_model` routing for OpenAI and region → `QwenCloud`/`Aliyun`, base URLs, key URLs, "Paid API" hint) and `Endpoint.qwen_region`; verify table-driven tests per preset and serde round-trip of `qwen_region`
- [ ] 1.2 Add the quirks to `chat_options()` (DeepSeek level clamp, Qwen `enable_thinking`, effort-suffix hatch for `qwen3-max`); verify table-driven unit tests per row of the preset table in design.md
- [ ] 1.3 Assert the HTTP bodies genai sends with wiremock request tests (OpenAI `gpt-5*` with `max_completion_tokens` and no `temperature`, DeepSeek thinking enabled/disabled, Qwen `enable_thinking`, `qwen3-max` id kept with no effort); verify fixtures under `crates/parley-providers/tests/fixtures/{openai,deepseek,qwen}/`
- [ ] 1.4 Feed recorded SSE fixtures through genai (OpenAI text with usage, DeepSeek reasoning, Qwen reasoning); verify the resulting `ChatEvent` sequences

- [ ] 1.5 Add the tool rows and reasoning echo per preset (design.md, Tools); verify wiremock body tests for OpenAI, DeepSeek (`reasoning_content` incl. empty) and Qwen, and stream fixtures with parallel calls and with reasoning before a call

## 2. Errors, models and capabilities

- [ ] 2.1 Add OpenAI `insufficient_quota` and DeepSeek 402 to the classifier and their user texts; verify wiremock tests for both and that neither is retried
- [ ] 2.2 Implement `models()` per preset (OpenAI non-chat filter) and the capability rows in design.md, incl. the attachment flags used by change 9; verify wiremock list tests and table-driven capability tests incl. unknown models
- [ ] 2.3 Add `#[ignore]` live contract tests using `OPENAI_API_KEY`, `DEEPSEEK_API_KEY`, `DASHSCOPE_API_KEY` with the change 5 helper (stream a short reply, reasoning on/off, list models, `qwen3-max` id, one tool call, for DeepSeek over two steps with thinking on); verify they skip cleanly without keys and print no key values

## 3. Settings and docs

- [ ] 3.1 Show the three presets after the free ones with the "Paid API" line, and the Qwen region picker that sets the base URL and clears the verified state; verify `update()` tests for every scenario in `specs/paid-presets/spec.md` and an `iced_test` view test of the Qwen form
- [ ] 3.2 Add OpenAI, DeepSeek and Qwen sections (keys, regions, billing) to `docs/providers.md`; verify each link opens
