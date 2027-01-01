ALTER TABLE sessions ADD COLUMN tools TEXT; -- JSON object; NULL = defaults of the MCP servers

CREATE TABLE mcp_tool_cache (
    server_id  TEXT    NOT NULL PRIMARY KEY,
    fetched_at INTEGER NOT NULL,
    tools      TEXT    NOT NULL -- JSON object
) STRICT, WITHOUT ROWID;
