// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/vault_destinations.test.ts`, except what its route tests say of the routes; then what the port
//! adds, `desktop/vault_lifecycle.ts`, and the pure functions beside the TypeScript's (needs `bun` on PATH).
//! The connector is a stand-in: no cloud, no network. Fake secrets.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "helpers of tests: a panic is the failed assertion"
)]

mod vault_common;

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use lucid_base::addon_seam::{ConnectorReply, ConnectorStatus};
use lucid_features::vault_destinations::*;
use lucid_features::vault_env_import::{EnvFiles, MATERIALIZED_FILE};
use lucid_features::vault_lifecycle::{shutdown_cleanup, startup_cleanup};
use lucid_vault::engine_vault::{VaultEntry, VaultMetaPatch, VaultSource};
use lucid_vault::secret_fallback::{DirOptions, create_user_only_dir};
use lucid_vault::vault_store::ImportEntry;
use serde_json::{Value, json};
use vault_common::{Engine, bun, output};

const ONE: &str = "sk-dest-ONE-000000000001";
const TWO: &str = "sk-dest-TWO-000000000002";
const PAST: &str = "2020-01-01T00:00:00.000Z";
const FUTURE: &str = "2099-01-01T00:00:00.000Z";

struct Call {
    verb: String,
    file: PathBuf,
    request: Value,
    #[cfg(unix)]
    mode: u32,
}

type Answer = Box<dyn FnMut(&str, &Value) -> ConnectorReply + Send>;

/// The add-on: what it was asked, and what it answers.
struct FakeAddon {
    installed: AtomicBool,
    calls: Mutex<Vec<Call>>,
    answer: Mutex<Answer>,
}

impl KmsConnector for FakeAddon {
    fn status(&self) -> ConnectorStatus {
        ConnectorStatus {
            installed: self.installed.load(Ordering::SeqCst),
            dir: None,
            note: "The kms connector is part of the LUCID enterprise add-on.".to_owned(),
        }
    }
    fn version(&self) -> Option<String> {
        Some("0.9.0".to_owned())
    }
    fn run(&self, verb: &str, file: &Path, _: Duration) -> ConnectorReply {
        let request: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        self.calls.lock().unwrap().push(Call {
            verb: verb.to_owned(),
            file: file.to_owned(),
            request: request.clone(),
            #[cfg(unix)]
            mode: std::os::unix::fs::PermissionsExt::mode(
                &fs::metadata(file).unwrap().permissions(),
            ) & 0o777,
        });
        // Not held during the call: it may panic.
        let mut answer = std::mem::replace(&mut *self.answer.lock().unwrap(), Box::new(pushed_all));
        let reply = answer(verb, &request);
        *self.answer.lock().unwrap() = answer;
        reply
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    clippy::needless_pass_by_value,
    reason = "a helper called with literals"
)]
fn reply(ok: bool, detail: &str, fields: Value) -> ConnectorReply {
    ConnectorReply {
        ok,
        detail: detail.to_owned(),
        reply: fields.as_object().cloned(),
    }
}

/// Every secret of a `put` arrived.
fn pushed_all(_: &str, request: &Value) -> ConnectorReply {
    let items = request["items"].as_array().cloned().unwrap_or_default();
    let names: Vec<Value> = items.iter().map(|i| json!({"name": i["name"]})).collect();
    reply(true, "ok", json!({ "pushed": names }))
}

#[derive(Default)]
struct Settings(Mutex<Vec<Value>>);

impl DestinationSettings for Settings {
    fn load(&self) -> io::Result<Vec<Value>> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn update(&self, change: &mut dyn FnMut(&mut Vec<Value>)) -> io::Result<()> {
        change(&mut self.0.lock().unwrap());
        Ok(())
    }
}

struct Bench {
    engine: Engine,
    addon: Arc<FakeAddon>,
    settings: Arc<Settings>,
    base: PathBuf,
    d: Destinations,
}

impl Bench {
    fn new() -> Bench {
        let engine = Engine::new();
        let base = engine.scratch.0.join("tmp");
        fs::create_dir(&base).unwrap();
        let addon = Arc::new(FakeAddon {
            installed: AtomicBool::new(true),
            calls: Mutex::default(),
            answer: Mutex::new(Box::new(pushed_all)),
        });
        let settings = Arc::new(Settings::default());
        let (host, bases) = (engine.host.clone(), base.clone());
        let d = Destinations::with_dirs(
            Arc::clone(&engine.store),
            Arc::clone(&engine.env),
            Arc::<Settings>::clone(&settings),
            Arc::<FakeAddon>::clone(&addon),
            Box::new(move |prefix| {
                let options = DirOptions {
                    bases: Some(vec![bases.clone()]),
                    ..DirOptions::new(host.clone())
                };
                create_user_only_dir(prefix, &options)
            }),
        );
        Bench {
            engine,
            addon,
            settings,
            base,
            d,
        }
    }

    fn answer(&self, f: impl FnMut(&str, &Value) -> ConnectorReply + Send + 'static) {
        *self.addon.answer.lock().unwrap() = Box::new(f);
    }

    fn save(&self, more: &Value) -> String {
        let mut input = json!({"name": "Gov KV", "kind": "azure-kv", "config": azure()});
        let fields = input.as_object_mut().unwrap();
        fields.extend(more.as_object().unwrap().clone());
        self.d.save(&input).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// The verbs so far, after checking that no request is left on the disk.
    fn verbs(&self) -> Vec<String> {
        assert_eq!(
            fs::read_dir(&self.base).unwrap().count(),
            0,
            "a folder left"
        );
        let calls = self.addon.calls.lock().unwrap();
        for c in &*calls {
            assert!(!c.file.exists(), "a request left");
            #[cfg(unix)]
            assert_eq!(c.mode, 0o600, "readable by others");
        }
        calls.iter().map(|c| c.verb.clone()).collect()
    }

    fn request(&self, n: usize) -> Value {
        self.addon.calls.lock().unwrap()[n].request.clone()
    }
}

fn azure() -> Value {
    json!({"vaultName": "lucid-test-kv", "cloud": "usgov", "auth": "azure-cli"})
}

fn remote(reference: &str, updated: &str) -> Value {
    json!({
        "name": azure_secret_name(reference).unwrap(),
        "tags": lucid_secret_tags(reference, "apikey", 1000.0),
        "updatedOn": updated,
    })
}

const NAMES: [(&str, &str); 16] = [
    ("key:OPENAI_API_KEY", "lucid-key-OPENAI-API-KEY"),
    (
        "ws:0123456789abcdef:DB_URL",
        "lucid-ws-0123456789abcdef-DB-URL",
    ),
    (
        "oauth:github:user@example.com",
        "lucid-oauth-github-user-example-com",
    ),
    (" mcp:a__b ", "lucid--mcp-a--b-"),
    ("account:anthropic-work", "lucid-account-anthropic-work"),
    ("turn:credential", "lucid-turn-credential"),
    ("kg:dek:store_01", "lucid-kg-dek-store-01"),
    ("git_pat_github_com", "lucid-git-pat-github-com"),
    ("figma_pat", "lucid-figma-pat"),
    ("cred_apikey_m1x2_9z", "lucid-cred-apikey-m1x2-9z"),
    ("secret:prod_jwt_2", "lucid-secret-prod-jwt-2"),
    ("a.b+c", "lucid-a-b-c"),
    ("key:A_B", "lucid-key-A-B"),
    ("key:A-B", "lucid-key-A-B"),
    ("--x--", "lucid---x--"),
    ("\u{c4}\u{d6}1", "lucid---1"),
];

#[test]
fn ts_dest_names_and_tags_are_the_connectors() {
    for (reference, name) in NAMES {
        assert_eq!(azure_secret_name(reference).as_deref(), Ok(name));
    }
    let long = azure_secret_name(&format!("key:{}", "A".repeat(300))).unwrap();
    assert_eq!(long, format!("lucid-key-{}", "A".repeat(117)));
    assert!(azure_secret_name("").unwrap_err().contains("does not map"));
    azure_secret_name(":::__").unwrap_err();
    assert_eq!(
        lucid_secret_tags("key:OPENAI", "apikey", 1_793_707_200_000.0),
        json!({"lucid-ref": "key:OPENAI", "lucid-kind": "apikey", "lucid-added": "2026-11-03T12:00:00.000Z"})
    );
}

// ---- the request ----

#[test]
fn ts_dest_a_push_goes_out_in_a_private_file_that_is_gone_afterwards() {
    let b = Bench::new();
    b.engine.put("key:LUCID_DEST_T_ONE", ONE);
    let id = b.save(&json!({}));
    b.answer(|_, r| {
        let name = &r["items"][0]["name"];
        reply(
            true,
            "pushed 1",
            json!({"pushed": [{"name": name, "version": "v7"}]}),
        )
    });
    let r = b.d.push(&id, None).unwrap();
    assert_eq!(
        serde_json::to_value(&r).unwrap(),
        json!({
            "ok": true,
            "pushed": [{"ref": "key:LUCID_DEST_T_ONE", "name": "lucid-key-LUCID-DEST-T-ONE", "version": "v7"}],
            "skipped": [], "detail": "pushed 1",
        })
    );
    assert_eq!(b.verbs(), ["put"]);
    let request = b.request(0);
    assert_eq!(
        request["destination"],
        json!({"kind": "azure-kv", "config": azure()})
    );
    let item = &request["items"][0];
    assert_eq!(item["value"], ONE);
    assert_eq!(item["tags"]["lucid-ref"], "key:LUCID_DEST_T_ONE");
}

#[test]
fn ts_dest_the_request_is_gone_after_a_failure_and_after_a_panic() {
    let b = Bench::new();
    b.engine.put("key:LUCID_DEST_T_ONE", ONE);
    let id = b.save(&json!({}));
    b.answer(|_, _| reply(false, "403: assign Key Vault Secrets Officer", json!({})));
    let r = b.d.push(&id, None).unwrap();
    assert!(!r.ok && r.detail.contains("Secrets Officer"));
    assert_eq!(b.verbs(), ["put"]);
    b.answer(|_, _| panic!("the connector broke"));
    let d = std::panic::AssertUnwindSafe(&b.d);
    std::panic::catch_unwind(|| d.push(&id, None)).unwrap_err();
    assert_eq!(b.verbs(), ["put", "put"]);
}

#[test]
fn char_dest_the_request_is_overwritten_before_it_is_removed() {
    let b = Bench::new();
    b.engine.put("key:LUCID_DEST_T_ONE", ONE);
    let id = b.save(&json!({}));
    // A second name for the same file shows what became of its bytes.
    let (kept, base) = (b.engine.scratch.0.join("kept"), b.base.clone());
    let link = kept.clone();
    b.answer(move |verb, r| {
        let dir = fs::read_dir(&base).unwrap().next().unwrap().unwrap();
        fs::hard_link(dir.path().join("put.request.json"), &link).unwrap();
        pushed_all(verb, r)
    });
    b.d.push(&id, None).unwrap();
    let bytes = fs::read(kept).unwrap();
    assert!(
        !bytes.is_empty() && bytes.iter().all(|b| *b == 0),
        "still there"
    );
}

#[test]
fn ts_dest_a_pull_reads_its_file_and_takes_what_is_new() {
    let b = Bench::new();
    let id = b.save(&json!({}));
    b.answer(|verb, r| {
        if verb == "list" {
            let items = [remote("key:LUCID_DEST_T_NEW", "2026-11-01T00:00:00.000Z")];
            return reply(true, "listed 1", json!({ "items": items }));
        }
        let out = json!({"lucid-key-LUCID-DEST-T-NEW": TWO}).to_string();
        fs::write(r["out"].as_str().unwrap(), out).unwrap();
        reply(true, "pulled 1", json!({"pulled": 1}))
    });
    let r = b.d.pull(&id, None).unwrap();
    assert!(r.ok, "{r:?}");
    assert_eq!(
        (r.added, r.updated, r.refs),
        (1, 0, vec!["key:LUCID_DEST_T_NEW".to_owned()])
    );
    assert_eq!(b.verbs(), ["list", "pull"]);
    assert_eq!(b.request(1)["names"], json!(["lucid-key-LUCID-DEST-T-NEW"]));
    assert_eq!(b.engine.get("key:LUCID_DEST_T_NEW").as_deref(), Some(TWO));
    let meta = b.engine.store.list().remove(0);
    assert_eq!(meta.source, VaultSource::DestinationPull);
    assert_eq!(meta.env_name.as_deref(), Some("LUCID_DEST_T_NEW"));
    // A reserved name: in the vault only.
    assert_eq!(b.engine.env.get("LUCID_DEST_T_NEW"), None);
}

#[test]
fn ts_dest_results_hold_no_value() {
    let b = Bench::new();
    let (secret, pulled) = ("client-SECRET-value-0003", "sk-dest-PULLED-00000000004");
    b.engine.put("key:LUCID_DEST_T_ONE", ONE);
    b.engine.put("key:LUCID_DEST_T_TWO", TWO);
    b.engine.put("secret:client", secret);
    let id = b.save(&json!({"config": {
        "vaultName": "lucid-test-kv", "cloud": "usgov", "auth": "client-secret", "tenantId": "contoso.us",
        "clientId": "11111111-2222-3333-4444-555555555555", "clientSecretRef": "secret:client",
    }}));
    b.answer(move |verb, r| {
        let echo = format!("echo {r}");
        match verb {
            "list" => {
                let items = [remote("key:LUCID_DEST_T_TWO", FUTURE)];
                reply(true, &echo, json!({ "items": items }))
            }
            "pull" => {
                let out = json!({"lucid-key-LUCID-DEST-T-TWO": pulled}).to_string();
                fs::write(r["out"].as_str().unwrap(), out).unwrap();
                reply(
                    false,
                    &format!("{echo} {pulled} sk-dest-PULLED-000"),
                    json!({}),
                )
            }
            "put" => {
                let mut all = pushed_all(verb, r);
                all.detail = echo;
                all
            }
            _ => reply(false, &format!("denied {echo}"), json!({})),
        }
    });
    let checked = b.d.check(&id).unwrap();
    assert!(!checked.ok);
    let all = format!(
        "{checked:?} {:?} {:?} {:?} {}",
        b.d.push(&id, None).unwrap(),
        b.d.list(&id).unwrap(),
        b.d.pull(&id, None).unwrap(),
        b.d.view().unwrap(),
    );
    for v in [ONE, TWO, secret, pulled, "sk-dest-PULLED"] {
        assert!(!all.contains(v), "{all}");
    }
    assert!(all.contains("[redacted]"));
    // It did reach the connector, in place of its ref.
    let config = &b.request(0)["destination"]["config"];
    assert_eq!(config["clientSecret"], secret);
    assert_eq!(config.get("clientSecretRef"), None);
    assert_eq!(b.verbs().len(), 5);
}

// ---- without the add-on ----

#[test]
fn ts_dest_without_the_addon_every_call_is_refused_and_a_backup_says_so() {
    let b = Bench::new();
    let id = b.save(&json!({"autoBackup": true}));
    b.addon.installed.store(false, Ordering::SeqCst);
    let view = b.d.view().unwrap();
    assert_eq!(view["addon"]["installed"], false);
    assert_eq!(view["addon"]["version"], Value::Null);
    let refused = [
        b.d.push(&id, None).unwrap_err(),
        b.d.pull(&id, None).unwrap_err(),
        b.d.check(&id).unwrap_err(),
        b.d.list(&id).unwrap_err(),
    ];
    for e in refused {
        assert_eq!(e.status, 409);
        assert!(e.message.contains("Enterprise add-on not installed"));
    }
    assert_eq!(b.d.push("nobody", None).unwrap_err().status, 404);
    b.engine.put("key:LUCID_DEST_T_ONE", ONE);
    b.d.flush_auto_backup();
    let last = b.d.view().unwrap()["destinations"][0]["lastAutoBackup"].clone();
    assert_eq!((&last["ok"], &last["pushed"]), (&json!(false), &json!(0)));
    assert!(
        last["detail"]
            .as_str()
            .unwrap()
            .contains("add-on not installed")
    );
    assert_eq!(b.verbs().len(), 0);
    assert!(b.d.remove(&id).unwrap());
    assert!(!b.d.remove(&id).unwrap());
    assert_eq!(b.d.stored().unwrap().len(), 0);
}

// ---- automatic backup ----

#[test]
fn ts_dest_each_burst_of_new_secrets_is_one_push_to_the_destinations_that_want_it() {
    let burst = || {
        let b = Bench::new();
        b.save(&json!({"autoBackup": true}));
        b.save(&json!({"name": "Manual", "config": {"vaultName": "lucid-manual-kv", "cloud": "public", "auth": "azure-cli"}}));
        let start = std::time::Instant::now();
        b.engine.put("key:LUCID_DEST_T_ONE", ONE);
        b.engine.put("key:LUCID_DEST_T_TWO", TWO);
        // A push waits 250 ms for more. Two secrets further apart, on a loaded machine, are no burst.
        (start.elapsed() < Duration::from_millis(200)).then_some(b)
    };
    let b = (0..50)
        .find_map(|_| burst())
        .expect("two secrets in 200 ms");
    b.d.flush_auto_backup();
    assert_eq!(b.verbs(), ["put"]);
    let request = b.request(0);
    assert_eq!(
        request["destination"]["config"]["vaultName"],
        "lucid-test-kv"
    );
    assert_eq!(request["items"].as_array().unwrap().len(), 2);
    let store = &b.engine.store;
    store
        .rotate("key:LUCID_DEST_T_ONE", "sk-dest-ROTATED-5", None)
        .unwrap();
    // On its own, a moment later.
    let start = std::time::Instant::now();
    while b.addon.calls.lock().unwrap().len() < 2 {
        assert!(start.elapsed() < Duration::from_secs(20), "never pushed");
        std::thread::sleep(Duration::from_millis(10));
    }
    b.d.flush_auto_backup();
    let items = b.request(1)["items"].clone();
    assert_eq!(items.as_array().unwrap().len(), 1);
    assert_eq!(items[0]["value"], "sk-dest-ROTATED-5");
    // What comes back from a backup is not new.
    let mut entry = store.export_entries().unwrap().remove(0);
    entry.meta.reference = "key:LUCID_DEST_T_NEW".to_owned();
    store.import_entries(&[ImportEntry::from(&entry)]).unwrap();
    b.d.flush_auto_backup();
    assert_eq!(b.verbs().len(), 2);
    let last = b.d.view().unwrap()["destinations"][0]["lastAutoBackup"].clone();
    assert_eq!((&last["ok"], &last["pushed"]), (&json!(true), &json!(1)));
}

// ---- push and pull ----

fn restore(b: &Bench, reference: &str, value: &str) {
    let meta = VaultMetaPatch {
        kind: Some(lucid_vault::engine_vault::VaultKind::Apikey),
        updated_at: Some(1.0),
        ..VaultMetaPatch::default()
    };
    let entry = ImportEntry {
        reference: reference.to_owned(),
        value: value.into(),
        meta,
    };
    b.engine.store.import_entries(&[entry]).unwrap();
}

#[test]
fn ts_dest_two_refs_with_one_name_there_are_both_left_out() {
    let b = Bench::new();
    restore(&b, "key:A-B", "sk-dest-COLLIDE-00000002");
    b.engine.put("key:A_B", "sk-dest-COLLIDE-00000001");
    b.engine.put("key:LUCID_DEST_T_ONE", ONE);
    let id = b.save(&json!({}));
    let r = b.d.push(&id, None).unwrap();
    let mut skipped: Vec<_> = r.skipped.iter().map(|s| s.reference.as_str()).collect();
    skipped.sort_unstable();
    assert_eq!(skipped, ["key:A-B", "key:A_B"]);
    assert_eq!(r.pushed.len(), 1);
    assert_eq!(r.detail, "ok (2 skipped)");
    let some = ["key:LUCID_DEST_T_ONE".to_owned(), "nobody".to_owned()];
    let r = b.d.push(&id, Some(&some)).unwrap();
    assert_eq!(
        (r.pushed.len(), r.skipped[0].reason.as_str()),
        (1, "not in the vault")
    );
}

#[test]
fn ts_dest_a_pull_takes_only_what_is_newer_and_all_of_it_or_nothing() {
    let b = Bench::new();
    b.engine.put("key:LUCID_DEST_T_ONE", ONE);
    b.engine.put("key:LUCID_DEST_T_TWO", TWO);
    let id = b.save(&json!({}));
    let mut other_name = remote("key:LUCID_DEST_T_ONE", FUTURE);
    other_name["name"] = json!("lucid-key-OTHER");
    let items = json!([
        remote("key:LUCID_DEST_T_ONE", PAST),
        remote("key:LUCID_DEST_T_TWO", FUTURE),
        {"name": "someone-elses-secret", "tags": {}},
        other_name,
    ]);
    let newer = "sk-dest-TWO-REMOTE-NEWER-3";
    let mut out = [
        json!({}),
        json!([]),
        json!({"lucid-key-LUCID-DEST-T-TWO": newer}),
    ]
    .into_iter();
    b.answer(move |verb, r| {
        if verb == "list" {
            return reply(true, "listed", json!({ "items": items }));
        }
        assert_eq!(r["names"], json!(["lucid-key-LUCID-DEST-T-TWO"]));
        let text = out.next().unwrap().to_string();
        fs::write(r["out"].as_str().unwrap(), text).unwrap();
        reply(true, "pulled", json!({}))
    });
    assert_eq!(b.d.list(&id).unwrap().unmapped, 2);
    // The name is missing, then the answer is no object.
    for why in ["lacked 1 of 1", "unreadable"] {
        let r = b.d.pull(&id, None).unwrap();
        assert!(!r.ok && r.detail.contains(why), "{r:?}");
        assert_eq!(b.engine.get("key:LUCID_DEST_T_TWO").as_deref(), Some(TWO));
    }
    let r = b.d.pull(&id, None).unwrap();
    assert_eq!((r.ok, r.added, r.updated), (true, 0, 1));
    assert_eq!(b.engine.get("key:LUCID_DEST_T_TWO").as_deref(), Some(newer));
    assert_eq!(b.engine.get("key:LUCID_DEST_T_ONE").as_deref(), Some(ONE));
    let list = b.engine.store.list();
    assert!(list.iter().all(|m| m.source == VaultSource::Typed));
}

#[test]
fn char_dest_nothing_is_pulled_into_a_vault_that_does_not_open() {
    let b = Bench::new();
    b.engine.put("key:LUCID_DEST_T_ONE", ONE);
    let id = b.save(&json!({}));
    let file = b.engine.scratch.vault().join("secrets.v1.json");
    fs::write(&file, "{}").unwrap();
    b.answer(|_, _| {
        let items = [remote("key:LUCID_DEST_T_ONE", FUTURE)];
        reply(true, "listed", json!({ "items": items }))
    });
    assert_eq!(b.d.pull(&id, None).unwrap_err().status, 500);
    assert_eq!(b.d.push(&id, None).unwrap_err().status, 500);
    assert_eq!(fs::read_to_string(&file).unwrap(), "{}");
}

#[test]
fn ts_dest_a_push_goes_out_in_batches_and_a_failed_one_ends_it() {
    let b = Bench::new();
    let n = PUSH_BATCH_SIZE * 2 + 3;
    let base = {
        b.engine.put("key:X", "sk-dest-BATCH-0000");
        b.engine.store.export_entries().unwrap().remove(0)
    };
    let many: Vec<ImportEntry> = (0..n)
        .map(|i| {
            let mut e: VaultEntry = base.clone();
            e.meta.reference = format!("key:VDEST_BATCH_{i:03}");
            ImportEntry::from(&e)
        })
        .collect();
    b.engine.store.delete("key:X").unwrap();
    b.engine.store.import_entries(&many).unwrap();
    let id = b.save(&json!({}));
    let r = b.d.push(&id, None).unwrap();
    assert_eq!((r.ok, r.pushed.len()), (true, n));
    assert_eq!(b.verbs(), ["put", "put", "put"]);
    assert_eq!(
        b.request(0)["items"].as_array().unwrap().len(),
        PUSH_BATCH_SIZE
    );
    let mut calls = 0;
    b.answer(move |verb, r| {
        calls += 1;
        if calls == 1 {
            pushed_all(verb, r)
        } else {
            reply(false, "throttled", json!({}))
        }
    });
    let r = b.d.push(&id, None).unwrap();
    assert_eq!((r.ok, r.pushed.len()), (false, PUSH_BATCH_SIZE));
    assert_eq!(
        r.detail,
        format!("ok; throttled (stopped after 25 of {n} pushed)")
    );
    assert_eq!(b.verbs().len(), 5);
}

#[test]
fn ts_dest_without_a_private_folder_nothing_is_written_or_run() {
    let b = Bench::new();
    b.engine.put("key:LUCID_DEST_T_ONE", ONE);
    let id = b.save(&json!({}));
    let (host, base) = (b.engine.host.clone(), b.base.clone());
    let d = Destinations::with_dirs(
        Arc::clone(&b.engine.store),
        Arc::clone(&b.engine.env),
        Arc::<Settings>::clone(&b.settings),
        Arc::<FakeAddon>::clone(&b.addon),
        Box::new(move |prefix| {
            let options = DirOptions {
                bases: Some(vec![base.clone()]),
                user_only: Some(&|_| false),
                ..DirOptions::new(host.clone())
            };
            create_user_only_dir(prefix, &options)
        }),
    );
    let e = d.push(&id, None).unwrap_err();
    assert_eq!(e.status, 500);
    assert_eq!(b.verbs().len(), 0);
}

#[test]
fn ts_dest_a_pulled_key_is_used_unless_its_name_is_reserved() {
    let b = Bench::new();
    let id = b.save(&json!({}));
    let held = [
        ("key:NODE_OPTIONS", "--require ./x-0001.js"),
        ("key:OPENAI_API_KEY", ONE),
    ];
    b.answer(move |verb, r| {
        if verb == "list" {
            let items = held.map(|(k, _)| remote(k, PAST));
            return reply(true, "listed", json!({ "items": items }));
        }
        let all: serde_json::Map<String, Value> = held
            .iter()
            .map(|(k, v)| (azure_secret_name(k).unwrap(), json!(v)))
            .collect();
        let out = Value::Object(all).to_string();
        fs::write(r["out"].as_str().unwrap(), out).unwrap();
        reply(true, "pulled", json!({}))
    });
    assert_eq!(b.d.pull(&id, None).unwrap().added, 2);
    assert_eq!(
        b.engine.env.get("NODE_OPTIONS"),
        b.engine.host.env.get("NODE_OPTIONS").cloned()
    );
    assert_eq!(b.engine.env.get("OPENAI_API_KEY").as_deref(), Some(ONE));
}

// ---- the settings ----

#[test]
fn ts_dest_settings_hold_no_secret_and_an_edit_keeps_id_and_date() {
    let b = Bench::new();
    let with = |k: &str, v: Value| {
        let mut c = azure();
        c[k] = v;
        json!({"name": "x", "kind": "azure-kv", "config": c})
    };
    let bad = [
        with("clientSecret", json!("client-SECRET-value-0003")),
        with("auth", json!("client-secret")),
        with("clientSecretRef", json!("secret:not_there")),
        with("vaultName", json!("a--b")),
        with("cloud", json!("china")),
        json!({"name": "x", "kind": "aws-sm", "config": {"secretAccessKey": "AKIA-SECRET-value-000"}}),
        json!({"name": "x", "kind": "nope", "config": {}}),
        json!([]),
    ];
    for input in bad {
        let e = b.d.save(&input).unwrap_err();
        assert_eq!(e.status, 400, "{input}");
        assert!(!e.message.contains("SECRET-value"), "{e}");
    }
    assert_eq!(b.d.stored().unwrap().len(), 0);
    let id = b.save(&json!({"name": "  Gov KV ", "autoBackup": true}));
    // A field of another build.
    b.settings.0.lock().unwrap()[0]["addedAt"] = json!(5);
    let first = b.d.stored().unwrap().remove(0);
    assert_eq!(
        (&first["name"], &first["autoBackup"]),
        (&json!("Gov KV"), &json!(true))
    );
    b.save(&json!({"id": id, "name": "Gov KV 2"}));
    let edited = b.d.stored().unwrap();
    assert_eq!(
        edited,
        [
            json!({"id": id, "name": "Gov KV 2", "kind": "azure-kv", "config": azure(), "addedAt": 5})
        ]
    );
    assert_eq!(
        b.d.set_auto_backup(&id, true).unwrap().unwrap()["autoBackup"],
        true
    );
    assert_eq!(
        b.d.set_auto_backup(&id, false)
            .unwrap()
            .unwrap()
            .get("autoBackup"),
        None
    );
    assert_eq!(b.d.set_auto_backup("nobody", true).unwrap(), None);
    for i in 1..20 {
        b.save(&json!({"name": format!("n{i}")}));
    }
    let e =
        b.d.save(&json!({"name": "x", "kind": "azure-kv", "config": azure()}));
    assert_eq!(e.unwrap_err().message, "at most 20 destinations");
}

// ---- cleaning ----

#[test]
fn ts_dest_scrubbing_takes_every_form() {
    let v = "sk-\"quoted\"\\path?>>~~0001";
    let quoted = Value::from(v).to_string();
    let standard = base64::engine::general_purpose::STANDARD.encode(v);
    let url = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v);
    let text = format!("{v} | {} | {standard} | {url}", quoted.trim_matches('"'));
    assert_eq!(
        scrub_values(&text, &[v]),
        "[redacted] | [redacted] | [redacted] | [redacted]"
    );
    assert_eq!(scrub_values("abc", &["abc"]), "abc");
    // One value inside another, and one at the end of the text that is not whole.
    assert_eq!(
        scrub_values("x abcdefgh", &["abcd", "abcdefgh"]),
        "x [redacted]"
    );
    assert_eq!(scrub_values("x abcdef", &["abcdefgh"]), "x [redacted]");
    assert_eq!(scrub_values("x abc", &["abcdefgh"]), "x abc");
}

#[test]
fn char_dest_scrubbing_takes_a_value_in_an_address_and_in_a_form() {
    let v = "Fk+e/9~not=real&x y\u{e9}%25";
    let b64 = base64::engine::general_purpose::STANDARD.encode("??>>~~k1");
    assert_eq!(b64, "Pz8+Pn5+azE=");
    for text in [
        "Fk%2Be%2F9~not%3Dreal%26x%20y%C3%A9%2525",
        "Fk%2be%2f9~not%3dreal%26x%20y%c3%a9%2525",
        "Fk%2Be%2F9%7Enot%3Dreal%26x+y%C3%A9%2525",
        // A program that leaves some of them as they are.
        "Fk%2Be/9~not=real%26x%20y\u{e9}%2525",
        "Pz8%2BPn5%2BazE%3D",
        "Pz8%2BPn5%2BazE",
    ] {
        let secrets = [v, "??>>~~k1"];
        let line = format!("GET /x?secret={text}&y=%20\u{e9}+z");
        assert_eq!(
            scrub_values(&line, &secrets),
            "GET /x?secret=[redacted]&y=%20\u{e9}+z",
            "{text}"
        );
    }
    // Cut off inside, also inside one sign.
    for end in ["Fk%2Be%2F9", "Fk%2Be%2", "Fk%2Be%"] {
        assert_eq!(scrub_values(&format!("s={end}"), &[v]), "s=[redacted]");
    }
    assert_eq!(scrub_values("s=Fk%2B", &[v]), "s=Fk%2B");
}

#[test]
fn diff_dest_the_pure_functions_answer_as_the_typescript() {
    let names: Vec<&str> = NAMES
        .iter()
        .map(|n| n.0)
        .chain(["", "::", "\u{1f600}a"])
        .collect();
    let long = "x".repeat(301);
    let scrub = json!([
        ["a sk-1234 b c2stMTIzNA== \"q", ["sk-1234", "abc"]],
        ["none", []]
    ]);
    let inputs = json!([
        null, [], "x", {"name": 1}, {"name": "n".repeat(81), "kind": "azure-kv", "config": []},
        {"name": " n ", "kind": "azure-kv", "config": azure()},
        {"id": "", "name": "n", "kind": "azure-kv", "config": azure(), "autoBackup": true},
        {"id": "a b", "name": "n", "kind": "azure-kv", "config": {"vaultName": "1ab", "x": "y", "tenantId": "-", "clientId": " "}},
        {"id": "ok_1-", "name": "n", "kind": "azure-kv", "config": {"vaultName": "ab-", "cloud": "public", "auth": "client-secret"}},
        {"name": "n", "kind": "gcp-sm", "config": {"project": " p ", "empty": "  ", "n": 1, "l": long}},
        {"name": "n", "kind": "aws-sm", "config": {"apiKey": "v", "keyRef": "v", "1x": "v", "PASSWORD": "v"}},
        {"name": "n", "kind": "hashicorp-vault", "config": (0..13).map(|i| (format!("k{i:02}"), json!("v"))).collect::<serde_json::Map<_, _>>()},
    ]);
    let s = vault_common::Scratch::new("dest");
    let file = s.0.join("input.json");
    fs::write(
        &file,
        json!({"names": names, "scrub": scrub, "inputs": inputs}).to_string(),
    )
    .unwrap();
    let mut command = bun("interop_vault_destinations.ts", &s);
    command.arg(file);
    let theirs: Value = serde_json::from_str(&output(command)).unwrap();
    let or_error = |r: Result<Value, String>| r.unwrap_or_else(|e| json!({ "error": e }));
    let ours: Vec<Value> = names
        .iter()
        .map(|n| or_error(azure_secret_name(n).map(Value::from)))
        .collect();
    assert_eq!(theirs["names"], json!(ours));
    let times = std::iter::successors(Some(1_700_000_000_000.0), |t| Some(t + 1.0));
    let ours: Vec<Value> = names
        .iter()
        .zip(times)
        .map(|(n, t)| lucid_secret_tags(n, "pem", t))
        .collect();
    assert_eq!(theirs["tags"], json!(ours));
    for (case, theirs) in scrub
        .as_array()
        .unwrap()
        .iter()
        .zip(theirs["scrub"].as_array().unwrap())
    {
        let secrets: Vec<&str> = case[1]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(
            &json!(scrub_values(case[0].as_str().unwrap(), &secrets)),
            theirs
        );
    }
    for (input, theirs) in inputs
        .as_array()
        .unwrap()
        .iter()
        .zip(theirs["inputs"].as_array().unwrap())
    {
        let ours = validate_destination_input(input, &BTreeSet::new()).map(|d| {
            let mut o = json!({"name": d.name, "kind": d.kind, "config": d.config, "autoBackup": d.auto_backup});
            if let Some(id) = d.id {
                o["id"] = id.into();
            }
            o
        });
        // The problems of one input may come in another order: its fields are sorted here.
        let sorted = |v: &Value| match v["error"].as_str() {
            Some(e) => {
                let mut all: Vec<&str> = e
                    .trim_start_matches("invalid destination: ")
                    .split("; ")
                    .collect();
                all.sort_unstable();
                json!(all)
            }
            None => v.clone(),
        };
        let ours = or_error(ours.map_err(|e| e.message));
        assert_eq!(sorted(&ours), sorted(theirs), "{input}");
    }
}

// ---- the start and the end of an engine ----

#[test]
fn char_lifecycle_folders_an_engine_left_go_at_the_start_and_its_own_at_the_end() {
    let e = Engine::new();
    let base = e.scratch.0.join("tmp");
    fs::create_dir(&base).unwrap();
    let mut host = e.host.clone();
    for k in ["TMPDIR", "TEMP", "TMP"] {
        host.env
            .insert(k.to_owned(), base.to_str().unwrap().to_owned());
    }
    // Only this folder: the machine's own temp folder is not the test's to clean.
    host.env.remove("LOCALAPPDATA");
    host.env.remove("XDG_RUNTIME_DIR");
    let files = EnvFiles::new(
        Arc::clone(&e.store),
        Arc::clone(&e.env),
        host.clone(),
        None,
        e.scratch.0.join("data").join(MATERIALIZED_FILE),
    );
    let options = DirOptions {
        bases: Some(vec![base.clone()]),
        ..DirOptions::new(host.clone())
    };
    let own = create_user_only_dir(REQUEST_DIR_PREFIX, &options).unwrap();
    let left = base.join(format!("{REQUEST_DIR_PREFIX}left01"));
    fs::create_dir(&left).unwrap();
    fs::write(left.join("put.request.json"), ONE).unwrap();
    let other = base.join("other-folder");
    fs::create_dir(&other).unwrap();
    startup_cleanup(&files, host.clone());
    assert!(!left.exists() && own.exists() && other.exists());
    shutdown_cleanup(&files, host);
    assert!(!own.exists() && other.exists());
}
