# Spec Delta

## Purpose

Lets the user connect Parley to model providers: endpoints created from presets, keys kept in the OS keychain, verified before use, with a default endpoint and model for new chats.

## ADDED Requirements

### Requirement: Endpoints from presets
The user SHALL add an endpoint by choosing a preset (OpenAI, DeepSeek, Qwen, Ollama, Custom; Anthropic is added by `add-anthropic-provider`), which fills in its protocol and default base URL. The name and base URL SHALL stay editable. The Qwen preset SHALL offer a region choice (International, China) that sets the base URL. Several endpoints of the same preset MAY exist.

#### Scenario: Add DeepSeek
- **WHEN** the user picks the DeepSeek preset
- **THEN** the form shows base URL `https://api.deepseek.com`, a key field and a link to get a key

#### Scenario: Qwen region
- **WHEN** the user switches the Qwen region to China
- **THEN** the base URL becomes `https://dashscope.aliyuncs.com/compatible-mode/v1` and the endpoint must be verified again

#### Scenario: Ollama needs no key
- **WHEN** the user picks the Ollama preset
- **THEN** no key field is shown and the base URL is `http://localhost:11434`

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

### Requirement: Verify before saving
Saving an endpoint SHALL verify it with the cheapest authenticated call. Rejected credentials, permission or quota errors MUST block saving with the provider's reason. A network failure SHALL offer "Save anyway".

#### Scenario: Wrong key
- **WHEN** the user saves an OpenAI endpoint with an invalid key
- **THEN** the endpoint is not saved and the form says the key was rejected

#### Scenario: Ollama not running
- **WHEN** the user saves an Ollama endpoint while Ollama is not running
- **THEN** the form says "Cannot reach Ollama at http://localhost:11434. Is Ollama running?" and offers "Save anyway"

### Requirement: Models and default model
After a successful verification the endpoint's models SHALL be listed for choosing its default model. When no list is available, the user SHALL be able to type a model id.

#### Scenario: Pick default model
- **WHEN** verification succeeds for an OpenAI endpoint
- **THEN** a searchable list of its chat models is shown and the chosen one is saved as the endpoint's default model

#### Scenario: No models endpoint
- **WHEN** a custom endpoint has no models list
- **THEN** the user can type a model id and save it as the default model

### Requirement: Default endpoint
Exactly one endpoint SHALL be the default whenever at least one exists; the first saved endpoint becomes the default. The user SHALL be able to make any endpoint the default. Removing the default endpoint SHALL make another remaining endpoint the default.

#### Scenario: First endpoint
- **WHEN** the user saves the first endpoint
- **THEN** it is marked as the default

#### Scenario: Remove default
- **WHEN** the user removes the default endpoint and another endpoint exists
- **THEN** after confirmation the other endpoint becomes the default
