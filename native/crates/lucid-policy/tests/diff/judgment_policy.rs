// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
use super::common::*;
use lucid_policy::json::Value;
use lucid_policy::judgment_policy::*;

fn prov(v: &Value) -> JudgmentProvider {
    let t = s(v).expect("provider string");
    let p = parse_judgment_provider(Some(t));
    assert_eq!(
        p.as_str(),
        t,
        "fixture provider {t:?} is not a known provider"
    );
    p
}

pub(crate) fn run(m: &Value) {
    let Value::Object(fns) = m else {
        panic!("judgment_policy: module is not an object")
    };
    for (f, cases) in fns {
        for (i, c) in arr(cases).iter().enumerate() {
            let (input, want) = (get(c, "input"), get(c, "output"));
            let got = match f.as_str() {
                "parseJudgmentProvider" => vs(parse_judgment_provider(s(get(input, "v"))).as_str()),
                "resolveJudgmentProvider" => {
                    let r =
                        resolve_judgment_provider(s(get(input, "stored")), b(get(input, "locked")));
                    vobj(vec![
                        ("stored", vs(r.stored.as_str())),
                        ("effective", vs(r.effective.as_str())),
                        ("clamped", vb(r.clamped)),
                        ("locked", vb(r.locked)),
                    ])
                }
                "jevActive" => vb(jev_active(
                    prov(get(input, "effective")),
                    b(get(input, "keySet")),
                )),
                "judgeChain" => {
                    let ci = JudgeChainInput {
                        effective: prov(get(input, "effective")),
                        key_set: b(get(input, "keySet")),
                        locals: strs(get(input, "locals")),
                        chat_model: opt_s(get(input, "chatModel")).unwrap_or_default(),
                    };
                    varr(judge_chain(&ci).iter().map(|x| vs(x)).collect())
                }
                "judgmentOverlayYaml" => vs(&judgment_overlay_yaml(&strs(get(input, "chain")))),
                other => panic!("judgment_policy: unknown fn {other}"),
            };
            check("judgment_policy", f, i, input, &got, want);
        }
    }
}
