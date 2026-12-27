// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Differential cases for `incident_report`.
use super::common::*;
use lucid_policy::incident_report::*;
use lucid_policy::json::Value;

const M: &str = "incident_report";

fn txt(v: &Value) -> String {
    s(v).unwrap_or("").to_string()
}

fn action(v: &str) -> IncidentProcessAction {
    match v {
        "stopped" => IncidentProcessAction::Stopped,
        "left-running" => IncidentProcessAction::LeftRunning,
        "stop-failed" => IncidentProcessAction::StopFailed,
        o => panic!("unknown process action {o}"),
    }
}

pub(crate) fn input_of(v: &Value) -> IncidentInput {
    let events = arr(get(v, "events"))
        .iter()
        .map(|e| IncidentEvent {
            at: int(n(get(e, "at")).expect("fixture number")),
            what: txt(get(e, "what")),
        })
        .collect();
    let processes = match get(v, "processes") {
        Value::Array(ps) => Some(
            ps.iter()
                .map(|p| IncidentProcess {
                    pid: int(n(get(p, "pid")).expect("fixture number")),
                    name: txt(get(p, "name")),
                    role: txt(get(p, "role")),
                    started_at: opt_s(get(p, "startedAt")),
                    action: action(s(get(p, "action")).expect("fixture field")),
                })
                .collect(),
        ),
        _ => None,
    };
    let logs = match get(v, "logs") {
        Value::Array(ls) => Some(
            ls.iter()
                .map(|l| IncidentLog {
                    name: txt(get(l, "name")),
                    text: txt(get(l, "text")),
                })
                .collect(),
        ),
        _ => None,
    };
    IncidentInput {
        kind: s(get(v, "kind"))
            .expect("fixture field")
            .parse::<IncidentKind>()
            .unwrap_or_else(|()| panic!("kind")),
        outcome: s(get(v, "outcome"))
            .expect("fixture field")
            .parse::<IncidentOutcome>()
            .unwrap_or_else(|()| panic!("outcome")),
        product: txt(get(v, "product")),
        version: txt(get(v, "version")),
        platform: txt(get(v, "platform")),
        arch: txt(get(v, "arch")),
        summary: txt(get(v, "summary")),
        events,
        processes,
        logs,
        home: opt_s(get(v, "home")),
    }
}

pub(crate) fn run(m: &Value) {
    let Value::Object(fns) = m else {
        panic!("incident_report fixture missing")
    };
    for (func, cases) in fns {
        for (idx, c) in arr(cases).iter().enumerate() {
            let i = get(c, "input");
            let want = get(c, "output");
            let got = match func.as_str() {
                "stripDiagnostics" => vs(&strip_diagnostics(&txt(get(i, "text")))),
                "redact" => vs(&redact(&txt(get(i, "text")), s(get(i, "home")))),
                "incidentId" => {
                    let r = n(get(i, "r")).expect("fixture field");
                    vs(&incident_id(
                        int(n(get(i, "now")).expect("fixture number")),
                        || r,
                    ))
                }
                "isIncidentKind" => vb(is_incident_kind(&txt(get(i, "v")))),
                "isIncidentOutcome" => vb(is_incident_outcome(&txt(get(i, "v")))),
                "buildIncident" => {
                    let r = n(get(i, "r")).expect("fixture field");
                    let inc = build_incident(
                        &input_of(get(i, "input")),
                        int(n(get(i, "now")).expect("fixture number")),
                        || r,
                        s(get(i, "fixedId")),
                    );
                    vobj(vec![
                        ("id", vs(&inc.id)),
                        ("createdAt", vn(num(inc.created_at))),
                        ("kind", vs(inc.kind.as_str())),
                        ("outcome", vs(inc.outcome.as_str())),
                        ("markdown", vs(&inc.markdown)),
                        ("issueTitle", vs(&inc.issue_title)),
                        ("issueBody", vs(&inc.issue_body)),
                    ])
                }
                "issueUrl" => vs(&issue_url(
                    &txt(get(i, "issueTitle")),
                    &txt(get(i, "issueBody")),
                    s(get(i, "repo")),
                )),
                o => panic!("incident_report: unknown fn {o}"),
            };
            check(M, func, idx, i, &got, want);
        }
    }
}
