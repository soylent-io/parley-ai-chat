# session-store Delta

## ADDED Requirements

### Requirement: Pinned sessions
The store SHALL keep for each session whether it is pinned. New sessions, and all sessions of a database from before this was stored, are not pinned. Pinning and unpinning MUST NOT change a session's last activity or anything else of it.

#### Scenario: Pin survives a restart
- **WHEN** a session is pinned and the app restarts
- **THEN** the session is still pinned

#### Scenario: Upgrade
- **WHEN** a database from before pinning is opened
- **THEN** all its sessions are kept and none is pinned

## MODIFIED Requirements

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
