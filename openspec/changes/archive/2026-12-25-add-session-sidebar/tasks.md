# Tasks

## 1. Core logic

- [x] 1.1 Add `group_for(updated_at)` for the days around `now` in `tz` (Today, Yesterday, Previous 7 days, Older) and the row flattening with headers; verify table-driven unit tests across midnight, a DST change and an empty group
- [x] 1.2 Add `next_selection(rows, removed)` and the shortcut mapping `shortcut(key, modifiers, platform)`; verify unit tests for first/middle/last/only row and every row of the shortcut table on each platform

## 2. Session list

- [x] 2.1 Build `src/ui/sidebar.rs`: `Sidebar`, `scrollable` of group headers and session rows, "New chat" for untitled sessions, selected-row style; verify an `iced_test` test renders groups and rows from fixture summaries in light and dark theme
- [x] 2.2 Load pages of 50 on start and when scrolled within 10 rows of the end; verify `update()` tests for page loading, end of list and no duplicate rows when a session moves between pages
- [x] 2.3 Select on click and at startup (most recent), emit `SessionOpened(Some(id))`, show the title placeholder in the chat pane and the empty state when there are no sessions; verify `update()` tests and an `iced_test` test of the empty state
- [x] 2.4 Measure with 5,000 sessions scrolled end to end in a headless benchmark, and the app with 5,000 sessions; record RSS against the target in `openspec/config.yaml` (manual check, result noted in design.md); unit-test that rows out of view are not built

## 3. New chat and rename

- [x] 3.1 Implement New chat (button + Cmd/Ctrl-N) reusing the empty session if one exists; verify `update()` tests with a fake store: no empty session → created; empty session exists → selected and moved to top, nothing created
- [x] 3.2 Implement inline rename (double-click, menu, F2; Enter/focus loss saves trimmed text, empty or Esc cancels, 200-char limit); verify `update()` tests for each path and that the row keeps its position

## 4. Archive, delete and archived view

- [x] 4.1 Add the hover "⋯" button and right-click / Ctrl-click overlay menu with per-mode items; verify `iced_test` tests that hover shows the button and right-click opens the menu with the right items
- [x] 4.2 Implement Archive (row removed, selection moves) and Unarchive; verify `update()` tests with a fake store including selection after archiving the selected row
- [x] 4.3 Build `src/ui/confirm.rs` and the delete flow (Cancel focused, Esc cancels, Enter presses the focused button, other messages ignored while open); verify `update()` tests that nothing is deleted on cancel and the store delete is called once on confirm, and an `iced_test` test of the dialog text
- [x] 4.4 Build the Archived view (footer "Archived (N)", back header, archive-time order, open, unarchive, delete); verify `update()` tests and an `iced_test` test switching views
- [ ] 4.5 Check in the app on macOS, Windows and Linux: row menu by right-click, "⋯" and (macOS) Ctrl-click, renaming with focus loss, scrolling a long list (manual check, noted in the PR)

## 5. Keyboard and docs

- [x] 5.1 Wire the keyboard subscription to the shortcut mapping (previous/next loading pages at the end, archive, delete with confirmation, rename); verify `update()` tests driving key events
- [x] 5.2 Document the sidebar, archive vs delete and shortcuts per platform in `docs/sessions.md`; verify the doc matches the shortcut table in design.md
