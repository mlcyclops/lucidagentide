// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Port of `desktop/sandbox_control.test.ts`.

use lucid_policy::managed_config::{
    ManagedConfig, SandboxFolders, managed_sandbox_folders, managed_sandbox_folders_locked,
    managed_sandbox_locks_on, merge_managed, parse_registry_policy,
};
use lucid_policy::sandbox_control::*;

fn input() -> SandboxControlInput {
    SandboxControlInput {
        platform: "win32".to_string(),
        helper_bundled: true,
        mode: Some(SandboxWindowsMode::Auto),
        policy_requires_isolation: false,
        registered: true,
        folders_locked: None,
        mxc: None,
    }
}
fn win(f: impl FnOnce(&mut SandboxControlInput)) -> SandboxControlView {
    let mut i = input();
    f(&mut i);
    sandbox_control_view(i)
}
fn d() -> SandboxControlView {
    win(|_| {})
}
fn off(i: &mut SandboxControlInput) {
    i.mode = Some(SandboxWindowsMode::Off);
}
fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(ToString::to_string).collect()
}
fn is_refuse(a: &ModeAction) -> bool {
    matches!(a, ModeAction::Refuse { .. })
}

#[test]
fn ts_sandbox_control_the_switch_exists_only_on_windows_with_the_helper_bundled() {
    assert!(d().available);
    assert!(!win(|i| i.helper_bundled = false).available);
    let linux = sandbox_control_view(SandboxControlInput {
        platform: "linux".to_string(),
        mode: Some(SandboxWindowsMode::Off),
        ..input()
    });
    assert_eq!(
        linux,
        SandboxControlView {
            available: false,
            user_off: false,
            policy_locked: false,
            registered: false,
            folders_locked: false,
            mxc: None,
        }
    );
}

#[test]
fn ts_sandbox_control_managed_require_isolation_wins_over_the_user_s_off_in_the_view_and_at_spawn()
{
    assert!(win(off).user_off);
    assert!(
        !win(|i| {
            off(i);
            i.policy_requires_isolation = true;
        })
        .user_off
    );
    assert!(user_turned_sandbox_off(
        Some(SandboxWindowsMode::Off),
        false
    ));
    assert!(!user_turned_sandbox_off(
        Some(SandboxWindowsMode::Off),
        true
    ));
    assert!(!user_turned_sandbox_off(None, false));
    assert!(!user_turned_sandbox_off(
        Some(SandboxWindowsMode::Auto),
        false
    ));
}

#[test]
fn ts_sandbox_control_off_never_needs_admin_policy_refuses_it_with_a_sentence_the_panel_can_show() {
    assert_eq!(plan_mode_change(ModeRequest::Off, &d()), ModeAction::SetOff);
    let locked = plan_mode_change(
        ModeRequest::Off,
        &win(|i| i.policy_requires_isolation = true),
    );
    match locked {
        ModeAction::Refuse { reason } => assert!(reason.contains("policy")),
        other => panic!("expected refuse, got {other:?}"),
    }
}

#[test]
fn ts_sandbox_control_on_registers_the_loopback_exemption_first_only_when_it_is_missing() {
    assert_eq!(
        plan_mode_change(ModeRequest::Auto, &win(off)),
        ModeAction::SetOn {
            register_first: false
        }
    );
    assert_eq!(
        plan_mode_change(
            ModeRequest::Auto,
            &win(|i| {
                off(i);
                i.registered = false;
            })
        ),
        ModeAction::SetOn {
            register_first: true
        }
    );
}

#[test]
fn ts_sandbox_control_remove_from_windows_only_once_the_user_turned_it_off_never_against_policy() {
    assert_eq!(
        plan_mode_change(ModeRequest::Unregister, &win(off)),
        ModeAction::Unregister
    );
    assert!(is_refuse(&plan_mode_change(ModeRequest::Unregister, &d())));
    assert!(is_refuse(&plan_mode_change(
        ModeRequest::Unregister,
        &win(|i| {
            off(i);
            i.policy_requires_isolation = true;
        })
    )));
    assert!(is_refuse(&plan_mode_change(
        ModeRequest::Off,
        &win(|i| i.helper_bundled = false)
    )));
}

const HOME: &str = "C:\\Users\\User";
const DATA: &str = "C:\\Users\\User\\AppData\\Roaming\\LUCID";

fn rgp(p: &str) -> Option<String> {
    refuse_grant_path(p, HOME, Some(DATA))
}
fn has(r: Option<String>, needle: &str) -> bool {
    r.is_some_and(|r| r.contains(needle))
}

#[test]
fn ts_sandbox_control_refusegrantpath_allows_a_normal_folder_and_refuses_the_too_broad_or_pointless_picks()
 {
    assert_eq!(rgp("C:\\Users\\User\\Pictures\\Screenshots"), None);
    assert_eq!(rgp("D:\\data\\"), None);
    assert!(has(rgp("C:\\"), "whole drive"));
    assert!(has(rgp("c:"), "whole drive"));
    assert!(has(rgp("c:\\users\\user\\"), "whole user folder"));
    assert!(has(rgp("C:\\Users"), "holds your whole user folder"));
    assert_eq!(rgp("C:\\Users\\UserData"), None);
    assert!(has(rgp("C:\\Windows\\System32"), "already readable"));
    assert!(has(
        rgp("C:\\Program Files (x86)\\Tool"),
        "already readable"
    ));
    assert!(has(rgp("\\\\server\\share\\x"), "network"));
    assert!(has(rgp("relative\\dir"), "local drive"));
}

#[test]
fn ts_sandbox_control_refusegrantpath_refuses_the_data_root_a_folder_holding_it_and_a_folder_inside_it_a_sibling_is_fine()
 {
    assert!(has(
        rgp("c:/users/user/appdata/roaming/lucid/"),
        "holds LUCID's own data folder"
    ));
    assert!(has(
        rgp("C:\\Users\\User\\AppData"),
        "holds LUCID's own data folder"
    ));
    assert!(has(
        rgp("C:\\Users\\User\\AppData\\Roaming\\LUCID\\incidents"),
        "inside LUCID's own data folder"
    ));
    assert_eq!(rgp("C:\\Users\\User\\AppData\\Roaming\\LUCID-other"), None);
    assert_eq!(
        refuse_grant_path("C:\\Users\\User\\AppData", HOME, None),
        None
    );
}

#[test]
fn ts_sandbox_control_a_contained_start_is_refused_when_its_workspace_or_another_granted_folder_would_reach_the_data_root()
 {
    let dr = Some(DATA);
    assert!(has(data_root_refusal(DATA, &[], &[], dr), "the workspace"));
    assert!(has(
        data_root_refusal("C:\\Users\\User", &[], &[], dr),
        "holds LUCID's own data folder"
    ));
    assert!(has(
        data_root_refusal(
            "C:\\Users\\User\\AppData\\Roaming\\LUCID\\notes",
            &[],
            &[],
            dr
        ),
        "is inside LUCID's own data folder"
    ));
    assert!(has(
        data_root_refusal("D:\\repo", &s(&["C:\\Users\\User\\AppData"]), &[], dr),
        "C:\\Users\\User\\AppData"
    ));
    assert!(has(
        data_root_refusal(
            "D:\\repo",
            &[],
            &s(&["C:\\Users\\User\\AppData\\Roaming"]),
            dr
        ),
        "C:\\Users\\User\\AppData\\Roaming"
    ));
    assert_eq!(
        data_root_refusal(
            "D:\\repo",
            &s(&["C:\\Users\\User\\.omp"]),
            &s(&["C:\\Users\\User\\AppData\\Roaming\\LUCID\\lane-runtime\\v1\\repo"]),
            dr
        ),
        None
    );
    assert_eq!(data_root_refusal("C:\\Users\\User", &[], &[], None), None);
}

fn mode_paths(v: &[RuntimeFolderView]) -> Vec<String> {
    v.iter()
        .map(|f| format!("{} {}", f.mode.as_str(), f.path))
        .collect()
}

#[test]
fn ts_sandbox_control_runtimefolderview_lists_the_workspace_the_agent_s_state_and_the_runtime_without_the_temp_dir()
 {
    let v = runtime_folder_view(RuntimeFolderViewInput {
        workspace: "C:\\ws".to_string(),
        grant_rx: s(&[
            "C:\\app\\repo",
            "C:\\Users\\U\\AppData\\Local\\Programs\\MinGit",
        ]),
        grant_rw: s(&["C:\\Users\\U\\.omp"]),
        tmp_dir: "C:\\Users\\U\\.omp\\lucid-sandbox-tmp".to_string(),
        policy: None,
    });
    assert_eq!(
        mode_paths(&v),
        s(&[
            "rw C:\\ws",
            "rw C:\\Users\\U\\.omp",
            "rx C:\\app\\repo",
            "rx C:\\Users\\U\\AppData\\Local\\Programs\\MinGit"
        ])
    );
    assert!(v.iter().all(|f| !f.why.is_empty()));
}

#[test]
fn ts_sandbox_control_allowuseroff_false_locks_the_switch_like_require_isolation_off_is_refused_and_not_honored()
 {
    // TS computes policyRequiresIsolation via managedSandboxLocksOn({allowUserOff:false}) === true.
    let v = win(|i| {
        off(i);
        i.policy_requires_isolation = true;
    });
    assert!(v.policy_locked);
    assert!(!v.user_off);
    assert!(is_refuse(&plan_mode_change(ModeRequest::Off, &v)));
    assert!(!user_turned_sandbox_off(
        Some(SandboxWindowsMode::Off),
        true
    ));
}

#[test]
fn ts_sandbox_control_lockuserfolders_refuses_user_folder_adds_unlocked_and_available_allows_them()
{
    assert_eq!(refuse_user_folder_add(&d()), None);
    assert!(has(
        refuse_user_folder_add(&win(|i| i.folders_locked = Some(true))),
        "organization"
    ));
    assert!(has(
        refuse_user_folder_add(&win(|i| i.helper_bundled = false)),
        "not available"
    ));
}

fn env(pairs: &[(&str, &str)]) -> Vec<(String, Option<String>)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), Some(v.to_string())))
        .collect()
}

#[test]
fn ts_sandbox_control_expandpolicypath_expands_var_case_insensitively_and_and_refuses_an_unset_variable()
 {
    let e = env(&[("USERPROFILE", "C:\\Users\\U"), ("Share", "D:\\s")]);
    let h = "C:\\Users\\U";
    assert_eq!(
        expand_policy_path("%userprofile%\\Documents\\Specs\\", &e, h).as_deref(),
        Some("C:\\Users\\U\\Documents\\Specs")
    );
    assert_eq!(
        expand_policy_path("%SHARE%/ref", &e, h).as_deref(),
        Some("D:\\s\\ref")
    );
    assert_eq!(
        expand_policy_path("~\\Pictures", &e, h).as_deref(),
        Some("C:\\Users\\U\\Pictures")
    );
    assert_eq!(expand_policy_path("%NOPE%\\x", &e, h), None);
    assert_eq!(expand_policy_path("  ", &e, h), None);
}

#[test]
fn ts_sandbox_control_policyfolderplan_bounded_like_user_picks_missing_folders_skipped_rw_wins_over_rx_every_skip_explained()
 {
    let exists = ["c:\\users\\u\\documents\\specs", "d:\\scratch", "d:\\both"];
    let is_dir = |p: &str| exists.contains(&p.to_lowercase().as_str());
    let plan = policy_folder_plan(PolicyFolderPlanInput {
        read: s(&[
            "%USERPROFILE%\\Documents\\Specs",
            "D:\\both",
            "C:\\",
            "%USERPROFILE%",
            "C:\\Windows",
            "D:\\gone",
            "%UNSET%\\x",
        ]),
        read_write: s(&["D:\\scratch", "d:\\both\\"]),
        env: env(&[("USERPROFILE", "C:\\Users\\U")]),
        home: "C:\\Users\\U".to_string(),
        data_root: None,
        is_dir: &is_dir,
    });
    assert_eq!(plan.grant_rw, s(&["D:\\scratch", "d:\\both"]));
    assert_eq!(plan.grant_rx, s(&["C:\\Users\\U\\Documents\\Specs"]));
    assert_eq!(
        plan.skipped
            .iter()
            .map(|x| x.entry.as_str())
            .collect::<Vec<_>>(),
        vec![
            "C:\\",
            "%USERPROFILE%",
            "C:\\Windows",
            "D:\\gone",
            "%UNSET%\\x"
        ]
    );
    assert!(plan.skipped.iter().all(|x| !x.why.is_empty()));
}

#[test]
fn ts_sandbox_control_runtimefolderview_labels_the_policy_folders_as_your_organization_s() {
    let v = runtime_folder_view(RuntimeFolderViewInput {
        workspace: "C:\\ws".to_string(),
        grant_rx: vec![],
        grant_rw: vec![],
        tmp_dir: "C:\\t".to_string(),
        policy: Some(PolicyFolderPlan {
            grant_rx: s(&["D:\\ref"]),
            grant_rw: s(&["D:\\scratch"]),
            skipped: vec![],
        }),
    });
    assert_eq!(
        mode_paths(&v),
        s(&["rw C:\\ws", "rw D:\\scratch", "rx D:\\ref"])
    );
    assert!(v[1].why.contains("organization"));
}

fn mc(json: &str) -> ManagedConfig {
    ManagedConfig::parse(json).expect("test policy is a JSON object")
}

#[test]
fn ts_sandbox_control_gpo_values_parse_into_security_sandbox_and_either_knob_keeps_the_switch_on() {
    let cfg = parse_registry_policy(
        &[
            r"HKEY_LOCAL_MACHINE\Software\Policies\LucidAgentIDE",
            "    SandboxAllowUserOff    REG_DWORD    0x0",
            r"    SandboxReadFolders    REG_MULTI_SZ    %USERPROFILE%\Documents\Specs\0D:\shared\refdata",
            r"    SandboxReadWriteFolders    REG_SZ    D:\scratch",
            "    SandboxLockFolders    REG_DWORD    0x1",
        ]
        .join("\r\n"),
    );
    assert_eq!(
        cfg.as_ref().and_then(|c| c.get(&["security", "sandbox"])),
        mc(r#"{"security":{"sandbox":{"allowUserOff":false,"readFolders":["%USERPROFILE%\\Documents\\Specs","D:\\shared\\refdata"],"readWriteFolders":["D:\\scratch"],"lockUserFolders":true}}}"#)
            .get(&["security", "sandbox"])
    );
    let cfg = cfg.as_ref();
    assert!(managed_sandbox_locks_on(cfg));
    assert!(managed_sandbox_folders_locked(cfg));
    let isolation = mc(r#"{"security":{"exec":{"requireIsolation":true}}}"#);
    assert!(managed_sandbox_locks_on(Some(&isolation)));
    let user_may_off = mc(r#"{"security":{"sandbox":{"allowUserOff":true}}}"#);
    assert!(!managed_sandbox_locks_on(Some(&user_may_off)));
    assert!(!(managed_sandbox_locks_on(None) || managed_sandbox_folders_locked(None)));
    assert_eq!(managed_sandbox_folders(None), SandboxFolders::default());
    let mixed = mc(r#"{"security":{"sandbox":{"readFolders":["C:\\a"," "]}}}"#);
    assert_eq!(managed_sandbox_folders(Some(&mixed)).read, [r"C:\a"]);
}

#[test]
fn ts_sandbox_control_a_policy_file_can_override_one_sandbox_knob_without_wiping_the_registry_s_others()
 {
    let merged = merge_managed(
        Some(mc(
            r#"{"security":{"sandbox":{"allowUserOff":false,"readFolders":["C:\\a"]}}}"#,
        )),
        Some(mc(r#"{"security":{"sandbox":{"lockUserFolders":true}}}"#)),
    )
    .expect("both sides present");
    assert_eq!(
        merged.get(&["security", "sandbox"]),
        mc(r#"{"security":{"sandbox":{"allowUserOff":false,"readFolders":["C:\\a"],"lockUserFolders":true}}}"#)
            .get(&["security", "sandbox"])
    );
}
