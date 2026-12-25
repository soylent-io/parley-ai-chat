-- Full-text index over the text of messages, kept current by triggers.

-- Gives messages a lasting rowid for the index: VACUUM may change their own.
CREATE TABLE search_rows (
    id         INTEGER PRIMARY KEY,
    message_id TEXT NOT NULL UNIQUE
) STRICT;

-- What is indexed: without thinking; NULL if there is no text.
CREATE VIEW search_texts (id, session_id, message_id, text) AS
SELECT r.id, m.session_id, m.id, (
    SELECT group_concat(part.value ->> 'text', char(10))
    FROM json_each(CASE WHEN json_valid(m.parts) THEN m.parts ELSE '[]' END) AS part
    WHERE CASE part.type WHEN 'object' THEN part.value ->> 'type' END = 'text'
)
FROM search_rows r JOIN messages m ON m.id = r.message_id;

-- Only tells which messages have the three-character parts of a word, not where:
-- that makes it several times smaller. The text itself is only in `messages`.
CREATE VIRTUAL TABLE search_index USING fts5 (
    text, tokenize = 'trigram', detail = none, content = ''
);
-- Deleted text must not stay readable in the index.
INSERT INTO search_index (search_index, rank) VALUES ('secure-delete', 1);

CREATE TRIGGER search_insert AFTER INSERT ON messages
WHEN new.role IN ('user', 'assistant') BEGIN
    INSERT INTO search_rows (message_id) VALUES (new.id);
    INSERT INTO search_index (rowid, text)
    SELECT id, text FROM search_texts WHERE message_id = new.id;
END;

-- The index does not know the old text, which must be given to remove it: so this
-- comes before the change.
CREATE TRIGGER search_before_update BEFORE UPDATE OF parts ON messages
WHEN old.parts <> new.parts BEGIN
    INSERT INTO search_index (search_index, rowid, text)
    SELECT 'delete', id, text FROM search_texts WHERE message_id = old.id;
END;

CREATE TRIGGER search_after_update AFTER UPDATE OF parts ON messages
WHEN old.parts <> new.parts BEGIN
    INSERT INTO search_index (rowid, text)
    SELECT id, text FROM search_texts WHERE message_id = new.id;
END;

-- Also fires for the messages of a deleted session.
CREATE TRIGGER search_delete BEFORE DELETE ON messages
WHEN old.role IN ('user', 'assistant') BEGIN
    INSERT INTO search_index (search_index, rowid, text)
    SELECT 'delete', id, text FROM search_texts WHERE message_id = old.id;
    DELETE FROM search_rows WHERE message_id = old.id;
END;

-- What exists already, the latest last.
INSERT INTO search_rows (message_id)
SELECT id FROM messages WHERE role IN ('user', 'assistant') ORDER BY created_at, seq;
INSERT INTO search_index (rowid, text) SELECT id, text FROM search_texts;
