// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the installer needs of the engine (`lucid_skills::plugins::install::InstallHost`): the gate and its records
//! as the group `skills` has them, the managed egress policy, the download, and the stop before a version switches.

use std::io::{self, Read};
use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt as _, Full};
use hyper::body::{Buf as _, Bytes, Incoming};
use hyper::header::{ACCEPT, CONTENT_LENGTH, USER_AGENT};
use hyper::{Request, Uri};
use lucid_policy::managed_config::{ManagedEgressPolicy, managed_policy_now};
use lucid_skills::host::{Block, GateDecision, SkillsHost as _};
use lucid_skills::plugins::install::{Fetched, InstallHost};
use lucid_updater::Web;
use tokio::runtime::Handle;
use tokio::time::{Instant, timeout_at};

use super::runtime::{PluginRuntime, StopBy};
use crate::skills::{RequestHost, SkillsHost};

/// The engine around the installer. Every call blocks: on a thread of the runtime that may.
pub(super) struct Host {
    pub(super) gate: Arc<SkillsHost>,
    pub(super) runtime: PluginRuntime,
}

impl InstallHost for Host {
    fn scan(&self, text: &str) -> Result<GateDecision, String> {
        RequestHost::new(Arc::clone(&self.gate)).scan(text)
    }

    fn record_block(&self, block: &Block) {
        RequestHost::new(Arc::clone(&self.gate)).record_block(block);
    }

    fn managed_egress(&self) -> Option<ManagedEgressPolicy> {
        managed_policy_now().policy.config()?.egress_policy()
    }

    fn fetch(&self, url: &str, timeout: Duration) -> Result<Fetched, String> {
        let uri: Uri = url.parse().map_err(|_| "not an address".to_owned())?;
        let request = Request::get(uri.clone())
            .header(USER_AGENT, "LUCID")
            .header(ACCEPT, "*/*")
            .body(Full::default())
            .map_err(|e| e.to_string())?;
        // The system's proxies and certificates. No redirect is followed and nothing of the user is sent.
        let web = Web::new().map_err(|e| e.to_string())?;
        let until = Instant::now() + timeout;
        let runtime = Handle::current();
        let answer = runtime
            .block_on(async { timeout_at(until, web.channel(&uri).send(request)).await })
            .map_err(|_| "it did not answer in time".to_owned())?
            .map_err(|e| e.to_string())?;
        let status = answer.status().as_u16();
        let content_length = answer
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let body: Box<dyn Read + Send> = Box::new(Download {
            runtime,
            body: answer.into_body(),
            chunk: Bytes::new(),
            until,
        });
        Ok(Fetched {
            status,
            content_length,
            body: Some(body),
        })
    }

    fn before_switch(&self, id: &str) -> Result<(), String> {
        Handle::current().block_on(self.runtime.stop(id, StopBy::Engine))
    }
}

/// A body read as a file is, given up at `until`.
struct Download {
    runtime: Handle,
    body: Incoming,
    chunk: Bytes,
    until: Instant,
}

impl Read for Download {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        while self.chunk.is_empty() {
            let (body, until) = (&mut self.body, self.until);
            let frame = self
                .runtime
                .block_on(async { timeout_at(until, body.frame()).await })
                .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))?;
            match frame {
                None => return Ok(0),
                Some(Err(e)) => return Err(io::Error::other(e)),
                Some(Ok(frame)) => self.chunk = frame.into_data().unwrap_or_default(),
            }
        }
        let n = into.len().min(self.chunk.len());
        into[..n].copy_from_slice(&self.chunk[..n]);
        self.chunk.advance(n);
        Ok(n)
    }
}
