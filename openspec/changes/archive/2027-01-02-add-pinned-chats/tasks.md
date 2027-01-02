# Tasks

## 1. Store

- [x] 1.1 Add `0006_pinned.sql` (column, index); verify with the migration harness that upgrades keep the sessions and pin none
- [x] 1.2 Add `Store::set_pinned` and `SessionSummary::pinned`, order list and cursor by pin first; verify store tests for order, unpin, restart, archive, paging with pins, the index used and unknown ids

## 2. Sidebar

- [x] 2.1 List pinned sessions before the groups, without a header; verify the grouping test
- [x] 2.2 Add Pin and Unpin to actions and effects; verify tests for moving there and back, archive, delete, rename, search and previous/next with pinned sessions
- [x] 2.3 Open the most recently active session at startup, also below pinned ones, and show new chats in view; verify tests, also with a first page of pinned sessions only
- [x] 2.4 Add Pin or Unpin to the row menu and the pin icon to the row and the font; verify `iced_test` tests of both, and look at the row in both themes

## 3. Docs

- [x] 3.1 Describe pinning in `docs/sessions.md`
