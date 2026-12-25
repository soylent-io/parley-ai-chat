# session-search Specification

## Purpose

Lets the user find past chats by words in their titles or messages and jump to the matching message.

## Requirements

### Requirement: Searchable content
Search SHALL cover session titles and the text of user and assistant messages in active and archived sessions. Thinking text and attachments MUST NOT be searched. The index MUST reflect new, changed, renamed and deleted content without user action.

#### Scenario: Message text found
- **WHEN** a message contains "sourdough starter" and the user searches "starter"
- **THEN** that session is in the results

#### Scenario: Deleted session not found
- **WHEN** a session is deleted
- **THEN** searching for its title or messages no longer returns it

#### Scenario: Existing chats after upgrade
- **WHEN** the app is upgraded to a version with search
- **THEN** chats created before the upgrade are found

### Requirement: Matching
Search SHALL match case-insensitively, find partial words and text without spaces between words (e.g. Chinese), and require all entered words to match. Characters with special meaning in the search engine MUST be treated as plain text.

#### Scenario: Partial word
- **WHEN** a message contains "Kubernetes" and the user searches "bernet"
- **THEN** that session is found

#### Scenario: Chinese text
- **WHEN** a message contains "机器学习模型" and the user searches "学习模"
- **THEN** that session is found

#### Scenario: Special characters
- **WHEN** the user searches `"foo" OR -bar*`
- **THEN** the search runs without error and matches that literal text

### Requirement: Short queries
For queries containing a word shorter than 3 characters, search SHALL match session titles only and tell the user that messages are searched from 3 characters.

#### Scenario: Two characters
- **WHEN** the user searches "AI"
- **THEN** sessions whose title contains "AI" are listed with the hint "Searching titles only — type 3 or more characters to search messages"

### Requirement: Search field
The sidebar SHALL show a search field at the top, focused by Cmd-K on macOS and Ctrl-K on Windows and Linux. Results SHALL update while typing. Esc SHALL clear the search and restore the session list and selection.

#### Scenario: Clear search
- **WHEN** the user presses Esc in the search field
- **THEN** the field is empty and the sidebar shows the session list as before

### Requirement: Results
While a query is entered, the sidebar SHALL show results instead of the session list: one row per session, those with a matching title first, then the best matching messages, with title, a snippet for a message match, the match highlighted in the title or snippet, date of last activity and an Archived badge for archived sessions. Without matches it SHALL say so.

#### Scenario: One row per session
- **WHEN** five messages of one session match
- **THEN** that session appears once, with the snippet of its best match

#### Scenario: Title and message match
- **WHEN** one session has "bread" in its title and another one only in a message
- **THEN** the one with the title comes first, with the match highlighted in the title

#### Scenario: No results
- **WHEN** nothing matches "xyzzy"
- **THEN** the sidebar shows "No chats match “xyzzy”"

### Requirement: Open result at match
Opening a result (click, or Enter on the highlighted result) SHALL open the session in the chat pane, scroll to the matching message and briefly highlight it. A title-only match SHALL open the session at its usual position.

#### Scenario: Jump to message
- **WHEN** the user opens a result whose match is in an older message of a long chat
- **THEN** the chat shows that message highlighted for about two seconds
