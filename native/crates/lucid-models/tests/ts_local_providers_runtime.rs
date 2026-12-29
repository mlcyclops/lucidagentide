// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/local_providers_runtime.test.ts`. Mapping: PORTING.md.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use lucid_models::local_providers::{
    LocalAuthKind, LocalModelCompat, LocalModelDef, LocalProviderApi, LocalProviderDef,
    OmpConfigOverlay, Zone, to_omp_runtime_overlay,
};
use lucid_models::local_providers_runtime::*;
use lucid_policy::network_whitelist::{AuthKind, EntryKind, NetZone, TrustScope, load_whitelist};
use lucid_policy::resolved::Resolver;
use serde_json::Value;

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "lucid-lpr-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("temp dir");
        Self(path)
    }

    fn yaml(&self) -> PathBuf {
        self.0.join("models.yml")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn model(id: &str) -> LocalModelDef {
    LocalModelDef {
        id: id.into(),
        name: None,
        context_window: None,
        max_tokens: None,
        reasoning: None,
        vision: None,
        supports_tools: None,
        compat: None,
    }
}

fn def() -> LocalProviderDef {
    let mut llama = model("llama-3.1-70b");
    llama.name = Some("Llama 3.1 70B".into());
    LocalProviderDef {
        id: "dgx1".into(),
        name: "DGX Vienna".into(),
        omp_provider: "dgx-vienna".into(),
        base_url: "https://10.20.30.40:8000/v1".into(),
        api: LocalProviderApi::OpenaiCompletions,
        auth_kind: LocalAuthKind::Bearer,
        vault_ref: Some("cred_dgx".into()),
        header_name: None,
        zone: Zone::Internal,
        enclave: None,
        models: vec![llama],
        enabled: true,
        created_at: 1_700_000_000_000.0,
        updated_at: 1_700_000_000_000.0,
    }
}

fn open_def() -> LocalProviderDef {
    LocalProviderDef {
        auth_kind: LocalAuthKind::None,
        vault_ref: None,
        ..def()
    }
}

fn overlay(defs: &[LocalProviderDef], refs: &[&str]) -> OmpConfigOverlay {
    let refs: BTreeSet<String> = refs.iter().map(|&r| r.to_owned()).collect();
    to_omp_runtime_overlay(defs, &refs).overlay
}

fn providers(text: &str) -> Value {
    serde_json::from_str::<Value>(text).expect("json")["providers"].take()
}

fn written(path: &Path) -> String {
    fs::read_to_string(path).expect("models.yml")
}

#[test]
fn ts_local_providers_runtime_fresh_file_is_just_our_providers_marked_managed() {
    let r = merge_models_yaml("", &overlay(&[open_def()], &[]), &[]).expect("merge");
    assert!(providers(&r.content).get("dgx-vienna").is_some());
    assert_eq!(r.managed_ids, ["dgx-vienna"]);
    assert_eq!(r.preserved, 0);
}

#[test]
fn ts_local_providers_runtime_preserves_a_non_lucid_provider_replaces_a_managed_one_and_drops_a_stale_id()
 {
    let existing = r#"{"providers":{
        "hand-authored":{"baseUrl":"http://x/v1","api":"openai-completions","auth":"none","models":[{"id":"m"}]},
        "dgx-vienna":{"baseUrl":"OLD","api":"openai-completions","models":[]},
        "old-lucid":{"baseUrl":"STALE","api":"openai-completions","models":[]}}}"#;
    let managed = ["dgx-vienna".to_owned(), "old-lucid".to_owned()];
    let r = merge_models_yaml(existing, &overlay(&[open_def()], &[]), &managed).expect("merge");
    assert!(!format!("{r:?}").contains("hand-authored"), "{r:?}");
    let p = providers(&r.content);
    assert!(p.get("hand-authored").is_some());
    assert_eq!(p.get("old-lucid"), None);
    assert_eq!(p["dgx-vienna"]["baseUrl"], "https://10.20.30.40:8000/v1");
    assert_eq!(r.preserved, 1);
}

#[test]
fn ts_local_providers_runtime_refuses_to_overwrite_a_file_it_cannot_parse() {
    let yaml = "providers:\n  ollama: # a yaml comment\n    baseUrl: http://x";
    let err = merge_models_yaml(yaml, &overlay(&[def()], &["cred_dgx"]), &[]).expect_err("yaml");
    assert!(err.to_string().contains("refusing to overwrite"));
}

#[test]
fn ts_local_providers_runtime_authed_provider_secret_lands_in_child_env_only() {
    let dir = Dir::new();
    let r = materialize_local_providers(
        &[def()],
        |r| (r == "cred_dgx").then(|| "sk-live-DGX".to_owned()),
        &dir.yaml(),
    );
    assert!(r.wrote, "{:?}", r.write_reason);
    assert_eq!(r.included, ["dgx-vienna"]);
    assert_eq!(
        r.child_env,
        BTreeMap::from([(
            "LUCID_LP_DGX_VIENNA_KEY".to_owned(),
            "sk-live-DGX".to_owned()
        )])
    );
    let text = written(&dir.yaml());
    assert!(text.contains("LUCID_LP_DGX_VIENNA_KEY"));
    assert!(!text.contains("sk-live-DGX"));
    assert!(!format!("{r:?}").contains("sk-live-DGX"), "{r:?}");
}

#[test]
fn ts_local_providers_runtime_no_vault_secret_skips_the_provider_and_still_writes() {
    let dir = Dir::new();
    let r = materialize_local_providers(&[def()], |_| None, &dir.yaml());
    assert_eq!(r.included, Vec::<String>::new());
    assert_eq!(r.child_env, BTreeMap::new());
    assert_eq!(r.skipped[0].id, "dgx-vienna");
    assert!(r.wrote);
}

#[test]
fn ts_local_providers_runtime_an_open_provider_needs_no_vault_and_still_routes() {
    let dir = Dir::new();
    let r = materialize_local_providers(&[open_def()], |_| None, &dir.yaml());
    assert_eq!(r.included, ["dgx-vienna"]);
    assert_eq!(r.child_env, BTreeMap::new());
    assert_eq!(
        providers(&written(&dir.yaml()))["dgx-vienna"]["auth"],
        "none"
    );
}

/// The defs are what `draftFromForm` returns for the two forms (the renderer is not ported).
#[test]
fn ts_local_providers_runtime_the_add_forms_context_window_reaches_every_model() {
    let dir = Dir::new();
    let spark =
        |name: &str, id: &str, host: &str, ids: &[&str], window: Option<f64>| LocalProviderDef {
            id: id.into(),
            name: name.into(),
            omp_provider: id.into(),
            base_url: format!("http://{host}:8000/v1"),
            models: ids
                .iter()
                .map(|&m| LocalModelDef {
                    context_window: window,
                    ..model(m)
                })
                .collect(),
            ..open_def()
        };
    let typed = spark(
        "Spark Phi",
        "spark_phi",
        "10.0.0.5",
        &["milgis-phi4", "bespoke-merge-v9"],
        Some(32768.0),
    );
    let blank = spark(
        "Spark Other",
        "spark_other",
        "10.0.0.6",
        &["bespoke-merge-v9"],
        None,
    );
    materialize_local_providers(&[typed, blank], |_| None, &dir.yaml());
    let p = providers(&written(&dir.yaml()));
    let windows: Vec<&Value> = p["spark_phi"]["models"]
        .as_array()
        .expect("models")
        .iter()
        .map(|m| &m["contextWindow"])
        .collect();
    assert_eq!(windows, [32768, 32768]);
    assert_eq!(p["spark_other"]["models"][0]["contextWindow"], 8192);
}

/// The def is what `planModelEndpointAdd` returns for the endpoint file (`model_endpoints` is not
/// ported, so its "Add never attests an enclave" assertion stays in TS).
#[test]
fn ts_local_providers_runtime_an_endpoint_files_reasoning_and_compat_reach_models_yml() {
    let dir = Dir::new();
    let added = LocalProviderDef {
        id: "spark-glm".into(),
        name: "Spark GLM".into(),
        omp_provider: "spark_glm".into(),
        base_url: "http://127.0.0.1:8000/v1".into(),
        vault_ref: Some("SPARK_GLM_KEY".into()),
        models: vec![LocalModelDef {
            context_window: Some(65536.0),
            reasoning: Some(false),
            compat: Some(LocalModelCompat {
                thinking_format: Some("qwen".into()),
                reasoning_content_field: None,
                supports_reasoning_effort: None,
            }),
            ..model("zai-org/GLM-5.3-Flash-FP8")
        }],
        ..def()
    };
    materialize_local_providers(
        &[added],
        |r| (r == "SPARK_GLM_KEY").then(|| "k".to_owned()),
        &dir.yaml(),
    );
    let m = providers(&written(&dir.yaml()))["spark_glm"]["models"][0].take();
    assert_eq!(m["contextWindow"], 65536);
    assert_eq!(m["reasoning"], false);
    assert_eq!(m["compat"], serde_json::json!({ "thinkingFormat": "qwen" }));
}

#[test]
fn ts_local_providers_runtime_builds_a_stable_ip_entry_bound_to_the_vault() {
    let e = local_provider_egress_entry(&def(), 1_700_000_000_000.0, None).expect("entry");
    assert_eq!(e.id, "lp_dgx1");
    assert_eq!(e.kind, EntryKind::Ip);
    assert_eq!(e.pattern, "10.20.30.40");
    assert_eq!(e.zone, NetZone::Internal);
    assert_eq!(e.scope, TrustScope::Always);
    let auth = e.auth.expect("auth");
    assert_eq!(auth.kind, AuthKind::Apikey);
    assert_eq!(auth.vault_ref, "cred_dgx");
}

#[test]
fn ts_local_providers_runtime_disabled_has_no_entry_and_open_has_no_auth() {
    let disabled = LocalProviderDef {
        enabled: false,
        ..def()
    };
    assert_eq!(local_provider_egress_entry(&disabled, 1.0, None), None);
    let entry = local_provider_egress_entry(&open_def(), 1.0, None).expect("entry");
    assert_eq!(entry.auth, None);
}

#[test]
fn local_providers_runtime_path_is_the_relocation_else_under_home() {
    let home = Path::new("/home/n");
    assert_eq!(
        models_yaml_path(Some("/t/m.yml"), home),
        Path::new("/t/m.yml")
    );
    let default = home.join(".omp").join("agent").join("models.yml");
    assert_eq!(models_yaml_path(None, home), default);
    assert_eq!(models_yaml_path(Some(""), home), default);
}

#[test]
fn local_providers_runtime_an_unreadable_or_foreign_file_is_left_exactly_as_it_was() {
    for bytes in [
        &b"providers:\n  a: {}\n"[..],
        b"[1]",
        b"{\"providers\":[]}",
        b"{\"providers\":{\"x\":\"\xff\"}}",
    ] {
        let dir = Dir::new();
        fs::write(dir.yaml(), bytes).expect("seed");
        let r = materialize_local_providers(&[open_def()], |_| None, &dir.yaml());
        assert!(!r.wrote);
        assert!(
            r.write_reason
                .expect("reason")
                .contains("refusing to overwrite")
        );
        assert_eq!(fs::read(dir.yaml()).expect("read"), bytes);
    }
    // A folder where the file belongs cannot be read, so it is not treated as empty.
    let dir = Dir::new();
    fs::create_dir(dir.yaml()).expect("folder");
    let r = materialize_local_providers(&[open_def()], |_| None, &dir.yaml());
    assert!(!r.wrote);
}

#[test]
fn local_providers_runtime_a_removed_provider_leaves_the_file_and_nothing_to_do_writes_nothing() {
    let dir = Dir::new();
    let nothing = materialize_local_providers(&[], |_| None, &dir.yaml());
    assert_eq!(nothing, MaterializeResult::default());
    assert!(!dir.yaml().exists());
    fs::write(dir.yaml(), r#"{"zeta":1,"providers":{"mine":{}}}"#).expect("seed");
    materialize_local_providers(&[open_def()], |_| None, &dir.yaml());
    let r = materialize_local_providers(&[], |_| None, &dir.yaml());
    assert!(r.wrote);
    assert_eq!(
        written(&dir.yaml()),
        "{\n  \"zeta\": 1,\n  \"providers\": {\n    \"mine\": {}\n  }\n}"
    );
}

#[cfg(unix)]
#[test]
fn local_providers_runtime_a_symlinked_models_yml_stays_a_link_and_the_file_is_owner_only() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = Dir::new();
    let real = dir.0.join("real.yml");
    fs::write(&real, "{}").expect("seed");
    std::os::unix::fs::symlink(&real, dir.yaml()).expect("link");
    assert!(materialize_local_providers(&[open_def()], |_| None, &dir.yaml()).wrote);
    assert!(fs::symlink_metadata(dir.yaml()).expect("stat").is_symlink());
    assert!(written(&real).contains("dgx-vienna"));
    let mode = fs::metadata(&real).expect("stat").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn local_providers_runtime_registering_twice_keeps_one_entry_per_provider() {
    let dir = Dir::new();
    let file = dir.0.join("lucid-whitelist.json");
    let defs = [def()];
    assert_eq!(register(&defs, 1.0, &file), 1);
    assert_eq!(register(&defs, 2.0, &file), 1);
    let store = load_whitelist(&file);
    assert_eq!(store.entries.len(), 1);
    assert_eq!(store.entries[0].added_at, Some(2.0));
    let off = [LocalProviderDef {
        enabled: false,
        ..def()
    }];
    let other = dir.0.join("none.json");
    assert_eq!(register(&off, 1.0, &other), 0);
    assert!(!other.exists());
}

#[test]
fn local_providers_runtime_two_launches_at_once_both_write_and_the_id_list_names_what_is_in_the_file()
 {
    let dir = Dir::new();
    fs::write(dir.yaml(), r#"{"providers":{"mine":{}}}"#).expect("seed");
    let list = dir.0.join(".lucid-local-managed.json");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < end {
        std::thread::scope(|scope| {
            for name in ["one", "two"] {
                let yaml = dir.yaml();
                scope.spawn(move || {
                    let mine = LocalProviderDef {
                        omp_provider: name.into(),
                        ..open_def()
                    };
                    let r = materialize_local_providers(&[mine], |_| None, &yaml);
                    assert_eq!(r.write_reason, None, "{name}");
                });
            }
        });
        let file: Value = serde_json::from_str(&written(&dir.yaml())).expect("models.yml");
        let ids: Vec<String> = serde_json::from_str(&written(&list)).expect("id list");
        let found: Vec<&String> = file["providers"]
            .as_object()
            .expect("providers")
            .keys()
            .collect();
        assert_eq!(found, [&"mine".to_owned(), &ids[0]], "{ids:?}");
        assert_eq!(ids.len(), 1);
    }
    let left = fs::read_dir(&dir.0).expect("folder").count();
    assert_eq!(left, 2, "no temp file is left");
}

#[test]
fn local_providers_runtime_two_launches_at_once_both_keep_their_whitelist_entries() {
    let dir = Dir::new();
    let file = dir.0.join("lucid-whitelist.json");
    let named = |id: &str| LocalProviderDef {
        id: id.into(),
        ..def()
    };
    let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < end {
        let _ = fs::remove_file(&file);
        register(&[named("mine")], 1.0, &file);
        std::thread::scope(|scope| {
            for id in ["one", "two"] {
                let (def, file) = (named(id), &file);
                scope.spawn(move || register(&[def], 1.0, file));
            }
        });
        let mut ids: Vec<String> = load_whitelist(&file)
            .entries
            .into_iter()
            .map(|e| e.id)
            .collect();
        ids.sort();
        assert_eq!(ids, ["lp_mine", "lp_one", "lp_two"]);
    }
    assert_eq!(
        fs::read_dir(&dir.0).expect("folder").count(),
        1,
        "no temp file is left"
    );
}

/// The registration with a resolver that knows no name.
fn register(defs: &[LocalProviderDef], now: f64, file: &std::path::Path) -> usize {
    register_with(defs, now, file, &no_names())
}

fn register_with(
    defs: &[LocalProviderDef],
    now: f64,
    file: &std::path::Path,
    resolve: &Resolver,
) -> usize {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(register_local_provider_egress(defs, now, file, resolve))
}

fn no_names() -> Resolver {
    std::sync::Arc::new(|_| Box::pin(async { Err(std::io::ErrorKind::NotFound.into()) }))
}

fn at(address: &'static str) -> Resolver {
    std::sync::Arc::new(move |_| {
        let found = std::net::SocketAddr::new(address.parse().expect("address"), 0);
        Box::pin(async move { Ok(vec![found]) })
    })
}

#[test]
fn local_providers_runtime_a_server_typed_by_name_gets_the_marks_of_where_it_is_now() {
    let gpu = LocalProviderDef {
        base_url: "http://gpu.corp.example:8000/v1".into(),
        ..def()
    };
    let dir = Dir::new();
    let file = dir.0.join("lucid-whitelist.json");
    let marks = || {
        let e = load_whitelist(&file).entries.remove(0);
        (e.local_address, e.loopback_address)
    };
    for (now, address, want) in [
        (1.0, "10.1.2.3", (Some(true), None)),
        (2.0, "127.0.0.1", (None, Some(true))),
        (3.0, "93.184.215.14", (None, None)),
        (4.0, "10.1.2.3", (Some(true), None)),
    ] {
        assert_eq!(
            register_with(std::slice::from_ref(&gpu), now, &file, &at(address)),
            1
        );
        assert_eq!(marks(), want, "{address}");
    }
    // A name that cannot be looked up at a later start keeps what the entry has.
    assert_eq!(register(&[gpu], 5.0, &file), 1);
    assert_eq!(marks(), (Some(true), None));
    // An address typed as is needs no lookup.
    let literal = LocalProviderDef {
        base_url: "http://127.0.0.1:8000/v1".into(),
        ..def()
    };
    assert_eq!(register(&[literal], 6.0, &file), 1);
    assert_eq!(marks(), (None, Some(true)));
}
