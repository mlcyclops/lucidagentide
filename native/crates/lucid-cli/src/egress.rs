// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The mediated egress proxy of a contained start (`liveProxyStart` in `harness/launcher/lucid_acp.ts`), and
//! the audit line for what it refuses (`desktop/egress_audit.ts`, the file sink of `desktop/audit_export.ts`).
//!
//! The proxy runs in this program, not in omp. It never asks: only what the rules allow passes. When it
//! cannot be started the caller starts omp without a network.

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lucid_base::repo_root::join_path;
use lucid_policy::egress_proxy::{
    Bind, BlockAudit, audit_sink, ensure_egress_proxy, stop_egress_proxy,
};
use lucid_policy::managed_config::managed_config;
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
    // A rooted path such as /bin/hostname would be looked up on the current drive of Windows.
    if cfg!(windows) {
        return std::env::var("COMPUTERNAME").unwrap_or_default();
    }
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

/// The audit file: one line per refused host. The proxy reports a host once however often it is asked
/// for, so a program that asks in a loop does not fill the file.
#[derive(Debug)]
pub struct AuditFile {
    /// The file, or `None` when the managed policy turns logging off.
    path: Option<String>,
    host: String,
    org: Option<String>,
    count: AtomicU64,
}

impl AuditFile {
    /// A file at `path`; `None` writes nothing.
    pub fn new(path: Option<String>, org: Option<String>) -> Self {
        Self {
            path,
            host: host_name(),
            org,
            count: AtomicU64::new(0),
        }
    }

    /// The file of this machine: the one of [`audit_path`], the organization of the managed policy, and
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

    /// Appends the line of one refusal. A line that cannot be written changes nothing: the request stays
    /// refused.
    pub fn write(&self, audit: &BlockAudit) {
        let Some(path) = self.path.as_deref() else {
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
        let line = ocsf(audit, &id, ms, &self.host, self.org.as_deref());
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

/// Starts the proxy of this process on `runtime` with the live rules, DNS on port 53 when that can be
/// bound, and the first refusal of each host written to `file`. `None` when it cannot be started: the
/// caller then starts without a network. The proxy serves while `runtime` runs, which it does while the
/// child is waited for.
pub fn start(runtime: &Runtime, file: AuditFile) -> Option<SandboxProxy> {
    let on_event = Some(audit_sink(move |audit| file.write(audit)));
    let bind = Bind {
        dns_port: 53,
        ..Bind::default()
    };
    let at = runtime.block_on(ensure_egress_proxy(on_event, bind))?;
    Some(SandboxProxy {
        // The proxy's `resolv.conf` is of use only when it answers on the port a resolver asks.
        resolv_conf_path: at
            .resolv_conf_to_bind()
            .map(|file| file.to_string_lossy().into_owned()),
        http_proxy_url: at.http_proxy_url,
    })
}

/// Ends the proxy of this process and removes its `resolv.conf`.
pub fn stop(runtime: &Runtime) {
    runtime.block_on(stop_egress_proxy());
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use lucid_policy::egress_proxy::{Action, Channel, ProxyDecision, ProxyEvent, block_audit};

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
        let file = dir.join("deep").join("audit.jsonl");
        file.to_string_lossy().into_owned()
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
        let own = "/home/u/.omp/lucid-audit.jsonl";
        assert_eq!(audit_path(&blank, "/home/u"), own);
        assert_eq!(audit_path(&Env::new(), "/home/u"), own);
    }

    // desktop/egress_audit.test.ts: one event per refused host, none for an allowed request.
    #[test]
    fn a_refused_host_is_written_once_and_an_allowed_request_never() {
        let path = scratch("once");
        let file = AuditFile::new(Some(path.clone()), Some("Acme".to_owned()));
        let sink = audit_sink(move |audit| file.write(audit));
        sink(&event(Channel::Connect, Action::Allow, "ok.example"));
        assert_eq!(lines(&path), Vec::<Value>::new());
        for _ in 0..3 {
            sink(&event(Channel::Dns, Action::Deny, "evil.example"));
        }
        sink(&event(Channel::Connect, Action::Deny, "evil.example"));
        sink(&event(Channel::Connect, Action::Deny, "other.example"));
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
    fn no_file_and_a_file_that_cannot_be_written_change_nothing() {
        let refused = block_audit(&event(Channel::Dns, Action::Deny, "evil.example"));
        let refused = refused.expect("a refusal");
        AuditFile::new(None, None).write(&refused);
        AuditFile::new(Some("/proc/lucid-cli/no/audit.jsonl".to_owned()), None).write(&refused);
    }

    #[test]
    fn the_started_proxy_names_a_loopback_address_and_its_resolv_conf_only_on_port_53() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let proxy = start(&rt, AuditFile::new(None, None)).expect("a loopback proxy starts");
        let url = &proxy.http_proxy_url;
        assert!(url.starts_with("http://127.0.0.1:"), "{url}");
        // Port 53 needs a privilege a test run does not have; with it the file is named and is there.
        if let Some(file) = &proxy.resolv_conf_path {
            assert!(std::path::Path::new(file).exists(), "{file}");
        }
        stop(&rt);
    }
}
