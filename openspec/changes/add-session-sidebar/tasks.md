# Tasks

## 1. Core logic

- [ ] 1.1 Add `group_for(updated_at, now, tz)` (Today, Yesterday, Previous 7 days, Older) and the row flattening with headers; verify table-driven unit tests across midnight, a DST change and an empty group
- [ ] 1.2 Add `next_selection(rows, removed)` and the shortcut mapping `shortcut(key, modifiers, platform)`; verify unit tests for first/middle/last/only row and every row of the shortcut table on each platform

## 2. Session list

- [ ] 2.1 Build `src/ui/sidebar.rs`: `SidebarState`, `scrollable` of group headers and `lazy` session rows, "New chat" for untitled sessions, selected-row style; verify an `iced_test` test renders groups and rows from fixture summaries in light and dark theme
- [ ] 2.2 Load pages of 50 on start and when scrolled within 10 rows of the end; verify `update()` tests for page loading, `end_reached` and no duplicate rows when a session moves between pages
- [ ] 2.3 Select on click and at startup (most recent), emit `SessionOpened(id)`, show the title placeholder in the chat pane and the empty state when there are no sessions; verify `update()` tests and an `iced_test` test of the empty state
- [ ] 2.4 Measure with 5,000 sessions scrolled end to end; record RSS against the target in `openspec/config.yaml` (manual check, result noted in PR); unit-test that row view building for unchanged rows is skipped (`lazy` key stable)

## 3. New chat and rename

- [ ] 3.1 Implement New chat (button + Cmd/Ctrl-N) reusing the empty session if one exists; verify `update()` tests with a fake store: no empty session → created; empty session exists → selected and moved to top, nothing created
- [ ] 3.2 Implement inline rename (double-click, menu, F2; Enter/focus loss saves trimmed text, empty or Esc cancels, 200-char limit); verify `update()` tests for each path and that the row keeps its position

## 4. Archive, delete and archived view

- [ ] 4.1 Add the hover "⋯" button and right-click / Ctrl-click overlay menu with per-mode items; verify `iced_test` tests that hover shows the button and right-click opens the menu with the right items; check the menu on macOS, Windows and Linux (manual check, noted in PR)
- [ ] 4.2 Implement Archive (row removed, selection moves) and Unarchive; verify `update()` tests with a fake store including selection after archiving the selected row
- [ ] 4.3 Build `src/ui/confirm.rs` and the delete flow (Cancel focused, Esc cancels, Enter/Delete confirms, other messages ignored while open); verify `update()` tests that nothing is deleted on cancel and the store delete is called once on confirm, and an `iced_test` test of the dialog text
- [ ] 4.4 Build the Archived view (footer "Archived (N)", back header, archive-time order, open, unarchive, delete); verify `update()` tests and an `iced_test` test switching views

## 5. Keyboard and docs

- [ ] 5.1 Wire the keyboard subscription to the shortcut mapping (previous/next loading pages at the end, archive, delete with confirmation, rename); verify `update()` tests driving key events
- [ ] 5.2 Document the sidebar, archive vs delete and shortcuts per platform in `docs/sessions.md`; verify the doc matches the shortcut table in design.md
