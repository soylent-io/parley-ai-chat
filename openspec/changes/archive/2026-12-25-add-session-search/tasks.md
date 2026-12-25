# Tasks

## 1. Index and query

- [x] 1.1 Add `0003_search.sql` (FTS5 trigram table, view, message triggers, backfill); verify the migration harness upgrades a version-2 fixture and finds existing message text, and excludes thinking parts
- [x] 1.2 Verify trigger maintenance; store tests for insert, streaming update, edit, message delete and session delete (cascade) comparing the index with a new one
- [x] 1.3 Add `search::Query` (words, FTS5 candidates, score, excerpt, highlighting) and the titles-only rule for short words; verify table-driven unit tests with quotes, FTS operators, empty input, a 2-character term and CJK text
- [x] 1.4 Add `Store::search(query, limit)` returning one best result per session (title, excerpt, updated_at, archived flag, optional message id), titles first; verify store tests for ranking, de-duplication per session, archived sessions included and highlighting
- [x] 1.5 Measure query time and index size on a generated 10,000-session / 200,000-message fixture (`search_speed`, an `#[ignore]` test printing timings; results in the design); unit-test that the fixture generator produces the stated counts

## 2. Search UI

- [x] 2.1 Add the search field at the top of `src/ui/sidebar.rs` and Cmd/Ctrl-K focus via the shortcut mapping from change 7; verify the shortcut unit test per platform and an `update()` test that the focus task is issued
- [x] 2.2 Debounce 200 ms, run the query, drop stale generations; verify tests with paused tokio time and answers out of order
- [x] 2.3 Render results (title, highlighted excerpt, date, Archived badge), the titles-only hint and the no-results text; verify `iced_test` tests per state
- [x] 2.4 Up/Down/Enter in results and Esc to clear and restore the list and selection; verify `update()` tests

## 3. Open at match

- [x] 3.1 Add `MatchOpened(session, Option<MessageId>)`; opening a result selects the session without leaving search; verify `update()` tests for message and title-only results
- [x] 3.2 In the chat view, scroll the focused message into view after layout and highlight it for 2 s; verify an `update()` test that the match is scrolled to, a test of the scroll operation, and that the highlight ends after 2 s with paused time

## 4. Docs

- [x] 4.1 Document search (what is searched, 3-character rule, shortcut per platform) in `docs/sessions.md`
- [ ] 4.2 Walk through "Search" in `docs/sessions.md` in the running app (maintainer)
