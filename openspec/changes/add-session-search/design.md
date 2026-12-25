# Design

## Context

Change 4 stores message parts as JSON and runs migrations; change 7 owns the sidebar; change 8 the chat view. Requirements are in `specs/session-search/spec.md`.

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
`search_index` is an FTS5 table with `tokenize='trigram'`, `detail=none` and `content=''`: it only tells which messages have which three-character parts. The store reads these candidates, the latest first, and checks, ranks and highlights them in Rust (`parley_core::search`). `search_rows` gives each user or assistant message a lasting rowid.

Measured with 10,000 sessions / 200,000 messages (115 MB of text), `search_speed`:

| | Full trigram index, `bm25()`, `snippet()` | Chosen |
|---|---|---|
| Frequent word | 540 ms | 1.3 ms |
| Three frequent words | 850 ms | 27 ms |
| Rare word | 50 ms | 9 ms |
| Index | 446 MB | 79 MB |

Trigrams match substrings in any script, so CJK text and partial words are found without a word segmenter. Alternative: `unicode61` — rejected, it treats a run of CJK characters as one token and misses partial words.

Titles are not in the index: reading all 10,000 takes 3 ms, and this also works for short words.

`secure-delete` is on, as deleted chats must not stay readable in the file.

### Text extraction and triggers
The view `search_texts` extracts the text parts of the `parts` JSON, joined with newlines; damaged JSON has no text. Triggers on `messages`: `AFTER INSERT`; `BEFORE` and `AFTER UPDATE OF parts`; `BEFORE DELETE`. The index does not store the text, so removing a message needs its old text, hence `BEFORE`. Foreign-key cascades fire the delete trigger. Streaming saves (every few seconds) rewrite the entry in a few milliseconds and keep partial replies searchable. Alternative: indexing from Rust after each write — rejected, triggers cannot be forgotten by later changes. Alternative: FTS5's external content (`content=`) — not possible, FTS5 may not use `json_each` in the view.

### Migration
`0003_search.sql` creates the table, view and triggers and fills the index in the same transaction.

### Query
The input is split on whitespace into words; all must be in the title or in one message. For candidates, the parts of the words (at most 32) are quoted as FTS5 strings and AND-ed, so input is never FTS syntax. They are passed as typed: FTS5 folds letters itself and knows fewer of them than Rust. At most 2000 matching messages of at most 200 sessions are ranked; for more frequent words the older ones are not looked at. Also at most 20,000 candidates are read, which takes 160 ms: a word can be rare although its parts are frequent. The score of a message grows with the number of matches and falls with its length, as in BM25. Sessions with a matching title come first, the latest first; then the best message of each other session, ties by `updated_at`. Limit 50. The excerpt is up to 120 characters from shortly before the first match.

### Short queries
Queries with a word shorter than 3 characters match titles only. The results header says "Searching titles only — type 3 or more characters to search messages".

### Search UI
A `text_input` at the top of the sidebar; Cmd-K (macOS) / Ctrl-K (Windows, Linux) focuses it. Typing debounces 200 ms, then runs the query on the store; each change of the text has a generation number and answers for older ones are dropped. While there is something to search for, the results replace the list, its header and the Archived button: title, excerpt, date of last activity, Archived badge. A match in the title is highlighted there, without an excerpt. Up/Down move the highlighted result while the field is focused, Enter opens it, or searches at once if the results are still for an earlier text, Esc clears the field and restores the list, scrolled to the selection only if a result was opened. An opened session below the loaded rows is added to the list, which then loads the rows between. A new chat ends the search. The shortcuts for the list (previous/next, rename, archive, delete) do nothing meanwhile. No results: "No chats match “<query>”".

### Open at match
Opening a result sends `MatchOpened(session, Option<MessageId>)` (a title match has `None`), separate from `SessionOpened`: the focus stays in the search field, and an open session is not loaded again. Once the messages are loaded, a widget operation (`reveal`) finds the message's bounds and scrolls it to the top, the list stops following new text (also if the match is near the end; reaching the end resumes following only after the highlight), and the message has an accent border for 2 s. The room for the border is always there, so nothing moves. Search stays active so the user can try other results. A message deleted meanwhile leads to the end of the chat, as a title match does.

### Platforms and protocols
Only the shortcut modifier differs per platform. Messages from both wire protocols are stored as the same parts (change 4), so search is protocol-independent.

## Risks / Trade-offs

- [Deleting from the index costs about 70 ms per message at 200,000 messages because of `secure-delete`, 1.5 s for a chat of 20] → accepted; proportional to the size of the database, and the store's thread does it.
- [Very frequent streaming updates rewrite index rows] → flush interval is seconds, not per delta.
- [Scroll offset unknown until the target message is laid out] → the operation runs after the layout; sessions are always loaded as a whole.
