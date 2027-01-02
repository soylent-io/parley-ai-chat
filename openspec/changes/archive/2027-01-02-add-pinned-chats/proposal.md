# Proposal

## Why

Chats the user keeps coming back to sink in the list as others become active. Pinning keeps them at hand.

## What Changes

- Pin and Unpin in the menu of an active chat in the sidebar.
- Pinned chats are at the top of the list, above the date groups, each marked with a pin icon, the most recently active first. Modelled on the Gemini app (see `design.md`).
- The pin is stored with the chat. Existing databases are migrated; nothing is pinned afterwards.
- At startup the most recently active chat still opens, pinned or not.
- Builds on the store and sidebar of changes 4 and 7; see `openspec/references/architecture.md`.

## Capabilities

### New Capabilities
<!-- none -->

### Modified Capabilities
- `session-store`: stores the pin and lists pinned sessions first.
- `session-sidebar`: pinned chats at the top, Pin and Unpin.

## Impact

- `parley-core`: migration `0006_pinned.sql`, `Store::set_pinned`, `SessionSummary::pinned`.
- `parley-app`: `sidebar.rs`, `ui/sidebar.rs`; the icon font gets Lucide's `pin`.
- `docs/sessions.md`. No new dependencies.
