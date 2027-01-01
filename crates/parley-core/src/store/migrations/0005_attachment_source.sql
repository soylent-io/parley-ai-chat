-- Which MCP resource or prompt an attachment is from: JSON; NULL for files of the user.
ALTER TABLE attachments ADD COLUMN source TEXT;
