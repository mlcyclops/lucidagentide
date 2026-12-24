// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Asking an engine who it is: `GET /api/health` answers with the nonce its start gave it (ADR-0305).

use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt as _, Empty, Limited};
use hyper::body::{Body, Bytes};
use hyper::client::conn::http1::SendRequest;
use hyper::{Request, client, header};
use hyper_util::rt::TokioIo;
use lucid_base::port_guard::{HealthVerdict, health_verdict};
use tokio::time::timeout;

use crate::link::{self, Place, Stream};

/// An engine whose queue is full.
const CONNECT_WAIT: Duration = Duration::from_secs(5);
/// The answer has about 60 bytes.
const ANSWER_MAX: usize = 4096;

/// What became of the question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Nobody took the connection.
    Nobody,
    /// Another process than the one that was asked for listens there. It was sent nothing.
    Another,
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
async fn verdict<B: Body + 'static>(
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

/// Asks whoever listens at `place`, or only process `pid`, and waits for the answer no longer than `wait`.
pub(crate) async fn ask(place: &Place, pid: Option<u32>, who: &Identity, wait: Duration) -> Asked {
    match timeout(CONNECT_WAIT, link::connect(place)).await {
        Err(_) => Asked::Silent,
        Ok(Err(_)) => Asked::Nobody,
        Ok(Ok((_, listener))) if pid.is_some() && pid != listener => Asked::Another,
        Ok(Ok((stream, _))) => timeout(wait, ask_on(stream, who))
            .await
            .unwrap_or(Asked::Silent),
    }
}

async fn ask_on(stream: Stream, who: &Identity) -> Asked {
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_the_process_that_is_asked_for_gets_the_question() {
        let file = std::env::temp_dir().join(format!("lh-{}.sock", std::process::id()));
        let listener = tokio::net::UnixListener::bind(&file).expect("binds");
        let who = Identity {
            public_port: 1,
            nonce: "n".into(),
        };
        let place = Place::Socket(file.as_path().into());
        let own = std::process::id();
        for (pid, asked) in [(own + 1, Asked::Another), (own, Asked::Silent)] {
            let wait = Duration::from_millis(100);
            assert_eq!(ask(&place, Some(pid), &who, wait).await, asked);
            let (mut stream, _) = listener.accept().await.expect("a connection");
            let mut got = Vec::new();
            let read = tokio::io::AsyncReadExt::read_to_end(&mut stream, &mut got).await;
            read.expect("it is closed");
            assert_eq!(got.is_empty(), asked == Asked::Another, "{asked:?}");
        }
        std::fs::remove_file(&file).expect("it is ours");
    }
}
