// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `net-status`: `/api/net-status`, the network indicator's probe (`desktop/net_probe.ts`, ADR-0423). A `HEAD`
//! is timed to the host the model's turns travel to and the last answers are summed up. A request that names no model is
//! lent to the TypeScript engine, which alone knows the chat's.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use http_body_util::Full;
use hyper::body::Bytes;
use hyper::header::{ACCEPT, USER_AGENT};
use hyper::{Request, Uri};
use lucid_base::net_status::{
    NET_WINDOW, NetSample, ProbeOpts, host_of, probe_target_for, summarize_net,
};
use lucid_updater::{Channel, Web};
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::time::timeout;

use crate::local::{Asked, Local, Outcome};
use crate::log::log;

/// A probe that has not answered in this long is a failed sample.
const PROBE_TIMEOUT: Duration = Duration::from_secs(4);
/// The least time between two probes; a request inside it reads the last summary.
const MIN_GAP: Duration = Duration::from_millis(2_500);
/// `desktop/asksage.ts`.
const ASKSAGE_BASE: &str = "https://api.civ.asksage.ai/server";

/// This program's client for what it asks of the network itself: the system's certificates and proxies, made at the
/// first use.
#[must_use]
pub fn system_web() -> Option<&'static Web> {
    static WEB: LazyLock<Option<Web>> = LazyLock::new(|| {
        Web::new()
            .map_err(|e| log(format_args!("nothing is asked over the network: {e}")))
            .ok()
    });
    WEB.as_ref()
}

/// The samples of one target.
#[derive(Debug, Default)]
struct Window {
    url: String,
    /// The open way to it, so that a later probe times the wire and not a new handshake, as bun's `fetch` does.
    channel: Option<Channel>,
    samples: Vec<NetSample>,
    probed: Option<Instant>,
}

/// The network probe.
#[derive(Debug)]
pub struct NetStatus {
    /// `LUCID_NET_PROBE_URL`, the operator's target.
    pinned: Option<String>,
    /// `ASKSAGE_BASE_URL`.
    asksage: Option<String>,
    /// The settings file, which names the `AskSage` gateway.
    settings: PathBuf,
    web: fn() -> Option<&'static Web>,
    window: Mutex<Window>,
}

impl NetStatus {
    /// The probe for an engine with the environment `env` and the settings file `settings`, over the client `web`
    /// gives ([`system_web`]).
    #[must_use]
    pub fn new(
        env: &HashMap<String, String>,
        settings: PathBuf,
        web: fn() -> Option<&'static Web>,
    ) -> Self {
        Self {
            pinned: env.get("LUCID_NET_PROBE_URL").cloned(),
            asksage: env.get("ASKSAGE_BASE_URL").cloned(),
            settings,
            web,
            window: Mutex::default(),
        }
    }

    /// `asksageConfig().base`: the settings' gateway, else the environment's, else the civil one.
    fn asksage_base(&self) -> String {
        let saved = std::fs::read(&self.settings)
            .ok()
            .and_then(|text| serde_json::from_slice::<Value>(&text).ok())
            .and_then(|s| s.get("asksageBaseUrl")?.as_str().map(str::to_owned));
        let base = saved.or_else(|| self.asksage.clone());
        base.as_deref()
            .unwrap_or(ASKSAGE_BASE)
            .trim_end_matches('/')
            .to_owned()
    }

    fn target(&self, model: &str) -> String {
        let asksage = model
            .to_lowercase()
            .contains("asksage")
            .then(|| self.asksage_base());
        let opts = ProbeOpts {
            override_url: self.pinned.as_deref(),
            asksage_base: asksage.as_deref(),
        };
        probe_target_for(model, opts).to_owned()
    }

    /// One timed `HEAD`; `None` when nothing answered. Any answer counts, a refusal too.
    fn probe(&self, window: &mut Window) -> Option<f64> {
        let url: Uri = window.url.parse().ok()?;
        url.host()?;
        let web = (self.web)()?;
        let channel = window.channel.get_or_insert_with(|| web.channel(&url));
        let request = Request::head(url)
            .header(USER_AGENT, "LUCID")
            .header(ACCEPT, "*/*")
            .body(Full::<Bytes>::default())
            .ok()?;
        let started = Instant::now();
        let answered = Handle::current()
            .block_on(async { timeout(PROBE_TIMEOUT, channel.send(request)).await });
        matches!(answered, Ok(Ok(_))).then(|| (started.elapsed().as_secs_f64() * 1000.0).round())
    }
}

impl Local for NetStatus {
    fn group(&self) -> &'static str {
        "net-status"
    }

    fn takes(&self, asked: &Asked<'_>) -> bool {
        asked.param("model").is_some_and(|m| !m.is_empty())
    }

    fn answer(&self, asked: &Asked<'_>, _body: &[u8]) -> Outcome {
        let url = self.target(&asked.param("model").unwrap_or_default());
        // Held over the probe, so requests that come together probe once.
        let mut window = self.window.lock().unwrap_or_else(PoisonError::into_inner);
        if url != window.url {
            // The old host's times say nothing about this one.
            *window = Window {
                url,
                ..Window::default()
            };
        }
        if window.probed.is_none_or(|at| at.elapsed() >= MIN_GAP) {
            let ms = self.probe(&mut window);
            window.probed = Some(Instant::now());
            let at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |d| (d.as_secs_f64() * 1000.0).floor());
            window.samples.push(NetSample {
                at,
                ok: ms.is_some(),
                ms,
            });
            let over = window.samples.len().saturating_sub(NET_WINDOW);
            window.samples.drain(..over);
        }
        Outcome::data(&summarize_net(&window.samples, &host_of(&window.url)).to_json())
    }
}
