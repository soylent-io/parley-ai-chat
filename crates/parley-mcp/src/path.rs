//! Where commands are looked up. An app started from the Dock or a launcher does not
//! have the `PATH` of the user's shell, where `npx` and `uvx` are.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use process_wrap::tokio::{CommandWrap, KillOnDrop};
use tokio::io::AsyncReadExt as _;

const SHELL_TIMEOUT: Duration = Duration::from_secs(3);
/// Around the value: shells may print something else when they start.
const MARK: &str = "__PARLEY_PATH__";
/// In bytes.
const MAX_OUTPUT: usize = 1024 * 1024;

/// Runs the user's shell; faked in tests.
#[async_trait::async_trait]
pub(crate) trait Shell: Send + Sync {
    /// What it prints for this command, at least up to the second [`MARK`].
    async fn output(&self, command: &str) -> std::io::Result<String>;
}

/// `$SHELL`, as it is in a terminal.
pub(crate) struct LoginShell;

#[async_trait::async_trait]
impl Shell for LoginShell {
    async fn output(&self, command: &str) -> std::io::Result<String> {
        let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/sh".into());
        let mut wrap = CommandWrap::with_new(shell, |process| {
            process
                .args(["-ilc", command])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null());
        });
        wrap.wrap(KillOnDrop);
        // Its own session: an interactive shell would take the terminal of an app
        // started from one, and stop it.
        #[cfg(unix)]
        wrap.wrap(process_wrap::tokio::ProcessSession);
        let mut child = wrap.spawn()?;
        let mut text = Vec::new();
        if let Some(mut stdout) = child.stdout().take() {
            // Not until the end: a program that the shell started in the background
            // may keep the pipe open.
            while text.len() < MAX_OUTPUT && marked(&String::from_utf8_lossy(&text)).is_none() {
                if stdout.read_buf(&mut text).await? == 0 {
                    break;
                }
            }
        }
        Ok(String::from_utf8_lossy(&text).into_owned())
    }
}

/// The folders to search: those of the shell, then ours, then the usual ones.
pub(crate) async fn search_path(shell: Option<&dyn Shell>) -> OsString {
    let from_shell = match shell {
        Some(shell) => {
            let command = format!("printf '{MARK}%s{MARK}' \"$PATH\"");
            match tokio::time::timeout(SHELL_TIMEOUT, shell.output(&command)).await {
                Ok(Ok(output)) => marked(&output).map(OsString::from),
                Ok(Err(error)) => {
                    tracing::warn!(target: "mcp", %error, "cannot ask the shell for its PATH");
                    None
                }
                Err(_) => {
                    tracing::warn!(target: "mcp", "the shell did not tell its PATH in time");
                    None
                }
            }
        }
        None => None,
    };
    let own = std::env::var_os("PATH");
    let usual = if shell.is_some() { usual() } else { vec![] };
    joined(from_shell.as_deref(), own.as_deref(), usual)
}

/// The text between the marks.
fn marked(output: &str) -> Option<&str> {
    let (_, rest) = output.split_once(MARK)?;
    let (path, _) = rest.split_once(MARK)?;
    (!path.is_empty()).then_some(path)
}

fn usual() -> Vec<PathBuf> {
    let home = std::env::home_dir();
    let in_home = |folder| home.as_ref().map(|home| home.join(folder));
    [
        Some("/opt/homebrew/bin".into()),
        Some("/usr/local/bin".into()),
        in_home(".local/bin"),
        in_home(".cargo/bin"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub(crate) fn joined(shell: Option<&OsStr>, own: Option<&OsStr>, usual: Vec<PathBuf>) -> OsString {
    let mut folders: Vec<PathBuf> = Vec::new();
    let known = shell.into_iter().chain(own).flat_map(std::env::split_paths);
    for folder in known.chain(usual) {
        // A relative one would depend on where the server runs.
        if folder.is_absolute() && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    std::env::join_paths(folders).unwrap_or_default()
}

/// `~/x` in the user's home, as a shell would have it.
pub(crate) fn expanded(text: &str) -> String {
    let home = std::env::home_dir();
    match (text.strip_prefix('~'), home) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            format!("{}{rest}", home.display())
        }
        _ => text.to_owned(),
    }
}

/// The file to run.
pub(crate) fn find(command: &str, path: &OsStr, cwd: &Path) -> Option<PathBuf> {
    which::which_in(expanded(command), Some(path), cwd).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    struct Fake(Duration, std::io::Result<&'static str>);

    #[cfg(unix)]
    #[async_trait::async_trait]
    impl Shell for Fake {
        async fn output(&self, command: &str) -> std::io::Result<String> {
            assert!(command.contains("$PATH"));
            tokio::time::sleep(self.0).await;
            match &self.1 {
                Ok(text) => Ok((*text).into()),
                Err(error) => Err(error.kind().into()),
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn the_shell_comes_first() {
        let second = Duration::from_secs(1);
        let missing = || Err(std::io::ErrorKind::NotFound.into());
        for (case, shell, knows) in [
            (
                "normal",
                Fake(second, Ok("__PARLEY_PATH__/x:/y__PARLEY_PATH__")),
                true,
            ),
            (
                "noisy",
                Fake(
                    second,
                    Ok("Hi! /z\n__PARLEY_PATH__/x:/y__PARLEY_PATH__\nbye"),
                ),
                true,
            ),
            (
                "other output",
                Fake(second, Ok("unknown option -ilc")),
                false,
            ),
            ("cut off", Fake(second, Ok("__PARLEY_PATH__/x")), false),
            (
                "slow",
                Fake(second * 9, Ok("__PARLEY_PATH__/x__PARLEY_PATH__")),
                false,
            ),
            ("missing", Fake(second, missing()), false),
        ] {
            let path = search_path(Some(&shell)).await.into_string().unwrap();
            assert_eq!(path.starts_with("/x:/y:"), knows, "{case}: {path}");
            assert!(path.contains("/usr/local/bin"), "{case}: {path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn folders_are_searched_once() {
        let path = joined(
            Some("/a:/b".as_ref()),
            Some("/b:rel:/c".as_ref()),
            vec!["/a".into(), "/d".into()],
        );
        assert_eq!(path, "/a:/b:/c:/d");
    }

    #[test]
    fn tilde_is_the_home_folder() {
        let home = std::env::home_dir().unwrap().display().to_string();
        assert_eq!(expanded("~/Documents"), format!("{home}/Documents"));
        assert_eq!(expanded("~"), home);
        for same in ["~other/x", "a~/x", "/x", ""] {
            assert_eq!(expanded(same), same);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_program_in_the_background_does_not_delay_the_answer() {
        let command = format!("sleep 20 & printf '{MARK}/x{MARK}'");
        // Shorter than the program runs, but enough for a slow shell.
        let limit = Duration::from_secs(15);
        let output = tokio::time::timeout(limit, LoginShell.output(&command)).await;
        assert_eq!(marked(&output.unwrap().unwrap()), Some("/x"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_real_shell_answers() {
        // Whatever it is, its output is usable or it ends in time.
        let path = search_path(Some(&LoginShell)).await;
        assert!(find("sh", &path, Path::new("/")).is_some());
        assert!(find("no-such-command", &path, Path::new("/")).is_none());
    }
}
