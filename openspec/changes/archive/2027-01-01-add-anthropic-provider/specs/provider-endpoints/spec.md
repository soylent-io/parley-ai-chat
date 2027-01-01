## MODIFIED Requirements

### Requirement: Endpoints from presets
The user SHALL add an endpoint by choosing a preset (Ollama, Gemini, OpenRouter, Groq, Anthropic, Custom) from a drop-down list, which fills in its protocol and default base URL. The name and base URL SHALL stay editable. Several endpoints of the same preset MAY exist.

#### Scenario: Add Gemini
- **WHEN** the user picks the Gemini preset
- **THEN** the form shows base URL `https://generativelanguage.googleapis.com/v1beta/`, a key field and a link to get a Google AI Studio key

#### Scenario: Ollama needs no key
- **WHEN** the user picks the Ollama preset
- **THEN** no key field is shown and the base URL is `http://localhost:11434`

#### Scenario: Custom server without key
- **WHEN** the user adds a Custom endpoint at `http://localhost:1234/v1` without a key
- **THEN** it is saved and requests to it carry no `Authorization` header

#### Scenario: Add Anthropic
- **WHEN** the user picks the Anthropic preset
- **THEN** the form shows base URL `https://api.anthropic.com`, a key field and a link to get a key, and no model is preselected

### Requirement: Free options hint
The form for a new endpoint SHALL show what using its preset costs and how it can be used at no cost, if possible, with links to the provider's website and its limits and terms pages, and SHALL say for Gemini and OpenRouter that their free tiers may use prompts. It MUST NOT show limit numbers.

#### Scenario: Hint shown
- **WHEN** the user chooses Gemini from the list of providers to add
- **THEN** the form shows its free-use line with the data-use note, and the Website, Limits and Terms links open the provider's pages

#### Scenario: Paid provider
- **WHEN** the user chooses Anthropic
- **THEN** the form says that there is no free tier, with links to the prices, limits and terms
