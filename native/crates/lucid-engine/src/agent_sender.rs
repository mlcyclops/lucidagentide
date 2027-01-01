// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Who sent a request of a route that an agent's tools call. The agent of the chat of this program is named by the
//! front door. Every other agent, a held lane's channel among them, only the TypeScript engine knows: it says whether
//! the request is one of its agents', and proves the answer to a lane (`desktop/lane_channel.ts`). Without that engine
//! there is no yes.

use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hyper::StatusCode;
use hyper::body::Bytes;
use hyper::header::{CACHE_CONTROL, CONTENT_TYPE, HeaderMap, HeaderName};
use lucid_features::browser_control::BrowserStatus;
use lucid_features::lanes::channel::{
    CHANNEL_MAC_HEADER, CHANNEL_NONCE_HEADER, CHANNEL_PROOF_HEADER, CHANNEL_TIME_HEADER,
};
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::internal::InternalCalls;
use crate::local::{Asked, Outcome};
use crate::log::log;

/// The headers that say who sent a request. No other one goes to the TypeScript engine.
const SAID_BY: [&str; 4] = [
    "x-lucid-token",
    CHANNEL_NONCE_HEADER,
    CHANNEL_TIME_HEADER,
    CHANNEL_MAC_HEADER,
];
/// Set by the front door alone, on a request of the chat's agent.
const CHAT_AGENT: &str = "x-lucid-agent";

/// The check of a sender. Blocks, so not on a thread of the runtime.
#[derive(Debug)]
pub struct Senders {
    calls: InternalCalls,
    runtime: Handle,
}

impl Senders {
    /// `runtime` serves the calls to the TypeScript engine.
    #[must_use]
    pub const fn new(calls: InternalCalls, runtime: Handle) -> Self {
        Self { calls, runtime }
    }

    /// One request to the TypeScript engine about its browser and preview state.
    ///
    /// # Errors
    /// Why it cannot be had.
    pub fn tell(&self, said: &Value) -> Result<Value, String> {
        self.runtime
            .block_on(self.calls.browser(said))
            .map_err(|e| e.to_string())
    }

    /// Tells the TypeScript engine the browser's status, on a task of its own: that engine can answer nothing for a
    /// while, and neither the window nor a waiting command waits for it. Of several that wait, the newest is sent.
    #[must_use]
    pub fn status_teller(&self) -> watch::Sender<BrowserStatus> {
        let (said, mut heard) = watch::channel(BrowserStatus::default());
        let calls = self.calls.clone();
        self.runtime.spawn(async move {
            while heard.changed().await.is_ok() {
                let told = json!({ "op": "status", "status": *heard.borrow_and_update() });
                if let Err(why) = calls.browser(&told).await {
                    log(format_args!(
                        "the list of processes does not know the browser: {why}"
                    ));
                }
            }
        });
        said
    }

    /// `answer` for a sender that is an agent of LUCID, and 403 for any other, before anything is done. `answer` gives
    /// [`Outcome::Data`] or [`Outcome::Status`].
    pub fn admit(
        &self,
        asked: &Asked<'_>,
        sent: &HeaderMap,
        body: &[u8],
        answer: impl FnOnce() -> Outcome,
    ) -> Outcome {
        if sent.get(CHAT_AGENT).is_some_and(|v| v == "chat") {
            return answer();
        }
        let mac = match self.known(asked, sent, body) {
            Ok(Some(mac)) => mac,
            Ok(None) => return answer(),
            Err(refused) => return refused,
        };
        self.proven(&mac, answer())
    }

    /// The MAC of a lane's request, which its answer is proven against; `None`: an agent that needs no proof.
    fn known(
        &self,
        asked: &Asked<'_>,
        sent: &HeaderMap,
        body: &[u8],
    ) -> Result<Option<String>, Outcome> {
        let headers: Map<String, Value> = SAID_BY
            .iter()
            .filter_map(|name| {
                let value = sent.get(*name)?.to_str().ok()?;
                Some(((*name).to_owned(), Value::from(value)))
            })
            .collect();
        let target = asked.query.map_or_else(
            || asked.path.to_owned(),
            |query| format!("{}?{query}", asked.path),
        );
        let said = json!({
            "op": "sender", "method": asked.method, "target": target, "headers": headers,
            "body": STANDARD.encode(body),
        });
        let forbidden = || Outcome::Status(StatusCode::FORBIDDEN, "forbidden".to_owned());
        let known = self.tell(&said).map_err(|why| {
            log(format_args!("a sender cannot be checked: {why}"));
            forbidden()
        })?;
        if known["ok"] != true {
            return Err(forbidden());
        }
        Ok(known["mac"].as_str().map(str::to_owned))
    }

    /// `outcome` with the proof a lane's side looks for before it believes it. Without one the lane refuses it.
    fn proven(&self, mac: &str, outcome: Outcome) -> Outcome {
        let (status, body, kind) = match outcome {
            Outcome::Data(body) => (StatusCode::OK, body, "application/json; charset=utf-8"),
            Outcome::Status(status, body) => {
                (status, Bytes::from(body), "application/json;charset=utf-8")
            }
            other => return other,
        };
        let digest = Sha256::digest(&body)
            .iter()
            .fold(String::new(), |mut hex, b| {
                let _ = write!(hex, "{b:02x}");
                hex
            });
        let said =
            json!({ "op": "prove", "mac": mac, "status": status.as_u16(), "digest": digest });
        let proof = self.tell(&said).unwrap_or_else(|why| {
            log(format_args!("an answer to a lane has no proof: {why}"));
            Value::Null
        });
        let mut headers = vec![
            (CONTENT_TYPE, kind.to_owned()),
            (CACHE_CONTROL, "no-store".to_owned()),
        ];
        if let Some(proof) = proof["proof"].as_str() {
            headers.push((
                HeaderName::from_static(CHANNEL_PROOF_HEADER),
                proof.to_owned(),
            ));
        }
        Outcome::File {
            status,
            headers,
            body,
        }
    }
}
