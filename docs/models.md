# Models and parameters

Each chat shows its provider and model in the message bar. Changes are saved with the chat and apply from the next message; a reply in progress finishes with the model it started with. The line below a reply names the model that wrote it.

- **Provider:** choosing another one selects its default model.
- **Model:** type to filter the list, Enter or a click chooses. For a model that is not in the list, type its id and choose **Use “id”**. "Not listed by …" marks such a model; it is used all the same.
- **Tools** marks models that can call tools, see [tools.md](tools.md).
- **Free models only** hides models that cost money. It appears if the provider lists free ones.

## Parameters

**⋮** at the top right → Parameters opens the settings for the chat's replies. "Default" leaves the choice to the provider. Parley still asks Gemini models that think, and Claude 5 and later, to show their thinking, and always sends Anthropic a token limit (the model's highest), as its API requires one. Only what the model supports is shown and sent. Other values stay with the chat and are used again when you switch back; until then "Not supported by …" lists them. A reasoning effort the model does not have becomes the nearest one it has.

| Provider | Temperature | Max tokens | Reasoning |
|---|---|---|---|
| Ollama | 0–2 | Yes | Thinking models, with the levels Ollama reports |
| Gemini | 0 to the model's maximum | Up to the model's limit | Gemini 3 and Gemma 4: Low, Medium, High. Gemini 2.5 Flash also Off. Not for other models and ids without a version (`gemini-flash-latest`) |
| OpenRouter | 0–2, if the model supports it | Up to the model's limit | The levels OpenRouter lists for the model |
| Groq | 0–2 | Up to the model's limit | GPT-OSS: Low, Medium, High. Qwen 3.8 also Off. Qwen 3: Off. Muse Spark: Low to Extra high |
| Anthropic | 0–1, only Claude 4.6 and older, without thinking | Up to the model's limit | The levels Anthropic lists for the model; Off if it can be turned off. Low, Medium, High are token budgets for Claude 4.5 and older |
| Custom | 0–2 | Yes | No |

Gemini 3 works best at its default temperature; Parley says so if you set another one.

## New chats

Settings → New chats sets the provider, model and parameters that new chats start with. Existing chats keep theirs.

## Model lists

Parley keeps each provider's model list and what the models support, so both are known without a connection. A list is fetched again

- when you open the model field or send a message, and there is no list or it is older than 24 hours,
- with **⋮** → Refresh models, or **Refresh** in Settings,
- after the provider's URL or key changed.

The line below the message bar shows when the list was updated. If fetching fails, the old list stays and the line says why.
