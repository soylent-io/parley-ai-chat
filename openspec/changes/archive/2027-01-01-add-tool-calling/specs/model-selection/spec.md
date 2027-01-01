# Spec Delta

## Purpose

Extends per-session model selection (change 11) with tool support: tool-capable models are marked, and a tool turn keeps its model.

## ADDED Requirements

### Requirement: Tool support marks
Models that support tools SHALL be marked in the list; picking a model without tool support while the session has tools available SHALL be allowed and marked "No tools".

#### Scenario: Model without tools
- **WHEN** the session has tools available and the user picks a model without tool support
- **THEN** the picker marks the model "No tools" and the switch is allowed

## MODIFIED Requirements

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
