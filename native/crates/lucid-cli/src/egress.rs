// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The mediated egress proxy of a contained start (`liveProxyStart` in `harness/launcher/lucid_acp.ts`), and
//! the audit line for what it refuses (`desktop/egress_audit.ts`, the file sink of `desktop/audit_export.ts`).
//!
//! The proxy runs in this program, not in omp. It never asks: only what the rules allow passes. When it
//! cannot be started the caller starts omp without a network.

use std::collections::HashSet;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use lucid_base::repo_root::join_path;
use lucid_policy::egress_proxy::{
    Bind, BlockAudit, EgressProxy, Options, ProxyEvent, block_audit, live_decide,
};
use lucid_policy::managed_config::managed_config;
use lucid_policy::network_whitelist::WhitelistContext;
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::repo::Env;
use crate::sandbox::SandboxProxy;

/// What the user reads when the proxy cannot be started, without the program's prefix and line end.
pub const NETWORK_OFF: &str =
    "mediated egress proxy unavailable \u{2014} running network-off (fail-closed, ADR-0166).";

/// The file the audit lines go to: `LUCID_AUDIT_PATH` when it is set, else `~/.omp/lucid-audit.jsonl`.
pub fn audit_path(env: &Env, home: &str) -> String {
    match env.get("LUCID_AUDIT_PATH").map(|p| p.trim()) {
        Some(given) if !given.is_empty() => given.to_owned(),
        _ => join_path(&[home, ".omp", "lucid-audit.jsonl"]),
    }
}

/// The name of this machine, empty when it cannot be read.
fn host_name() -> String {
    let read = std::fs::read_to_string("/proc/sys/kernel/hostname").ok();
    let asked = || {
        let out = std::process::Command::new("/bin/hostname").output().ok()?;
        String::from_utf8(out.stdout).ok()
    };
    read.or_else(asked)
        .map(|name| name.trim().to_owned())
        .unwrap_or_default()
}

/// One refused request as the audit trail's line: an OCSF Detection Finding, the fields and their order
/// those of `toOcsf` for an `egress` event that was blocked.
fn ocsf(audit: &BlockAudit, id: &str, ms: u64, host: &str, org: Option<&str>) -> Value {
    let mut device = json!({ "hostname": host });
    if let (Some(org), Some(fields)) = (org, device.as_object_mut()) {
        fields.insert("org".to_owned(), json!({ "name": org }));
    }
    json!({
        "category_uid": 2,
        "class_uid": 2004,
        "type_uid": 200_401,
        "activity_id": 1,
        "severity_id": 4,
        "status_id": 1,
        "disposition_id": 2,
        "time": ms,
        "message": audit.reason,
        "metadata": {
            "version": "1.1.0",
            "product": { "name": "LucidAgentIDE", "vendor_name": "TechLead 187 LLC", "feature": { "name": "security-gate" } },
            "uid": id,
            "log_name": "lucid-audit",
        },
        "finding_info": { "uid": id, "title": "egress:block", "types": [audit.kind] },
        "observables": [{ "name": "tool", "type": "Resource", "value": audit.tool }],
        "device": device,
        "unmapped": { "lucid_schema": 1, "category": "egress", "decision": "block" },
    })
}

/// Writes one audit line per refused host. A host is written once however often it is asked for, so a
/// program that asks in a loop does not fill the trail.
#[derive(Debug)]
pub struct AuditSink {
    /// The file, or `None` when the managed policy turns logging off.
    path: Option<String>,
    host: String,
    org: Option<String>,
    seen: Mutex<HashSet<String>>,
    count: AtomicU64,
}

impl AuditSink {
    /// A sink that appends to `path`; `None` writes nothing.
    pub fn new(path: Option<String>, org: Option<String>) -> Self {
        Self {
            path,
            host: host_name(),
            org,
            seen: Mutex::new(HashSet::new()),
            count: AtomicU64::new(0),
        }
    }

    /// The sink of this machine: the file of [`audit_path`], the organization of the managed policy, and
    /// nothing at all when that policy turns logging off.
    pub fn live(env: &Env, home: &str) -> Self {
        let config = managed_config().policy.config();
        let off = matches!(
            config.and_then(|c| c.get(&["logging", "enabled"])),
            Some(lucid_policy::json::Value::Bool(false))
        );
        let org = config.and_then(|c| c.org_name()).map(str::to_owned);
        Self::new((!off).then(|| audit_path(env, home)), org)
    }

    /// Takes one decision of the proxy. An allowed request and a host already written are passed over.
    /// A line that cannot be written changes nothing: the request stays refused.
    pub fn observe(&self, event: &ProxyEvent) {
        let Some(audit) = block_audit(event) else {
            return;
        };
        let new = self
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(audit.host.clone());
        let (true, Some(path)) = (new, self.path.as_deref()) else {
            return;
        };
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |t| u64::try_from(t.as_millis()).unwrap_or(u64::MAX));
        // Unique in this file: the time, this process and a count.
        let n = self.count.fetch_add(1, Ordering::Relaxed);
        let id = format!(
            "{:016x}",
            (ms << 22) | (u64::from(std::process::id() & 0x3ff) << 12) | (n & 0xfff)
        );
        let line = ocsf(&audit, &id, ms, &self.host, self.org.as_deref());
        let _ = append(path, &format!("{line}\n"));
    }
}

fn append(path: &str, line: &str) -> std::io::Result<()> {
    if let Some(folder) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(line.as_bytes())
}

/// A running proxy. Dropping it ends it.
#[derive(Debug)]
pub struct Mediated {
    /// What the sandbox steers the child with.
    pub sandbox: SandboxProxy,
    _proxy: EgressProxy,
}

/// Starts the proxy on `runtime` with the live rules, DNS on port 53 when that can be bound, and `sink`
/// told of every decision. `None` when it cannot be started: the caller then starts without a network.
/// The proxy serves while `runtime` runs, which it does while the child is waited for.
pub fn start(runtime: &Runtime, sink: Arc<AuditSink>) -> Option<Mediated> {
    let mut options = Options::new(live_decide(WhitelistContext::default()));
    options.on_event = Some(Arc::new(move |event| sink.observe(event)));
    let bind = Bind {
        dns_port: 53,
        ..Bind::default()
    };
    let proxy = runtime.block_on(EgressProxy::start(options, bind)).ok()?;
    let at = proxy.endpoint();
    // The proxy's `resolv.conf` is of use only when it answers on the port a resolver asks.
    let resolv_conf_path =
        (at.dns_port == 53).then(|| at.resolv_conf.to_string_lossy().into_owned());
    Some(Mediated {
        sandbox: SandboxProxy {
            http_proxy_url: at.http_proxy_url.clone(),
            resolv_conf_path,
        },
        _proxy: proxy,
    })
}

#[cfg(test)]
mod tests {
    use lucid_policy::egress_proxy::{Action, Channel, ProxyDecision};

    use super::*;

    fn event(channel: Channel, action: Action, host: &str) -> ProxyEvent {
        ProxyEvent {
            channel,
            decision: ProxyDecision {
                action,
                host: host.to_owned(),
                reason: "prompt-not-auto-allowed".to_owned(),
                via: None,
            },
        }
    }

    fn scratch(name: &str) -> String {
        let dir =
            std::env::temp_dir().join(format!("lucid-cli-egress-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("deep")
            .join("audit.jsonl")
            .to_string_lossy()
            .into_owned()
    }

    fn lines(path: &str) -> Vec<Value> {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        text.lines()
            .map(|l| serde_json::from_str(l).expect("a JSON line"))
            .collect()
    }

    #[test]
    fn the_audit_file_is_the_one_named_else_the_one_in_the_home_folder() {
        let named = Env::from([("LUCID_AUDIT_PATH".to_owned(), " /var/a.jsonl ".to_owned())]);
        assert_eq!(audit_path(&named, "/home/u"), "/var/a.jsonl");
        let blank = Env::from([("LUCID_AUDIT_PATH".to_owned(), "  ".to_owned())]);
        assert_eq!(
            audit_path(&blank, "/home/u"),
            "/home/u/.omp/lucid-audit.jsonl"
        );
        assert_eq!(
            audit_path(&Env::new(), "/home/u"),
            "/home/u/.omp/lucid-audit.jsonl"
        );
    }

    // desktop/egress_audit.test.ts: one event per refused host, none for an allowed request.
    #[test]
    fn a_refused_host_is_written_once_and_an_allowed_request_never() {
        let path = scratch("once");
        let sink = AuditSink::new(Some(path.clone()), Some("Acme".to_owned()));
        sink.observe(&event(Channel::Connect, Action::Allow, "ok.example"));
        assert_eq!(lines(&path), Vec::<Value>::new());
        for _ in 0..3 {
            sink.observe(&event(Channel::Dns, Action::Deny, "evil.example"));
        }
        sink.observe(&event(Channel::Connect, Action::Deny, "evil.example"));
        sink.observe(&event(Channel::Connect, Action::Deny, "other.example"));
        let written = lines(&path);
        assert_eq!(written.len(), 2, "{written:?}");
        let first = &written[0];
        assert_eq!(
            first["message"],
            "subprocess DNS to evil.example denied (prompt-not-auto-allowed)"
        );
        assert_eq!(first["finding_info"]["types"], json!(["dns_query_blocked"]));
        assert_eq!(first["finding_info"]["title"], "egress:block");
        assert_eq!(first["observables"][0]["value"], "subprocess-dns");
        assert_eq!(first["device"]["org"]["name"], "Acme");
        assert_eq!(first["disposition_id"], 2);
        assert_eq!(first["severity_id"], 4);
        assert_eq!(first["metadata"]["uid"], first["finding_info"]["uid"]);
        assert_ne!(first["metadata"]["uid"], written[1]["metadata"]["uid"]);
        assert_eq!(
            written[1]["finding_info"]["types"],
            json!(["subprocess_egress_blocked"])
        );
        assert!(
            first["time"]
                .as_u64()
                .is_some_and(|ms| ms > 1_700_000_000_000)
        );
        // The fields come in the order the TypeScript writes them.
        let keys: Vec<&str> = first
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "category_uid",
                "class_uid",
                "type_uid",
                "activity_id",
                "severity_id",
                "status_id",
                "disposition_id",
                "time",
                "message",
                "metadata",
                "finding_info",
                "observables",
                "device",
                "unmapped"
            ]
        );
    }

    #[test]
    fn a_sink_without_a_file_and_a_file_that_cannot_be_written_change_nothing() {
        AuditSink::new(None, None).observe(&event(Channel::Dns, Action::Deny, "evil.example"));
        let sink = AuditSink::new(Some("/proc/lucid-cli/no/audit.jsonl".to_owned()), None);
        sink.observe(&event(Channel::Dns, Action::Deny, "evil.example"));
    }

    #[test]
    fn the_started_proxy_names_a_loopback_address_and_its_resolv_conf_only_on_port_53() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let sink = Arc::new(AuditSink::new(None, None));
        let mediated = start(&rt, sink).expect("a loopback proxy starts");
        let url = &mediated.sandbox.http_proxy_url;
        assert!(url.starts_with("http://127.0.0.1:"), "{url}");
        // Port 53 needs a privilege a test run does not have; with it the file is named and is there.
        if let Some(file) = &mediated.sandbox.resolv_conf_path {
            assert!(std::path::Path::new(file).exists(), "{file}");
        }
    }
}
