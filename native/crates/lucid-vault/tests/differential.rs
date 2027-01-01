// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential tests: tests/fixtures/differential.json is produced by running the TypeScript originals
//! (`bun native/crates/lucid-vault/diff/gen.ts`); every case is replayed through the Rust port and compared.
//! One #[test] per public function; each reports ALL mismatching cases, not just the first.
//! Not differentially checkable (side effects or clock, covered by the ported tests instead):
//! `OauthFailures::record/clear/get` (module-level `Map`, `Date.now`) and `RENEW_TIMEOUT_MS` (`AbortSignal`).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::rc::Rc;

use lucid_vault::auth_vault;
use lucid_vault::auth_vault::sqlite::SqliteAuthStore;
use lucid_vault::cred_env::{self, CredSource, CredSourceError};
use lucid_vault::cred_vault::{self, AuthKind, VaultIo};
use lucid_vault::engine_vault::{VaultEntryMeta, VaultKind, VaultSource, infer_meta, vault_last4};
use lucid_vault::fips_crypto::{self, FipsCrypto, FipsPolicy};
use lucid_vault::secret_fallback::HostEnv;
use lucid_vault::vault_backup::VaultBackupEnvelope;
use lucid_vault::vault_store::{self, CredView};
use lucid_vault::{
    device_code, env_file, env_name_policy, market_auth_store, market_token, meetings_hub,
    oauth_failure, oauth_relogin, oscrypt_seed, secret_intake_view, vault_hint,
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

// ---- cred_vault ----

struct Identity;
impl cred_vault::SafeStorage for Identity {
    fn is_encryption_available(&self) -> bool {
        true
    }
    fn encrypt_string(&self, p: &str) -> Result<Vec<u8>, cred_vault::SafeStorageError> {
        Ok(p.as_bytes().to_vec())
    }
    fn decrypt_string(&self, e: &[u8]) -> Result<String, cred_vault::SafeStorageError> {
        Ok(String::from_utf8_lossy(e).into_owned())
    }
}

#[derive(Default)]
struct MemIo(RefCell<BTreeMap<String, Vec<u8>>>);
impl VaultIo for MemIo {
    fn ensure_dir(&self, _: &str) -> io::Result<()> {
        Ok(())
    }
    fn write_file(&self, p: &str, d: &[u8]) -> io::Result<()> {
        self.0.borrow_mut().insert(p.into(), d.to_vec());
        Ok(())
    }
    fn read_file(&self, p: &str) -> io::Result<Vec<u8>> {
        let found = self.0.borrow().get(p).cloned();
        found.ok_or_else(|| io::ErrorKind::NotFound.into())
    }
    fn remove(&self, p: &str) -> io::Result<()> {
        self.0.borrow_mut().remove(p);
        Ok(())
    }
    fn list(&self, dir: &str) -> Vec<String> {
        let prefix = format!("{dir}/");
        let files = self.0.borrow();
        files
            .keys()
            .filter_map(|k| k.strip_prefix(&prefix).map(str::to_owned))
            .collect()
    }
}

fn kind(v: &Value) -> Option<AuthKind> {
    v.as_str().map(|k| k.parse().expect("known kind"))
}

/// A number the way `JSON.stringify` writes it: integers without `.0`.
fn num(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "checked integral and small"
        )]
        let i = n as i64;
        json!(i)
    } else {
        json!(n)
    }
}

/// The object without the `None` entries, like `JSON.stringify` drops `undefined`.
fn object(fields: Vec<(&str, Option<Value>)>) -> Value {
    Value::Object(
        fields
            .into_iter()
            .filter_map(|(k, v)| Some((k.to_owned(), v?)))
            .collect(),
    )
}

fn status(i: &Value) -> cred_vault::RotationStatus {
    let t = &i["times"];
    cred_vault::rotation_status(
        &cred_vault::RotationTimes {
            rotated_at: t["rotatedAt"].as_f64(),
            created_at: t["createdAt"].as_f64(),
            expires_at: t["expiresAt"].as_f64(),
            rotation_interval_days: t["rotationIntervalDays"].as_f64(),
        },
        i["now"].as_f64().expect("now"),
    )
}

#[test]
fn diff_derive_last4() {
    check("derive_last4", |i| {
        json!(cred_vault::derive_last4(s(&i["secret"]), kind(&i["kind"])))
    });
}

#[test]
fn diff_is_valid_ref() {
    check("is_valid_ref", |i| json!(cred_vault::is_valid_ref(s(i))));
}

#[test]
fn diff_rotation_status() {
    check("rotation_status", |i| {
        let r = status(i);
        object(vec![
            ("ageDays", r.age_days.map(num)),
            ("overdue", Some(json!(r.overdue))),
            ("dueInDays", r.due_in_days.map(num)),
            ("expired", Some(json!(r.expired))),
            ("expiresInDays", r.expires_in_days.map(num)),
        ])
    });
}

#[test]
fn diff_rotation_label() {
    check("rotation_label", |i| {
        let l = cred_vault::rotation_label(&status(i));
        json!({"text": l.text, "tone": l.tone.as_str()})
    });
}

#[test]
fn diff_store_credential() {
    check("store_credential", |i| {
        let io = MemIo::default();
        let reference = s(&i["ref"]);
        let input = cred_vault::StoreCredentialInput {
            reference: Some(reference),
            label: i["label"].as_str(),
            created_at: i["createdAt"].as_f64(),
            expires_at: i["expiresAt"].as_f64(),
            rotation_interval_days: i["rotationIntervalDays"].as_f64(),
            ..cred_vault::StoreCredentialInput::new(
                kind(&i["kind"]).expect("kind"),
                s(&i["secret"]),
            )
        };
        if let Err(e) = cred_vault::store_credential(&Identity, &io, "/v", &input) {
            return json!({"error": e.to_string()});
        }
        let bytes = io
            .read_file(&format!("/v/{reference}.meta.json"))
            .expect("meta");
        json!({"meta": String::from_utf8(bytes).expect("utf-8")})
    });
}

#[test]
fn diff_rotate_credential() {
    check("rotate_credential", |i| {
        let io = MemIo::default();
        io.write_file("/v/k1.meta.json", s(&i["prev"]).as_bytes())
            .expect("seed");
        let input = cred_vault::RotateCredentialInput {
            rotated_at: i["rotatedAt"].as_f64(),
            expires_at: i["expiresAt"].as_f64(),
            ..cred_vault::RotateCredentialInput::new("k1", s(&i["secret"]))
        };
        match cred_vault::rotate_credential(&Identity, &io, "/v", &input) {
            Err(e) => json!({"error": e.to_string()}),
            Ok(None) => json!({"result": null}),
            Ok(Some(_)) => {
                let bytes = io.read_file("/v/k1.meta.json").expect("meta");
                json!({"meta": String::from_utf8(bytes).expect("utf-8")})
            }
        }
    });
}

#[test]
fn diff_list_credentials() {
    check("list_credentials", |i| {
        let io = MemIo::default();
        for (name, text) in i.as_object().expect("files") {
            io.write_file(&format!("/v/{name}"), s(text).as_bytes())
                .expect("seed");
        }
        let list = cred_vault::list_credentials(&io, "/v");
        Value::Array(list.iter().map(cred_vault::CredMeta::to_json).collect())
    });
}

// ---- meetings_hub ----

fn value<T: serde::Serialize>(v: T) -> Value {
    serde_json::to_value(v).expect("serializes")
}

#[test]
fn diff_parse_hub_endpoint() {
    check("parse_hub_endpoint", |i| {
        meetings_hub::parse_hub_endpoint(s(i))
            .map_or(Value::Null, |e| json!({"port": e.port, "key": e.key}))
    });
}

#[test]
fn diff_resolve_hub() {
    check("resolve_hub", |i| {
        let host = HostEnv {
            env: [
                ("LUCID_MEETING_HUB_URL", s(i)),
                (
                    "LUCID_MEETING_HUB_ENDPOINT",
                    "/nonexistent/hub-endpoint.json",
                ),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
            home: "/nonexistent".into(),
            platform: "linux".into(),
        };
        match meetings_hub::resolve_hub(&host) {
            meetings_hub::HubResolution::Hub(t) => {
                json!({"origin": t.origin, "port": t.port, "key": t.key})
            }
            meetings_hub::HubResolution::Refused => json!("refused"),
            meetings_hub::HubResolution::Absent => json!("none"),
        }
    });
}

#[test]
fn diff_normalize_meetings_page() {
    check("normalize_meetings_page", |i| {
        value(meetings_hub::normalize_meetings_page(i))
    });
}

#[test]
fn diff_normalize_meeting_detail() {
    check("normalize_meeting_detail", |i| {
        value(meetings_hub::normalize_meeting_detail(
            &i["raw"],
            s(&i["filename"]),
        ))
    });
}

#[test]
fn diff_normalize_todos() {
    check("normalize_todos", |i| {
        value(meetings_hub::normalize_todos(i))
    });
}

#[test]
fn diff_normalize_upcoming() {
    check("normalize_upcoming", |i| {
        value(meetings_hub::normalize_upcoming(i))
    });
}

// ---- cred_env ----

/// The case's `creds` object: `null` reads as absent, `"!"` fails to read.
struct Creds<'a>(&'a Value);

impl CredSource for Creds<'_> {
    fn refs(&self) -> Result<Vec<String>, CredSourceError> {
        if self.0["refsThrow"] == json!(true) {
            return Err(CredSourceError);
        }
        let creds = self.0["creds"].as_object().expect("creds");
        Ok(creds.keys().cloned().collect())
    }
    fn read(&self, reference: &str) -> Result<Option<String>, CredSourceError> {
        match self.0["creds"].get(reference).and_then(Value::as_str) {
            Some("!") => Err(CredSourceError),
            found => Ok(found.map(str::to_owned)),
        }
    }
}

#[test]
fn diff_cred_env_plan() {
    check("cred_env_plan", |i| {
        let e = &i["embeddings"];
        let embeddings = e.is_object().then(|| cred_env::EmbeddingsAuth {
            enabled: e["enabled"] == json!(true),
            auth_kind: s(&e["authKind"]),
            vault_ref: e["vaultRef"].as_str(),
        });
        let env = cred_env::cred_env_plan(&Creds(i), embeddings.as_ref());
        value(env.into_map())
    });
}

#[test]
fn diff_creator_target_env_name() {
    check("creator_target_env_name", |i| {
        json!(cred_env::creator_target_env_name(s(i)))
    });
}

// ---- auth_vault ----

/// The case's rows in a real database file, seeded as the TS generator seeds it: ids from 1 in order.
struct Rows {
    dir: std::path::PathBuf,
    store: SqliteAuthStore,
}

fn array(v: &Value) -> &[Value] {
    v.as_array().expect("array")
}

fn insert(db: &rusqlite::Connection, r: &Value) {
    db.execute(
        "insert into auth_credentials (provider, credential_type, data, disabled_cause, identity_key, updated_at)
         values (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![
            s(&r["provider"]),
            s(&r["type"]),
            s(&r["data"]),
            r["cause"].as_str(),
            r["identity"].as_str(),
            r["updatedAt"].as_i64().expect("updatedAt"),
        ],
    )
    .expect("insert");
}

impl Rows {
    fn of(i: &Value) -> Rows {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lucid-auth-diff-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        let rows = Rows {
            store: SqliteAuthStore::new(dir.join("agent.db")),
            dir,
        };
        let db = rows.db();
        db.execute_batch(
            "create table auth_credentials (id integer primary key autoincrement, provider text not null,
             credential_type text not null, data text not null, disabled_cause text, identity_key text,
             updated_at integer not null)",
        )
        .expect("schema");
        for r in array(&i["rows"]) {
            insert(&db, r);
        }
        rows
    }
    fn db(&self) -> rusqlite::Connection {
        let db = rusqlite::Connection::open(self.dir.join("agent.db")).expect("open");
        db.pragma_update(None, "synchronous", "off")
            .expect("seed fast");
        db
    }
    /// `{result, causes}` as the TS generator records them.
    fn outcome(&self, result: &Value) -> Value {
        let db = self.db();
        let mut statement = db
            .prepare("select id, disabled_cause from auth_credentials order by id")
            .expect("prepare");
        let causes: Vec<Value> = statement
            .query_map([], |r| {
                Ok(json!([r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?]))
            })
            .expect("query")
            .map(|r| r.expect("row"))
            .collect();
        json!({"result": result, "causes": causes})
    }
}

impl Drop for Rows {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Replays a write: build the store, run `f`, record the result and the final causes.
fn check_auth(func: &str, f: impl Fn(&Value, &SqliteAuthStore) -> Value) {
    check(func, |i| {
        let rows = Rows::of(i);
        let result = f(i, &rows.store);
        rows.outcome(&result)
    });
}

fn disconnected(r: auth_vault::DisconnectResult) -> Value {
    // TS gives no reason when nothing matched; this port says so on purpose.
    let reason = r
        .reason
        .filter(|why| r.removed != 0 || why != "no matching sign-in");
    object(vec![
        ("removed", Some(json!(r.removed))),
        ("reason", reason.map(Value::String)),
    ])
}

fn applied(r: auth_vault::AccountApplyResult) -> Value {
    object(vec![
        ("parked", Some(json!(r.parked))),
        ("unparked", Some(json!(r.unparked))),
        ("reason", r.reason.map(Value::String)),
    ])
}

#[test]
fn diff_clear_disabled_credential() {
    check_auth("clear_disabled_credential", |i, store| {
        let r = auth_vault::clear_disabled_credential(s(&i["provider"]), store);
        object(vec![
            ("cleared", Some(json!(r.cleared))),
            ("identity", r.identity.map(Value::String)),
            ("reason", r.reason.map(Value::String)),
        ])
    });
}

#[test]
fn diff_disconnect_credential() {
    check_auth("disconnect_credential", |i, store| {
        disconnected(auth_vault::disconnect_credential(s(&i["provider"]), store))
    });
}

#[test]
fn diff_clear_all_oauth_credentials() {
    check_auth("clear_all_oauth_credentials", |_, store| {
        disconnected(auth_vault::clear_all_oauth_credentials(store))
    });
}

#[test]
fn diff_disconnect_oauth_identity() {
    check_auth("disconnect_oauth_identity", |i, store| {
        disconnected(auth_vault::disconnect_oauth_identity(
            s(&i["provider"]),
            i["identity"].as_str(),
            store,
        ))
    });
}

#[test]
fn diff_list_oauth_rows() {
    check_auth("list_oauth_rows", |i, store| {
        auth_vault::list_oauth_rows(s(&i["provider"]), store)
            .iter()
            .map(|r| json!({"identityKey": r.identity_key, "disabledCause": r.disabled_cause}))
            .collect()
    });
}

#[test]
fn diff_activate_oauth_identity() {
    check_auth("activate_oauth_identity", |i, store| {
        applied(auth_vault::activate_oauth_identity(
            s(&i["provider"]),
            i["identity"].as_str(),
            store,
        ))
    });
}

#[test]
fn diff_activate_landed_identity() {
    check_auth("activate_landed_identity", |i, store| {
        applied(auth_vault::activate_landed_identity(
            s(&i["provider"]),
            i["identity"].as_str(),
            store,
        ))
    });
}

#[test]
fn diff_park_all_oauth() {
    check_auth("park_all_oauth", |i, store| {
        applied(auth_vault::park_all_oauth(s(&i["provider"]), store))
    });
}

#[test]
fn diff_enforce_one_active_oauth() {
    check_auth("enforce_one_active_oauth", |i, store| {
        let active = |p: &str| i["activeIds"][p].as_str().map(str::to_owned);
        auth_vault::enforce_one_active_oauth(&active, store)
            .into_iter()
            .map(|e| json!({"provider": e.provider, "kept": e.kept, "parked": e.parked}))
            .collect()
    });
}

#[test]
fn diff_landed_identity() {
    check("landed_identity", |i| {
        let rows = Rows::of(i);
        let before = auth_vault::credential_snapshot("p1", &rows.store);
        let db = rows.db();
        for e in array(&i["edits"]) {
            db.execute(
                "update auth_credentials set data = ?1, updated_at = ?2 where id = ?3",
                rusqlite::params![
                    s(&e["data"]),
                    e["updatedAt"].as_i64().expect("updatedAt"),
                    e["id"].as_i64().expect("id"),
                ],
            )
            .expect("edit");
        }
        for r in array(&i["added"]) {
            insert(&db, r);
        }
        let after = auth_vault::credential_snapshot("p1", &rows.store);
        let exit = if i["exitedOk"] == json!(true) {
            auth_vault::BrokerExit::Clean
        } else {
            auth_vault::BrokerExit::Failed
        };
        auth_vault::landed_identity(&before, &after, exit)
            .map_or(Value::Null, |l| json!({"identityKey": l.identity_key}))
    });
}

// ---- env_name_policy ----

#[test]
fn diff_is_reserved_env_name() {
    check("is_reserved_env_name", |i| {
        json!(env_name_policy::is_reserved_env_name(s(i)))
    });
}

#[test]
fn diff_may_hold_global_env() {
    check("may_hold_global_env", |i| {
        json!(env_name_policy::may_hold_global_env(s(i)))
    });
}

#[test]
fn diff_may_hold_workspace_env() {
    check("may_hold_workspace_env", |i| {
        json!(env_name_policy::may_hold_workspace_env(s(i)))
    });
}

#[test]
fn diff_provider_envs() {
    let fx = fixtures();
    assert_eq!(
        json!(env_name_policy::provider_key_envs()),
        fx["provider_key_envs"][0]["expected"],
        "provider_key_envs differs from auth_status.ts"
    );
    assert_eq!(
        json!(env_name_policy::provider_config_envs()),
        fx["provider_config_envs"][0]["expected"],
        "provider_config_envs differs from auth_status.ts"
    );
}

// ---- env_file ----

fn assignment_json(a: &env_file::DotEnvAssignment) -> Value {
    json!({"name": a.name, "value": a.value, "startLine": a.start_line, "endLine": a.end_line, "exported": a.exported})
}

#[test]
fn diff_parse_dot_env() {
    check("parse_dot_env", |i| {
        let p = env_file::parse_dot_env(s(i));
        json!({
            "assignments": p.assignments.iter().map(assignment_json).collect::<Vec<_>>(),
            "entries": p.entries().into_iter().map(assignment_json).collect::<Vec<_>>(),
            "problems": p.problems.iter().map(|x| json!({"line": x.line, "reason": x.reason})).collect::<Vec<_>>(),
        })
    });
}

#[test]
fn diff_blank_dot_env() {
    check("blank_dot_env", |i| {
        let names = i["names"].as_array();
        json!(env_file::blank_dot_env(s(&i["text"]), |a| {
            names.is_none_or(|n| n.iter().any(|x| s(x) == a.name))
        }))
    });
}

#[test]
fn diff_guess_kind() {
    check("guess_kind", |i| {
        json!(env_file::guess_kind(s(&i["name"]), s(&i["value"])).as_str())
    });
}

#[test]
fn diff_map_env_name() {
    let providers = std::collections::BTreeSet::from(["OPENAI_API_KEY", "PATH"]);
    check("map_env_name", |i| {
        let slot = env_file::map_env_name(s(&i["name"]), s(&i["value"]), &providers, |n| {
            format!("ws:0123456789abcdef:{n}")
        });
        match slot {
            Err(e) => json!({"error": e.to_string()}),
            Ok(x) => {
                let kind = match x.slot {
                    env_file::EnvSlotKind::GitHost => "git-host",
                    env_file::EnvSlotKind::ProviderKey => "provider-key",
                    env_file::EnvSlotKind::Workspace => "workspace",
                };
                let mut v = json!({"slot": kind, "ref": x.reference, "envName": x.env_name, "kind": x.kind.as_str()});
                if let Some(host) = x.host {
                    v["host"] = json!(host);
                }
                v
            }
        }
    });
}

// ---- oauth_relogin ----

fn list(v: &Value) -> &[Value] {
    v.as_array().expect("array input")
}

fn rows(v: &Value) -> Vec<oauth_relogin::VaultRowLite> {
    list(v)
        .iter()
        .map(|r| oauth_relogin::VaultRowLite {
            provider: s(&r["provider"]).to_owned(),
            credential_type: s(&r["credential_type"]).to_owned(),
            disabled_cause: r["disabled_cause"].as_str().map(str::to_owned),
        })
        .collect()
}

fn memory(v: &Value) -> oauth_relogin::OauthMemory {
    oauth_relogin::OauthMemory {
        seen: list(&v["seen"]).iter().map(|x| s(x).to_owned()).collect(),
        displaced: v["displaced"]
            .as_object()
            .expect("object")
            .iter()
            .map(|(k, m)| (k.clone(), s(m).to_owned()))
            .collect(),
    }
}

fn memory_json(m: Option<oauth_relogin::OauthMemory>) -> Value {
    m.map_or(
        Value::Null,
        |m| json!({"seen": m.seen, "displaced": m.displaced}),
    )
}

fn need_json(n: Option<oauth_relogin::ReloginNeed>) -> Value {
    n.map_or(Value::Null, |n| {
        let mut v = json!({"reason": match n.reason {
            oauth_relogin::ReloginReason::Expired => "expired",
            oauth_relogin::ReloginReason::Missing => "missing",
        }});
        if let Some(detail) = n.detail {
            v["detail"] = json!(detail);
        }
        v
    })
}

fn cards(v: &Value) -> Vec<oauth_relogin::ProviderSignIn> {
    list(v)
        .iter()
        .map(|c| oauth_relogin::ProviderSignIn {
            oauth_id: s(&c["oauthId"]).to_owned(),
            can_oauth: c["canOauth"] == true,
            oauth_active: c["oauthActive"] == true,
            ..Default::default()
        })
        .collect()
}

#[test]
fn diff_model_provider() {
    check("model_provider", |i| {
        json!(oauth_relogin::model_provider(s(i)))
    });
}

#[test]
fn diff_relogin_need() {
    check("relogin_need", |i| {
        need_json(oauth_relogin::relogin_need(
            s(&i["id"]),
            &rows(&i["rows"]),
            &memory(&i["memory"]),
        ))
    });
}

#[test]
fn diff_observe_oauth() {
    check("observe_oauth", |i| {
        let current: Vec<&str> = list(&i["current"]).iter().map(s).collect();
        memory_json(oauth_relogin::observe_oauth(
            &cards(&i["cards"]),
            &rows(&i["rows"]),
            &memory(&i["memory"]),
            &current,
        ))
    });
}

#[test]
fn diff_forget_oauth() {
    check("forget_oauth", |i| {
        let ids: Vec<&str> = list(&i["ids"]).iter().map(s).collect();
        memory_json(oauth_relogin::forget_oauth(&memory(&i["memory"]), &ids))
    });
}

#[test]
fn diff_clear_displaced() {
    check("clear_displaced", |i| {
        memory_json(oauth_relogin::clear_displaced(
            &memory(&i["memory"]),
            s(&i["id"]),
        ))
    });
}

#[test]
fn diff_annotate_relogin() {
    check("annotate_relogin", |i| {
        let mut all = cards(&i["cards"]);
        oauth_relogin::annotate_relogin(&mut all, &rows(&i["rows"]), &memory(&i["memory"]));
        all.into_iter()
            .map(|c| json!({"relogin": need_json(c.relogin), "restoreModel": c.restore_model}))
            .collect()
    });
}

// ---- market_auth_store ----

#[derive(Default, Clone)]
struct MemVault(Rc<RefCell<BTreeMap<String, String>>>);

impl market_auth_store::MarketVault for MemVault {
    fn get(&self, reference: &str) -> io::Result<Option<String>> {
        Ok(self.0.borrow().get(reference).cloned())
    }
    fn put(&self, write: &market_auth_store::VaultWrite<'_>) -> io::Result<()> {
        self.0
            .borrow_mut()
            .insert(write.reference.into(), write.value.into());
        Ok(())
    }
    fn update(
        &self,
        reference: &str,
        _: lucid_vault::vault_types::VaultKind,
        _: &str,
        change: &mut dyn FnMut(Option<&str>) -> Option<String>,
    ) -> io::Result<()> {
        let mut entries = self.0.borrow_mut();
        match change(entries.get(reference).map(String::as_str)) {
            Some(value) => entries.insert(reference.into(), value),
            None => entries.remove(reference),
        };
        Ok(())
    }
    fn delete(&self, reference: &str) -> io::Result<()> {
        self.0.borrow_mut().remove(reference);
        Ok(())
    }
}

fn market_store(
    reference: &str,
    seed: &Value,
) -> (MemVault, market_auth_store::MarketAuthStore<MemVault>) {
    let vault = MemVault::default();
    if let Some(raw) = seed.as_str() {
        vault.0.borrow_mut().insert(reference.into(), raw.into());
    }
    let store = market_auth_store::MarketAuthStore::new(vault.clone());
    (vault, store)
}

/// A number as the fixture holds it: JS writes integers without `.0`.
fn js_json(n: f64) -> Value {
    let text = if n.fract() == 0.0 && n.abs() < 1e18 {
        format!("{n:.0}")
    } else {
        format!("{n:e}")
    };
    serde_json::from_str(&text).expect("a finite number")
}

#[test]
fn diff_market_auth_read() {
    check("market_auth_read", |i| {
        market_store(market_auth_store::MARKET_AUTH_REF, i)
            .1
            .read_market_auth()
            .map_or(Value::Null, |r| rec_json(&r))
    });
}

#[test]
fn diff_market_receipts() {
    check("market_receipts", |i| {
        let (vault, store) = market_store(market_auth_store::MARKET_RECEIPTS_REF, &i["raw"]);
        let counts: Vec<usize> = list(&i["patches"])
            .iter()
            .map(|p| {
                let patch = market_auth_store::ReceiptPatch {
                    set: p["set"].as_object().cloned().unwrap_or_default(),
                    drop: p["drop"].as_array().cloned().unwrap_or_default(),
                };
                store.write_receipts(&patch).expect("the vault accepts")
            })
            .collect();
        let held: serde_json::Map<String, Value> = store
            .read_receipts()
            .into_iter()
            .map(|(id, at)| (id, js_json(at)))
            .collect();
        let stored = vault
            .0
            .borrow()
            .contains_key(market_auth_store::MARKET_RECEIPTS_REF);
        json!({"counts": counts, "held": held, "stored": stored})
    });
}

#[test]
fn diff_market_auth_renew() {
    use market_token::{FetchError, FetchRequest, FetchResponse, RenewOptions, RenewStatus};
    check("market_auth_renew", |i| {
        let raw = if i["rec"].is_null() {
            Value::Null
        } else {
            Value::String(i["rec"].to_string())
        };
        let store = market_store(market_auth_store::MARKET_AUTH_REF, &raw).1;
        let options = RenewOptions {
            api_key: "fake-key".into(),
            now: i["now"].as_i64().expect("now"),
            ..RenewOptions::default()
        };
        let reply = store.renew_market_auth(&options, &mut |_: &FetchRequest| {
            let fetch = &i["fetch"];
            if fetch.get("throw").is_some() {
                return Err(FetchError);
            }
            Ok(FetchResponse {
                status: fetch["status"]
                    .as_u64()
                    .and_then(|s| u16::try_from(s).ok())
                    .expect("status"),
                body: s(&fetch["body"]).to_owned(),
            })
        });
        let status = match reply.status {
            RenewStatus::Ok => "ok",
            RenewStatus::SignedOut => "signed-out",
            RenewStatus::Unavailable => "unavailable",
        };
        json!({
            "reply": {"status": status, "view": reply.view.as_ref().map(view_json)},
            "held": store.read_market_auth().map(|r| rec_json(&r)),
        })
    });
}

// ---- fips_crypto ----

/// This machine's module, whatever its own policy says.
fn crypto() -> FipsCrypto {
    FipsCrypto::probe(FipsPolicy::new(None, None, None))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        write!(out, "{b:02x}").expect("a String takes any text");
        out
    })
}

/// `det` of `diff/cases_fips_crypto.ts`: SHA-256(label:counter) blocks.
fn det(label: &str, n: usize) -> Vec<u8> {
    let c = crypto_once();
    (0..n.div_ceil(32))
        .flat_map(|i| c.sha256(format!("{label}:{i}").as_bytes()).expect("sha256"))
        .take(n)
        .collect()
}

fn crypto_once() -> &'static FipsCrypto {
    static CRYPTO: std::sync::OnceLock<FipsCrypto> = std::sync::OnceLock::new();
    CRYPTO.get_or_init(crypto)
}

/// Long outputs are recorded as their hash.
fn short(bytes: &[u8]) -> String {
    if bytes.len() <= 100 {
        hex(bytes)
    } else {
        hex(&crypto_once().sha256(bytes).expect("sha256"))
    }
}

fn size(v: &Value) -> usize {
    v.as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .expect("a length")
}

#[test]
fn diff_aes_gcm_encrypt() {
    check("aes_gcm_encrypt", |i| {
        let (key, iv) = (det("gcm-key", 32), det("gcm-iv", 12));
        let (plain, aad) = (det("pt", size(&i["n"])), det("aad", size(&i["aad"])));
        let c = crypto_once();
        let sealed = c.aes_gcm_encrypt(&key, &iv, &plain, &aad).expect("seal");
        let back = c.aes_gcm_decrypt(&key, &iv, &sealed.ct, &sealed.tag, &aad);
        assert_eq!(back.expect("open"), plain);
        json!({"ct": short(&sealed.ct), "tag": hex(&sealed.tag)})
    });
}

#[test]
fn diff_pbkdf2_sha256() {
    check("pbkdf2_sha256", |i| {
        let mut out = vec![0; size(&i["len"])];
        let rounds = u32::try_from(size(&i["iters"])).expect("rounds");
        let (pw, salt) = (det("pw", size(&i["pw"])), det("salt", size(&i["salt"])));
        crypto_once()
            .pbkdf2_sha256(&pw, &salt, rounds, &mut out)
            .expect("derive");
        json!(short(&out))
    });
}

#[test]
fn diff_sha256() {
    check("sha256", |i| {
        json!(hex(&crypto_once()
            .sha256(&det("sha", size(i)))
            .expect("sha256")))
    });
}

#[test]
fn diff_hmac_sha256() {
    check("hmac_sha256", |i| {
        let (key, data) = (det("hk", size(&i["k"])), det("hd", size(&i["n"])));
        json!(hex(&crypto_once().hmac_sha256(&key, &data).expect("hmac")))
    });
}

#[test]
fn diff_legacy_blob() {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut kek = [0; 32];
    crypto_once()
        .pbkdf2_sha256(
            b"correct horse battery staple",
            &det("kg-salt", 16),
            1000,
            &mut kek,
        )
        .expect("derive");
    for c in fixtures()["legacy_blob"].as_array().expect("cases") {
        let part = |k: &str| b64.decode(s(&c["expected"][k])).expect("base64");
        let plain = crypto_once()
            .aes_gcm_decrypt(&kek, &part("iv"), &part("ct"), &part("tag"), b"")
            .expect("a blob sealed by node:crypto opens");
        assert_eq!(plain, s(&c["input"]).as_bytes());
        // The same nonce, so the same bytes: node:crypto would open ours too.
        let again = crypto_once()
            .aes_gcm_encrypt(&kek, &part("iv"), &plain, b"")
            .expect("seal");
        assert_eq!((again.ct, again.tag.to_vec()), (part("ct"), part("tag")));
    }
}

fn number(v: &Value) -> Option<u32> {
    v.as_u64().and_then(|n| u32::try_from(n).ok())
}

#[test]
fn diff_windows_cng_claim() {
    check("windows_cng_claim", |i| {
        let build = number(&i["build"]).expect("build");
        let c = fips_crypto::windows_cng_claim(i["policy"].as_bool(), build, number(&i["ubr"]));
        json!({"fips": c.fips, "basis": c.basis})
    });
}

#[test]
fn diff_corecrypto_claim() {
    check("corecrypto_claim", |i| {
        let c = fips_crypto::corecrypto_claim(s(&i["rel"]), s(&i["arch"]));
        json!({"fips": c.fips, "basis": c.basis})
    });
}

#[test]
fn diff_requires_fips() {
    check("requires_fips", |i| json!(fips_crypto::requires_fips(i)));
}

// ---- engine_vault, vault_store, vault_backup ----

#[test]
fn diff_is_vault_ref() {
    check("is_vault_ref", |i| json!(vault_store::is_vault_ref(s(i))));
}

#[test]
fn diff_infer_meta() {
    check("infer_meta", |i| {
        let m = infer_meta(s(i));
        json!({"kind": m.kind.as_str(), "label": m.label, "envName": m.env_name})
    });
}

#[test]
fn diff_compare_refs() {
    check("compare_refs", |i| {
        let mut refs: Vec<&str> = i.as_array().expect("refs").iter().map(s).collect();
        refs.sort_by(|a, b| vault_store::compare_refs(a, b));
        json!(refs)
    });
}

#[test]
fn diff_vault_last4() {
    check("vault_last4", |i| {
        let kind = VaultKind::from_name(s(&i["kind"])).expect("kind");
        json!(vault_last4(s(&i["value"]), kind))
    });
}

/// The fixtures were made on a system whose paths are case-sensitive.
#[cfg(not(windows))]
#[test]
fn diff_workspace_ref() {
    check("workspace_ref", |i| {
        let r = vault_store::workspace_ref(crypto_once(), s(&i["path"]), s(&i["env"]));
        json!(r.expect("a ref"))
    });
}

#[test]
fn diff_mint_cred_ref() {
    check("mint_cred_ref", |i| {
        let at = i["at"].as_f64().expect("time");
        let minted = vault_store::mint_cred_ref(s(&i["kind"]), at).expect("random");
        assert!(vault_store::is_valid_ref(&minted));
        let (stem, random) = minted.rsplit_once('_').expect("three parts");
        assert_ne!(random, "");
        json!(format!("{stem}_"))
    });
}

#[test]
fn diff_cred_view() {
    check("cred_view", |i| {
        let text = |k: &str| i[k].as_str().map(str::to_owned);
        let view = CredView::from(&VaultEntryMeta {
            reference: text("ref").expect("ref"),
            label: text("label").expect("label"),
            kind: VaultKind::from_name(s(&i["kind"])).expect("kind"),
            source: VaultSource::from_name(s(&i["source"])).expect("source"),
            workspace: None,
            host: None,
            env_name: text("envName"),
            added_at: i["addedAt"].as_f64().expect("addedAt"),
            updated_at: i["updatedAt"].as_f64().expect("updatedAt"),
            rotated_at: i["rotatedAt"].as_f64(),
            expires_at: i["expiresAt"].as_f64(),
            rotation_interval_days: i["rotationIntervalDays"].as_f64(),
            last4: text("last4"),
        });
        let number = |n: f64| -> Value { serde_json::from_str(&n.to_string()).expect("number") };
        let mut out = json!({"ref": view.reference, "kind": view.kind.as_str(), "label": view.label,
            "createdAt": number(view.created_at), "rotatedAt": number(view.rotated_at)});
        let optional = [
            ("last4", view.last4.map(Value::from)),
            ("expiresAt", view.expires_at.map(number)),
            (
                "rotationIntervalDays",
                view.rotation_interval_days.map(number),
            ),
        ];
        for (k, v) in optional {
            if let Some(v) = v {
                out[k] = v;
            }
        }
        out
    });
}

#[test]
fn diff_parse_backup() {
    check("parse_backup", |i| match VaultBackupEnvelope::parse(s(i)) {
        Ok(envelope) => json!({"ok": envelope.to_json()}),
        Err(e) => json!({"code": e.code(), "message": e.to_string()}),
    });
}
