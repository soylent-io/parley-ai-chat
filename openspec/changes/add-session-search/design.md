# Design

## Context

Change 4 stores message parts as JSON and runs migrations; change 7 owns the sidebar and `SessionOpened(id)`. Scrolling to a matching message needs the chat view of change 8. The execution plan lists only 7 as a dependency; since 8 is in M1 and this change in M2, 8 will be done first in practice. **Recommendation for the maintainer: add 8 to this change's Depends on.** If it is not done when this change starts, task group 3 is skipped and opening a result only selects the session. Requirements are in `specs/session-search/spec.md`.

## Goals / Non-Goals

**Goals:**
- Results while typing, under 100 ms for 10,000 sessions / 200,000 messages on a typical laptop.
- Works for languages without spaces (Chinese users of Qwen/DeepSeek) and for partial words.

**Non-Goals:**
- Searching thinking text, attachment contents or file names.
- Search operators, filters (date, model), semantic search.
- Find-in-chat within the open session.

## Decisions

### Index
`search_index` is an FTS5 table with `tokenize='trigram'` and columns `text`, `session_id UNINDEXED`, `message_id UNINDEXED` (NULL for title rows). The trigram tokenizer matches substrings case-insensitively in any script, so CJK text and partial words are found without a word segmenter. Alternative: `unicode61` — rejected, it treats a run of CJK characters as one token and misses partial words. Cost: index about 3× the text size and queries need at least 3 characters (see Short queries).

### Text extraction and triggers
Message text = text parts of the `parts` JSON joined with newlines, extracted in SQL: `(SELECT group_concat(json_extract(value,'$.text'), char(10)) FROM json_each(parts) WHERE json_extract(value,'$.type')='text')`. Triggers: message `AFTER INSERT`, `AFTER UPDATE OF parts` (delete + insert of the row), `AFTER DELETE`; session `AFTER INSERT`, `AFTER UPDATE OF title`, `AFTER DELETE` (removes the title row and any message rows). Foreign-key cascades fire the message delete trigger. Streaming flushes (every few seconds) rewrite the message row; that cost is small and keeps partial replies searchable. Alternative: indexing from Rust after each write — rejected, triggers cannot be forgotten by later changes (e.g. 13 editing messages).

### Migration
`0002_search.sql` creates the table and triggers and backfills from existing sessions and messages in the same transaction. The change 4 harness tests the upgrade from version 1 with fixture data.

### Query
User input is split on whitespace; each term is quoted as an FTS5 string (`"` doubled) and the terms are AND-ed, so input is never interpreted as FTS syntax. Pure `fts_query(input) -> Option<String>`, unit-tested with quotes, `*`, `-`, `NEAR` and CJK. Ranking: `bm25` with title rows weighted higher (title rows score ×2 via a `CASE` on `message_id IS NULL`), ties broken by `updated_at` desc. Results are reduced to the best row per session, limit 50. Snippet: `snippet(search_index, 0, '\u{2}', '\u{3}', '…', 12)`; the UI splits on the markers into highlighted `rich_text` spans.

### Short queries
Queries with a term shorter than 3 characters cannot use the trigram index; for those, the store matches titles only with `instr(lower(title), lower(?))`. Message text is not scanned (too slow at scale). The results header says "Searching titles only — type 3 or more characters to search messages".

### Search UI
A `text_input` above the session list; Cmd-K (macOS) / Ctrl-K (Windows, Linux) focuses it. Typing debounces 200 ms, then runs the query on the store; each query carries a generation number and stale results are dropped. A non-empty query replaces the list (active and archived view alike) with results: title, snippet, date of last activity, Archived badge. Up/Down move the highlighted result while the field is focused, Enter opens it, Esc clears the field and restores the list and selection. No results: "No chats match “<query>”".

### Open at match
Opening a result emits `SessionOpened { id, focus: Option<MessageId> }` (title-only matches have `None`). The chat view (change 8) loads the session, scrolls the message into view with `scrollable::scroll_to` using the message's offset once laid out, and highlights it briefly (2 s accent border). Search stays active so the user can try other results; Esc returns to the list.

### Platforms and protocols
Only the shortcut modifier differs per platform. Messages from both wire protocols are stored as the same parts (change 4), so search is protocol-independent.

## Risks / Trade-offs

- [Trigram index grows the database ~3× text size] → acceptable for local chat text; measured on the 200,000-message fixture and noted in the PR.
- [Very frequent streaming updates rewrite index rows] → flush interval is seconds, not per delta.
- [Scroll offset unknown until the target message is laid out] → chat view scrolls after the first layout of the loaded session; if the message is outside the loaded window, it loads around the message first (change 8 paging).
