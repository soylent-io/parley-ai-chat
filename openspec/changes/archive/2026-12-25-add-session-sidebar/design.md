# Design

## Context

Change 1 provides the window with a sidebar and a chat pane; change 4 provides `Store` with paged `list_sessions`, rename, archive, unarchive and delete (including attachment GC). Change 8 replaces the chat pane placeholder and moves sessions to the top when messages are added. Requirements are in `specs/session-sidebar/spec.md`.

## Goals / Non-Goals

**Goals:**
- Smooth with thousands of sessions; memory near the target in `openspec/config.yaml`.
- Every state transition in `update()`, unit-tested without a window.

**Non-Goals:**
- Search (change 14), pinning, folders, multi-select, drag to reorder.
- Resizable or collapsible sidebar (fixed width from change 1).
- Undo for delete (the confirmation is the safeguard; archive is the reversible option).

## Decisions

### View model
`crate::sidebar::Sidebar` keeps an active and an archived list (rows, paging state, scroll offset), which of them is shown, and the selected session, title being edited and open menu. User input arrives as `Action`, store answers and viewport changes as `Event`; both return `Effect`s, which `sidebar::perform` turns into store calls and widget operations. Both lists stay loaded, so an open chat keeps its title when the view changes.

Rows and headers have fixed heights, and only the items in the viewport plus 10 on each side are built; empty space stands in for the rest. Alternative: `lazy` rows (the original plan) — rejected, `lazy` skips rebuilding a row but still keeps the widgets and text layout of every loaded row and lays them all out. Fixed heights also give the positions for the row menu and for scrolling to the selection without asking the widgets. Hover is iced's `hover` widget, so moving the mouse causes no messages.

Changes are applied when the store confirms them, except a new title, which would otherwise flicker; each rename then takes over what is stored, so a failed one is undone. Errors show as text above the footer until the next action.

### Grouping
Pure `Days::new(now, tz)` with `group_for(updated_at) -> Group` in `parley_core::session_list`, so the day boundaries are computed once per list: Today and Yesterday by local calendar day; Previous 7 days = 2–7 local days ago; Older otherwise. Empty groups are not shown. The archived view is a flat list ordered by archive time, newest first (no groups). Times in the future count as today. Tests use a fake clock and fixed time zones, including midnight and DST boundaries. Zones come from `jiff`. There is no timer at midnight: the headers are right again at the next message, at the latest when the window gets the focus.

### Paging
Pages of 50 via change 4's keyset cursor. The next page loads when the last loaded item is built, i.e. within 10 rows of the visible end, also without scrolling in a tall window. A failed page is retried at the next scroll or action. `Message::SessionChanged(id)` (for change 8: activity, automatic title) reads one row again and puts it in its place, also if it was not loaded. A listed row wins over the same one in a later page, and rows are always sorted, so moves cause neither duplicates nor gaps.

### New chat
New chat (button at the top of the sidebar, Cmd on macOS / Ctrl elsewhere + N) selects the existing empty active session (`has_messages == false`) if there is one, otherwise creates one; either way it is moved to the top and selected. This keeps at most one empty active session without deleting anything behind the user's back; an archived empty one is left alone and may come back by unarchiving. Finding or creating it is one store call, so pressing twice cannot create two. A reused session moves to the top only in the sidebar: in the store only messages change `updated_at`, so after a restart it is back at its old place unless it was used. Alternative: an unsaved draft persisted on first send — rejected here, it cannot be exercised before change 8 and complicates selection.

### Selection
Clicking a row selects it and sends `SessionOpened(Some(id))` if it was not selected; change 8 handles it. Archiving or deleting the last one sends `SessionOpened(None)`. Selecting also closes Settings, which covers the chat pane. Until change 8 the pane shows the title (or "New chat"). Switching between the active and archived list keeps the chat open; previous/next then start at the top, and shortcuts for the selected session do nothing while it is not in the shown list. When the last archived session is deleted nothing is selected until the user goes back. At startup the most recently active session is selected; with none, the sidebar shows the empty state ("No chats yet" + New chat). After archive or delete of the selected session, selection moves to the next row below, else the one above, else the empty state (pure `next_selection` function).

### Row actions
iced has no native context menu. Each row shows a "⋯" button on hover; the button and a right-click on the row (`mouse_area::on_right_press`; on macOS Ctrl-click is treated the same) open one small overlay menu below the row, or above it at the end of the list, drawn with `stack`: Rename, Archive, Delete for active rows; Unarchive, Delete for archived rows. Esc or a click outside closes it.

### Rename
Double-click a title, the Rename menu item or F2 replaces the title with a focused `text_input`. Enter or focus loss saves the trimmed text (max 200 chars); empty text or Esc cancels. iced reports no focus loss: while renaming, each click checks whether the field still has the focus, and every other action, scrolling the row away, closing the window or quitting saves too. Switching to another app does not. Archived sessions are not renamed (their menu has no Rename). iced's field inserts the character of a shortcut (any Cmd key on macOS, Ctrl-, on Linux); `ui::map_events` wraps the field and drops those keys, and on macOS turns a Ctrl-click on the list into a right-click (needs iced's `advanced` feature, which only exposes its widget API). The store keeps `updated_at` (change 4), so the row stays in place.

### Delete confirmation
A modal dialog (`stack` over the window with a dimmed backdrop): "Delete “<title>”?" with "This permanently deletes the chat and its attachments." and Cancel / Delete. Cancel has initial focus; Esc cancels; Delete is styled destructive. The dialog belongs to `App` (`ui::confirm::Confirm`), as later changes ask for other confirmations: the sidebar requests it with `Effect::AskDelete` and gets `Action::ConfirmDelete` back. iced buttons have no focus, so the dialog keeps its own: Tab or ←/→ change the button, Enter or Space press it. So Enter alone cancels, as the spec makes Cancel the default. Opening the dialog takes the focus from any text field, or typing would go there. Archive needs no confirmation.

### Archived view
A footer entry "Archived (N)" switches the list to archived mode with a back arrow header. Selecting an archived session opens it in the chat pane like an active one (whether sending to it unarchives it is decided in change 8). Unarchive returns it to the active list in its activity position.

### Keyboard
Shortcuts are handled in a keyboard subscription and mapped by change 1's pure `Shortcut::for_key` (the dialog's keys, active only while it is open, by `DialogKey::for_key`):

| Action | macOS | Windows / Linux |
|---|---|---|
| New chat | Cmd-N | Ctrl-N |
| Previous / next session | Cmd-Option-↑ / ↓ | Ctrl-Alt-↑ / ↓ |
| Rename selected | F2 | F2 |
| Archive selected | Cmd-Shift-A | Ctrl-Shift-A |
| Delete selected (asks) | Cmd-Backspace | Ctrl-Delete |
| Dialog: change / press button, cancel | Tab, ← → / Enter, Space, Esc | same |

Modifier shortcuts work while a text field (e.g. the composer) has focus; plain arrow keys are left to text fields. Previous/next stop at the ends and load the next page when needed; only they repeat while the key is held. While a title is edited, Cmd-Backspace and Ctrl-Delete edit the text.

### Platforms
Differences are limited to the modifier key, the delete key and Ctrl-click on macOS (table above). With the window closed in Dock mode (change 3), Cmd-N is out of scope here.

## Risks / Trade-offs

- [Overlay menu and modal built from `stack` may not trap focus] → while the dialog is open, `update()` ignores sidebar and shortcut messages other than the dialog's own, quit and close window.
- [Cmd/Ctrl-Option/Alt-arrow can clash with OS or window-manager shortcuts on Linux] → the sidebar is fully usable by mouse; shortcuts are listed in docs.
- [Each store answer is its own iced task, so two could in theory arrive swapped] → accepted; the store answers in order from one thread and the next reread corrects the row. Deleted sessions never come back.
- [iced's pressable widgets capture a finger press, so swiping over the rows does not scroll the list] → accepted; the scroll bar, wheel and trackpad scroll it.
- [Large loaded lists] → 50-row pages and only visible rows built; measured with 5,000 sessions, see below.

## Measurements

5,000 sessions, `cargo test --release -p parley-app --test render_bench long_session_list -- --ignored --nocapture` on the Linux builder (headless, all 100 pages loaded while scrolling to the end, 126 frames drawn): RSS 8 MB before and 39 MB after, including fonts and the frame buffer; update and layout 0.5 ms median, 2.8 ms max; full frame at 2× 12.9 ms median, 22.9 ms max.

The app on macOS (Intel, release build, 5,000 sessions in the store, window open for 10 s, not scrolled): RSS 93 MB, physical footprint 27 MB, no CPU time used while idle. An empty app has 90.6 MB and 26.5 MB (`docs/footprint.md`); the ~80 MB target was already missed by the shared system framework pages. Scrolling in the real window was not measured: sending it events needs a permission the session did not have.
