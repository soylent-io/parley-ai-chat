//! One-shot HTTP listener on the loopback interface for browser sign-in.

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

/// Browsers open connections ahead of time and may never use them.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REQUEST: usize = 16 * 1024;

/// Where browsers bring what a sign-in gave.
pub const CALLBACK_PATH: &str = "/callback";
pub const SIGNED_IN_PAGE: &str = "<!DOCTYPE html><meta charset=\"utf-8\"><title>Parley</title>\
    <p>Signed in. You can close this tab and return to Parley.</p>";
pub const NOT_FOUND_PAGE: &str = "Not found";

pub struct Loopback {
    v4: TcpListener,
    /// Browsers may resolve `localhost` to `::1`.
    v6: Option<TcpListener>,
    port: u16,
}

impl Loopback {
    /// Listens on a free port of `127.0.0.1` and, where available, `[::1]`.
    pub async fn bind() -> io::Result<Self> {
        let mut attempts = 10;
        loop {
            let v4 = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
            let port = v4.local_addr()?.port();
            let v6 = match TcpListener::bind((Ipv6Addr::LOCALHOST, port)).await {
                Ok(v6) => Some(v6),
                // The browser would reach another program: take another port.
                Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
                    attempts -= 1;
                    if attempts == 0 {
                        return Err(e);
                    }
                    continue;
                }
                // No IPv6.
                Err(_) => None,
            };
            return Ok(Self { v4, v6, port });
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Passes the path and query of each GET request to `accept` until it
    /// returns a value; that request is answered with `page` (HTML), others with
    /// 404 and the returned HTML. Dropping the future closes the listener.
    pub async fn wait_for<T>(
        self,
        page: &str,
        accept: impl Fn(&str) -> Result<T, &'static str>,
    ) -> T {
        let (value, browser) = self.wait_to_answer(accept).await;
        browser.answer(page).await;
        value
    }

    /// Like [`Self::wait_for`], but the caller answers the accepted request.
    pub async fn wait_to_answer<T>(
        self,
        accept: impl Fn(&str) -> Result<T, &'static str>,
    ) -> (T, Browser) {
        let mut requests = JoinSet::<Option<(TcpStream, String)>>::new();
        loop {
            let accepted = tokio::select! {
                accepted = self.v4.accept() => accepted,
                accepted = accept_v6(self.v6.as_ref()) => accepted,
                Some(request) = requests.join_next() => {
                    let Ok(Some((stream, target))) = request else { continue };
                    match accept(&target) {
                        Ok(value) => return (value, Browser(stream)),
                        Err(page) => {
                            respond(stream, "404 Not Found", page).await;
                            continue;
                        }
                    }
                }
            };
            let stream = match accepted {
                Ok((stream, _)) => stream,
                // Usually only that connection, e.g. reset by the browser.
                Err(error) => {
                    tracing::warn!(%error, "cannot accept a connection");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            requests.spawn(async {
                tokio::time::timeout(REQUEST_TIMEOUT, read_target(stream))
                    .await
                    .ok()
                    .flatten()
            });
        }
    }
}

/// Waits for the answer to its request.
pub struct Browser(TcpStream);

impl Browser {
    /// `page`: HTML.
    pub async fn answer(self, page: &str) {
        respond(self.0, "200 OK", page).await;
    }
}

async fn accept_v6(
    listener: Option<&TcpListener>,
) -> io::Result<(TcpStream, std::net::SocketAddr)> {
    match listener {
        Some(listener) => listener.accept().await,
        None => std::future::pending().await,
    }
}

/// Reads the request head; `None` if it is not a GET request.
async fn read_target(mut stream: TcpStream) -> Option<(TcpStream, String)> {
    let mut head = Vec::new();
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        if head.len() > MAX_REQUEST || stream.read_buf(&mut head).await.ok()? == 0 {
            return None;
        }
    }
    let line = std::str::from_utf8(&head).ok()?.lines().next()?;
    let mut words = line.split(' ');
    let target = words
        .next()
        .filter(|method| *method == "GET")
        .and_then(|_| words.next())?
        .to_owned();
    Some((stream, target))
}

/// A browser that is gone does not matter.
async fn respond(mut stream: TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let send = async {
        stream.write_all(response.as_bytes()).await?;
        stream.shutdown().await
    };
    let _ = tokio::time::timeout(Duration::from_secs(5), send).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn get(port: u16, target: &str) -> String {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        let request = format!("GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        response
    }

    #[tokio::test]
    async fn waits_for_the_accepted_request() {
        let loopback = Loopback::bind().await.unwrap();
        let port = loopback.port();
        let accept = |target: &str| (target == "/ok?a=1").then_some(7).ok_or("other");
        let waiting = tokio::spawn(loopback.wait_for("done", accept));

        // An idle connection must not block the others.
        let _idle = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        for other in ["/favicon.ico", "/ok?a=2"] {
            let response = get(port, other).await;
            assert!(response.starts_with("HTTP/1.1 404"), "{response}");
            assert!(response.ends_with("\r\n\r\nother"), "{response}");
        }
        assert!(!waiting.is_finished());

        let response = get(port, "/ok?a=1").await;
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(response.ends_with("\r\n\r\ndone"), "{response}");
        assert_eq!(waiting.await.unwrap(), 7);
        assert!(
            TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn the_browser_can_be_answered_later() {
        let loopback = Loopback::bind().await.unwrap();
        let port = loopback.port();
        let waiting = loopback.wait_to_answer(|_| Ok(()));
        let answered = async {
            let ((), browser) = waiting.await;
            // Nobody else is served meanwhile.
            let other = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await;
            assert!(other.is_err());
            browser.answer("signed in").await;
        };
        let (response, ()) = tokio::join!(get(port, "/"), answered);
        assert!(response.ends_with("\r\n\r\nsigned in"), "{response}");
    }

    #[tokio::test]
    async fn dropping_the_wait_closes_the_port() {
        let loopback = Loopback::bind().await.unwrap();
        let port = loopback.port();
        let wait = loopback.wait_for("done", |_| Err::<(), _>(""));
        let timed_out = tokio::time::timeout(Duration::from_millis(50), wait).await;
        assert!(timed_out.is_err());
        assert!(
            TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .is_err()
        );
    }
}
