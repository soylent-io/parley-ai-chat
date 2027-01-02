# session-store Specification

## Purpose

Stores chats locally and durably: sessions, their messages and attached files, with archive and delete, schema upgrades and recovery after a crash.

## Requirements

### Requirement: Local persistence
The store SHALL keep sessions, messages and attachment metadata in one SQLite database in the platform data dir, and attachment contents as files named by their SHA-256 hash under `<data dir>/attachments/`. Data MUST survive app restarts.

#### Scenario: Restart keeps chats
- **WHEN** a session with three messages is stored and the app restarts
- **THEN** the session and its three messages load in the same order with the same content, status, usage and model

#### Scenario: Identical files stored once
- **WHEN** the same file is attached to two messages
- **THEN** there are two attachment records and one file on disk

### Requirement: One process at a time
Only one running app SHALL use the chats at a time. A second one MUST wait for an app that is quitting, and otherwise show an error and change nothing.

#### Scenario: Relaunch while quitting
- **WHEN** the app is started again while the previous one still finishes its work
- **THEN** it opens the chats once the previous one has stopped

#### Scenario: Chats in use
- **WHEN** another running app keeps using the chats
- **THEN** the app shows an error and opens no chat

### Requirement: Schema migrations
The store SHALL upgrade older databases to the current schema at startup, one transaction per migration. It MUST refuse to open a database created by a newer app version and leave it unchanged.

#### Scenario: Upgrade
- **WHEN** the app starts with a database at an earlier schema version
- **THEN** all pending migrations are applied and existing data is kept

#### Scenario: Newer database
- **WHEN** the database schema version is newer than the app supports
- **THEN** the app shows an error naming the database path, does not modify the file, and opens no chat

### Requirement: Session listing
The store SHALL list active sessions with the pinned ones first, each part by last activity, newest first, and archived sessions by archive time, newest first, in pages. Last activity MUST change only when a message is added or finishes, not on rename, pin, archive or settings changes.

#### Scenario: Activity order
- **WHEN** session A had a message added after session B and both are pinned or both are not
- **THEN** A is listed before B

#### Scenario: Pinned first
- **WHEN** an older session is pinned
- **THEN** it is listed before every session that is not pinned

#### Scenario: Unpinned session returns to its place
- **WHEN** a session is pinned and unpinned again
- **THEN** the list is as it was before

#### Scenario: Rename keeps position
- **WHEN** an older session is renamed
- **THEN** its position in the list does not change

#### Scenario: Paging
- **WHEN** 120 active sessions exist, some of them pinned, and pages of 50 are requested
- **THEN** three pages return all 120 sessions once each, in order

### Requirement: Archive and unarchive
Archiving SHALL move a session from the active list to the archived list without changing its messages. Unarchiving SHALL return it to the active list at its last-activity position, among the pinned sessions if it was pinned when it was archived.

#### Scenario: Archive
- **WHEN** a session is archived
- **THEN** it is no longer in the active list, appears first in the archived list, and its messages are unchanged

#### Scenario: Unarchive
- **WHEN** an archived session is unarchived
- **THEN** it appears in the active list ordered by its last activity

#### Scenario: Pin kept in the archive
- **WHEN** a pinned session is archived and unarchived
- **THEN** it is pinned

### Requirement: Delete session
Deleting a session SHALL permanently remove it, its messages and its attachment records. Attachment files no longer referenced by any record MUST be removed; files still referenced by other sessions MUST be kept.

#### Scenario: Delete removes everything
- **WHEN** a session with messages and an attached image is deleted
- **THEN** the session, messages, attachment record and image file are gone

#### Scenario: Shared file kept
- **WHEN** a file attached in two sessions is deleted with one of them
- **THEN** the file remains and the other session still opens it

#### Scenario: Interrupted delete
- **WHEN** the app crashes after a delete was committed but before its files were removed
- **THEN** the next startup removes the unreferenced files

### Requirement: Streaming message updates
The store SHALL allow a message's parts, status and usage to be updated while it is generated, so partial replies are saved periodically.

#### Scenario: Partial reply saved
- **WHEN** a streaming reply has been flushed with partial text
- **THEN** reading the message returns that text with status Streaming

### Requirement: Crash recovery
At startup the store SHALL mark every message still in status Streaming as Stopped, keeping its saved text.

#### Scenario: Crash during a reply
- **WHEN** the app is killed while a reply streams and is started again
- **THEN** the reply shows the text saved before the crash with status Stopped

### Requirement: No chat content in logs
Store logs MUST NOT contain message text, session titles or attachment file names.

#### Scenario: Delete logged
- **WHEN** a session is deleted
- **THEN** the log line contains the session id and counts only

### Requirement: Pinned sessions
The store SHALL keep for each session whether it is pinned. New sessions, and all sessions of a database from before this was stored, are not pinned. Pinning and unpinning MUST NOT change a session's last activity or anything else of it.

#### Scenario: Pin survives a restart
- **WHEN** a session is pinned and the app restarts
- **THEN** the session is still pinned

#### Scenario: Upgrade
- **WHEN** a database from before pinning is opened
- **THEN** all its sessions are kept and none is pinned
