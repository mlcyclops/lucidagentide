// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential cases from `diff/cases_omp_bin.ts`. The recorded paths are POSIX.
use lucid_models::omp_bin::*;
use serde_json::{Value, json};

fn each<'a>(fx: &'a Value, f: &str) -> impl Iterator<Item = &'a Value> {
    fx[f].as_array().expect("cases").iter()
}

fn with_input<T>(i: &Value, f: impl FnOnce(&OmpCandidateInput<'_>) -> T) -> T {
    let installed: Vec<Option<&str>> = i["installed"]
        .as_array()
        .expect("installed")
        .iter()
        .map(Value::as_str)
        .collect();
    f(&OmpCandidateInput {
        env_bin: i["envBin"].as_str(),
        installed: &installed,
        home: i["home"].as_str().expect("home"),
        exe_suffix: i["exeSuffix"].as_str().expect("exeSuffix"),
        path_omp: i["pathBin"].as_str().map_or(PathOmp::Missing, PathOmp::At),
    })
}

fn resolve(c: &Value) -> OmpResolution {
    with_input(&c["input"], |input| {
        resolve_omp_bin(input, |p| match c["verdicts"].get(p) {
            Some(Value::Bool(true)) => ProbeVerdict::Ran,
            Some(Value::String(_)) => ProbeVerdict::TimedOut,
            _ => ProbeVerdict::Failed,
        })
    })
}

pub(crate) fn run(fx: &Value) {
    for c in each(fx, "omp_candidates") {
        let got = with_input(&c["in"], omp_candidates);
        assert_eq!(json!(got), c["out"], "omp_candidates {}", c["in"]);
    }
    for c in each(fx, "resolve_omp_bin") {
        let r = resolve(&c["in"]);
        let got = json!({
            "bin": r.bin,
            "proven": r.proof == OmpProof::Proven,
            "indeterminate": r.proof == OmpProof::Indeterminate,
            "rejected": r.rejected,
            "timedOut": r.timed_out,
        });
        assert_eq!(got, c["out"], "resolve_omp_bin {}", c["in"]);
    }
    for c in each(fx, "probe_verdict") {
        let i = &c["in"];
        let got = probe_verdict(ProbeOutcome {
            exit_code: i["exitCode"]
                .as_i64()
                .map(|n| i32::try_from(n).expect("exit code")),
            signaled: i["signaled"].as_bool().expect("signaled"),
            timed_out: i["timedOut"].as_bool().expect("timedOut"),
        });
        let got = match got {
            ProbeVerdict::Ran => json!(true),
            ProbeVerdict::Failed => json!(false),
            ProbeVerdict::TimedOut => json!("timeout"),
        };
        assert_eq!(got, c["out"], "probe_verdict {i}");
    }
    for c in each(fx, "is_omp_spawn_failure") {
        let got = is_omp_spawn_failure(c["in"].as_str().expect("message"));
        assert_eq!(json!(got), c["out"], "is_omp_spawn_failure {}", c["in"]);
    }
    for c in each(fx, "omp_unavailable_report") {
        let r = omp_unavailable_report(&resolve(&c["in"]));
        let got = json!({ "title": r.title, "detail": r.detail });
        assert_eq!(got, c["out"], "omp_unavailable_report {}", c["in"]);
    }
}
