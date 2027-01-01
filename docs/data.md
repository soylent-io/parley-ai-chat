# Chat data

Chats stay on this computer. They are kept in the data directory:

| OS | Data directory |
|---|---|
| macOS | `~/Library/Application Support/io.soylent.parley/` |
| Windows | `%APPDATA%\soylent\parley\data\` |
| Linux | `$XDG_DATA_HOME/parley/` (default `~/.local/share/parley/`) |

With `PARLEY_PROFILE_DIR=<dir>` it is `<dir>/data/`.

| Path in it | Contents |
|---|---|
| `parley.sqlite3` | SQLite database: chats, messages, attachment names and types, the providers' model lists, the tools of MCP servers, and an index of the message text for the search. While Parley runs, and after a crash, recent changes are in `parley.sqlite3-wal`, which belongs to exactly this file; `parley.sqlite3-shm` belongs to it. |
| `parley.lock` | Empty; locked while Parley runs. |
| `attachments/<sha256>` | Contents of attached files, named by their SHA-256. A file attached several times is stored once. |

Settings and logs are described in [troubleshooting.md](troubleshooting.md). API keys are never stored here.

## Backup

Quit Parley, then copy `parley.sqlite3`, `parley.sqlite3-wal` if it exists, and `attachments/` together. To restore, quit Parley, delete `parley.sqlite3`, `parley.sqlite3-wal` and `parley.sqlite3-shm`, then put the copies in place.

If Parley starts without `parley.sqlite3`, it creates an empty database and renames what is left of the old one: `attachments/` to `attachments.<time>` and `parley.sqlite3-wal` to `parley.sqlite3-wal.<time>`. To use the old database again, restore it as above with these two renamed back.

## Deleting

Deleting a chat removes its messages, also from the search index, and its attachments. An attached file that another chat also uses stays until that chat is deleted. A file that cannot be removed, for example because another program has it open, is removed at the next start.

At each start Parley also removes files in `attachments/` that no chat uses, and attachments added more than 24 hours ago to a message that was never sent.

## Database of a newer version

A database written by a newer version of Parley is not opened or changed: Parley shows an error with its path. Update Parley to use it again.

## Two instances

Only one running Parley can use the chats. A second one normally hands over to the first ([single instance](troubleshooting.md#single-instance)). If it does not find the first, it waits 10 seconds for the chats and then shows an error.
