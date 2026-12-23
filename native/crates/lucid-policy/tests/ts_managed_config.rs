// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Port of `desktop/managed_config.test.ts`, one test per TS test. The TS "live" tests set environment variables;
//! here the policy paths are passed in.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use lucid_attach::attach_kinds::ATTACH_LIMITS;
use lucid_policy::json::Value;
use lucid_policy::managed_config::*;

fn mc(json: &str) -> ManagedConfig {
    ManagedConfig::parse(json).expect("test policy is a JSON object")
}

fn update(json: &str) -> UpdatePolicy {
    resolve_update_policy(Some(&mc(json)))
}

fn feed(url: &str) -> UpdatePolicy {
    UpdatePolicy::Feed {
        feed_url: url.to_owned(),
    }
}

// ---- resolveUpdatePolicy (ADR-A009) ------------------------------------------------------------

#[test]
fn ts_managed_config_unmanaged_null_defaults_to_the_github_channel() {
    assert_eq!(resolve_update_policy(None), UpdatePolicy::Github);
}

#[test]
fn ts_managed_config_a_managed_config_with_no_updatechannel_defaults_to_github() {
    assert_eq!(update(r#"{"orgName":"Acme"}"#), UpdatePolicy::Github);
}

#[test]
fn ts_managed_config_an_unknown_channel_value_fails_safe_to_github() {
    assert_eq!(
        update(r#"{"updateChannel":"nonsense"}"#),
        UpdatePolicy::Github
    );
}

#[test]
fn ts_managed_config_github_channel_is_explicit_github() {
    assert_eq!(
        update(r#"{"updateChannel":"github"}"#),
        UpdatePolicy::Github
    );
}

#[test]
fn ts_managed_config_feed_channel_with_a_url_uses_that_internal_mirror() {
    let got = update(r#"{"updateChannel":"feed","updateFeedUrl":"https://feed.acme.com/lucid/"}"#);
    assert_eq!(got, feed("https://feed.acme.com/lucid/"));
}

#[test]
fn ts_managed_config_feed_url_is_trimmed() {
    let got = update(r#"{"updateChannel":"feed","updateFeedUrl":"  https://feed.acme.com/  "}"#);
    assert_eq!(got, feed("https://feed.acme.com/"));
}

#[test]
fn ts_managed_config_feed_channel_with_no_usable_url_fails_safe_to_managed() {
    assert_eq!(update(r#"{"updateChannel":"feed"}"#), UpdatePolicy::Managed);
    assert_eq!(
        update(r#"{"updateChannel":"feed","updateFeedUrl":"   "}"#),
        UpdatePolicy::Managed
    );
}

#[test]
fn ts_managed_config_managed_channel_disables_the_in_app_check() {
    assert_eq!(
        update(r#"{"updateChannel":"managed"}"#),
        UpdatePolicy::Managed
    );
    assert_eq!(
        update(r#"{"updateChannel":"managed","updateFeedUrl":"https://ignored/"}"#),
        UpdatePolicy::Managed
    );
}

// ---- clampToManaged ----------------------------------------------------------------------------

use RiskTier::{T0, T1, T2, T3, T4};

#[test]
fn ts_managed_config_a_user_choice_riskier_than_the_ceiling_is_clamped_down() {
    assert_eq!(clamp_to_managed(Some(T4), Some(T1)), T1);
    assert_eq!(clamp_to_managed(Some(T3), Some(T2)), T2);
}

#[test]
fn ts_managed_config_a_user_choice_safer_than_the_ceiling_is_kept() {
    assert_eq!(clamp_to_managed(Some(T0), Some(T3)), T0);
    assert_eq!(clamp_to_managed(Some(T1), Some(T4)), T1);
}

#[test]
fn ts_managed_config_equal_tiers_pass_through() {
    assert_eq!(clamp_to_managed(Some(T2), Some(T2)), T2);
}

#[test]
fn ts_managed_config_no_ceiling_unmanaged_the_user_s_choice_stands() {
    assert_eq!(clamp_to_managed(Some(T3), None), T3);
}

#[test]
fn ts_managed_config_unset_garbage_user_choice_fails_closed_to_t0() {
    assert_eq!(clamp_to_managed(None, Some(T3)), T0);
    assert_eq!(clamp_to_managed(RiskTier::parse("nope"), Some(T3)), T0);
    assert_eq!(clamp_to_managed(None, None), T0);
}

#[test]
fn ts_managed_config_a_garbage_ceiling_is_treated_as_no_ceiling() {
    assert_eq!(clamp_to_managed(Some(T3), RiskTier::parse("T9")), T3);
}

// ---- modelAllowed ------------------------------------------------------------------------------

fn allowed(model: &str, models: &str) -> bool {
    let policy = mc(&format!(r#"{{"models":{models}}}"#));
    model_allowed(model, Some(&policy))
}

#[test]
fn ts_managed_config_no_policy_everything_routes() {
    assert!(model_allowed("anthropic/claude-opus", None));
    assert!(allowed("gpt-5", "{}"));
}

#[test]
fn ts_managed_config_a_denied_substring_always_blocks() {
    assert!(!allowed("openai/gpt-5", r#"{"denied":["gpt"]}"#));
}

#[test]
fn ts_managed_config_a_non_empty_allow_list_restricts_routing() {
    let m = r#"{"allowed":["claude","gemini"]}"#;
    assert!(allowed("anthropic/claude-opus", m));
    assert!(!allowed("openai/gpt-5", m));
}

#[test]
fn ts_managed_config_deny_wins_even_when_also_allow_listed() {
    let m = r#"{"allowed":["claude"],"denied":["opus"]}"#;
    assert!(!allowed("anthropic/claude-opus", m));
}

// ---- managedAsksageOnly + managedLocks ---------------------------------------------------------

#[test]
fn ts_managed_config_asksageonly_is_or_d_from_the_top_level_flag_and_the_models_block() {
    assert!(managed_asksage_only(Some(&mc(r#"{"asksageOnly":true}"#))));
    assert!(managed_asksage_only(Some(&mc(
        r#"{"models":{"asksageOnly":true}}"#
    ))));
    assert!(!managed_asksage_only(Some(&mc("{}"))));
    assert!(!managed_asksage_only(None));
}

fn locks(json: &str) -> ManagedLocks {
    managed_locks(Some(&mc(json)))
}

#[test]
fn ts_managed_config_each_lock_flag_surfaces_asksage_only_implies_a_models_lock() {
    assert_eq!(
        locks(r#"{"security":{"exec":{"lock":true}}}"#),
        ManagedLocks {
            exec: true,
            ..ManagedLocks::default()
        }
    );
    assert!(locks(r#"{"security":{"egress":{"lock":true}}}"#).egress);
    assert!(locks(r#"{"security":{"loop":{"lock":true}}}"#).r#loop);
    assert!(locks(r#"{"models":{"lock":true}}"#).models);
    assert!(locks(r#"{"asksageOnly":true}"#).models);
    assert_eq!(managed_locks(None), ManagedLocks::default());
}

// ---- dangerModeAllowed -------------------------------------------------------------------------

#[test]
fn ts_managed_config_danger_mode_is_forbidden_per_knob_independently() {
    let exec = mc(r#"{"security":{"exec":{"disableDangerMode":true}}}"#);
    let egress = mc(r#"{"security":{"egress":{"disableDangerMode":true}}}"#);
    assert!(!danger_mode_allowed(DangerKind::Exec, Some(&exec)));
    assert!(danger_mode_allowed(DangerKind::Egress, Some(&exec)));
    assert!(!danger_mode_allowed(DangerKind::Egress, Some(&egress)));
}

#[test]
fn ts_managed_config_unmanaged_danger_mode_is_allowed() {
    assert!(danger_mode_allowed(DangerKind::Exec, None));
    assert!(danger_mode_allowed(DangerKind::Egress, Some(&mc("{}"))));
}

// ---- parseRegistryPolicy -----------------------------------------------------------------------

fn registry(lines: &[&str]) -> ManagedConfig {
    parse_registry_policy(&lines.join("\r\n")).expect("registry output carries values")
}

fn strings(v: &[&str]) -> PolicyList {
    PolicyList::Strings(v.iter().map(|s| (*s).to_owned()).collect())
}

#[test]
fn ts_managed_config_maps_scalars_tiers_dwords_csv_and_multi_sz_lists() {
    let cfg = registry(&[
        "",
        r"HKEY_LOCAL_MACHINE\Software\Policies\LucidAgentIDE",
        "    OrgName    REG_SZ    Acme Corp",
        "    AsksageOnly    REG_DWORD    0x1",
        "    ExecMaxAutoTier    REG_SZ    T2",
        "    ExecDisableDangerMode    REG_DWORD    0x1",
        "    ExecDenylist    REG_SZ    rm,sudo,dd",
        r"    EgressDeniedHosts    REG_MULTI_SZ    bank.example\0evil.test",
        "    LoopMaxAutoTier    REG_SZ    T1",
        "    ModelsLock    REG_DWORD    0x1",
        "",
    ]);
    assert_eq!(cfg.org_name().as_deref(), Some("Acme Corp"));
    assert!(managed_asksage_only(Some(&cfg)));
    let exec = cfg.exec_policy().expect("exec section");
    assert_eq!(exec.max_auto_tier, Some(T2));
    assert!(exec.disable_danger_mode);
    assert_eq!(exec.denylist, strings(&["rm", "sudo", "dd"]));
    let egress = cfg.egress_policy().expect("egress section");
    assert_eq!(egress.denied_hosts, strings(&["bank.example", "evil.test"]));
    assert_eq!(cfg.loop_max_auto_tier(), Some(T1));
    assert!(managed_locks(Some(&cfg)).models);
}

#[test]
fn ts_managed_config_a_zero_dword_is_false_an_invalid_tier_is_dropped() {
    let cfg = registry(&[
        "k",
        "    AsksageOnly    REG_DWORD    0x0",
        "    ExecMaxAutoTier    REG_SZ    T9",
        "",
    ]);
    assert_eq!(
        cfg.get(&["asksageOnly"]).and_then(Value::as_bool),
        Some(false)
    );
    assert!(cfg.get(&["security", "exec", "maxAutoTier"]).is_none());
}

#[test]
fn ts_managed_config_a_json_blob_is_the_base_flat_values_overlay_it() {
    let cfg = registry(&[
        "k",
        r#"    Json    REG_SZ    {"orgName":"FromJson","models":{"denied":["x"]}}"#,
        "    OrgName    REG_SZ    Override",
        "",
    ]);
    assert_eq!(cfg.org_name().as_deref(), Some("Override"));
    assert!(!model_allowed("x", Some(&cfg)));
}

#[test]
fn ts_managed_config_empty_value_less_output_is_none() {
    assert!(parse_registry_policy("").is_none());
    assert!(
        parse_registry_policy("HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE\r\n")
            .is_none()
    );
}

// ---- mergeManaged ------------------------------------------------------------------------------

fn merge(base: &str, over: &str) -> ManagedConfig {
    merge_managed(Some(mc(base)), Some(mc(over))).expect("both sides present")
}

#[test]
fn ts_managed_config_file_overrides_one_security_sub_knob_without_wiping_the_others() {
    let merged = merge(
        r#"{"orgName":"Reg","security":{"exec":{"maxAutoTier":"T3"},"egress":{"disableDangerMode":true}}}"#,
        r#"{"orgName":"File","security":{"exec":{"maxAutoTier":"T1"}}}"#,
    );
    assert_eq!(merged.org_name().as_deref(), Some("File"));
    assert_eq!(merged.exec_policy().and_then(|e| e.max_auto_tier), Some(T1));
    assert!(!danger_mode_allowed(DangerKind::Egress, Some(&merged)));
}

#[test]
fn ts_managed_config_merge_null_handling_either_side_missing_returns_the_other() {
    let f = mc(r#"{"orgName":"F"}"#);
    let r = mc(r#"{"orgName":"R"}"#);
    assert_eq!(merge_managed(None, Some(f.clone())), Some(f));
    assert_eq!(merge_managed(Some(r.clone()), None), Some(r));
    assert_eq!(merge_managed(None, None), None);
}

// ---- collab relay governance (ADR-0193) --------------------------------------------------------

#[test]
fn ts_managed_config_serve_is_allowed_by_default_and_when_not_explicitly_disabled() {
    assert!(collab_serve_allowed(None));
    assert!(collab_serve_allowed(Some(&mc(r#"{"orgName":"Acme"}"#))));
    assert!(collab_serve_allowed(Some(&mc(
        r#"{"collab":{"allowServe":true}}"#
    ))));
}

#[test]
fn ts_managed_config_a_managed_allowserve_false_forbids_hosting_entirely() {
    let off = mc(r#"{"collab":{"allowServe":false}}"#);
    assert!(!collab_serve_allowed(Some(&off)));
    let acme = mc(r#"{"orgName":"Acme","collab":{"allowServe":false}}"#);
    let refused = authorize_relay_bind("127.0.0.1", 8790, Some(&acme)).expect_err("hosting is off");
    assert!(
        refused.to_string().contains("disabled by Acme"),
        "{refused}"
    );
}

fn bind(host: &str, port: u16, policy: Option<&ManagedConfig>) -> bool {
    authorize_relay_bind(host, port, policy).is_ok()
}

#[test]
fn ts_managed_config_localhost_binds_are_always_allowed() {
    let managed = mc(r#"{"orgName":"Acme","collab":{}}"#);
    for h in ["127.0.0.1", "::1", "localhost", "LocalHost"] {
        assert!(bind(h, 8790, None), "{h}");
        assert!(bind(h, 8790, Some(&managed)), "{h}");
    }
}

#[test]
fn ts_managed_config_unmanaged_a_lan_bind_is_the_user_s_call() {
    assert!(bind("10.0.0.5", 8790, None));
    assert!(bind("0.0.0.0", 8790, None));
}

#[test]
fn ts_managed_config_managed_with_no_allowlist_a_non_localhost_bind_is_refused() {
    let managed = mc(r#"{"orgName":"Acme","collab":{}}"#);
    assert!(!bind("10.0.0.5", 8790, Some(&managed)));
    assert!(!bind("0.0.0.0", 8790, Some(&managed)));
}

#[test]
fn ts_managed_config_allowedbinds_is_an_absolute_allowlist() {
    let managed = mc(
        r#"{"orgName":"Acme","collab":{"allowedBinds":["10.0.0.5:8790","relay.corp.internal"]}}"#,
    );
    let m = Some(&managed);
    assert!(bind("10.0.0.5", 8790, m));
    assert!(!bind("10.0.0.5", 9999, m));
    assert!(bind("relay.corp.internal", 443, m));
    assert!(bind("relay.corp.internal", 8443, m));
    assert!(!bind("10.0.0.6", 8790, m));
    assert!(bind("127.0.0.1", 1, m));
}

#[test]
fn ts_managed_config_relay_connect_is_unrestricted_unless_allowedrelays_is_set() {
    assert!(authorize_relay_connect("wss://anything.example", None).is_ok());
    let managed = mc(
        r#"{"orgName":"Acme","collab":{"allowedRelays":["relay.corp.internal:443","my.omp.sh"]}}"#,
    );
    let ok = |endpoint: &str| authorize_relay_connect(endpoint, Some(&managed)).is_ok();
    assert!(ok("wss://relay.corp.internal/r/abc"));
    assert!(ok("wss://my.omp.sh/r/x"));
    assert!(!ok("wss://evil.example/r/x"));
    assert!(!ok("ws://relay.corp.internal:8790/r/x"));
    assert!(!ok("not a url"));
}

#[test]
fn ts_managed_config_locks_collab_reflects_lock_or_a_forced_allowserve_false() {
    assert!(locks(r#"{"collab":{"lock":true}}"#).collab);
    assert!(locks(r#"{"collab":{"allowServe":false}}"#).collab);
    assert!(!locks(r#"{"collab":{"allowServe":true}}"#).collab);
    assert!(!managed_locks(None).collab);
}

#[test]
fn ts_managed_config_gpo_registry_channel_parses_the_collab_knobs() {
    let cfg = registry(&[
        r"HKEY_LOCAL_MACHINESoftwarePoliciesLucidAgentIDE",
        "    OrgName    REG_SZ    Acme",
        "    CollabAllowServe    REG_DWORD    0x1",
        "    CollabAllowedBinds    REG_SZ    10.0.0.5:8790,relay.corp.internal",
        "    CollabAllowedRelays    REG_SZ    my.omp.sh,relay.corp.internal:443",
        "    CollabLock    REG_DWORD    0x1",
    ]);
    assert_eq!(
        cfg.get(&["collab", "allowServe"]).and_then(Value::as_bool),
        Some(true)
    );
    let list = |key: &str| PolicyList::from_value(cfg.get(&["collab", key]));
    assert_eq!(
        list("allowedBinds"),
        strings(&["10.0.0.5:8790", "relay.corp.internal"])
    );
    assert_eq!(
        list("allowedRelays"),
        strings(&["my.omp.sh", "relay.corp.internal:443"])
    );
    assert!(managed_locks(Some(&cfg)).collab);
}

#[test]
fn ts_managed_config_mergemanaged_deep_merges_the_collab_block() {
    let merged = merge(
        r#"{"collab":{"allowServe":true,"allowedBinds":["10.0.0.5:8790"]}}"#,
        r#"{"collab":{"allowServe":false}}"#,
    );
    assert!(!collab_serve_allowed(Some(&merged)));
    assert_eq!(
        PolicyList::from_value(merged.get(&["collab", "allowedBinds"])),
        strings(&["10.0.0.5:8790"])
    );
}

// ---- requireFips and damaged policy files ------------------------------------------------------

const FIPS_ON: &str = r#"{"security":{"crypto":{"requireFips":true}}}"#;
const FIPS_OFF: &str = r#"{"security":{"crypto":{"requireFips":false}}}"#;

/// A temp folder removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "lucid-policy-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }
    fn file(&self, name: &str, body: &str) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, body).expect("write policy");
        private(&p);
        p
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The umask may leave a test file group-writable, which the trust check refuses.
fn private(p: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    }
    #[cfg(not(unix))]
    let _ = p;
}

fn paths(env: Option<&Path>, machine: &Path) -> PolicyPaths {
    PolicyPaths {
        env: env.map(Path::to_path_buf),
        machine: machine.to_path_buf(),
    }
}

#[test]
fn ts_managed_config_any_one_source_requiring_fips_is_enough() {
    let (on, off) = (mc(FIPS_ON), mc(FIPS_OFF));
    let from = |registry: Option<&ManagedConfig>,
                machine_file: Option<&ManagedConfig>,
                env_file: Option<&ManagedConfig>| {
        require_fips_from(&FipsPolicySources {
            registry,
            machine_file,
            env_file,
        })
    };
    assert_eq!(from(None, None, None).len(), 0);
    assert_eq!(from(Some(&off), Some(&off), Some(&off)).len(), 0);
    assert_eq!(from(Some(&on), Some(&off), Some(&off)).len(), 1);
    assert_eq!(from(Some(&off), Some(&on), Some(&off)).len(), 1);
    assert_eq!(from(Some(&off), Some(&off), Some(&on)).len(), 1);
    assert_eq!(from(Some(&on), None, Some(&off)).len(), 1);
    assert_eq!(from(Some(&on), Some(&on), Some(&on)).len(), 3);
    let gpo = registry(&["k", "    CryptoRequireFips    REG_DWORD    0x1", ""]);
    assert!(from(Some(&gpo), None, Some(&off))[0].contains("CryptoRequireFips"));
}

#[test]
fn ts_managed_config_live_a_lucid_managed_config_file_requiring_fips_is_honored() {
    let tmp = Temp::new();
    let env = tmp.file("user.json", FIPS_ON);
    let p = paths(Some(&env), &tmp.0.join("absent.json"));
    let by = require_fips_by(&p, &RegistryPolicy::default());
    assert!(
        by.iter().any(|s| s.contains("LUCID_MANAGED_CONFIG")),
        "{by:?}"
    );
}

/// TS runs this on Windows only, where `ProgramData` moves the machine file; the paths are explicit here.
#[test]
fn ts_managed_config_live_a_user_file_saying_false_cannot_override_the_machine_file() {
    let tmp = Temp::new();
    let machine = tmp.file("machine.json", FIPS_ON);
    let env = tmp.file("user.json", FIPS_OFF);
    let p = paths(Some(&env), &machine);
    let none = RegistryPolicy::default();
    let loaded = load_managed_config(&p, &none);
    assert!(!managed_require_fips(loaded.config.as_ref()));
    assert_eq!(loaded.path.as_deref(), Some(env.as_path()));
    let by = require_fips_by(&p, &none);
    assert!(
        by.iter().any(|s| s.contains("machine policy file")),
        "{by:?}"
    );
}

#[test]
fn ts_managed_config_live_malformed_non_object_and_array_files_are_damaged_by_path() {
    let tmp = Temp::new();
    let file = tmp.0.join("managed-config.json");
    let p = paths(Some(&file), &tmp.0.join("absent.json"));
    let none = RegistryPolicy::default();
    assert_eq!(policy_damaged(&p, &none), None);
    for bad in ["{ not json", "null", "[1]", "\"text\"", ""] {
        tmp.file("managed-config.json", bad);
        assert_eq!(policy_damaged(&p, &none), Some(file.clone()), "{bad:?}");
    }
    tmp.file(
        "managed-config.json",
        r#"{"security":{"exec":{"requireIsolation":true}}}"#,
    );
    assert_eq!(policy_damaged(&p, &none), None);
}

#[test]
fn ts_managed_config_a_gpo_json_value_that_is_not_an_object_is_damaged() {
    let reg = |json: &str| {
        format!(
            "HKEY_LOCAL_MACHINE\\SOFTWARE\\Policies\\LucidAgentIDE\r\n    Json    REG_SZ    {json}\r\n"
        )
    };
    assert!(registry_json_damaged(&reg("{ bad")));
    assert!(registry_json_damaged(&reg("[1]")));
    assert!(!registry_json_damaged(&reg(r#"{"security":{}}"#)));
    assert!(!registry_json_damaged(
        "k\r\n    ExecRequireIsolation    REG_DWORD    0x1\r\n"
    ));
    assert!(!registry_json_damaged(""));
}

// ---- managedAttachmentPolicy (ADR-0598) --------------------------------------------------------

fn built_in() -> AttachPolicyView {
    AttachPolicyView {
        enabled: true,
        files: ATTACH_LIMITS.files,
        bytes: ATTACH_LIMITS.bytes,
        retention_days: ATTACH_LIMITS.retention_days,
    }
}

fn attach(section: &str) -> AttachPolicyView {
    let policy = mc(&format!(r#"{{"security":{{"attachments":{section}}}}}"#));
    managed_attachment_policy(Some(&policy))
}

#[test]
fn ts_managed_config_attachments_unmanaged_or_empty_are_on_at_the_built_in_limits() {
    assert_eq!(managed_attachment_policy(None), built_in());
    assert_eq!(attach("{}"), built_in());
}

#[test]
fn ts_managed_config_lower_values_tighten_higher_values_are_clamped() {
    assert_eq!(
        attach(r#"{"maxFiles":3,"maxBytes":1024,"retentionDays":2}"#),
        AttachPolicyView {
            enabled: true,
            files: 3,
            bytes: 1024,
            retention_days: 2
        }
    );
    assert_eq!(
        attach(r#"{"maxFiles":500,"maxBytes":1000000000000,"retentionDays":365}"#),
        built_in()
    );
}

#[test]
fn ts_managed_config_fractions_floor_below_one_is_one_garbage_keeps_the_limit() {
    assert_eq!(
        attach(r#"{"maxFiles":"lots","maxBytes":null,"retentionDays":2.9}"#),
        AttachPolicyView {
            retention_days: 2,
            ..built_in()
        }
    );
    assert_eq!(
        attach(r#"{"maxFiles":0,"maxBytes":-5}"#),
        AttachPolicyView {
            files: 1,
            bytes: 1,
            ..built_in()
        }
    );
}

#[test]
fn ts_managed_config_only_a_literal_false_turns_attachments_off() {
    assert!(!attach(r#"{"enabled":false}"#).enabled);
    assert!(attach(r#"{"enabled":true}"#).enabled);
}

#[test]
fn ts_managed_config_the_gpo_channel_maps_the_attachment_dwords() {
    let reg = registry(&[
        r"HKEY_LOCAL_MACHINE\Software\Policies\LucidAgentIDE",
        "    AttachmentsEnabled    REG_DWORD    0x0",
        "    AttachmentsMaxFiles    REG_DWORD    0x4",
        "    AttachmentsMaxBytes    REG_DWORD    0x100000",
        "    AttachmentsRetentionDays    REG_DWORD    0x3",
    ]);
    let want = |files| AttachPolicyView {
        enabled: false,
        files,
        bytes: 1_048_576,
        retention_days: 3,
    };
    assert_eq!(managed_attachment_policy(Some(&reg)), want(4));
    let merged = merge_managed(
        Some(reg),
        Some(mc(r#"{"security":{"attachments":{"maxFiles":2}}}"#)),
    );
    assert_eq!(managed_attachment_policy(merged.as_ref()), want(2));
}

// ---- managedMcpCatalog (ADR-0616) --------------------------------------------------------------

#[test]
fn ts_managed_config_mcp_catalog_unmanaged_absent_or_non_array_is_empty() {
    assert_eq!(managed_mcp_catalog(None).len(), 0);
    assert_eq!(
        managed_mcp_catalog(Some(&mc(r#"{"orgName":"Acme"}"#))).len(),
        0
    );
    let object = mc(r#"{"mcpCatalog":{"name":"x","url":"https://x.example.com"}}"#);
    assert_eq!(managed_mcp_catalog(Some(&object)).len(), 0);
}

#[test]
fn ts_managed_config_mcp_catalog_keeps_well_formed_https_entries_as_source_org() {
    let policy = mc(r#"{"orgName":"Acme","mcpCatalog":[
        {"name":"Acme Jira","url":"https://mcp.atlassian.com/v2/mcp","auth":"oauth","category":"productivity"},
        {"name":"Plain http","url":"http://intranet.acme.example/mcp"},
        "garbage"]}"#);
    let out = managed_mcp_catalog(Some(&policy));
    let got: Vec<(&str, &str, &str)> = out
        .iter()
        .map(|e| (e.id.as_str(), e.url.as_str(), e.source.as_str()))
        .collect();
    assert_eq!(
        got,
        [("acme-jira", "https://mcp.atlassian.com/v2/mcp", "org")]
    );
}

#[test]
fn ts_managed_config_the_policy_file_s_catalog_replaces_the_registry_s_whole_list() {
    let merged = merge(
        r#"{"mcpCatalog":[{"name":"Reg","url":"https://reg.example.com"}]}"#,
        r#"{"mcpCatalog":[{"name":"File","url":"https://file.example.com"}]}"#,
    );
    let names: Vec<String> = managed_mcp_catalog(Some(&merged))
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["File"]);
}

// ---- managedBrowserRelay -----------------------------------------------------------------------

const ABS: &str = if cfg!(windows) {
    r"C:\ProgramData\LucidAgentIDE\relay-extension"
} else {
    "/opt/lucid/relay-extension"
};

fn relay(json: &str) -> BrowserRelayPolicy {
    managed_browser_relay(Some(&mc(json)))
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "builds the expected struct"
)]
fn policy(mode: BrowserRelayMode, dir: Option<&str>, managed: bool) -> BrowserRelayPolicy {
    BrowserRelayPolicy {
        mode,
        extension_dir: dir.map(str::to_owned),
        managed,
    }
}

#[test]
fn ts_managed_config_relay_unmanaged_or_unmentioned_leaves_the_user_in_charge() {
    let want = policy(BrowserRelayMode::User, None, false);
    assert_eq!(managed_browser_relay(None), want);
    assert_eq!(relay(r#"{"orgName":"Acme"}"#), want);
}

#[test]
fn ts_managed_config_relay_off_user_and_auto_are_read_case_insensitively() {
    assert_eq!(
        relay(r#"{"browserRelay":"off"}"#),
        policy(BrowserRelayMode::Off, None, true)
    );
    assert_eq!(
        relay(r#"{"browserRelay":" AUTO "}"#).mode,
        BrowserRelayMode::Auto
    );
    assert_eq!(
        relay(r#"{"browserRelay":"user"}"#).mode,
        BrowserRelayMode::User
    );
}

#[test]
fn ts_managed_config_relay_a_value_it_does_not_know_fails_closed_to_off() {
    assert_eq!(
        relay(r#"{"browserRelay":"disabled"}"#).mode,
        BrowserRelayMode::Off
    );
    assert_eq!(relay(r#"{"browserRelay":1}"#).mode, BrowserRelayMode::User);
}

#[test]
fn ts_managed_config_relay_the_extension_folder_must_be_absolute() {
    let dir = |d: &str| {
        relay(&format!(
            r#"{{"browserRelayExtensionDir":"{}"}}"#,
            d.replace('\\', r"\\")
        ))
    };
    assert_eq!(dir(ABS), policy(BrowserRelayMode::User, Some(ABS), true));
    assert_eq!(dir(r"relay\extension").extension_dir, None);
    assert!(!dir("  ").managed);
}

#[test]
fn ts_managed_config_relay_the_registry_channel_carries_both_keys() {
    let dir_line = format!("    BrowserRelayExtensionDir    REG_SZ    {ABS}");
    let parsed = registry(&[
        r"HKEY_LOCAL_MACHINE\Software\Policies\LucidAgentIDE",
        "    BrowserRelay    REG_SZ    auto",
        &dir_line,
    ]);
    assert_eq!(
        managed_browser_relay(Some(&parsed)),
        policy(BrowserRelayMode::Auto, Some(ABS), true)
    );
    let merged = merge_managed(Some(parsed), Some(mc(r#"{"browserRelay":"off"}"#)));
    assert_eq!(
        managed_browser_relay(merged.as_ref()),
        policy(BrowserRelayMode::Off, Some(ABS), true)
    );
}

// ---- update feed URL scheme --------------------------------------------------------------------

fn feed_policy(url: &str) -> UpdatePolicy {
    update(&format!(
        r#"{{"updateChannel":"feed","updateFeedUrl":"{url}"}}"#
    ))
}

#[test]
fn ts_managed_config_a_non_https_feed_fails_closed_to_managed() {
    for u in [
        "http://feed.acme.com/",
        "ftp://feed.acme.com/",
        "not a url",
        "http://localhost.evil/",
        "http://localhost@evil.com/",
    ] {
        assert_eq!(feed_policy(u), UpdatePolicy::Managed, "{u}");
    }
}

#[test]
fn ts_managed_config_loopback_http_is_allowed() {
    for u in [
        "http://127.0.0.1:8080/",
        "http://localhost/feed/",
        "http://[::1]:9/",
    ] {
        assert_eq!(feed_policy(u), feed(u), "{u}");
    }
}

// ---- policy files that are large, deep or irregular ---------------------------------------------

/// Over the policy file cap (64 MiB).
const OVER_CAP: u64 = (64 << 20) + 1;

fn deep_policy() -> String {
    format!(r#"{{"a":{}{}}}"#, "[".repeat(600), "]".repeat(600))
}

fn grow(p: &Path, len: u64) {
    std::fs::File::options()
        .write(true)
        .open(p)
        .and_then(|f| f.set_len(len))
        .expect("grow the file");
}

#[expect(
    clippy::missing_assert_message,
    reason = "each line names the knob it checks"
)]
fn assert_most_restrictive(c: Option<&ManagedConfig>) {
    let policy = c.expect("a policy, never none");
    assert!(managed_require_isolation(c));
    assert!(managed_require_fips(c));
    assert!(!danger_mode_allowed(DangerKind::Exec, c));
    assert!(!danger_mode_allowed(DangerKind::Egress, c));
    let exec = policy.exec_policy().expect("exec section");
    assert_eq!(exec.denylist, PolicyList::Malformed);
    assert_eq!(exec.max_auto_tier, Some(RiskTier::T0));
    let egress = policy.egress_policy().expect("egress section");
    assert_eq!(egress.allowed_hosts, PolicyList::Malformed);
    assert_eq!(egress.denied_hosts, PolicyList::Malformed);
    assert_eq!(policy.loop_max_auto_tier(), Some(RiskTier::T0));
    assert!(!model_allowed("any-model", c));
    assert!(managed_asksage_only(c));
    assert!(!email_domain_allowed("a@example.com", c));
    assert!(!collab_serve_allowed(c));
    assert!(authorize_relay_connect("relay.example:8790", c).is_err());
    assert!(!managed_attachment_policy(c).enabled);
    assert!(managed_sandbox_locks_on(c));
    assert!(managed_sandbox_folders_locked(c));
    assert!(managed_workspace_roots(c).is_some_and(|r| !r.is_empty()));
    assert_eq!(managed_browser_relay(c).mode, BrowserRelayMode::Off);
    assert_eq!(resolve_update_policy(c), UpdatePolicy::Managed);
    assert!(!managed_jobs_policy(c).enabled);
    assert_eq!(managed_fleet_max_lanes(c), Some(0));
}

#[test]
fn char_managed_config_a_policy_over_a_megabyte_is_enforced() {
    let t = Temp::new();
    let hosts = vec![r#""blocked.example.test""#; 60_000].join(",");
    let body = format!(
        r#"{{"security":{{"crypto":{{"requireFips":true}},"egress":{{"deniedHosts":[{hosts}]}},
            "exec":{{"requireIsolation":true,"disableDangerMode":true}}}}}}"#
    );
    assert!(body.len() > 1 << 20, "{}", body.len());
    let machine = t.file("m.json", &body);
    let p = paths(None, &machine);
    let c = load_managed_config(&p, &RegistryPolicy::default()).config;
    assert!(managed_require_isolation(c.as_ref()));
    assert!(!danger_mode_allowed(DangerKind::Exec, c.as_ref()));
    let denied = c.and_then(|c| c.egress_policy()).map(|e| e.denied_hosts);
    assert!(matches!(denied, Some(PolicyList::Strings(h)) if h.len() == 60_000));
    assert_eq!(require_fips_by(&p, &RegistryPolicy::default()).len(), 1);
    assert_eq!(policy_damaged(&p, &RegistryPolicy::default()), None);
}

#[test]
fn char_managed_config_a_policy_too_large_or_deep_is_most_restrictive() {
    let t = Temp::new();
    let machine = t.file("m.json", r#"{"orgName":"Machine"}"#);
    let big = t.file("big.json", "{}");
    grow(&big, OVER_CAP);
    let deep = t.file("deep.json", &deep_policy());
    let none = RegistryPolicy::default();
    for bad in [&big, &deep] {
        let p = paths(Some(bad), &machine);
        let loaded = load_managed_config(&p, &none);
        assert_eq!(loaded.path.as_deref(), Some(bad.as_path()));
        assert_most_restrictive(loaded.config.as_ref());
        assert_eq!(policy_damaged(&p, &none).as_deref(), Some(bad.as_path()));
        assert_eq!(require_fips_by(&p, &none).len(), 1);
    }
}

#[test]
fn char_managed_config_a_too_deep_registry_policy_is_most_restrictive() {
    let line = format!("    Json    REG_SZ    {}", deep_policy());
    let registry = RegistryPolicy::from_output(&line);
    assert!(registry.damaged);
    assert_most_restrictive(registry.config.as_ref());
}

#[cfg(unix)]
#[test]
fn char_managed_config_an_untrusted_or_irregular_policy_path_is_ignored_and_reported() {
    use std::os::unix::fs::PermissionsExt;

    let t = Temp::new();
    let chmod = |p: &Path, mode: u32| {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).expect("chmod");
    };
    let body = r#"{"orgName":"Untrusted"}"#;
    let group = t.file("group.json", body);
    chmod(&group, 0o664);
    let world = t.file("world.json", body);
    chmod(&world, 0o646);
    let world_big = t.file("world-big.json", body);
    grow(&world_big, OVER_CAP);
    chmod(&world_big, 0o666);
    let dir = t.0.join("dir.json");
    std::fs::create_dir(&dir).expect("dir");
    let fifo = t.0.join("fifo.json");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status();
    assert!(made.is_ok_and(|s| s.success()), "mkfifo");

    let none = RegistryPolicy::default();
    let absent = t.0.join("absent.json");
    let machine = t.file("m.json", r#"{"orgName":"Machine"}"#);
    for bad in [&group, &world, &world_big, &dir, &fifo] {
        let alone = paths(Some(bad), &absent);
        let loaded = load_managed_config(&alone, &none);
        assert_eq!((loaded.config, loaded.path), (None, None), "{bad:?}");
        assert_eq!(
            policy_damaged(&alone, &none).as_deref(),
            Some(bad.as_path())
        );
        let loaded = load_managed_config(&paths(Some(bad), &machine), &none);
        assert_eq!(loaded.path.as_deref(), Some(machine.as_path()), "{bad:?}");
    }
}
