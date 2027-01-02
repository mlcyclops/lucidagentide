// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `meetings`: the Meetings panel's routes of `desktop/dev.ts` (`/api/meetings`, `/detail`, `/pair`,
//! `/todo`), over [`lucid_vault::meetings_hub`], a client of the Meeting Hub on this machine.
//!
//! The Hub's bearer is held in memory here. It starts as the one the app handed over at the start; before each request
//! the vault's is taken by the rules of `desktop/vault_env.ts` ([`VaultEnv`]), so a pairing not yet stored stays.
//! No other group and no chat turn reads it. It is never logged and never put into an environment.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Bytes;
use hyper::{Method, Request, header};
use hyper_util::rt::TokioIo;
use lucid_features::vault_env::{EnvSettings, VaultEnv};
use lucid_session::util::js_number;
use lucid_vault::meetings_hub::{
    HubMethod, HubRequest, HubResponse, HubTransport, HubTransportError, MEETING_HUB_CRED_REF,
    MEETING_HUB_TOKEN_ENV, MeetingHub, MeetingsQuery,
};
use lucid_vault::secret_fallback::HostEnv;
use lucid_vault::vault_store::VaultStore;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::runtime::Handle;
use tokio::task::JoinSet;
use tokio::time::timeout;
use url::Url;

use crate::local::{Asked, Local, Outcome, body_json, js_string, truthy};
use crate::preview_files::loopback;

/// HTTP to the Hub: this machine only, no proxy, no redirect followed.
#[derive(Debug, Default)]
struct Loopback(OnceLock<Handle>);

impl HubTransport for Loopback {
    fn send(&self, request: &HubRequest) -> Result<HubResponse, HubTransportError> {
        let runtime = self.0.get().ok_or(HubTransportError)?;
        runtime
            .block_on(async { timeout(request.timeout, exchange(request)).await })
            .ok()
            .flatten()
            .ok_or(HubTransportError)
    }
}

async fn exchange(request: &HubRequest) -> Option<HubResponse> {
    let url = Url::parse(&request.url).ok()?;
    let addresses = loopback(&url).filter(|_| url.scheme() == "http")?;
    let stream = TcpStream::connect(&*addresses).await.ok()?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .ok()?;
    // Ends with this exchange, also when its time is up.
    let mut driver = JoinSet::new();
    driver.spawn(connection);
    let mut path = url.path().to_owned();
    if let Some(query) = url.query() {
        path.push('?');
        path.push_str(query);
    }
    let method = match request.method {
        HubMethod::Head => Method::HEAD,
        HubMethod::Get => Method::GET,
        HubMethod::Post => Method::POST,
    };
    let mut asked = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, url.authority());
    for (name, value) in &request.headers {
        asked = asked.header(*name, value);
    }
    let body = Full::new(Bytes::from(request.body.clone().unwrap_or_default()));
    let response = sender.send_request(asked.body(body).ok()?).await.ok()?;
    let status = response.status().as_u16();
    let body = Limited::new(response.into_body(), request.max_body);
    let body = body.collect().await.ok()?.to_bytes().to_vec();
    Some(HubResponse { status, body })
}

/// The Meetings panel.
pub struct Meetings {
    transport: Arc<Loopback>,
    hub: Arc<MeetingHub>,
    vault: VaultEnv,
}

impl fmt::Debug for Meetings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Meetings").finish_non_exhaustive()
    }
}

impl Meetings {
    /// `env` is the TypeScript engine's, `token` the Hub bearer this start was handed, "" for none.
    pub fn new(
        vault: Arc<VaultStore>,
        home: &Path,
        env: &HashMap<String, String>,
        token: &str,
    ) -> Self {
        let mut env = env.clone();
        env.remove(MEETING_HUB_TOKEN_ENV);
        let host = HostEnv {
            env,
            home: home.to_string_lossy().into_owned(),
            ..HostEnv::current()
        };
        let transport = Arc::new(Loopback::default());
        let client = Arc::<Loopback>::clone(&transport);
        let hub = Arc::new(MeetingHub::new(client, host.clone(), token));
        // No providers are handed to it, so it writes no file.
        let vault = VaultEnv::new(
            vault,
            Arc::clone(&hub),
            host,
            PathBuf::new(),
            EnvSettings::default,
        );
        Self {
            transport,
            hub,
            vault,
        }
    }
}

impl Local for Meetings {
    fn group(&self) -> &'static str {
        "meetings"
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        self.transport.0.get_or_init(Handle::current);
        self.vault.refresh();
        let body = || match body_json(body)? {
            Value::Null => Err(Outcome::failed(&"the body is null")),
            body => Ok(body),
        };
        let number = |name| asked.param(name).map(|v| js_number(&Value::from(v)));
        match asked.path {
            "/api/meetings" => Outcome::data(&self.hub.meetings_view(&MeetingsQuery {
                limit: number("limit"),
                offset: number("offset"),
                q: asked.param("q"),
            })),
            "/api/meetings/detail" => {
                let file = asked.param("file").unwrap_or_default();
                Outcome::data(&self.hub.meeting_detail(&file))
            }
            "/api/meetings/todo" => match body() {
                Ok(b) => Outcome::data(
                    &self
                        .hub
                        .mark_todo(&js_string(b.get("id")), truthy(b.get("done"))),
                ),
                Err(refused) => refused,
            },
            "/api/meetings/pair" => match body() {
                Ok(b) => {
                    let claim = self.hub.claim_pairing(&js_string(b.get("code")));
                    // The token goes back once, for the window to store in the vault.
                    Outcome::data(&json!({
                        "ok": claim.ok,
                        "error": claim.error,
                        "token": claim.token,
                        "vaultRef": MEETING_HUB_CRED_REF,
                    }))
                }
                Err(refused) => refused,
            },
            _ => Outcome::failed(&"not a path of this group"),
        }
    }
}
