// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Differential checks for `exec_policy`.

use crate::common::{arr, b, check, get, s, strs, varr, vb, vobj, vopt, vs};
use lucid_policy::exec_policy::*;
use lucid_policy::json::Value;
use lucid_policy::managed_config::{ManagedExecPolicy, PolicyList, RiskTier};

fn list(v: &[String]) -> Value {
    varr(v.iter().map(|x| vs(x)).collect())
}

fn store_value(x: &ExecStore) -> Value {
    vobj(vec![
        ("dangerMode", vb(x.danger_mode)),
        ("allowPrograms", list(&x.allow_programs)),
        ("denyPrograms", list(&x.deny_programs)),
    ])
}

fn store(v: &Value) -> ExecStore {
    ExecStore {
        danger_mode: b(get(v, "dangerMode")),
        allow_programs: strs(get(v, "allowPrograms")),
        deny_programs: strs(get(v, "denyPrograms")),
        max_tier: None,
    }
}

fn class_value(c: &ExecClass) -> Value {
    vobj(vec![
        ("risk", vs(c.risk.as_str())),
        ("tier", vs(c.tier.as_str())),
        ("key", vopt(c.key.as_deref())),
        ("alwaysPrompt", vb(c.always_prompt)),
        ("reason", vs(&c.reason)),
    ])
}

/// The policy as it stands, not as a loaded one reads.
fn managed_policy(v: &Value) -> Option<ManagedExecPolicy> {
    let policy = Value::parse(s(v)?).expect("policy parses");
    Some(ManagedExecPolicy {
        disable_danger_mode: b(get(&policy, "disableDangerMode")),
        denylist: PolicyList::from_value(policy.get("denylist")),
        ..ManagedExecPolicy::default()
    })
}

fn parsed(v: &Value) -> Value {
    Value::parse(s(v).expect("JSON text")).expect("case JSON parses")
}

#[expect(clippy::too_many_lines, reason = "one block per TS function")]
pub(crate) fn run(m: &Value) {
    for (i, c) in arr(get(m, "classify")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let cmd = s(get(input, "cmd")).expect("cmd");
        // The reader for the shells of Windows follows rules of its own (`src/exec_policy/windows.rs`).
        let got = class_value(&classify_command_in(cmd, Shell::Posix));
        check(
            "exec_policy",
            "classify",
            i,
            input,
            &got,
            get(want, "posix"),
        );
    }
    for (i, c) in arr(get(m, "evals")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let got = class_value(&classify_eval(s(get(input, "code")).expect("code")));
        check("exec_policy", "evals", i, input, &got, want);
    }
    for (i, c) in arr(get(m, "verdicts")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let st = store(get(input, "store"));
        let cmd = s(get(input, "cmd")).expect("cmd");
        let cls = if cmd.is_empty() {
            classify_eval("")
        } else {
            classify_command_in(cmd, Shell::Posix)
        };
        let opts = [(false, false), (true, false), (false, true)];
        let got = vobj(vec![
            (
                "verdicts",
                varr(
                    opts.iter()
                        .map(|&(unattended, turn_allowed)| {
                            let o = ExecOpts {
                                unattended,
                                turn_allowed,
                            };
                            vs(exec_verdict(&st, &cls, o).as_str())
                        })
                        .collect(),
                ),
            ),
            (
                "applied",
                varr(
                    [
                        "allow-once",
                        "allow-turn",
                        "allow-program",
                        "danger",
                        "deny",
                    ]
                    .iter()
                    .map(|c| {
                        let choice = c.parse().expect("choice");
                        store_value(&apply_exec_choice(&st, &cls, choice))
                    })
                    .collect(),
                ),
            ),
        ]);
        check("exec_policy", "verdicts", i, input, &got, want);
    }
    for (i, c) in arr(get(m, "clamp")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let managed = managed_policy(get(input, "managed"));
        let clamped = clamp_exec(&store(get(input, "store")), managed.as_ref());
        if b(get(want, "throws")) {
            assert!(denies(&clamped, None), "throwing clamp {i}");
            continue;
        }
        check(
            "exec_policy",
            "clamp",
            i,
            input,
            &store_value(&clamped),
            want,
        );
    }
    for (i, c) in arr(get(m, "asks")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let call = parsed(get(input, "call"));
        let tools: Vec<&Value> = arr(get(input, "tools")).iter().collect();
        let st = store(get(input, "store"));
        let name = ask_tool_name(&call, &tools);
        let got = vobj(vec![
            ("name", vs(&name)),
            ("command", vopt(exec_command(&call, &name).as_deref())),
            ("floor", vopt(exec_floor(&call, &st, &tools).as_deref())),
        ]);
        check("exec_policy", "asks", i, input, &got, want);
    }
    for (i, c) in arr(get(m, "elicitation")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let params = parsed(get(input, "params"));
        let got = vobj(vec![
            ("options", list(&elicitation_options(&params))),
            ("answer", elicitation_answer(&params).to_value()),
        ]);
        check("exec_policy", "elicitation", i, input, &got, want);
    }
    for (i, c) in arr(get(m, "dial")).iter().enumerate() {
        let (input, want) = (get(c, "input"), get(c, "output"));
        let dial = RiskTier::from_value(get(input, "dial"));
        let tier = RiskTier::from_value(get(input, "tier")).expect("tier");
        let cls = ExecClass {
            tier,
            ..classify_command("ls")
        };
        let verdict = match loop_exec_verdict(&ExecStore::default(), &cls, dial) {
            LoopVerdict::Auto => "auto",
            LoopVerdict::Block => "block",
        };
        let got = vobj(vec![
            ("loop", vs(verdict)),
            ("row", vs(clamp_dial_row(Some(tier), dial).as_str())),
        ]);
        check("exec_policy", "dial", i, input, &got, want);
    }
    let want = get(&arr(get(m, "toolTiers"))[0], "output").clone();
    let got = varr(
        DialType::ALL
            .iter()
            .map(|t| varr(vec![vs(t.as_str()), vs(t.tier().as_str())]))
            .collect(),
    );
    check("exec_policy", "toolTiers", 0, &Value::Null, &got, &want);
}
