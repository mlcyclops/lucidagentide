// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Asking an engine who it is: `GET /api/health` answers with the nonce its start gave it (ADR-0305), and to a question
//! with a challenge with its proof ([`crate::proof`]).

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
use crate::proof::{CHALLENGE_HEADER, Secret, random_hex};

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

/// Who an engine must be.
#[derive(Debug, Clone)]
pub struct Identity {
    /// The port it expects in `Host`.
    pub public_port: u16,
    /// The nonce it was given, for everybody to read.
    pub nonce: Arc<str>,
    /// What it proves itself with. `None` for the engine of an earlier start, which is sent nothing but the question.
    pub secret: Option<Secret>,
}

/// Asks on a connection that stands. `None` when it ends without an answer.
pub(crate) async fn verdict<B: Body + 'static>(
    sender: &mut SendRequest<B>,
    nothing: B,
    who: &Identity,
) -> Option<HealthVerdict> {
    let (verdict, _) = answer(sender, nothing, who).await?;
    Some(verdict)
}

/// The verdict and the answer it is about.
async fn answer<B: Body + 'static>(
    sender: &mut SendRequest<B>,
    nothing: B,
    who: &Identity,
) -> Option<(HealthVerdict, serde_json::Value)> {
    let mut request =
        Request::get("/api/health").header(header::HOST, format!("127.0.0.1:{}", who.public_port));
    let asked = match &who.secret {
        Some(secret) => Some((secret, random_hex::<32>().ok()?)),
        None => None,
    };
    if let Some((_, challenge)) = &asked {
        request = request.header(CHALLENGE_HEADER, challenge);
    }
    let request = request.body(nothing).ok()?;
    let response = sender.send_request(request).await.ok()?;
    let ok = response.status().is_success();
    let body = Limited::new(response.into_body(), ANSWER_MAX);
    let body = body.collect().await.ok()?.to_bytes();
    let body: Option<serde_json::Value> = serde_json::from_slice(&body).ok();
    let verdict = health_verdict(&who.nonce, ok, body.as_ref());
    let body = body.unwrap_or_default();
    let proven = asked.is_none_or(|(secret, challenge)| {
        let answer = body["proof"].as_str();
        answer.is_some_and(|answer| secret.proves(&challenge, answer))
    });
    let verdict = if verdict == HealthVerdict::Ours && !proven {
        HealthVerdict::ForeignWrongNonce
    } else {
        verdict
    };
    Some((verdict, body))
}

/// Asks whoever listens at `place`, or only process `pid`, and waits for the answer no longer than `wait`.
pub(crate) async fn ask(place: &Place, pid: Option<u32>, who: &Identity, wait: Duration) -> Asked {
    ask_groups(place, pid, who, wait).await.0
}

/// [`ask`], and the groups whose locks the engine says it holds.
pub(crate) async fn ask_groups(
    place: &Place,
    pid: Option<u32>,
    who: &Identity,
    wait: Duration,
) -> (Asked, Vec<String>) {
    let nothing = |asked| (asked, Vec::new());
    match timeout(CONNECT_WAIT, link::connect(place)).await {
        Err(_) => nothing(Asked::Silent),
        Ok(Err(_)) => nothing(Asked::Nobody),
        Ok(Ok((_, listener))) if pid.is_some() && pid != listener => nothing(Asked::Another),
        Ok(Ok((stream, _))) => timeout(wait, ask_on(stream, who))
            .await
            .unwrap_or_else(|_| nothing(Asked::Silent)),
    }
}

async fn ask_on(stream: Stream, who: &Identity) -> (Asked, Vec<String>) {
    let handshake = client::conn::http1::handshake(TokioIo::new(stream)).await;
    let Ok((mut sender, connection)) = handshake else {
        return (Asked::Answered(HealthVerdict::NotReady), Vec::new());
    };
    let answer = answer(&mut sender, Empty::<Bytes>::new(), who);
    tokio::pin!(answer);
    // The connection has to be driven while the answer is read; its own end says nothing the answer does not.
    let answer = tokio::select! {
        answer = &mut answer => answer,
        _ = connection => answer.await,
    };
    let (verdict, mut body) = answer.unwrap_or((HealthVerdict::NotReady, serde_json::Value::Null));
    let holds = body.get_mut("holds").map(serde_json::Value::take);
    let holds = holds.and_then(|holds| serde_json::from_value(holds).ok());
    (Asked::Answered(verdict), holds.unwrap_or_default())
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
            secret: None,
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
