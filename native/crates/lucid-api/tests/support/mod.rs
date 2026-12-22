// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! An in-process fake engine: a raw HTTP/1.1 server on loopback that applies the engine's origin guard
//! (`desktop/origin_guard.ts` `isAllowedRequest`), records every request, and answers from a script.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// One step of a streamed answer.
#[derive(Debug, Clone)]
pub(crate) enum Step {
    /// One NDJSON line.
    Line(Value),
    /// Raw bytes as one chunk (torn lines, junk).
    Raw(String),
    /// Wait.
    Sleep(u64),
    /// Close the socket mid-body (no terminating chunk).
    Die,
}

/// The scripted answer to one request.
#[derive(Debug, Clone)]
pub(crate) enum Reply {
    /// A JSON body with a status.
    Json(u16, Value),
    /// A chunked NDJSON body; ends cleanly unless a step dies.
    Stream(Vec<Step>),
    /// Never send headers.
    HangHeaders,
    /// Close the socket without answering.
    Close,
}

/// One request the fake engine saw.
#[derive(Debug, Clone)]
pub(crate) struct Seen {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) headers: HashMap<String, String>,
    pub(crate) body: Value,
    pub(crate) allowed: bool,
}

pub(crate) struct Server {
    pub(crate) port: u16,
    pub(crate) seen: Arc<Mutex<Vec<Seen>>>,
}

type Handler = dyn Fn(&Seen) -> Reply + Send + Sync;

impl Server {
    pub(crate) async fn start(handler: impl Fn(&Seen) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("fake engine");
        let port = listener.local_addr().expect("fake engine").port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let handler: Arc<Handler> = Arc::new(handler);
        let log = Arc::clone(&seen);
        tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = listener.accept().await else {
                    return;
                };
                tokio::spawn(serve(sock, port, Arc::clone(&handler), Arc::clone(&log)));
            }
        });
        Self { port, seen }
    }

    pub(crate) fn paths(&self) -> Vec<String> {
        self.seen
            .lock()
            .expect("fake engine")
            .iter()
            .map(|s| s.path.clone())
            .collect()
    }

    pub(crate) fn count(&self, path: &str) -> usize {
        self.paths().iter().filter(|p| *p == path).count()
    }

    pub(crate) fn bodies(&self, path: &str) -> Vec<Value> {
        self.seen
            .lock()
            .expect("fake engine")
            .iter()
            .filter(|s| s.path == path)
            .map(|s| s.body.clone())
            .collect()
    }
}

/// `isAllowedRequest` from `desktop/origin_guard.ts`, checked against its golden cases in `tests/guard.rs`.
pub(crate) fn allowed(
    method: &str,
    host: Option<&str>,
    origin: Option<&str>,
    content_type: Option<&str>,
    port: u16,
) -> bool {
    let local = |a: &str| {
        ["localhost", "127.0.0.1", "[::1]"]
            .iter()
            .any(|h| format!("{h}:{port}") == a)
    };
    let Some(host) = host.filter(|h| !h.is_empty()) else {
        return false;
    };
    if !local(&host.to_lowercase()) {
        return false;
    }
    if ["GET", "HEAD", "OPTIONS"].contains(&method.to_uppercase().as_str()) {
        return true;
    }
    let origin_ok = match origin.filter(|o| !o.is_empty()) {
        None => true,
        Some(o) => o
            .split_once("://")
            .filter(|(scheme, _)| {
                !scheme.is_empty()
                    && scheme
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
                    && !scheme.contains(' ')
            })
            .map(|(_, rest)| rest.split('/').next().unwrap_or_default().to_lowercase())
            .is_some_and(|authority| !authority.contains(' ') && local(&authority)),
    };
    origin_ok
        && content_type
            .unwrap_or_default()
            .to_lowercase()
            .contains("application/json")
}

async fn serve(mut sock: TcpStream, port: u16, handler: Arc<Handler>, log: Arc<Mutex<Vec<Seen>>>) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        match sock.read(&mut tmp).await {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let method = first.next().unwrap_or_default().to_owned();
    let path = first.next().unwrap_or_default().to_owned();
    let headers: HashMap<String, String> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_owned()))
        .collect();
    let len: usize = headers
        .get("content-length")
        .and_then(|l| l.parse().ok())
        .unwrap_or(0);
    while buf.len() < head_end + len {
        match sock.read(&mut tmp).await {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
        }
    }
    let body = serde_json::from_slice(&buf[head_end..head_end + len]).unwrap_or(Value::Null);
    let ok = allowed(
        &method,
        headers.get("host").map(String::as_str),
        headers.get("origin").map(String::as_str),
        headers.get("content-type").map(String::as_str),
        port,
    );
    let seen = Seen {
        method,
        path,
        headers,
        body,
        allowed: ok,
    };
    log.lock().expect("fake engine").push(seen.clone());
    if !ok {
        let _ = sock.write_all(b"HTTP/1.1 403 Forbidden\r\ncontent-length: 9\r\nconnection: close\r\n\r\nforbidden").await;
        return;
    }
    match handler(&seen) {
        Reply::Json(status, v) => {
            let b = v.to_string();
            let msg = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{b}",
                b.len()
            );
            let _ = sock.write_all(msg.as_bytes()).await;
        }
        Reply::HangHeaders => tokio::time::sleep(Duration::from_secs(30)).await,
        Reply::Close => {}
        Reply::Stream(steps) => {
            if sock.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n").await.is_err() {
                return;
            }
            for step in steps {
                let data = match step {
                    Step::Line(v) => format!("{v}\n"),
                    Step::Raw(s) => s,
                    Step::Sleep(ms) => {
                        tokio::time::sleep(Duration::from_millis(ms)).await;
                        continue;
                    }
                    Step::Die => return,
                };
                if sock
                    .write_all(format!("{:x}\r\n{data}\r\n", data.len()).as_bytes())
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = sock.flush().await;
            }
            let _ = sock.write_all(b"0\r\n\r\n").await;
        }
    }
    let _ = sock.shutdown().await;
}
