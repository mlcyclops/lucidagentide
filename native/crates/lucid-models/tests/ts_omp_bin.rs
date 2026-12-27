// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/omp_bin.test.ts`. Mapping and skipped cases: PORTING.md, section `omp_bin`.

use std::path::Path;

use lucid_models::omp_bin::{
    OMP_PROBE_TIMEOUT, OmpCandidateInput, OmpProof, OmpResolution, PathOmp, ProbeOutcome,
    ProbeVerdict, is_omp_spawn_failure, omp_candidates, omp_unavailable_report, probe_verdict,
    resolve_omp_bin,
};

/// The omp on PATH, as `exe_path::program_path` reports it: an absolute path.
const ON_PATH: &str = "/usr/local/bin/omp";
const PROGRAM_FILES: &str = "C:/Program Files/LucidAgentIDE/resources/repo/node_modules/.bin/omp";
const BUNDLED: &str = "C:/app/resources/repo/node_modules/.bin/omp.exe";
const MANAGED: &str = "C:/Users/j/AppData/Roaming/LucidAgentIDE/runtimes/bun-global/bin/omp.exe";

/// `~/.bun/bin/omp<suffix>` under `/home/n`, joined the way the host joins.
fn bun_bin(suffix: &str) -> String {
    Path::new("/home/n")
        .join(".bun")
        .join("bin")
        .join(format!("omp{suffix}"))
        .to_string_lossy()
        .into_owned()
}

fn input() -> OmpCandidateInput<'static> {
    OmpCandidateInput {
        env_bin: None,
        installed: &[],
        home: "/home/n",
        exe_suffix: "",
        path_omp: PathOmp::At(ON_PATH),
    }
}

fn with_env(env_bin: &str) -> OmpCandidateInput<'_> {
    OmpCandidateInput {
        env_bin: Some(env_bin),
        ..input()
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the TS probe returns a boolean"
)]
fn run_when(ok: bool) -> ProbeVerdict {
    if ok {
        ProbeVerdict::Ran
    } else {
        ProbeVerdict::Failed
    }
}

fn all_fail(_: &str) -> ProbeVerdict {
    ProbeVerdict::Failed
}

#[test]
fn ts_omp_bin_env_binary_first_then_the_users_bun_bin_then_the_omp_on_path_by_its_absolute_path() {
    assert_eq!(
        omp_candidates(&with_env("/opt/omp")),
        ["/opt/omp", &bun_bin(""), ON_PATH]
    );
}

#[test]
fn ts_omp_bin_an_absent_or_blank_env_binary_is_simply_not_a_candidate() {
    assert_eq!(omp_candidates(&input()), [&bun_bin(""), ON_PATH]);
    assert_eq!(omp_candidates(&with_env("   ")), [&bun_bin(""), ON_PATH]);
    assert_eq!(
        omp_candidates(&with_env("\u{feff}")),
        [&bun_bin(""), ON_PATH]
    );
}

#[test]
fn ts_omp_bin_never_the_bare_name_which_windows_looks_up_in_the_workspace_first() {
    let none = OmpCandidateInput {
        path_omp: PathOmp::Missing,
        ..input()
    };
    for i in [
        input(),
        none,
        with_env("/opt/omp"),
        OmpCandidateInput {
            exe_suffix: ".exe",
            ..none
        },
    ] {
        assert!(!omp_candidates(&i).iter().any(|c| c == "omp"));
    }
    assert_eq!(omp_candidates(&none), [bun_bin("")]);
    assert_eq!(resolve_omp_bin(&none, all_fail).bin, bun_bin(""));
}

#[test]
fn ts_omp_bin_the_env_binary_is_trimmed() {
    assert_eq!(omp_candidates(&with_env("  /opt/omp  "))[0], "/opt/omp");
}

#[test]
fn ts_omp_bin_the_windows_suffix_is_applied_to_the_bun_bin_fallback() {
    let i = OmpCandidateInput {
        exe_suffix: ".exe",
        ..input()
    };
    assert!(omp_candidates(&i).contains(&bun_bin(".exe")));
}

#[test]
fn ts_omp_bin_the_path_omp_is_always_last() {
    for i in [
        input(),
        with_env("/opt/omp"),
        OmpCandidateInput {
            exe_suffix: ".exe",
            ..input()
        },
    ] {
        assert_eq!(omp_candidates(&i).last().map(String::as_str), Some(ON_PATH));
    }
}

#[test]
fn ts_omp_bin_an_install_dir_binary_that_exists_but_cannot_run_is_skipped() {
    let r = resolve_omp_bin(&with_env(PROGRAM_FILES), |c| run_when(c != PROGRAM_FILES));
    assert_eq!(r.bin, bun_bin(""));
    assert_eq!(r.proof, OmpProof::Proven);
    assert_eq!(r.rejected, [PROGRAM_FILES]);
}

#[test]
fn ts_omp_bin_a_runnable_env_binary_wins_outright_and_nothing_else_is_probed() {
    let mut probed = Vec::new();
    let r = resolve_omp_bin(&with_env("/opt/omp"), |c| {
        probed.push(c.to_owned());
        ProbeVerdict::Ran
    });
    assert_eq!(
        r,
        OmpResolution {
            bin: "/opt/omp".into(),
            proof: OmpProof::Proven,
            rejected: vec![],
            timed_out: vec![],
        }
    );
    assert_eq!(probed, ["/opt/omp"]);
}

#[test]
fn ts_omp_bin_every_candidate_failing_yields_the_last_one_tried_flagged_not_proven() {
    let r = resolve_omp_bin(&with_env(PROGRAM_FILES), all_fail);
    assert_eq!(r.bin, ON_PATH);
    assert_eq!(r.proof, OmpProof::Unproven);
    assert_eq!(r.rejected, [PROGRAM_FILES, &bun_bin(""), ON_PATH]);
}

/// The TS "throwing probe" case: in Rust a probe cannot throw; a spawn that never ran has no exit
/// code and no signal, which is a failed probe.
#[test]
fn ts_omp_bin_a_throwing_probe_counts_as_a_failed_probe() {
    let bun = bun_bin("");
    let r = resolve_omp_bin(&with_env(PROGRAM_FILES), |c| {
        if c == PROGRAM_FILES {
            probe_verdict(ProbeOutcome::default())
        } else {
            run_when(c == bun)
        }
    });
    assert_eq!(r.bin, bun);
    assert_eq!(r.proof, OmpProof::Proven);
}

#[test]
fn ts_omp_bin_the_path_omp_can_itself_be_the_proven_answer_on_a_dev_box() {
    let r = resolve_omp_bin(&input(), |c| run_when(c == ON_PATH));
    assert_eq!(
        r,
        OmpResolution {
            bin: ON_PATH.into(),
            proof: OmpProof::Proven,
            rejected: vec![bun_bin("")],
            timed_out: vec![],
        }
    );
}

fn slow_bundled(c: &str) -> ProbeVerdict {
    if c == BUNDLED {
        ProbeVerdict::TimedOut
    } else {
        ProbeVerdict::Failed
    }
}

#[test]
fn ts_omp_bin_a_timed_out_probe_is_not_a_rejection_the_slow_candidate_is_used() {
    let r = resolve_omp_bin(&with_env(BUNDLED), slow_bundled);
    assert_eq!(r.bin, BUNDLED);
    assert_eq!(r.proof, OmpProof::Indeterminate);
    assert_eq!(r.timed_out, [BUNDLED]);
    assert!(!r.rejected.iter().any(|c| c == BUNDLED));
}

#[test]
fn ts_omp_bin_a_timed_out_probe_still_loses_to_a_candidate_that_answers() {
    let bun = bun_bin("");
    let r = resolve_omp_bin(&with_env(BUNDLED), |c| {
        if c == BUNDLED {
            ProbeVerdict::TimedOut
        } else {
            run_when(c == bun)
        }
    });
    assert_eq!(r.bin, bun);
    assert_eq!(r.proof, OmpProof::Proven);
    assert_eq!(r.timed_out, [BUNDLED]);
}

#[test]
fn ts_omp_bin_the_first_timeout_wins_when_several_are_slow() {
    let i = OmpCandidateInput {
        installed: &[Some("/managed/omp")],
        ..with_env(BUNDLED)
    };
    let r = resolve_omp_bin(&i, |_| ProbeVerdict::TimedOut);
    assert_eq!(r.bin, BUNDLED);
    assert_eq!(
        r.timed_out,
        [BUNDLED, "/managed/omp", &bun_bin(""), ON_PATH]
    );
    assert_eq!(r.rejected, Vec::<String>::new());
}

#[test]
fn ts_omp_bin_a_timeout_must_never_degrade_to_the_bare_name() {
    let r = resolve_omp_bin(&with_env(BUNDLED), slow_bundled);
    assert_ne!(r.bin, "omp");
    assert_eq!(r.bin, BUNDLED);
}

#[test]
fn ts_omp_bin_a_genuine_all_fail_reports_not_proven_with_no_timeouts() {
    let r = resolve_omp_bin(&with_env(BUNDLED), all_fail);
    assert_eq!(r.bin, ON_PATH);
    assert_eq!(r.proof, OmpProof::Unproven);
    assert_eq!(r.timed_out, Vec::<String>::new());
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one row of the verdict table"
)]
fn outcome(exit_code: Option<i32>, signaled: bool, timed_out: bool) -> ProbeVerdict {
    probe_verdict(ProbeOutcome {
        exit_code,
        signaled,
        timed_out,
    })
}

#[test]
fn ts_omp_bin_bun_exit_0_runs_non_zero_fails_killed_with_no_exit_is_a_timeout() {
    assert_eq!(outcome(Some(0), false, false), ProbeVerdict::Ran);
    assert_eq!(outcome(Some(255), false, false), ProbeVerdict::Failed);
    assert_eq!(outcome(None, true, false), ProbeVerdict::TimedOut);
    assert_eq!(outcome(None, false, true), ProbeVerdict::TimedOut);
    assert_eq!(outcome(None, false, false), ProbeVerdict::Failed);
}

#[test]
fn ts_omp_bin_node_same_rule_over_status_signal_plus_etimedout() {
    // ETIMEDOUT wins even when an exit status is present.
    assert_eq!(outcome(Some(0), false, true), ProbeVerdict::TimedOut);
    // A signal beside an exit code is not a timeout claim.
    assert_eq!(outcome(Some(1), true, false), ProbeVerdict::Failed);
}

#[test]
fn ts_omp_bin_the_shared_budget_is_well_clear_of_a_cold_start() {
    assert!(OMP_PROBE_TIMEOUT.as_secs() >= 20);
}

#[test]
fn ts_omp_bin_installed_candidates_are_probed_after_env_bin_and_before_the_fallbacks() {
    let i = OmpCandidateInput {
        installed: &[Some(BUNDLED), Some(MANAGED)],
        ..with_env("/opt/omp")
    };
    assert_eq!(
        omp_candidates(&i),
        ["/opt/omp", BUNDLED, MANAGED, &bun_bin(""), ON_PATH]
    );
}

#[test]
fn ts_omp_bin_null_undefined_and_blank_entries_are_not_candidates() {
    let i = OmpCandidateInput {
        installed: &[None, Some("   "), Some(BUNDLED)],
        ..input()
    };
    assert_eq!(omp_candidates(&i), [BUNDLED, &bun_bin(""), ON_PATH]);
}

#[test]
fn ts_omp_bin_a_duplicate_is_probed_once() {
    let i = OmpCandidateInput {
        installed: &[Some(BUNDLED), Some(MANAGED)],
        ..with_env(BUNDLED)
    };
    let c = omp_candidates(&i);
    assert_eq!(c.iter().filter(|x| *x == BUNDLED).count(), 1);
    assert_eq!(c, [BUNDLED, MANAGED, &bun_bin(""), ON_PATH]);
}

#[test]
fn ts_omp_bin_a_bundled_shim_that_exists_but_cannot_run_is_rejected_and_a_managed_one_wins() {
    let i = OmpCandidateInput {
        installed: &[Some(BUNDLED), Some(MANAGED)],
        ..input()
    };
    let r = resolve_omp_bin(&i, |c| run_when(c == MANAGED));
    assert_eq!(r.bin, MANAGED);
    assert_eq!(r.proof, OmpProof::Proven);
    assert_eq!(r.rejected, [BUNDLED]);
}

#[test]
fn ts_omp_bin_nothing_runnable_anywhere_reports_unproven() {
    let i = OmpCandidateInput {
        installed: &[Some(BUNDLED), Some(MANAGED)],
        ..input()
    };
    let r = resolve_omp_bin(&i, all_fail);
    assert_eq!(r.proof, OmpProof::Unproven);
    assert_eq!(r.rejected, [BUNDLED, MANAGED, &bun_bin(""), ON_PATH]);
}

#[test]
fn ts_omp_bin_recognizes_the_three_real_messages_from_the_engine_log() {
    for m in [
        r#"acp: agent process failed to start: Executable not found in $PATH: "omp""#,
        r"ENOENT: no such file or directory, uv_spawn 'C:\Temp\x\resources\repo\node_modules\.bin\omp.exe'",
        r#"EPERM reading "C:\Program Files\LucidAgentIDE\resources\repo\node_modules\.bin\omp.exe""#,
    ] {
        assert!(is_omp_spawn_failure(m), "{m}");
    }
}

#[test]
fn ts_omp_bin_the_all_fail_answers_enoent_is_still_recognized() {
    assert!(is_omp_spawn_failure(
        "ENOENT: no such file or directory, posix_spawn '/home/n/.bun/bin/omp'"
    ));
    assert!(is_omp_spawn_failure(
        r"ENOENT: no such file or directory, uv_spawn 'C:\Users\n\.bun\bin\omp.exe'"
    ));
}

#[test]
fn ts_omp_bin_the_v2_0_0_shape_too_which_named_the_shims_target() {
    assert!(is_omp_spawn_failure(
        r#"EPERM reading "C:\Program Files\LucidAgentIDE\resources\repo\node_modules\@oh-my-pi\pi-coding-agent\dist\cli.js""#
    ));
}

#[test]
fn ts_omp_bin_a_plain_string_is_accepted() {
    assert!(is_omp_spawn_failure("agent process failed to start"));
}

#[test]
fn ts_omp_bin_an_unrelated_error_is_never_swallowed_as_the_known_condition() {
    for m in [
        "ENOENT: no such file or directory, open '/tmp/whatever.json'",
        "DuckDB: could not acquire lock",
        "scanner sidecar timed out",
        r#"EPERM reading "C:\\Users\\j\\.omp\\agent\\agent.db""#,
        "",
    ] {
        assert!(!is_omp_spawn_failure(m), "{m}");
    }
}

#[test]
fn ts_omp_bin_the_report_names_every_path_tried_in_order_numbered() {
    let r = resolve_omp_bin(&with_env(PROGRAM_FILES), all_fail);
    let report = omp_unavailable_report(&r);
    assert!(report.title.contains("cannot start"));
    for (n, c) in r.rejected.iter().enumerate() {
        assert!(report.detail.contains(&format!("{}. {c}", n + 1)));
    }
}

#[test]
fn ts_omp_bin_the_report_carries_the_remedy_and_never_a_stack_or_credential() {
    let detail = omp_unavailable_report(&resolve_omp_bin(&input(), all_fail)).detail;
    assert!(detail.contains("reinstall"));
    assert!(detail.contains("bun.sh"));
    for bad in ["    at ", "sk-", "Bearer ", "api_key", "apikey"] {
        assert!(!detail.contains(bad), "{bad}");
    }
}

#[cfg(unix)]
#[test]
fn omp_bin_path_lookup_is_the_default_and_takes_only_absolute_path_entries() {
    let found = omp_candidates(&OmpCandidateInput {
        path_omp: PathOmp::Lookup,
        ..input()
    });
    assert!(found.iter().all(|c| c.starts_with('/')), "{found:?}");
}
