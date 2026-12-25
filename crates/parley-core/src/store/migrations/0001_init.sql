-- Times are UTC Unix milliseconds, ids are UUID text.

CREATE TABLE sessions (
    id            TEXT    NOT NULL PRIMARY KEY,
    title         TEXT,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    archived_at   INTEGER,
    endpoint_id   TEXT,
    model         TEXT,
    system_prompt TEXT
) STRICT;

CREATE INDEX sessions_active ON sessions (updated_at DESC, id DESC) WHERE archived_at IS NULL;
CREATE INDEX sessions_archived ON sessions (archived_at DESC, id DESC) WHERE archived_at IS NOT NULL;

CREATE TABLE messages (
    id            TEXT    NOT NULL PRIMARY KEY,
    session_id    TEXT    NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    seq           INTEGER NOT NULL,
    role          TEXT    NOT NULL,
    parts         TEXT    NOT NULL, -- JSON array
    status        TEXT    NOT NULL,
    error         TEXT,
    input_tokens  INTEGER,
    output_tokens INTEGER,
    model         TEXT,
    created_at    INTEGER NOT NULL,
    UNIQUE (session_id, seq)
) STRICT;

CREATE INDEX messages_streaming ON messages (status) WHERE status = 'streaming';

CREATE TABLE attachments (
    id         TEXT    NOT NULL PRIMARY KEY,
    sha256     TEXT    NOT NULL,
    file_name  TEXT    NOT NULL,
    media_type TEXT    NOT NULL,
    byte_size  INTEGER NOT NULL,
    kind       TEXT    NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;

CREATE INDEX attachments_sha256 ON attachments (sha256);

CREATE TABLE message_attachments (
    message_id    TEXT    NOT NULL REFERENCES messages (id) ON DELETE CASCADE,
    attachment_id TEXT    NOT NULL REFERENCES attachments (id),
    position      INTEGER NOT NULL,
    PRIMARY KEY (message_id, attachment_id)
) STRICT, WITHOUT ROWID;

CREATE INDEX message_attachments_attachment ON message_attachments (attachment_id);
