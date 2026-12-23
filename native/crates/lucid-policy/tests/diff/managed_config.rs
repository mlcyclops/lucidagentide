// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Differential checks for `managed_config` and the `lucid-base` MCP catalog.

use crate::common::{arr, check, get, num, s, varr, vb, vn, vobj, vopt, vs};
use lucid_base::mcp_catalog::{McpCatalogEntry, community_catalog};
use lucid_policy::json::Value;
use lucid_policy::managed_config::*;

fn entry(e: &McpCatalogEntry) -> Value {
    vobj(vec![
        ("id", vs(&e.id)),
        ("name", vs(&e.name)),
        ("vendor", vs(&e.vendor)),
        ("category", vs(e.category.as_str())),
        ("url", vs(&e.url)),
        ("transport", vs(e.transport.as_str())),
        ("auth", vs(e.auth.as_str())),
        ("docsUrl", vs(&e.docs_url)),
        (
            "officialDomains",
            varr(e.official_domains.iter().map(|d| vs(d)).collect()),
        ),
        ("verifiedOn", vs(&e.verified_on)),
        ("note", vopt(e.note.as_deref())),
        ("source", vs(e.source.as_str())),
    ])
}

fn list(v: &[String]) -> Value {
    varr(v.iter().map(|x| vs(x)).collect())
}

fn count(v: Option<u64>) -> Value {
    v.map_or(Value::Null, |n| {
        // A saturated count prints as the TS float does only below 2^53; the cases stay small.
        vn(num(i64::try_from(n).expect("small count")))
    })
}

fn relay(r: &Result<(), RelayRefused>) -> Value {
    match r {
        Ok(()) => vobj(vec![("ok", vb(true))]),
        Err(e) => vobj(vec![("ok", vb(false)), ("reason", vs(&e.0))]),
    }
}

const BINDS: &[(&str, u16)] = &[
    ("127.0.0.1", 1),
    ("[::1]", 1),
    (" LocalHost ", 1),
    ("10.0.0.5", 8790),
    ("10.0.0.5", 1),
    ("relay.corp.internal", 443),
    ("10.0.0.6", 8790),
    ("::2", 9),
    ("[::2]", 9),
    ("fe80::1", 5),
    ("host", 0),
    ("h", 80),
    ("0.0.0.0", 80),
    ("", 80),
];
const ENDPOINTS: &[&str] = &[
    "wss://relay.corp.internal/r",
    "WSS://Relay.Corp.Internal:443",
    "ws://relay.corp.internal",
    "relay.corp.internal:443",
    "my.omp.sh",
    "wss://my.omp.sh./x",
    "ws://user@evil.test@my.omp.sh",
    "ws://my.omp.sh@evil.test",
    "wss://[::1]:9/",
    "ws://[::1]:9",
    "evil.test",
    "ws://evil.test:80",
    "wss://evil.test:443",
    "http://my.omp.sh",
    "not a url",
    "",
    "ws://",
    "ws://my.omp.sh:99999",
    "my.omp.sh:abc",
];
const MODEL_IDS: &[&str] = &["", "  ", "openai/gpt-5", "Anthropic/Claude-Opus", "x"];
const EMAILS: &[&str] = &[
    "a@acme.com",
    " A@ACME.COM ",
    "a@b.org",
    "a@sub.acme.com",
    "acme.com",
    "",
];

#[expect(clippy::too_many_lines, reason = "one field per helper")]
fn view(mc: Option<&ManagedConfig>) -> Value {
    let update = match resolve_update_policy(mc) {
        UpdatePolicy::Feed { feed_url } => {
            vobj(vec![("channel", vs("feed")), ("feedUrl", vs(&feed_url))])
        }
        other => vobj(vec![("channel", vs(other.channel()))]),
    };
    let folders = managed_sandbox_folders(mc);
    let r = managed_browser_relay(mc);
    let j = managed_jobs_policy(mc);
    let l = managed_locks(mc);
    let a = managed_attachment_policy(mc);
    vobj(vec![
        ("update", update),
        ("asksageOnly", vb(managed_asksage_only(mc))),
        ("dangerExec", vb(danger_mode_allowed(DangerKind::Exec, mc))),
        (
            "dangerEgress",
            vb(danger_mode_allowed(DangerKind::Egress, mc)),
        ),
        ("isolation", vb(managed_require_isolation(mc))),
        ("fips", vb(managed_require_fips(mc))),
        ("sandboxOn", vb(managed_sandbox_locks_on(mc))),
        ("foldersLocked", vb(managed_sandbox_folders_locked(mc))),
        (
            "folders",
            vobj(vec![
                ("read", list(&folders.read)),
                ("readWrite", list(&folders.read_write)),
            ]),
        ),
        (
            "roots",
            managed_workspace_roots(mc).map_or(Value::Null, |r| list(&r)),
        ),
        (
            "relay",
            vobj(vec![
                (
                    "mode",
                    vs(match r.mode {
                        BrowserRelayMode::Off => "off",
                        BrowserRelayMode::User => "user",
                        BrowserRelayMode::Auto => "auto",
                    }),
                ),
                ("extensionDir", vopt(r.extension_dir.as_deref())),
                ("managed", vb(r.managed)),
            ]),
        ),
        (
            "jobs",
            vobj(vec![
                ("enabled", vb(j.enabled)),
                ("allowExternalWake", vb(j.allow_external_wake)),
                ("externalWakeForcedOff", vb(j.external_wake_forced_off)),
                ("maxAutoTier", vopt(j.max_auto_tier.map(RiskTier::as_str))),
                ("maxArmed", count(j.max_armed)),
                ("lock", vb(j.lock)),
            ]),
        ),
        ("jobAuto", vb(job_auto_allowed(mc))),
        ("lanes", count(managed_fleet_max_lanes(mc))),
        ("serve", vb(collab_serve_allowed(mc))),
        (
            "locks",
            vobj(vec![
                ("exec", vb(l.exec)),
                ("egress", vb(l.egress)),
                ("loop", vb(l.r#loop)),
                ("models", vb(l.models)),
                ("collab", vb(l.collab)),
            ]),
        ),
        (
            "attachments",
            vobj(vec![
                ("enabled", vb(a.enabled)),
                ("files", vn(f64::from(a.files))),
                ("bytes", count(Some(a.bytes))),
                ("retentionDays", vn(f64::from(a.retention_days))),
            ]),
        ),
        (
            "catalog",
            varr(managed_mcp_catalog(mc).iter().map(entry).collect()),
        ),
        (
            "binds",
            varr(
                BINDS
                    .iter()
                    .map(|&(h, p)| relay(&authorize_relay_bind(h, p, mc)))
                    .collect(),
            ),
        ),
        (
            "connects",
            varr(
                ENDPOINTS
                    .iter()
                    .map(|e| relay(&authorize_relay_connect(e, mc)))
                    .collect(),
            ),
        ),
        (
            "models",
            varr(
                MODEL_IDS
                    .iter()
                    .map(|id| vb(model_allowed(id, mc)))
                    .collect(),
            ),
        ),
    ])
}

/// Writes the texts of a case into a fresh folder and loads them.
struct Case {
    dir: std::path::PathBuf,
    loaded: LoadedPolicy,
}

impl Case {
    fn load(machine: Option<&str>, variable: Option<&str>, registry: Option<&str>) -> Self {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("lucid-policy-diff-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let place = |name: &str, text: Option<&str>| {
            let path = dir.join(name);
            if let Some(text) = text {
                std::fs::write(&path, text).expect("write");
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = std::fs::Permissions::from_mode(0o600);
                    std::fs::set_permissions(&path, mode).expect("chmod");
                }
            }
            path
        };
        let loaded = load_policy_with(
            &PolicySources {
                machine: place("machine.json", machine),
                variable: Some(place("variable.json", variable)),
                registry: registry.map_or(GroupPolicy::Absent, |t| GroupPolicy::Text(t.to_owned())),
            },
            &|_, _| None,
        );
        std::fs::remove_dir_all(&dir).expect("cleanup");
        Self { dir, loaded }
    }

    fn value(&self) -> Vec<(&str, Value)> {
        let named = |p: &std::path::Path| match p.strip_prefix(&self.dir) {
            Ok(name) => vs(name.with_extension("").to_str().expect("utf-8")),
            Err(_) => vs(p.to_str().expect("utf-8")),
        };
        let (source, reason) = match &self.loaded.policy {
            Policy::Unusable { source, reason } => (named(source), vs(reason)),
            _ => (Value::Null, Value::Null),
        };
        let path = |p: &Option<std::path::PathBuf>| p.as_deref().map_or(Value::Null, named);
        vec![
            (
                "config",
                self.loaded
                    .policy
                    .config()
                    .cloned()
                    .map_or(Value::Null, Value::from),
            ),
            ("path", path(&self.loaded.path)),
            ("unusable", source),
            ("reason", reason),
            ("ignored", path(&self.loaded.ignored_variable)),
        ]
    }
}

pub(crate) fn run(m: &Value) {
    let texts = |input: &Value, keys: [&str; 3]| keys.map(|k| s(get(input, k)).map(str::to_owned));
    for (i, c) in arr(get(m, "policies")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        // The fixture is made on Linux, where a drive path is relative; `ts_managed_config.rs` has the Windows answer.
        if cfg!(windows) && s(get(input, "policy")).is_some_and(|t| t.contains(r#""C:\\x""#)) {
            continue;
        }
        let case = Case::load(None, s(get(input, "policy")), None);
        let mc = case.loaded.policy.config();
        let mut got = case.value();
        // The generator loads the text once as the machine file and once as the variable's.
        for (key, v) in &mut got {
            if *v == vs("variable") && matches!(*key, "path" | "unusable") {
                *v = vs("machine");
            }
        }
        let emails = EMAILS.iter().map(|e| vb(email_domain_allowed(e, mc)));
        got.extend([
            ("view", view(mc)),
            ("emails", varr(emails.collect())),
            ("skip", vb(skip_allowed(mc))),
            ("fipsBy", list(&case.loaded.fips_by)),
        ]);
        check("managed_config", "policies", i, input, &vobj(got), want);
    }
    for (i, c) in arr(get(m, "registry")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let case = Case::load(None, None, s(get(input, "text")));
        check(
            "managed_config",
            "registry",
            i,
            input,
            &vobj(case.value()),
            want,
        );
    }
    for (i, c) in arr(get(m, "sources")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let [json, machine, variable] = texts(input, ["json", "machine", "variable"]);
        let registry = json.map(|j| {
            format!(
                "HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE\r\n    Json    REG_SZ    {j}"
            )
        });
        let case = Case::load(machine.as_deref(), variable.as_deref(), registry.as_deref());
        check(
            "managed_config",
            "sources",
            i,
            input,
            &vobj(case.value()),
            want,
        );
    }
    let want = get(&arr(get(m, "communityCatalog"))[0], "output").clone();
    let got = varr(community_catalog().iter().map(entry).collect());
    check(
        "managed_config",
        "communityCatalog",
        0,
        &Value::Null,
        &got,
        &want,
    );
}
