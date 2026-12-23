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

/// Where the TS threw, the port must have refused: false, or `ok: false`.
fn expect_refusals(want: &Value, got: &Value) -> Value {
    let throws = matches!(get(want, "throws"), Value::Bool(true));
    if throws {
        let refused =
            matches!(got, Value::Bool(false)) || matches!(get(got, "ok"), Value::Bool(false));
        assert!(refused, "the TS threw and the port allowed");
        return got.clone();
    }
    match want {
        Value::Array(a) => varr(
            a.iter()
                .zip(arr(got))
                .map(|(w, g)| expect_refusals(w, g))
                .collect(),
        ),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, w)| (k.clone(), expect_refusals(w, get(got, k))))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn parse(v: &Value) -> Option<ManagedConfig> {
    s(v).map(|t| ManagedConfig::parse(t).expect("case policy parses"))
}

fn whole(c: Option<ManagedConfig>) -> Value {
    c.and_then(|c| c.get(&[]).cloned()).unwrap_or(Value::Null)
}

pub(crate) fn run(m: &Value) {
    for (i, c) in arr(get(m, "helpers")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let got = view(parse(get(input, "policy")).as_ref());
        let want = expect_refusals(want, &got);
        check("managed_config", "helpers", i, input, &got, &want);
    }
    for (i, c) in arr(get(m, "live")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let policy = parse(get(input, "policy"));
        let got = vobj(vec![
            (
                "emails",
                varr(
                    EMAILS
                        .iter()
                        .map(|e| vb(email_domain_allowed(e, policy.as_ref())))
                        .collect(),
                ),
            ),
            ("skip", vb(skip_allowed(policy.as_ref()))),
        ]);
        let want = expect_refusals(want, &got);
        check("managed_config", "live", i, input, &got, &want);
    }
    for (i, c) in arr(get(m, "parseRegistryPolicy")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let out = s(get(input, "out")).expect("registry output");
        // An array `Json` blob is an array with named members in JS; here it is an object with index keys, and
        // the fixture's JSON.stringify of that array drops the names, so only its damage flag is compared.
        let array_blob = out.contains("REG_SZ    [");
        let parsed = whole(parse_registry_policy(out));
        let got = vobj(vec![
            ("config", if array_blob { Value::Null } else { parsed }),
            ("damaged", vb(registry_json_damaged(out))),
        ]);
        let want = if array_blob {
            vobj(vec![("damaged", get(want, "damaged").clone())])
        } else {
            want.clone()
        };
        check(
            "managed_config",
            "parseRegistryPolicy",
            i,
            input,
            &got,
            &want,
        );
    }
    for (i, c) in arr(get(m, "mergeManaged")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let got = whole(merge_managed(
            parse(get(input, "base")),
            parse(get(input, "over")),
        ));
        check("managed_config", "mergeManaged", i, input, &got, want);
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
