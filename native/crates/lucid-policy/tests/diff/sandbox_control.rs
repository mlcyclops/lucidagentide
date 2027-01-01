// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
use crate::common::*;
use lucid_policy::json::Value;
use lucid_policy::sandbox_control::*;

const M: &str = "sandbox_control";

fn mode(v: &Value) -> Option<SandboxWindowsMode> {
    match s(v) {
        Some("auto") => Some(SandboxWindowsMode::Auto),
        Some("off") => Some(SandboxWindowsMode::Off),
        _ => None,
    }
}

fn opt_b(v: &Value) -> Option<bool> {
    if let Value::Bool(x) = v {
        Some(*x)
    } else {
        None
    }
}

fn mxc_in(v: &Value) -> Option<MxcView> {
    if matches!(v, Value::Null) {
        return None;
    }
    Some(MxcView {
        staged: b(get(v, "staged")),
        tier: opt_s(get(v, "tier")),
        prep_needed: strs(get(v, "prepNeeded")),
        loopback_needed: b(get(v, "loopbackNeeded")),
        source: opt_s(get(v, "source")),
        reason: opt_s(get(v, "reason")),
        boot_task: opt_b(get(v, "bootTask")),
    })
}

fn mxc_out(x: &MxcView) -> Value {
    vobj(vec![
        ("staged", vb(x.staged)),
        ("tier", vopt(x.tier.as_deref())),
        (
            "prepNeeded",
            varr(x.prep_needed.iter().map(|p| vs(p)).collect()),
        ),
        ("loopbackNeeded", vb(x.loopback_needed)),
        ("source", vopt(x.source.as_deref())),
        ("reason", vopt(x.reason.as_deref())),
        ("bootTask", x.boot_task.map_or(Value::Null, vb)),
    ])
}

fn view_in(v: &Value) -> SandboxControlView {
    SandboxControlView {
        available: b(get(v, "available")),
        user_off: b(get(v, "userOff")),
        policy_locked: b(get(v, "policyLocked")),
        registered: b(get(v, "registered")),
        folders_locked: b(get(v, "foldersLocked")),
        mxc: mxc_in(get(v, "mxc")),
    }
}

fn view_out(x: &SandboxControlView) -> Value {
    vobj(vec![
        ("available", vb(x.available)),
        ("userOff", vb(x.user_off)),
        ("policyLocked", vb(x.policy_locked)),
        ("registered", vb(x.registered)),
        ("foldersLocked", vb(x.folders_locked)),
        ("mxc", x.mxc.as_ref().map_or(Value::Null, mxc_out)),
    ])
}

fn env_in(v: &Value) -> Vec<(String, Option<String>)> {
    arr(v)
        .iter()
        .map(|p| {
            (
                opt_s(&arr(p)[0]).unwrap_or_default(),
                arr(p).get(1).and_then(opt_s),
            )
        })
        .collect()
}

fn str_arr(xs: &[String]) -> Value {
    varr(xs.iter().map(|x| vs(x)).collect())
}

fn plan_out(p: &PolicyFolderPlan) -> Value {
    vobj(vec![
        ("grantRx", str_arr(&p.grant_rx)),
        ("grantRw", str_arr(&p.grant_rw)),
        (
            "skipped",
            varr(
                p.skipped
                    .iter()
                    .map(|k| vobj(vec![("entry", vs(&k.entry)), ("why", vs(&k.why))]))
                    .collect(),
            ),
        ),
    ])
}

fn plan_in(v: &Value) -> Option<PolicyFolderPlan> {
    if matches!(v, Value::Null) {
        return None;
    }
    Some(PolicyFolderPlan {
        grant_rx: strs(get(v, "grantRx")),
        grant_rw: strs(get(v, "grantRw")),
        skipped: arr(get(v, "skipped"))
            .iter()
            .map(|k| SkippedEntry {
                entry: opt_s(get(k, "entry")).unwrap_or_default(),
                why: opt_s(get(k, "why")).unwrap_or_default(),
            })
            .collect(),
    })
}

fn str_or(v: &Value) -> &str {
    s(v).unwrap_or("")
}

#[expect(
    clippy::too_many_lines,
    reason = "one flat match arm per ported TS function reads best as a single dispatch table"
)]
pub(crate) fn run(m: &Value) {
    let Value::Object(fns) = m else {
        panic!("{M}: not an object")
    };
    for (f, cases) in fns {
        for (i, c) in arr(cases).iter().enumerate() {
            let (inp, want) = (get(c, "input"), get(c, "output"));
            let got = match f.as_str() {
                "sandboxControlView" => view_out(&sandbox_control_view(SandboxControlInput {
                    platform: str_or(get(inp, "platform")).to_string(),
                    helper_bundled: b(get(inp, "helperBundled")),
                    mode: mode(get(inp, "mode")),
                    policy_requires_isolation: b(get(inp, "policyRequiresIsolation")),
                    registered: b(get(inp, "registered")),
                    folders_locked: opt_b(get(inp, "foldersLocked")),
                    mxc: mxc_in(get(inp, "mxc")),
                })),
                "mxcHostPrepSteps" => match mxc_host_prep_steps(&view_in(inp)) {
                    None => Value::Null,
                    Some(p) => vobj(vec![
                        ("systemDrive", vb(p.system_drive)),
                        ("nullDevice", vb(p.null_device)),
                        ("loopback", vb(p.loopback)),
                        ("bootTask", vb(p.boot_task)),
                    ]),
                },
                "userTurnedSandboxOff" => vb(user_turned_sandbox_off(
                    mode(get(inp, "mode")),
                    b(get(inp, "policyRequiresIsolation")),
                )),
                "planModeChange" => {
                    let req = match s(get(get(inp, "req"), "mode")) {
                        Some("off") => ModeRequest::Off,
                        Some("auto") => ModeRequest::Auto,
                        Some("unregister") => ModeRequest::Unregister,
                        r => panic!("{M}: bad req {r:?}"),
                    };
                    match plan_mode_change(req, &view_in(get(inp, "view"))) {
                        ModeAction::SetOff => vobj(vec![("action", vs("set-off"))]),
                        ModeAction::SetOn { register_first } => vobj(vec![
                            ("action", vs("set-on")),
                            ("registerFirst", vb(register_first)),
                        ]),
                        ModeAction::Unregister => vobj(vec![("action", vs("unregister"))]),
                        ModeAction::Refuse { reason } => {
                            vobj(vec![("action", vs("refuse")), ("reason", vs(&reason))])
                        }
                    }
                }
                "refuseGrantPath" => vopt(
                    refuse_grant_path(
                        str_or(get(inp, "path")),
                        str_or(get(inp, "home")),
                        s(get(inp, "dataRoot")),
                    )
                    .as_deref(),
                ),
                "dataRootRefusal" => vopt(
                    data_root_refusal(
                        str_or(get(inp, "workspace")),
                        &strs(get(inp, "grantRw")),
                        &strs(get(inp, "grantRx")),
                        s(get(inp, "dataRoot")),
                    )
                    .as_deref(),
                ),
                "refuseUserFolderAdd" => vopt(refuse_user_folder_add(&view_in(inp)).as_deref()),
                "expandPolicyPath" => vopt(
                    expand_policy_path(
                        str_or(get(inp, "raw")),
                        &env_in(get(inp, "env")),
                        str_or(get(inp, "home")),
                    )
                    .as_deref(),
                ),
                "policyFolderPlan" => {
                    let existing = strs(get(inp, "existing"));
                    let is_dir = |p: &str| existing.contains(&p.to_lowercase());
                    plan_out(&policy_folder_plan(PolicyFolderPlanInput {
                        read: strs(get(inp, "read")),
                        read_write: strs(get(inp, "readWrite")),
                        env: env_in(get(inp, "env")),
                        home: str_or(get(inp, "home")).to_string(),
                        data_root: opt_s(get(inp, "dataRoot")),
                        is_dir: &is_dir,
                    }))
                }
                "runtimeFolderView" => varr(
                    runtime_folder_view(RuntimeFolderViewInput {
                        workspace: str_or(get(inp, "workspace")).to_string(),
                        grant_rx: strs(get(inp, "grantRx")),
                        grant_rw: strs(get(inp, "grantRw")),
                        tmp_dir: str_or(get(inp, "tmpDir")).to_string(),
                        policy: plan_in(get(inp, "policy")),
                    })
                    .iter()
                    .map(|r| {
                        vobj(vec![
                            ("path", vs(&r.path)),
                            ("mode", vs(r.mode.as_str())),
                            ("why", vs(&r.why)),
                        ])
                    })
                    .collect(),
                ),
                other => panic!("{M}: unknown fn {other}"),
            };
            check(M, f, i, inp, &got, want);
        }
    }
}
