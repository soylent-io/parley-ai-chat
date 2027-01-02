# Design

## Context

The store lists active sessions by last activity in pages; the sidebar keeps the loaded rows in the store's order and derives the group headers from them. Selection, previous/next, scrolling and the choice after archive or delete all work on that one list.

The maintainer asked for it "the same way as Gemini does it". Checked on 2027-01-02:

| Gemini (web app) | Source |
|---|---|
| Pin and Unpin are in the ⋯ menu that appears when pointing at a chat | [Gemini help](https://support.google.com/gemini/answer/13666746?hl=en&co=GENIE.Platform%3DDesktop) |
| A pinned chat is at the top of the "Recent" section; no section of its own is mentioned | Gemini help |
| Pinned chats are ordered by last use and cannot be arranged by hand | [A user's post](https://discuss.ai.google.dev/t/feature-request-fixed-position-pinning-manual-reordering-for-gemini-conversations/113592), seen in search results only |
| Before pinning, the name can be edited, then Pin is pressed | Gemini help |

Not confirmed: that a pin icon marks the pinned chats and where it is (the help page does not say; from memory), whether the name is really asked for in the current app, and a limit (users contradict each other).

## Goals / Non-Goals

**Goals:**
- Pinned chats stay at the top, also across restarts and with thousands of chats.

**Non-Goals:**
- Ordering pinned chats by hand, a limit, a shortcut for pinning, pins in the Archived view or in search results.

## Decisions

### One list, pinned first
The order of active sessions becomes `(pinned, updated_at, id)`, descending, in the index, the query, the cursor and the sidebar. Every pinned session is then loaded before any other, no session is listed twice, and paging, keyboard navigation and the selection after a delete need no special case. Alternative: a second query for pinned sessions — rejected, it needs its own paging, loading and error states.

### As in Gemini
Pinned chats are the first rows of the list, without a header; the date headers follow. A pin icon at the right end of the row marks them, as nothing else tells them from the others; pointing at the row replaces it with ⋯. Pin acts at once. Alternatives: a header "Pinned" — rejected, Gemini's list has none; asking for the name when pinning — rejected, Rename is the next entry of the same menu.

### Storage
`0006_pinned.sql` adds `sessions.pinned INTEGER NOT NULL DEFAULT 0` and replaces the index `sessions_active`. A flag is enough: pinned chats are ordered by activity, not by when a chat was pinned. Pinning never changes `updated_at`, so an unpinned chat is back in its place.

### Archive
Archiving keeps the flag, so Unarchive undoes it completely: the chat is pinned again. The Archived view has its own order and shows no pins. Alternative: archiving unpins — rejected, as the pin would be lost by a mistaken Archive.

### Startup and new chats
The first row may be a pinned chat of last month, so the chat opened at startup is the most recently active of the loaded rows, and it is scrolled into view. It is known once the store's list is past its pinned part, or has ended; until then the sidebar loads on, which takes more than one page only with 50 or more pins. A new chat is the first one below the pinned ones and is scrolled into view. An empty chat that New chat uses again keeps its pin.

### Sidebar
Pin and Unpin send `Effect::SetPinned`; the answer changes only the flag of the row, which then moves. A selected chat that was in view is kept in view. The icon is Lucide's `pin`, added to the bundled font.

### Platforms and protocols
No differences.

## Risks / Trade-offs

- [An older version cannot open the migrated database] → as with every migration; it says so and changes nothing.
- [`empty_session` no longer reads in index order] → it looks at each active session once, as it already did when there was no empty one.
