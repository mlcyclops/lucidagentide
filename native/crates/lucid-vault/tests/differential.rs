// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential tests: tests/fixtures/differential.json is produced by running the TypeScript originals
//! (`bun native/crates/lucid-vault/diff/gen.ts`); every case is replayed through the Rust port and compared.
//! One #[test] per public function; each reports ALL mismatching cases, not just the first.
//! Not differentially checkable (side effects or clock, covered by the ported tests instead):
//! `OauthFailures::record/clear/get` (module-level `Map`, `Date.now`) and `RENEW_TIMEOUT_MS` (`AbortSignal`).

use lucid_vault::{
    device_code, market_token, oauth_failure, oscrypt_seed, secret_intake_view, vault_hint,
};
use serde_json::{Value, json};

fn fixtures() -> Value {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/differential.json"
    ))
    .expect("fixtures/differential.json (run: bun native/crates/lucid-vault/diff/gen.ts)");
    serde_json::from_str(&text).expect("fixture json")
}

/// Replay every case of `func` through `f(input)` and compare with the recorded TS output.
fn check(func: &str, f: impl Fn(&Value) -> Value) {
    let fx = fixtures();
    let cases = fx[func]
        .as_array()
        .unwrap_or_else(|| panic!("no fixtures for {func}"));
    assert!(
        cases.len() >= 10 || func == "secret_manager_label",
        "{func}: need at least 10 cases"
    );
    let mut bad = Vec::new();
    for c in cases {
        let got = f(&c["input"]);
        if got != c["expected"] {
            bad.push(format!(
                "  {}\n    input:    {}\n    expected: {}\n    got:      {}",
                c["name"], c["input"], c["expected"], got
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{func}: {} of {} cases differ from TS:\n{}",
        bad.len(),
        cases.len(),
        bad.join("\n")
    );
}

fn s(v: &Value) -> &str {
    v.as_str().expect("string input")
}
fn opt(o: Option<String>) -> Value {
    o.map_or(Value::Null, Value::String)
}

// ---- device_code ----

#[test]
fn diff_strip_ansi() {
    check("strip_ansi", |i| json!(device_code::strip_ansi(s(i))));
}

#[test]
fn diff_extract_device_code() {
    check("extract_device_code", |i| {
        opt(device_code::extract_device_code(
            s(&i["text"]),
            i["final"].as_bool().unwrap(),
        ))
    });
}

#[test]
fn diff_device_code_scanner() {
    check("device_code_scanner", |i| {
        let mut sc = match i["keep"].as_u64() {
            None => device_code::DeviceCodeScanner::default(),
            Some(k) => device_code::DeviceCodeScanner::new(usize::try_from(k).unwrap()),
        };
        let chunks = i["chunks"].as_array().unwrap();
        let fin = i["final"].as_bool().unwrap();
        let pushes: Vec<Value> = chunks
            .iter()
            .enumerate()
            .map(|(n, c)| opt(sc.push(s(c), fin && n == chunks.len() - 1)))
            .collect();
        json!({"pushes": pushes, "code": opt(sc.code())})
    });
}

#[test]
fn diff_vault_provider_for() {
    check("vault_provider_for", |i| {
        json!(device_code::vault_provider_for(s(i)))
    });
}

#[test]
fn diff_is_show_code_login() {
    check("is_show_code_login", |i| {
        json!(device_code::is_show_code_login(s(i)))
    });
}

#[test]
fn diff_device_login_alias() {
    check(
        "device_login_alias",
        |i| match device_code::device_login_alias(s(i)) {
            Some(a) => json!({"storesAs": a.stores_as, "hosts": a.hosts}),
            None => Value::Null,
        },
    );
}

#[test]
fn diff_device_url_allowed() {
    check("device_url_allowed", |i| {
        json!(device_code::device_url_allowed(s(&i["id"]), s(&i["url"])))
    });
}

// ---- oauth_failure ----

#[test]
fn diff_oauth_failure_hint() {
    check("oauth_failure_hint", |i| {
        json!(oauth_failure::oauth_failure_hint(s(i)))
    });
}

#[test]
fn diff_extract_oauth_failure() {
    check("extract_oauth_failure", |i| {
        let cap = i
            .get("cap")
            .and_then(Value::as_u64)
            .map_or(500, |c| usize::try_from(c).unwrap());
        json!(oauth_failure::extract_oauth_failure(
            s(&i["out"]),
            s(&i["err"]),
            cap
        ))
    });
}

// ---- oscrypt_seed ----

fn seed_json(r: oscrypt_seed::SeedResult) -> Value {
    json!({"changed": r.changed, "content": opt(r.content), "reason": opt(r.reason)})
}

#[test]
fn diff_extract_os_crypt_key() {
    check("extract_os_crypt_key", |i| {
        opt(oscrypt_seed::extract_os_crypt_key(s(i)))
    });
}

#[test]
fn diff_seed_instance_from_canonical() {
    check("seed_instance_from_canonical", |i| {
        seed_json(oscrypt_seed::seed_instance_from_canonical(
            s(&i["canonical"]),
            s(&i["instance"]),
        ))
    });
}

#[test]
fn diff_backfill_canonical_from_instance() {
    check("backfill_canonical_from_instance", |i| {
        seed_json(oscrypt_seed::backfill_canonical_from_instance(
            s(&i["canonical"]),
            s(&i["instance"]),
        ))
    });
}

// ---- vault_hint ----

#[test]
fn diff_locked_vault_hint() {
    use vault_hint::VaultScope;
    check("locked_vault_hint", |i| {
        let scope = match s(&i["scope"]) {
            "work" => VaultScope::Work,
            "personal" => VaultScope::Personal,
            "cui" => VaultScope::Cui,
            "combined" => VaultScope::Combined,
            other => panic!("scope {other}"),
        };
        let b = |k: &str| i[k].as_bool().unwrap();
        let st = vault_hint::VaultLockState {
            scope,
            personal_configured: b("personalConfigured"),
            personal_unlocked: b("personalUnlocked"),
            cui_configured: b("cuiConfigured"),
            cui_unlocked: b("cuiUnlocked"),
            count: i.get("count").and_then(Value::as_f64),
        };
        json!(vault_hint::locked_vault_hint(&st))
    });
}

// ---- secret_intake_view ----

#[test]
fn diff_is_secret_stored_view() {
    check("is_secret_stored_view", |i| {
        json!(secret_intake_view::is_secret_stored_view(i))
    });
}

#[test]
fn diff_secret_manager_label() {
    use secret_intake_view::{SecretManagerAnswer as A, SecretManagerKind as K};
    check("secret_manager_label", |i| {
        let mut m = serde_json::Map::new();
        for a in i.as_array().unwrap() {
            let ans = match s(a) {
                "none" => A::None,
                "other" => A::Other,
                "azure-kv" => A::Kind(K::AzureKv),
                "aws-sm" => A::Kind(K::AwsSm),
                "gcp-sm" => A::Kind(K::GcpSm),
                "hashicorp-vault" => A::Kind(K::HashicorpVault),
                other => panic!("answer {other}"),
            };
            m.insert(
                s(a).to_string(),
                json!(secret_intake_view::secret_manager_label(ans)),
            );
        }
        Value::Object(m)
    });
}

// ---- market_token ----

fn rec_json(r: &market_token::TokenRecord) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("idToken".into(), json!(r.id_token));
    m.insert("expiresAt".into(), json!(r.expires_at));
    if let Some(v) = &r.email {
        m.insert("email".into(), json!(v));
    }
    if let Some(v) = &r.refresh_token {
        m.insert("refreshToken".into(), json!(v));
    }
    if let Some(v) = &r.drive_token {
        m.insert("driveToken".into(), json!(v));
    }
    if let Some(v) = r.drive_expires_at {
        m.insert("driveExpiresAt".into(), json!(v));
    }
    Value::Object(m)
}

fn view_json(v: &market_token::AuthView) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("idToken".into(), json!(v.id_token));
    m.insert("expiresAt".into(), json!(v.expires_at));
    m.insert("renewable".into(), json!(v.renewable));
    if let Some(e) = &v.email {
        m.insert("email".into(), json!(e));
    }
    if let Some(d) = &v.drive_token {
        m.insert("driveToken".into(), json!(d));
    }
    if let Some(d) = v.drive_expires_at {
        m.insert("driveExpiresAt".into(), json!(d));
    }
    Value::Object(m)
}

#[test]
fn diff_parse_token_record() {
    check("parse_token_record", |i| {
        market_token::parse_token_record(i).map_or(Value::Null, |r| rec_json(&r))
    });
}

#[test]
fn diff_view_of() {
    check("view_of", |i| {
        let r = market_token::parse_token_record(i).expect("fixture record parses");
        view_json(&market_token::view_of(&r))
    });
}

#[test]
fn diff_renew_record() {
    use market_token::{FetchError, FetchRequest, FetchResponse, RenewOptions, RenewResult};
    check("renew_record", |i| {
        let rec = market_token::parse_token_record(&i["rec"]).expect("fixture record parses");
        let mut calls: Vec<Value> = Vec::new();
        let result = {
            let mut fetch = |req: &FetchRequest| -> Result<FetchResponse, FetchError> {
                calls.push(json!({"url": req.url, "body": req.body}));
                if i["fetch"].get("throw").is_some() {
                    return Err(FetchError);
                }
                Ok(FetchResponse {
                    status: i["fetch"]["status"]
                        .as_u64()
                        .and_then(|s| u16::try_from(s).ok())
                        .unwrap(),
                    body: i["fetch"]["body"].as_str().unwrap().to_string(),
                })
            };
            let opts = RenewOptions {
                api_key: s(&i["apiKey"]).into(),
                now: i["now"].as_i64().unwrap(),
                skew_ms: i.get("skewMs").and_then(Value::as_i64),
                force: i.get("force").and_then(Value::as_bool).unwrap_or(false),
            };
            market_token::renew_record(&rec, &opts, &mut fetch)
        };
        let result = match result {
            RenewResult::Ok { rec, changed } => {
                json!({"status": "ok", "rec": rec_json(&rec), "changed": changed})
            }
            RenewResult::SignedOut => json!({"status": "signed-out"}),
            RenewResult::Unavailable { rec } => {
                json!({"status": "unavailable", "rec": rec_json(&rec)})
            }
        };
        json!({"result": result, "request": calls.first().cloned().unwrap_or(Value::Null), "calls": calls.len()})
    });
}
