// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The one proxy of a process (`ensureEgressProxy`, `runningEgressProxyUrl`, `stopEgressProxy` of
//! `harness/runs/egress_proxy.ts`) and the audit sink of `desktop/egress_audit.ts`.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::Mutex as StartLock;

use super::{Bind, BlockAudit, EgressProxy, Endpoint, Observer, Options, block_audit};

/// The proxy of this process. The lock is held for a whole start, so starts run one at a time.
static SHARED: StartLock<Option<EgressProxy>> = StartLock::const_new(None);

/// Starts the proxy of this process once and answers where it listens: the HTTP port, the DNS port and the
/// `resolv.conf` ([`Endpoint::resolv_conf_to_bind`] says whether to bind it). It decides by the live rules
/// ([`Options::live`]) and no others, and tells `on_event` of every decision. Callers that start together get the one
/// proxy, and `on_event` and `bind` of a later call are not used: the first caller's observer stays. A proxy whose
/// runtime ended is replaced. `None`: it could not be started, nothing stays bound, and the caller runs its child
/// without network.
///
/// The rules are not the caller's to choose ([`EgressProxy::start`] takes any, for a proxy of its own):
///
/// ```compile_fail
/// use lucid_policy::egress_proxy::{Bind, Decide, Options, ensure_egress_proxy};
/// fn start(rules: Decide) {
///     drop(ensure_egress_proxy(Options::new(rules), Bind::default()));
/// }
/// ```
pub async fn ensure_egress_proxy(on_event: Option<Observer>, bind: Bind) -> Option<Endpoint> {
    let mut shared = SHARED.lock().await;
    if let Some(proxy) = shared.as_ref().filter(|p| p.running()) {
        return Some(proxy.endpoint().clone());
    }
    if let Some(ended) = shared.take() {
        ended.stop().await;
    }
    let proxy = EgressProxy::start(Options::live(on_event), bind)
        .await
        .ok()?;
    let endpoint = proxy.endpoint().clone();
    *shared = Some(proxy);
    Some(endpoint)
}

/// The HTTP URL of the proxy of this process while it runs. Never starts one.
pub async fn running_egress_proxy_url() -> Option<String> {
    let shared = SHARED.lock().await;
    let proxy = shared.as_ref().filter(|p| p.running())?;
    Some(proxy.endpoint().http_proxy_url.clone())
}

/// Stops the proxy of this process and removes its `resolv.conf`; a launcher calls it before it exits.
pub async fn stop_egress_proxy() {
    if let Some(proxy) = SHARED.lock().await.take() {
        proxy.stop().await;
    }
}

/// An observer that hands `emit` the first refusal of each host, on either listener: one audit event per denied
/// host, however often a child asks again. Allowed requests are not reported. One sink per proxy: it remembers the
/// hosts it reported.
pub fn audit_sink(emit: impl Fn(&BlockAudit) + Send + Sync + 'static) -> Observer {
    let seen = Mutex::new(HashSet::new());
    Arc::new(move |event| {
        let Some(audit) = block_audit(event) else {
            return;
        };
        let first = seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(audit.host.clone());
        if first {
            emit(&audit);
        }
    })
}
