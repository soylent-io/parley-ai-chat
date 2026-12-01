# Tasks

## 1. Index and query

- [ ] 1.1 Add `0002_search.sql` (FTS5 trigram table, message and session triggers, backfill); verify the migration harness upgrades a version-1 fixture and finds existing titles and message text, and excludes thinking parts
- [ ] 1.2 Verify trigger maintenance; store tests for insert, streaming update, rename, message delete and session delete (cascade) leaving no stale index rows
- [ ] 1.3 Add `fts_query(input)` escaping and the short-query title fallback; verify table-driven unit tests with quotes, FTS operators, empty input, a 2-character term and CJK text
- [ ] 1.4 Add `Store::search(query, limit)` returning one best result per session (title, snippet with markers, updated_at, archived flag, optional message id), title boost, limit 50; verify store tests for ranking, de-duplication per session, archived sessions included and snippet markers
- [ ] 1.5 Measure query time and DB size on a generated 10,000-session / 200,000-message fixture (an `#[ignore]` test printing timings; result noted in PR); unit-test that the fixture generator produces the stated counts

## 2. Search UI

- [ ] 2.1 Add the search field at the top of `src/ui/sidebar.rs` and Cmd/Ctrl-K focus via the shortcut mapping from change 7; verify the shortcut unit test per platform and an `update()` test that the focus task is issued
- [ ] 2.2 Debounce 200 ms, run the query, drop stale generations; verify `update()` tests with paused tokio time and a fake store answering out of order
- [ ] 2.3 Render results (title, highlighted snippet, date, Archived badge), the titles-only hint and the no-results text; verify `iced_test` tests per state and a unit test splitting snippet markers into spans
- [ ] 2.4 Up/Down/Enter in results and Esc to clear and restore the list and selection; verify `update()` tests

## 3. Open at match (needs change 8)

- [ ] 3.1 Extend `SessionOpened` with `focus: Option<MessageId>`; opening a result selects the session without leaving search; verify `update()` tests for message and title-only results
- [ ] 3.2 In the chat view, scroll the focused message into view after layout and highlight it for 2 s; verify an `update()` test that the scroll task targets the message and the highlight clears after 2 s with paused time

## 4. Docs

- [ ] 4.1 Document search (what is searched, 3-character rule, shortcut per platform) in `docs/sessions.md`; verify against the running app
