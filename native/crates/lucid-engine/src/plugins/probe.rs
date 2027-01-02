// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The health check of `desktop/plugins/runtime.ts`: a GET of the plugin's `healthPath` on the loopback, healthy
//! when the answer is 2xx. A redirect is followed only on the plugin's own origin.

use std::time::Duration;

use http_body_util::Empty;
use hyper::body::Bytes;
use hyper::header::{ACCEPT, HOST, LOCATION, USER_AGENT};
use hyper::{Request, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::TcpStream;
use url::Url;

/// How long one check may take.
const ONE: Duration = Duration::from_secs(2);
/// As many as `fetch` follows.
const REDIRECTS: usize = 20;

/// One GET of `url`: its status, and its `location` if it names one. The body is not read.
async fn get(url: &Url, port: u16) -> Option<(StatusCode, Option<String>)> {
    let target = &url[url::Position::BeforePath..url::Position::AfterQuery];
    let stream = TcpStream::connect(("127.0.0.1", port)).await.ok()?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .ok()?;
    let request = Request::get(target)
        .header(HOST, format!("127.0.0.1:{port}"))
        .header(ACCEPT, "*/*")
        .header(USER_AGENT, "lucid-engine")
        .body(Empty::<Bytes>::new())
        .ok()?;
    // The connection is driven only while its one answer is awaited, and closed with this function.
    let answer = sender.send_request(request);
    tokio::pin!(answer);
    let response = tokio::select! {
        biased;
        response = &mut answer => response,
        // It may end in the same turn in which it hands over the answer.
        _ = connection => answer.await,
    }
    .ok()?;
    let location = response.headers().get(LOCATION);
    let location = location.and_then(|v| v.to_str().ok()).map(str::to_owned);
    Some((response.status(), location))
}

async fn follow(port: u16, path: &str) -> Option<bool> {
    let mut url = Url::parse(&format!("http://127.0.0.1:{port}{path}")).ok()?;
    for _ in 0..=REDIRECTS {
        let (status, location) = get(&url, port).await?;
        let moved = matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308);
        let Some(location) = location.filter(|_| moved) else {
            return Some(status.is_success());
        };
        url = url.join(&location).ok()?;
        let own = matches!(url.host_str(), Some("127.0.0.1" | "localhost"));
        if url.scheme() != "http" || !own || url.port_or_known_default() != Some(port) {
            return Some(false);
        }
    }
    Some(false)
}

/// Whether `path` answers 2xx on the loopback `port` within two seconds.
pub(super) async fn healthy(port: u16, path: &str) -> bool {
    tokio::time::timeout(ONE, follow(port, path))
        .await
        .ok()
        .flatten()
        == Some(true)
}
