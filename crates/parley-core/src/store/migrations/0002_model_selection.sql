ALTER TABLE sessions ADD COLUMN params TEXT; -- JSON object; NULL = provider defaults

CREATE TABLE model_cache (
    endpoint_id TEXT    NOT NULL PRIMARY KEY,
    fetched_at  INTEGER NOT NULL,
    models      TEXT    NOT NULL -- JSON array
) STRICT, WITHOUT ROWID;
