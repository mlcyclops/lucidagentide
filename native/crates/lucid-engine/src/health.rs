// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Asking an engine who it is: `GET /api/health` answers with the nonce its start gave it (ADR-0305).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt as _, Empty, Limited};
use hyper::body::{Body, Bytes};
use hyper::client::conn::http1::SendRequest;
use hyper::{Request, client, header};
use hyper_util::rt::TokioIo;
use lucid_base::port_guard::{HealthVerdict, health_verdict};
use tokio::net::TcpStream;
use tokio::time::timeout;

/// Windows takes about 2 s to say that nobody listens on a port.
const CONNECT_WAIT: Duration = Duration::from_secs(5);
/// The answer has about 60 bytes.
const ANSWER_MAX: usize = 4096;

/// What became of the question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Nobody took the connection.
    Nobody,
    /// Somebody may be there and did not answer in time.
    Silent,
    /// Somebody did, and this is what the answer says. No answer in HTTP counts as `NotReady`.
    Answered(HealthVerdict),
}

/// Who an engine must be: the port it expects in `Host`, and the nonce it was given.
#[derive(Debug, Clone)]
pub(crate) struct Identity {
    pub(crate) public_port: u16,
    pub(crate) nonce: Arc<str>,
}

/// Asks on a connection that stands. `None` when it ends without an answer.
pub(crate) async fn verdict<B: Body + 'static>(
    sender: &mut SendRequest<B>,
    nothing: B,
    who: &Identity,
) -> Option<HealthVerdict> {
    let request = Request::get("/api/health")
        .header(header::HOST, format!("127.0.0.1:{}", who.public_port))
        .body(nothing)
        .ok()?;
    let response = sender.send_request(request).await.ok()?;
    let ok = response.status().is_success();
    let body = Limited::new(response.into_body(), ANSWER_MAX);
    let body = body.collect().await.ok()?.to_bytes();
    let body = serde_json::from_slice(&body).ok();
    Some(health_verdict(&who.nonce, ok, body.as_ref()))
}

/// Asks whoever listens on `addr`, and waits for the answer no longer than `wait`.
pub(crate) async fn ask(addr: SocketAddr, who: &Identity, wait: Duration) -> Asked {
    match timeout(CONNECT_WAIT, TcpStream::connect(addr)).await {
        Err(_) => Asked::Silent,
        Ok(Err(_)) => Asked::Nobody,
        Ok(Ok(stream)) => timeout(wait, ask_on(stream, who))
            .await
            .unwrap_or(Asked::Silent),
    }
}

async fn ask_on(stream: TcpStream, who: &Identity) -> Asked {
    let handshake = client::conn::http1::handshake(TokioIo::new(stream)).await;
    let Ok((mut sender, connection)) = handshake else {
        return Asked::Answered(HealthVerdict::NotReady);
    };
    let answer = verdict(&mut sender, Empty::<Bytes>::new(), who);
    tokio::pin!(answer);
    // The connection has to be driven while the answer is read; its own end says nothing the answer does not.
    let answer = tokio::select! {
        answer = &mut answer => answer,
        _ = connection => answer.await,
    };
    Asked::Answered(answer.unwrap_or(HealthVerdict::NotReady))
}
