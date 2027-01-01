# provider-endpoints Specification

## Purpose

Lets the user connect Parley to model providers: endpoints created from presets, keys kept in the OS keychain, verified before use, with a default endpoint and model for new chats.

## Requirements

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

### Requirement: Keys only in the keychain
API keys SHALL be stored only in the OS keychain under the endpoint id. They MUST NOT appear in `settings.toml`, the database, logs or error messages, and the UI MUST NOT display a stored key. Removing an endpoint SHALL delete its key.

#### Scenario: Key saved
- **WHEN** the user saves an endpoint with a key
- **THEN** the key is in the keychain, `settings.toml` contains the endpoint without the key, and the form shows "Key stored"

#### Scenario: No keyring service on Linux
- **WHEN** no Secret Service is available on Linux and the user saves a key
- **THEN** saving fails with a message naming the missing keyring service and the key is not written anywhere else

#### Scenario: Key missing
- **WHEN** the keychain item of a key-requiring endpoint was deleted outside Parley
- **THEN** the endpoint shows "Key missing" and requests to it fail with an authentication error

### Requirement: Sign in with OpenRouter
The OpenRouter form SHALL offer "Sign in with OpenRouter", which opens the browser for OpenRouter's PKCE authorization with a loopback callback, exchanges the returned code for a key and stores that key like a pasted one. A callback with the wrong `state` MUST be ignored. The flow SHALL be cancellable and SHALL time out after 5 minutes.

#### Scenario: Successful sign-in
- **WHEN** the user signs in and approves in the browser
- **THEN** the key is stored in the keychain, the endpoint is verified and the form shows "Key stored"

#### Scenario: Wrong state
- **WHEN** a request reaches the callback with a `state` that does not match
- **THEN** no code is exchanged and the form keeps waiting

#### Scenario: Browser cannot be opened
- **WHEN** opening the browser fails
- **THEN** the form shows the authorization URL with a Copy button and keeps waiting

### Requirement: Verify before saving
Saving an endpoint SHALL verify it with the cheapest authenticated call of its preset. Rejected credentials, permission or quota errors MUST block saving with the provider's reason. A network failure SHALL offer "Save anyway".

#### Scenario: Wrong Gemini key
- **WHEN** the user saves a Gemini endpoint and Gemini answers 400 with reason `API_KEY_INVALID`
- **THEN** the endpoint is not saved and the form says the key was rejected

#### Scenario: OpenRouter key check
- **WHEN** the user saves an OpenRouter endpoint
- **THEN** the key is checked with `GET /key` and an invalid key blocks saving

#### Scenario: Ollama not running
- **WHEN** the user saves an Ollama endpoint while Ollama is not running
- **THEN** the form says "Cannot reach Ollama at http://localhost:11434. Is Ollama running?" and offers "Save anyway"

### Requirement: Models and default model
After a successful verification the endpoint's chat models SHALL be listed for choosing its default model. Gemini lists SHALL contain only models that support `generateContent`, and the Gemini default SHALL be the newest stable Flash-Lite model in the list. OpenRouter models without cost SHALL carry a "Free" badge, and a "Free models only" filter SHALL be on by default for OpenRouter. When no list is available, the user SHALL be able to type a model id.

#### Scenario: Gemini default model
- **WHEN** verification succeeds for a Gemini endpoint whose list has several pages and includes embedding models
- **THEN** all pages are read, embedding models are left out and the newest stable Flash-Lite model is preselected

#### Scenario: OpenRouter free filter
- **WHEN** the OpenRouter list has `meta-llama/llama-3.3-70b-instruct:free` and a paid model
- **THEN** only the free model is shown, with a "Free" badge, until the user turns the filter off

#### Scenario: No models endpoint
- **WHEN** a Custom endpoint has no models list
- **THEN** the user can type a model id and save it as the default model

### Requirement: Default endpoint
Exactly one endpoint SHALL be the default whenever at least one exists; the first saved endpoint becomes the default. The user SHALL be able to make any endpoint the default. Removing the default endpoint SHALL make another remaining endpoint the default.

#### Scenario: First endpoint
- **WHEN** the user saves the first endpoint
- **THEN** it is marked as the default

#### Scenario: Remove default
- **WHEN** the user removes the default endpoint and another endpoint exists
- **THEN** after confirmation the other endpoint becomes the default
