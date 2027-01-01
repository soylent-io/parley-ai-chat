# Spec Delta

## Purpose

Adds the paid OpenAI, DeepSeek and Qwen (Alibaba Model Studio) APIs as presets on top of the provider framework.

## ADDED Requirements

### Requirement: Paid presets
The user SHALL be able to add OpenAI, DeepSeek and Qwen endpoints from presets that fill in the base URL and a link to get a key, marked as paid APIs. The Qwen preset SHALL offer a region choice (International, China) that sets the base URL.

#### Scenario: Add DeepSeek
- **WHEN** the user picks the DeepSeek preset
- **THEN** the form shows base URL `https://api.deepseek.com`, a key field, a link to get a key and the note that it is a paid API

#### Scenario: Qwen region
- **WHEN** the user switches the Qwen region to China
- **THEN** the base URL becomes `https://dashscope.aliyuncs.com/compatible-mode/v1` and the endpoint must be verified again

### Requirement: Request mapping for paid presets
Requests SHALL use each preset's token-limit and reasoning parameters, send temperature only to models that accept it, and send the model id exactly as configured.

#### Scenario: OpenAI reasoning model
- **WHEN** a request to an OpenAI reasoning model sets max tokens 4000, reasoning high and a temperature
- **THEN** the body has `max_completion_tokens: 4000` and `reasoning_effort: "high"` and no `temperature`

#### Scenario: DeepSeek thinking off
- **WHEN** a request to DeepSeek sets reasoning off
- **THEN** the body has `thinking: {"type": "disabled"}` and no `reasoning_effort`

#### Scenario: Qwen thinking off
- **WHEN** a request to a Qwen endpoint sets reasoning off
- **THEN** the body has `enable_thinking: false`

#### Scenario: Model id ending in an effort word
- **WHEN** a request to Qwen model `qwen3-max` sets no reasoning
- **THEN** the body has `model: "qwen3-max"` and no effective `reasoning_effort`

#### Scenario: DeepSeek reasoning
- **WHEN** DeepSeek streams `reasoning_content` deltas followed by `content` deltas
- **THEN** the stream yields thinking deltas first and then text deltas

### Requirement: Balance errors
Exhausted credit SHALL be reported as a quota error that is not retried: DeepSeek 402 and OpenAI 429 with code `insufficient_quota`.

#### Scenario: Out of balance
- **WHEN** DeepSeek returns 402
- **THEN** the error is a quota error, is not retried, and the text says the DeepSeek balance is used up

#### Scenario: OpenAI without credit
- **WHEN** OpenAI returns 429 with code `insufficient_quota`
- **THEN** the error is a quota error and is not retried

### Requirement: Paid preset models
After verification, each paid endpoint SHALL list its chat models; OpenAI lists MUST NOT contain embedding, audio, image or moderation models.

#### Scenario: OpenAI list
- **WHEN** verification succeeds for an OpenAI endpoint
- **THEN** a searchable list of its chat models is shown without embedding or audio models

### Requirement: Reasoning sent back with tools
When tools are sent, DeepSeek SHALL receive earlier reasoning as `reasoning_content`, and Qwen SHALL receive the current turn's reasoning.

#### Scenario: DeepSeek reasoning echo
- **WHEN** a DeepSeek request with tools contains an earlier assistant reply that had reasoning
- **THEN** that assistant message carries its `reasoning_content`
