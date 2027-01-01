//! A server for the integration tests, over stdio.

use std::io::Cursor;
use std::time::Duration;

use rmcp::ServiceExt as _;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, BufReader};

#[path = "../common/mod.rs"]
mod common;

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    if has("--linger") {
        tokio::time::sleep(Duration::from_secs(300)).await;
        return;
    }
    if let Ok(secret) = std::env::var("ECHO_TOKEN") {
        eprintln!("started with {secret}");
    }
    if has("--crash") {
        eprintln!("cannot start");
        std::process::exit(1);
    }
    let mut stdin = BufReader::new(tokio::io::stdin());
    let mut first = String::new();
    if has("--exit-on-unknown") {
        stdin.read_line(&mut first).await.expect("a request");
        if !first.contains(r#""initialize""#) {
            std::process::exit(1);
        }
    }
    let stdin = Cursor::new(first.into_bytes()).chain(stdin);
    let server = common::Echo {
        is_old: has("--old") || has("--exit-on-unknown"),
        can_discover: has("--discover"),
        is_endless: has("--endless"),
        is_silent: has("--silent"),
        ..Default::default()
    };
    if let Ok(running) = server.serve((stdin, tokio::io::stdout())).await {
        let _ = running.waiting().await;
    }
    if has("--ignore-end") {
        #[cfg(unix)]
        let _term = {
            use tokio::signal::unix::{SignalKind, signal};
            signal(SignalKind::terminate()).expect("a handler")
        };
        tokio::time::sleep(Duration::from_secs(300)).await;
    }
}
