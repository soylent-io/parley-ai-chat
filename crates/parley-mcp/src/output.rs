//! What servers write to stderr: for the log and for the user.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use parley_core::mcp::ServerId;
use parley_core::text::shortened;
use tokio::io::{AsyncBufReadExt as _, AsyncRead, BufReader};

use crate::secrets::Secrets;

const KEPT_LINES: usize = 200;
/// In characters.
const MAX_LINE: usize = 500;
/// Of a line while it is read, in bytes: enough to find a secret at the cut.
const MAX_RAW: usize = 16 * 1024;

/// The last lines of one server.
#[derive(Default)]
pub(crate) struct Output {
    lines: Mutex<Lines>,
    on_line: Option<Box<dyn Fn() + Send + Sync>>,
}

#[derive(Default)]
struct Lines {
    kept: VecDeque<String>,
    /// `on_line` was called and nobody has read them since.
    is_told: bool,
}

impl Output {
    /// `on_line` is called for the first line since they were last read.
    pub fn new(on_line: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            lines: Mutex::default(),
            on_line: Some(Box::new(on_line)),
        }
    }

    pub fn push(&self, line: String) {
        let mut lines = self.lines();
        if lines.kept.len() == KEPT_LINES {
            lines.kept.pop_front();
        }
        lines.kept.push_back(line);
        let was_told = std::mem::replace(&mut lines.is_told, true);
        drop(lines);
        if let Some(on_line) = self.on_line.as_ref().filter(|_| !was_told) {
            on_line();
        }
    }

    pub fn read_all(&self) -> Vec<String> {
        let mut lines = self.lines();
        lines.is_told = false;
        lines.kept.iter().cloned().collect()
    }

    fn lines(&self) -> MutexGuard<'_, Lines> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads until the end.
    pub async fn read(&self, server: &ServerId, stderr: impl AsyncRead + Unpin, secrets: &Secrets) {
        let mut stderr = BufReader::new(stderr);
        while let Ok(Some(line)) = next_line(&mut stderr).await {
            let line = cut(&secrets.redact(&line));
            if !line.is_empty() {
                tracing::info!(target: "mcp", %server, "{line}");
                self.push(line);
            }
        }
    }
}

/// The start of the next line. `None` at the end.
async fn next_line(
    from: &mut BufReader<impl AsyncRead + Unpin>,
) -> std::io::Result<Option<String>> {
    let mut line = Vec::new();
    let mut is_any = false;
    loop {
        let chunk = from.fill_buf().await?;
        if chunk.is_empty() {
            break;
        }
        is_any = true;
        let end = chunk.iter().position(|&byte| byte == b'\n');
        let part = &chunk[..end.unwrap_or(chunk.len())];
        line.extend_from_slice(&part[..part.len().min(MAX_RAW - line.len())]);
        let read = end.map_or(chunk.len(), |end| end + 1);
        from.consume(read);
        if end.is_some() {
            break;
        }
    }
    Ok(is_any.then(|| String::from_utf8_lossy(&line).into_owned()))
}

/// Without the codes for colours and other control characters.
fn cut(line: &str) -> String {
    let mut shown = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.next_if_eq(&'[').is_some() {
                while chars.next_if(|c| !('@'..='~').contains(c)).is_some() {}
                chars.next();
            }
        } else if !c.is_control() || c == '\t' {
            shown.push(c);
        }
    }
    shortened(shown.trim_end(), MAX_LINE).into_owned()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    async fn read(text: &[u8], secret: &str) -> Vec<String> {
        let output = Output::default();
        let secrets = Secrets::new(BTreeMap::from([("A".into(), secret.into())]));
        output.read(&"s".into(), text, &secrets).await;
        output.read_all()
    }

    #[tokio::test]
    async fn lines_are_cut_and_redacted() {
        let text = b"start\r\n\n\x1b[31mtoken sk-1\x1b[0m\nlast \xff";
        let expected = ["start", "token ***", "last \u{fffd}"];
        assert_eq!(read(text, "sk-1").await, expected);

        let long = "ä".repeat(100_000) + "\nnext";
        let lines = read(long.as_bytes(), "sk-1").await;
        assert_eq!(lines, ["ä".repeat(MAX_LINE) + "…", "next".into()]);

        // A secret at the cut must not be shown in part.
        let text = "a".repeat(MAX_LINE - 2) + "sk-123456";
        let lines = read(text.as_bytes(), "sk-123456").await;
        assert!(!lines[0].contains("sk"), "{lines:?}");
    }

    #[tokio::test]
    async fn only_the_last_lines_are_kept() {
        let text = (0..300).map(|number| number.to_string());
        let text = text.collect::<Vec<_>>().join("\n") + "\n";
        let output = Output::default();
        let secrets = Secrets::default();
        output.read(&"s".into(), text.as_bytes(), &secrets).await;
        let lines = output.read_all();
        assert_eq!(lines.len(), KEPT_LINES);
        assert_eq!(lines[KEPT_LINES - 2..], ["298", "299"]);
    }
}
