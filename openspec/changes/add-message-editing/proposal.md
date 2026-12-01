# Proposal

## Why

A typo or a vague question in an earlier message currently means starting a new session. Users also want another answer when a reply is weak, without retyping the question.

## What Changes

- Edit any user message and resend it; the messages after it are deleted, after a confirmation when there are any besides the old reply.
- Regenerate the last reply with the session's current endpoint and model; a reply with tool calls (change 17) is replaced as a whole turn and its tools run again under the normal approval rules.
- The conversation stays linear: an edit or regenerate replaces what follows, no branches or reply versions are kept.

## Capabilities

### New Capabilities
- `message-editing`: editing and resending user messages and regenerating the last reply.

### Modified Capabilities
<!-- none -->

## Impact

- `parley-core`: `chat::truncate_after` planning (which messages and attachment references go), store call deleting messages after a given one in one transaction (attachment GC from change 4).
- `parley-app`: inline editor on user messages, Regenerate button on the last assistant message, confirmation overlay.
- Reuses sending/streaming from change 8, the tool loop from change 17 and attachment checks from change 9. No new dependencies.
