# Providers

Settings → Providers adds, verifies, edits and removes connections to model providers ("endpoints"). Pick one from **Add a provider…**, enter what its form asks for, and Save: Parley checks the connection first and then lists the models to choose a default from. If the check fails for a reason other than the key, permission or quota, "Save anyway" keeps the endpoint (e.g. Ollama is not started yet).

The first endpoint becomes the default for new chats; "Make default" changes that, as does Settings → New chats (see [models.md](models.md)). Several endpoints of the same provider may exist.

## Ollama

Local models, no key, no account. Install it from [ollama.com](https://ollama.com), download a model (`ollama pull qwen3:8b`) and add the provider. The base URL is `http://localhost:11434`; change it for Ollama on another computer.

## Gemini

- Key: [Google AI Studio](https://aistudio.google.com/apikey).
- Free tier with limits per model and day ([limits](https://aistudio.google.com/docs/rate-limits)); Flash-Lite has the highest ones and is preselected. Daily limits reset at midnight Pacific time. It is not available in every region.
- Data use: on the free tier Google may use prompts and replies to improve its products ([terms](https://aistudio.google.com/docs/terms)).

## OpenRouter

- "Sign in with OpenRouter" opens the browser and creates a key named "Parley", or paste a key from [openrouter.ai/settings/keys](https://openrouter.ai/settings/keys). "Remove key" signs out in Parley; delete the key itself on that page.
- Models ending in `:free` cost nothing, with limits per minute and day ([limits](https://openrouter.ai/docs/api/reference/limits)). The model list shows only free models until you turn off "Free models only". A negative balance blocks free models too.
- Data use: providers of free models may log or use prompts ([privacy](https://openrouter.ai/privacy)).

The sign-in listens on a random port of the loopback interface for at most 5 minutes. If the browser does not open, the form shows the address to copy.

## Groq

- Key: [console.groq.com/keys](https://console.groq.com/keys).
- Free tier with limits per minute and day ([limits](https://console.groq.com/docs/rate-limits), [terms](https://groq.com/terms-of-use)). The per-minute token limit also caps the size of a single conversation.

## Anthropic

- Key: [platform.claude.com/settings/keys](https://platform.claude.com/settings/keys).
- No free tier: each reply is paid from the credit of your Anthropic account ([prices](https://platform.claude.com/docs/en/about-claude/pricing), [limits](https://platform.claude.com/docs/en/api/rate-limits), [terms](https://www.anthropic.com/legal/commercial-terms)). No model is preselected, as the choice decides about the cost.
- Thinking: Claude 5 and later think by default, older models only if you choose a reasoning effort. Parley shows the summary that Anthropic sends; for some models it arrives only when the thinking is over.
- Reasoning effort: the levels Anthropic lists for the model. Claude 4.5 and older get a token budget instead: Low 1,024, Medium 8,000, High 24,000; Parley raises a smaller "Max tokens" so that room for the answer remains. "Off" is offered only for models that can turn thinking off; Opus 5.5, Opus 5.6, Sonnet 5.6 and Fable cannot.
- Temperature: only Claude 4.6 and older accept one (0–1), and only without thinking; with thinking Parley does not send it.
- Earlier thinking goes back to the model that wrote it, which counts as input. Anthropic rejects it if something before it changed, e.g. the system prompt; Parley then sends the request again without it.
- When Anthropic is overloaded, Parley tries again up to two times before the reply starts. If it happens during a reply, the text so far stays and you can retry.

## Custom

Any server with an OpenAI-compatible Chat Completions API. The base URL is the part before `/chat/completions`; a key is optional.

| Server | Base URL |
|---|---|
| LM Studio (Developer → Start server) | `http://localhost:1234/v1` |
| llama.cpp (`llama-server -m model.gguf`) | `http://localhost:8080/v1` |

Without a models list, type the model id.

## Where keys are stored

Only in the OS keychain, as service `io.soylent.parley` with the endpoint's `id` from `settings.toml` as account. Parley reads a key once per run. Removing an endpoint deletes its key.

| OS | Keychain | Notes |
|---|---|---|
| macOS | Keychain Access → login | Unsigned builds may ask for access again after a rebuild |
| Windows | Credential Manager → Windows Credentials | |
| Linux | Secret Service | Needs a running, unlocked keyring such as GNOME Keyring or KWallet; without one keys cannot be saved |

"Key missing" means that the keychain item is gone: edit the endpoint and enter the key again.

## Development

`parley-providers` implements `parley_core::llm::ChatProtocol` with [genai](https://crates.io/crates/genai), which is pinned to an exact version: its patch releases add variants and change behaviour. Upgrade it in a separate change and read the diff of its adapters; the tests in `src/wire_tests.rs` cover what Parley relies on. Workarounds to recheck then:

- effort words at the end of a model id and `x::` prefixes are cut off (`options::keep_model_id`),
- blocked Gemini prompts and errors within Ollama replies are lost (`events::NoteFrame`),
- thinking and effort of Claude models follow from tables of model names, so Parley sends them as extra body fields (`anthropic::options`); the temperature still passes such a table,
- a reply cut off early looks complete for Gemini and Ollama (`events::EventMapper`),
- its log output contains response bodies and stays off, whatever `RUST_LOG` says.

Fixtures are in `crates/parley-providers/tests/fixtures/<preset>/`; remove keys and ids from recorded ones. Those of Anthropic are written from its API docs. Contract tests against the real providers need keys in `.env` (template: `dot.env`):

```bash
cargo test -p parley-providers --test live -- --ignored --nocapture
```

The keychain test uses the real keychain of the computer:

```bash
cargo test -p parley-platform keychain -- --ignored
```
