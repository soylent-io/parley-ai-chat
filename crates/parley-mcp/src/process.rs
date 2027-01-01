//! A server as a child process with everything it starts.

use std::ffi::OsStr;
use std::io;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use tokio::process::{ChildStderr, ChildStdin, ChildStdout};
use tokio::time::timeout;

/// For a server to end after its stdin was closed.
const GRACE: Duration = Duration::from_secs(2);
/// Then to end after it was told to.
const TERM_GRACE: Duration = Duration::from_secs(1);

/// Dropping it kills the whole tree.
#[derive(Debug)]
pub(crate) struct Process {
    child: Box<dyn ChildWrapper>,
    /// Of the group it leads.
    #[cfg(unix)]
    group: Option<nix::unistd::Pid>,
    is_gone: bool,
}

pub(crate) struct Pipes {
    pub stdin: ChildStdin,
    pub stdout: ChildStdout,
    pub stderr: ChildStderr,
}

/// What to run.
pub(crate) struct Command<'a> {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(&'a str, &'a str)>,
    pub path: &'a OsStr,
}

impl Process {
    pub fn spawn(command: &Command<'_>) -> io::Result<(Self, Pipes)> {
        let mut wrap = CommandWrap::with_new(&command.program, |process| {
            process
                .args(&command.args)
                .current_dir(&command.cwd)
                .env("PATH", command.path)
                .envs(command.env.iter().copied())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
        });
        wrap.wrap(KillOnDrop);
        #[cfg(unix)]
        wrap.wrap(process_wrap::tokio::ProcessGroup::leader());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            wrap.wrap(process_wrap::tokio::CreationFlags(CREATE_NO_WINDOW));
            wrap.wrap(process_wrap::tokio::JobObject);
        }
        let mut child = wrap.spawn()?;
        #[cfg(unix)]
        let group = {
            let id = child.id().and_then(|id| i32::try_from(id).ok());
            id.map(nix::unistd::Pid::from_raw)
        };
        let pipes = (
            child.stdin().take(),
            child.stdout().take(),
            child.stderr().take(),
        );
        let process = Self {
            child,
            #[cfg(unix)]
            group,
            is_gone: false,
        };
        let (Some(stdin), Some(stdout), Some(stderr)) = pipes else {
            return Err(io::Error::other("the server has no pipes"));
        };
        let pipes = Pipes {
            stdin,
            stdout,
            stderr,
        };
        Ok((process, pipes))
    }

    /// Its stdin is closed: waits until it ended, or ends it. Launchers such as `npx`
    /// may be gone while the server they started is not.
    pub async fn stop(mut self) {
        let ended = timeout(GRACE, self.child.wait()).await.is_ok();
        self.end_rest(ended).await;
        self.is_gone = true;
    }

    #[cfg(unix)]
    async fn end_rest(&mut self, mut ended: bool) {
        use nix::sys::signal::Signal;
        if !self.signal(Signal::SIGTERM) && ended {
            return;
        }
        let deadline = tokio::time::Instant::now() + TERM_GRACE;
        while tokio::time::Instant::now() < deadline {
            ended = ended || matches!(self.child.try_wait(), Ok(Some(_)));
            if ended && !self.signal(None) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        self.signal(Signal::SIGKILL);
        let _ = timeout(TERM_GRACE, self.child.wait()).await;
    }

    /// Whether any process of the group is there.
    #[cfg(unix)]
    fn signal(&self, signal: impl Into<Option<nix::sys::signal::Signal>>) -> bool {
        self.group.is_some_and(|group| {
            let sent = nix::sys::signal::killpg(group, signal);
            // macOS says so if only ended ones are left that nobody waited for.
            !matches!(
                sent,
                Err(nix::errno::Errno::ESRCH | nix::errno::Errno::EPERM)
            )
        })
    }

    /// The job waits for all processes, so `ended` is about the tree.
    #[cfg(windows)]
    async fn end_rest(&mut self, ended: bool) {
        if !ended {
            let _ = self.child.start_kill();
            let _ = timeout(TERM_GRACE, self.child.wait()).await;
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if !self.is_gone {
            let _ = self.child.start_kill();
        }
    }
}
