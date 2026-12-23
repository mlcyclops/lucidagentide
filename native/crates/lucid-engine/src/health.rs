// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Asking an engine who it is: `GET /api/health` answers with the nonce its start gave it (ADR-0305).

use std::net::SocketAddr;

use http_body_util::{BodyExt as _, Empty, Limited};
use hyper::body::Bytes;
use hyper::{Request, client, header};
use hyper_util::rt::TokioIo;
use lucid_base::port_guard::{HealthVerdict, health_verdict};
use tokio::net::TcpStream;

/// The answer has about 60 bytes.
const ANSWER_MAX: usize = 4096;

/// What became of the question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Nobody took the connection.
    Nobody,
    /// Somebody did, and this is what the answer says. No answer in HTTP counts as `NotReady`.
    Answered(HealthVerdict),
}

/// Asks whoever listens on `addr` whether it is the engine that was given `nonce`. `public_port` is the port that
/// engine expects in `Host`. It waits for as long as the other side does; the caller sets the limit.
pub(crate) async fn ask(addr: SocketAddr, public_port: u16, nonce: &str) -> Asked {
    let Ok(stream) = TcpStream::connect(addr).await else {
        return Asked::Nobody;
    };
    let answer = async {
        let (mut sender, connection) =
            client::conn::http1::handshake::<_, Empty<Bytes>>(TokioIo::new(stream))
                .await
                .ok()?;
        let request = Request::get("/api/health")
            .header(header::HOST, format!("127.0.0.1:{public_port}"))
            .body(Empty::new())
            .ok()?;
        let read = async {
            let response = sender.send_request(request).await.ok()?;
            let ok = response.status().is_success();
            let body = Limited::new(response.into_body(), ANSWER_MAX);
            let body = body.collect().await.ok()?.to_bytes();
            Some(health_verdict(
                nonce,
                ok,
                serde_json::from_slice(&body).ok().as_ref(),
            ))
        };
        tokio::pin!(read);
        // The connection has to be driven while the answer is read; its own end says nothing the answer does not.
        tokio::select! {
            verdict = &mut read => verdict,
            _ = connection => read.await,
        }
    };
    Asked::Answered(answer.await.unwrap_or(HealthVerdict::NotReady))
}
