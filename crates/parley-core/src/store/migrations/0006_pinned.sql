ALTER TABLE sessions ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0; -- 0 or 1

DROP INDEX sessions_active;
CREATE INDEX sessions_active ON sessions (pinned DESC, updated_at DESC, id DESC) WHERE archived_at IS NULL;
