# Spec Delta

## MODIFIED Requirements

### Requirement: Tool messages in the history
Tool results SHALL be stored as one tool message per assistant step, holding one result per call with content and an error flag, and SHALL be sent back in the protocol's native form: Gemini `functionResponse` parts in one user turn, OpenAI-compatible `role: tool` messages with `tool_call_id`. Every tool call in a request's history MUST have a result; calls without one SHALL be sent with an error result saying that the outcome is unknown and the tool may have run.

#### Scenario: Results sent back to Gemini
- **WHEN** an assistant step called two tools and both results are stored
- **THEN** the next request has one user turn with two `functionResponse` parts in call order

#### Scenario: Results sent back to OpenAI-compatible
- **WHEN** an assistant step called two tools and both results are stored
- **THEN** the next request has the assistant message with `tool_calls` followed by two `role: tool` messages with matching `tool_call_id`

#### Scenario: Crash before results
- **WHEN** the app was killed after a tool call was received, or its result could not be saved, and the user sends a new message
- **THEN** the request contains an error result for that call saying that its outcome is unknown and it may have run, and the provider accepts it

#### Scenario: History with tools sent to a model without tools
- **WHEN** a session with earlier tool calls switches to a model without tool support
- **THEN** earlier tool calls and results are sent as plain text and the request has no tool blocks

### Requirement: Approval before running
A tool whose policy is Ask SHALL NOT run until the user chooses Allow once or Always allow for this tool; Deny SHALL send an error result saying the user denied the call and continue the turn. Always allow SHALL run the call and make the tool's policy Always allow. Tools with policy Always allow SHALL run without a prompt. An answer SHALL apply only to the tool it was asked for: if another server or command is behind the name by then, the call SHALL NOT run.

#### Scenario: Allow once
- **WHEN** the model calls a tool with policy Ask and the user presses Allow once
- **THEN** the tool runs, its result is sent, and the next call of that tool asks again

#### Scenario: Always allow
- **WHEN** the user presses Always allow for this tool
- **THEN** the tool runs and later calls of it run without asking

#### Scenario: Deny
- **WHEN** the user presses Deny
- **THEN** the tool does not run, an error result "The user denied this tool call." is sent and the reply continues

#### Scenario: Tool replaced while asking
- **WHEN** the server behind a waiting call is replaced by another one with the same tool name and the user presses Allow once or Always allow for this tool
- **THEN** the call does not run, gets an error result and the new tool's policy stays Ask

### Requirement: Tool loop
After a step that ends with tool calls, the app SHALL run the calls in order, store their results and request the next step, until a step ends without tool calls. Tool failures SHALL be sent as error results with the error text, and the loop SHALL continue, also when running the tool fails internally. Calls with invalid arguments or unknown tool names SHALL NOT run and SHALL get error results.

#### Scenario: Two-step answer
- **WHEN** the model calls a tool, gets its result and then answers in text
- **THEN** the session shows the tool call card and the answer, and the turn ends

#### Scenario: Tool fails
- **WHEN** a tool returns an error "file not found"
- **THEN** an error result with "file not found" is sent and the model's next step streams

#### Scenario: Invalid arguments
- **WHEN** a tool call's arguments are not valid JSON
- **THEN** the tool is not run and an error result naming the parse error is sent

#### Scenario: Internal failure
- **WHEN** the code that runs a tool panics
- **THEN** the call ends with an error result saying that the tool may have run, and the turn continues

### Requirement: Stop during a tool turn
Stop SHALL end the whole turn: it cancels a streaming step, a pending approval or a running tool. Every complete call of the step without a result SHALL get an error result "Stopped by the user"; that of a running call SHALL also say that it may have taken effect. Send SHALL be replaced by Stop for the whole turn.

#### Scenario: Stop a running tool
- **WHEN** the user presses Stop while a tool runs
- **THEN** the tool call is cancelled, the card shows Stopped and no further step is requested

#### Scenario: Stop at approval
- **WHEN** the user presses Stop while an approval prompt is shown
- **THEN** the tool does not run and the card shows Stopped

### Requirement: Tool call display
Each tool call SHALL be shown as a card in its assistant message with the tool name and status (waiting for approval, running, done, error, denied, stopped, not run, outcome unknown). The card SHALL be collapsed by default, expanded while waiting for approval, and when expanded SHALL show the arguments, the result and Copy buttons for both. Tool messages SHALL NOT be shown as separate rows.

#### Scenario: Completed call
- **WHEN** a tool call finished successfully
- **THEN** a collapsed card shows the tool name and Done, and expanding it shows the pretty-printed arguments and the result

#### Scenario: Waiting for approval
- **WHEN** a call waits for approval
- **THEN** its card is expanded with the arguments and Allow once, Always allow for this tool and Deny

#### Scenario: Result lost
- **WHEN** a chat has a tool call without a stored result
- **THEN** its card shows Outcome unknown
