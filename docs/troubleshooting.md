# Troubleshooting

## Logs

Daily rolling files named `parley.YYYY-MM-DD.log`; at most 7 are kept.

| OS | Log directory |
|---|---|
| macOS | `~/Library/Application Support/io.soylent.parley/logs/` |
| Windows | `%APPDATA%\soylent\parley\data\logs\` |
| Linux | `$XDG_DATA_HOME/parley/logs/` (default `~/.local/share/parley/logs/`) |

The level defaults to `info`. Override it with `RUST_LOG`, e.g. `RUST_LOG=debug` or `RUST_LOG=info,parley_app=debug` (`debug` on `parley_app` logs the name of every UI message).

Logging rule: never log message text, prompts, attachment contents, API keys or `Authorization` headers. Log ids, counts, sizes, durations and status codes instead. In code, wrap such values in `parley_core::Redacted`, which prints `<redacted>`. The `genai` crate logs response bodies, so its output is always off.

## Settings

`settings.toml`, plain TOML, no secrets. API keys are in the OS keychain (see [providers.md](providers.md)).

| OS | Settings file |
|---|---|
| macOS | `~/Library/Application Support/io.soylent.parley/settings.toml` |
| Windows | `%APPDATA%\soylent\parley\config\settings.toml` |
| Linux | `$XDG_CONFIG_HOME/parley/settings.toml` (default `~/.config/parley/settings.toml`) |

Missing keys take their defaults and unknown keys are ignored, as is an unusable `theme` or `[window]` value. With a file that cannot be read or parsed, the app starts with defaults and logs a warning. A file that cannot be parsed is renamed to `settings.toml.corrupt-<Unix seconds>`; one that cannot be read stays until you change a setting and is renamed then. Delete the settings file to reset everything.

## Window size and position

The main window reopens with its last size and position (`[window]` in `settings.toml`, logical pixels), saved 1 s after the last change and when the window closes. It opens centered when no position is saved or, on macOS and Windows, when the saved one is on no connected monitor (on Linux X11 the window manager decides). Under Wayland the compositor places the window. To reset it, quit the app and delete the `[window]` section.

## Tray icon

No icon: on Windows look in the overflow area; on GNOME an extension is needed (see [tray.md](tray.md)). If the icon could not be created, the log contains `running without a tray icon` with the reason; if the Linux tray disappears later, `tray host went away`.

## Single instance

A second launch hands over to the running instance (which shows its window) and exits. The running instance listens on:

| OS | Socket |
|---|---|
| macOS | `~/Library/Application Support/io.soylent.parley/instance.sock` |
| Windows | named pipe `\\.\pipe\io.soylent.parley-<user SID>.sock` |
| Linux | `$XDG_RUNTIME_DIR/io.soylent.parley.sock`; without `XDG_RUNTIME_DIR` (e.g. some `ssh`/`su` sessions) `~/.local/share/parley/instance.sock`, so such a session does not see an instance running in the desktop session |

A socket file left behind by a crash is detected and replaced on the next start.

On Windows, pipe names are machine-wide. If the pipe belongs to a process of another user, the app ignores it and starts without the single-instance check; the log then contains `single-instance check failed, continuing` with `instance pipe belongs to another user`.

## Development environment variables

For tests and measurements only.

| Variable | Effect |
|---|---|
| `PARLEY_PROFILE_DIR=<dir>` | Keeps settings (`<dir>/config`), logs (`<dir>/data/logs`) and the single-instance socket (`<dir>/instance.sock`; a pipe named after the dir on Windows) inside `<dir>`. Lets a test instance run next to your real one; it has its own tray icon. |
| `PARLEY_BACKGROUND=1` | Opens windows without keeping focus, also when a second launch activates the app. On macOS and Windows the app hands focus back to the previously active app once a window is shown. On Linux it requests no focus; whether a new window gets it is up to the window manager. |
| `PARLEY_UPDATE_URL=<url>` | Looks for [updates](updates.md) in the `latest.json` at this address instead of the newest release, also for pre-releases. Signatures are checked as always. |

`cargo xtask footprint` sets the first two; the integration tests use `PARLEY_PROFILE_DIR`. A running instance also accepts `close-window` on its socket (Unix: `echo close-window | nc -U <socket>`), which `cargo xtask footprint` uses to close the window.
