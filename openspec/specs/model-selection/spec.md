# model-selection Specification

## Purpose

Lets the user choose, per chat session, which endpoint and model answer and with which parameters, and set the defaults that new sessions start with.

## Requirements

### Requirement: Per-session endpoint and model
The message bar SHALL show the open session's endpoint and model and let the user change both. The model field SHALL filter the endpoint's models as the user types and SHALL accept a model id that is not listed. A change SHALL be saved to the session and apply from the next message; a reply in progress, including all its tool steps, MUST finish with the model it started with.

#### Scenario: Switch model mid-session
- **WHEN** the user switches a session from one model to another and sends a message
- **THEN** the new reply comes from the new model, earlier replies keep showing the model that produced them

#### Scenario: Switch endpoint
- **WHEN** the user picks another endpoint in the message bar
- **THEN** that endpoint's default model is selected

#### Scenario: Typed model id
- **WHEN** the user types a model id the endpoint did not list and confirms
- **THEN** the session uses that id and the picker marks it as not listed

#### Scenario: Switch during a tool turn
- **WHEN** the user switches the model while a tool turn waits for approval
- **THEN** the remaining steps of that turn use the old model and the next user message uses the new one

### Requirement: Model list cache
Each endpoint's model list and model capabilities SHALL be cached locally and refreshed when older than 24 hours, when the user presses refresh, and after the endpoint's URL, key or region changes. A failed refresh MUST keep the previous list and show when it was last updated.

#### Scenario: Offline
- **WHEN** the user opens the picker while offline
- **THEN** the cached models are shown with the time they were last updated and a note that the refresh failed

#### Scenario: Manual refresh
- **WHEN** the user presses refresh
- **THEN** the list is fetched again and the cache updated

### Requirement: Per-session parameters
Each session SHALL have optional temperature, max tokens and reasoning effort. A control SHALL be shown only when the current model supports it, and only supported values SHALL be sent. Unset values SHALL use the provider's default. Stored values MUST be kept when the model changes.

#### Scenario: Reasoning model hides temperature
- **WHEN** the session uses a model whose capabilities do not allow temperature
- **THEN** the temperature control is hidden and no temperature is sent

#### Scenario: Effort levels from capabilities
- **WHEN** the model supports reasoning levels low, medium and high
- **THEN** the reasoning control offers Default, Low, Medium and High

#### Scenario: Value kept across a switch
- **WHEN** a session with temperature 0.3 switches to a model without temperature and back
- **THEN** temperature 0.3 is used again

### Requirement: Defaults for new sessions
Settings SHALL hold a default endpoint, model and parameters for new sessions. A new session SHALL copy them when it is created, and later changes to the defaults MUST NOT change existing sessions.

#### Scenario: Defaults changed
- **WHEN** the user changes the default model after creating a session
- **THEN** that session keeps its model and the next new session uses the new default

#### Scenario: Default parameters
- **WHEN** the default reasoning effort is High and the user creates a session
- **THEN** the new session's reasoning effort is High

### Requirement: Tool support marks
Models that support tools SHALL be marked in the list; picking a model without tool support while the session has tools available SHALL be allowed and marked "No tools".

#### Scenario: Model without tools
- **WHEN** the session has tools available and the user picks a model without tool support
- **THEN** the picker marks the model "No tools" and the switch is allowed
