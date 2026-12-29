// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from `desktop/health_watch.test.ts`: one #[test] per TS test, same order.
#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBe(0)); kept 1:1 in the port test"
)]
#![expect(
    clippy::fn_params_excessive_bools,
    reason = "test helper mirrors the TS flag parameters"
)]

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use lucid_base::health_watch::{
    COMPACTION_CEILING_MS, CompactionWatch, HEALTH_ACTION_GAP_MS, HEALTH_DEFAULTS,
    HEALTH_PROBE_NOTE, HealthAction, HealthConfig, HealthEpisode, HealthInput, HealthVerdict,
    RESUME_MAX_PER_RUN, RecoverMark, RecoverMarker, ResumeInput, ResumeNoteInput, ResumeVerdict,
    build_resume_note, health_label, health_verdict, new_episode, on_activity, on_probe,
    on_recover, resume_verdict,
};

const NOW: f64 = 1_700_000_000_000.0;
const HOUR: f64 = 3_600_000.0;
const QUIET_MS: f64 = HEALTH_DEFAULTS.quiet_ms;
const PROBE_MS: f64 = HEALTH_DEFAULTS.probe_ms;
const RECOVER_MS: f64 = HEALTH_DEFAULTS.recover_ms;

/// An episode whose last action is long past, so `HEALTH_ACTION_GAP_MS` is out of the way unless a test
/// deliberately puts it back.
fn ep() -> HealthEpisode {
    HealthEpisode {
        probes: 0.0,
        recovers: 0.0,
        started_at: NOW - HOUR,
        last_action_at: NOW - HOUR,
    }
}

/// A busy session that has been silent for `ms`.
fn silent(ms: f64) -> HealthInput {
    HealthInput {
        busy: true,
        dead: false,
        last_activity_at: NOW - ms,
        now: NOW,
        open_calls: 0.0,
        compacting: false,
        episode: ep(),
    }
}

fn verdict(i: HealthInput) -> HealthVerdict {
    health_verdict(&i, &HEALTH_DEFAULTS)
}

fn action(i: HealthInput) -> HealthAction {
    verdict(i).action
}

fn has_ci(hay: &str, needle: &str) -> bool {
    hay.to_lowercase().contains(&needle.to_lowercase())
}

fn resume(recovered: bool, session_alive: bool, resumes_so_far: f64) -> ResumeVerdict {
    resume_verdict(&ResumeInput {
        recovered,
        session_alive,
        resumes_so_far,
        max: None,
    })
}

#[test]
fn ts_health_watch_only_this_session_s_unfinished_context_rewrites_explain_silence_never_a_dead_child()
 {
    let mut watch = CompactionWatch::default();
    let v = |watch: &CompactionWatch, dead: bool| {
        action(HealthInput {
            compacting: watch.active(),
            dead,
            ..silent(439_000.0)
        })
    };
    watch.observe("_omp/compaction/start", "utility", Some("main"));
    assert_eq!(v(&watch, false), HealthAction::Recover);
    watch.observe("_omp/compaction/start", "main", Some("main"));
    watch.observe("_omp/compaction/start", "main", Some("main"));
    watch.observe("_omp/compaction/end", "utility", Some("main"));
    watch.observe("_omp/compaction/end", "main", Some("main"));
    assert_eq!(v(&watch, false), HealthAction::Quiet);
    assert_eq!(v(&watch, true), HealthAction::Recover);
    watch.observe("_omp/compaction/end", "main", Some("main"));
    assert_eq!(v(&watch, false), HealthAction::Recover);
}

#[test]
fn ts_health_watch_a_compaction_that_never_ends_holds_the_watchdog_off_only_up_to_the_ceiling_timed_from_its_first_start()
 {
    let now = Arc::new(Mutex::new(0.0_f64));
    let clock = Arc::clone(&now);
    let mut watch = CompactionWatch::new(move || *clock.lock().expect("clock"));
    watch.observe("_omp/compaction/start", "main", Some("main"));
    *now.lock().expect("clock") = COMPACTION_CEILING_MS - 60_000.0;
    // a replacement pass does not restart the clock
    watch.observe("_omp/compaction/start", "main", Some("main"));
    assert!(watch.active());
    *now.lock().expect("clock") = COMPACTION_CEILING_MS;
    assert!(!watch.active());
    assert_eq!(
        action(HealthInput {
            compacting: watch.active(),
            ..silent(439_000.0)
        }),
        HealthAction::Recover
    );
    // Once every pass ended, the next compaction gets its own full allowance.
    watch.observe("_omp/compaction/end", "main", Some("main"));
    watch.observe("_omp/compaction/end", "main", Some("main"));
    watch.observe("_omp/compaction/start", "main", Some("main"));
    *now.lock().expect("clock") += COMPACTION_CEILING_MS - 1.0;
    assert!(watch.active());
}

// describe: P-HEALTH.2: the recovered run is resumed, not silently dropped

#[test]
fn ts_health_watch_a_recovery_with_a_live_session_resumes_and_says_so_in_the_words_the_user_reads()
{
    let v = resume(true, true, 0.0);
    assert!(v.resume);
    assert!(has_ci(&v.reason, "restarting the stalled session"));
    assert!(has_ci(&v.reason, "picking up where it left off"));
    assert!(v.reason.contains("restart 1 of 2"));
}

#[test]
fn ts_health_watch_a_user_stop_is_never_resumed() {
    let v = resume(false, true, 0.0);
    assert!(!v.resume);
    assert!(has_ci(&v.reason, "nothing to resume"));
}

#[test]
fn ts_health_watch_a_session_that_failed_to_reload_is_never_resumed_no_talking_to_a_phantom_session()
 {
    let v = resume(true, false, 0.0);
    assert!(!v.resume);
    assert!(has_ci(&v.reason, "could not be reloaded"));
}

#[test]
fn ts_health_watch_the_budget_is_spendable_exactly_resume_max_per_run_times_then_it_stops_for_good()
{
    let mut spent = 0.0;
    while spent < RESUME_MAX_PER_RUN {
        assert!(resume(true, true, spent).resume);
        spent += 1.0;
    }
    let spent_out = resume(true, true, RESUME_MAX_PER_RUN);
    assert!(!spent_out.resume);
    assert!(has_ci(&spent_out.reason, "leaving it stopped"));
    assert!(has_ci(&spent_out.reason, "saved in this session"));
    assert!(!resume(true, true, 99.0).resume);
}

#[test]
fn ts_health_watch_a_garbage_counter_or_budget_cannot_authorize_an_extra_restart() {
    for bad in [f64::NAN, f64::INFINITY, -1.0] {
        let with_bad_max = resume_verdict(&ResumeInput {
            recovered: true,
            session_alive: true,
            resumes_so_far: 0.0,
            max: Some(bad),
        });
        assert!(!with_bad_max.resume);
        assert!(resume(true, true, bad).resume);
    }
}

#[test]
fn ts_health_watch_every_refusal_still_explains_itself_in_one_plain_non_empty_sentence() {
    let all = [
        resume(false, true, 0.0),
        resume(true, false, 0.0),
        resume(true, true, RESUME_MAX_PER_RUN),
        resume(true, true, 0.0),
    ];
    for v in &all {
        assert!(v.reason.trim().chars().count() > 20);
        assert!(!v.reason.contains('\u{2014}'));
    }
}

// describe: P-HEALTH.2: the recovery marker authorizes exactly one resume

fn mark() -> RecoverMark {
    RecoverMark {
        reason: "stalled".to_string(),
        at: NOW,
        silent_ms: 420_000.0,
        pending: vec!["write x.ts".to_string()],
    }
}

#[test]
fn ts_health_watch_nothing_is_authorized_until_the_watchdog_sets_it() {
    assert_eq!(RecoverMarker::new().take(), None);
}

#[test]
fn ts_health_watch_the_invariant_taken_exactly_once_so_a_second_failure_cannot_reuse_one_authorization()
 {
    let mut m = RecoverMarker::new();
    m.set(mark());
    assert_eq!(m.take(), Some(mark()));
    assert_eq!(m.take(), None);
}

#[test]
fn ts_health_watch_a_user_stop_clears_it_stopping_means_stop_never_restart_automatically() {
    let mut m = RecoverMarker::new();
    m.set(mark());
    m.clear();
    assert_eq!(m.take(), None);
}

#[test]
fn ts_health_watch_a_fresh_run_cannot_inherit_the_previous_run_s_authorization() {
    let mut m = RecoverMarker::new();
    m.set(mark());
    m.clear();
    m.set(RecoverMark {
        reason: "a later stall".to_string(),
        ..mark()
    });
    assert_eq!(m.take().map(|x| x.reason).as_deref(), Some("a later stall"));
}

// describe: P-HEALTH.2: the note that orients the resumed agent

fn note_input() -> ResumeNoteInput {
    ResumeNoteInput {
        request: "add a health endpoint to the server".to_string(),
        progress: "I have added the route and was about to write the test".to_string(),
        pending: vec![
            "write src/server.ts".to_string(),
            "bash: bun test".to_string(),
        ],
        stalled_ms: 420_000.0,
        attempt: 1.0,
        max: RESUME_MAX_PER_RUN,
    }
}

fn note() -> String {
    build_resume_note(&note_input())
}

#[test]
fn ts_health_watch_it_is_harness_authored_operator_origin_like_the_probe_note() {
    assert!(note().starts_with("Operator note from the LUCID harness:"));
}

#[test]
fn ts_health_watch_the_point_it_forbids_starting_over_and_demands_re_verifying_a_half_written_file()
{
    let n = note();
    assert!(has_ci(&n, "do not start over"));
    assert!(has_ci(&n, "read it first and verify"));
}

#[test]
fn ts_health_watch_it_carries_the_original_request_the_last_output_and_what_was_open() {
    let n = note();
    assert!(n.contains("add a health endpoint to the server"));
    assert!(n.contains("about to write the test"));
    assert!(n.contains("write src/server.ts"));
    assert!(n.contains("bash: bun test"));
    assert!(n.contains("restart 1 of 2"));
}

#[test]
fn ts_health_watch_it_stays_short_session_load_already_restored_the_conversation() {
    let n = build_resume_note(&ResumeNoteInput {
        request: "q".repeat(5000),
        progress: "a".repeat(5000),
        ..note_input()
    });
    assert!(n.chars().count() < 1400);
    assert!(n.contains("..."));
}

#[test]
fn ts_health_watch_missing_pieces_are_omitted_rather_than_rendered_as_empty_quotes() {
    let n = build_resume_note(&ResumeNoteInput {
        request: String::new(),
        progress: String::new(),
        pending: vec![],
        ..note_input()
    });
    assert!(!n.contains("\"\""));
    // TS: expect(n).not.toMatch(/waiting on:\s*\./)
    for (idx, _) in n.match_indices("waiting on:") {
        let rest = n[idx + "waiting on:".len()..].trim_start();
        assert!(!rest.starts_with('.'));
    }
    assert!(has_ci(&n, "Continue from where you left off"));
}

#[test]
fn ts_health_watch_blank_pending_labels_are_dropped_and_an_unusable_clock_does_not_print_nan() {
    let n = build_resume_note(&ResumeNoteInput {
        pending: vec!["  ".to_string(), "real work".to_string()],
        stalled_ms: f64::NAN,
        ..note_input()
    });
    assert!(n.contains("real work"));
    assert!(!n.contains("NaN"));
}

// describe: an idle session is not a stalled session

#[test]
fn ts_health_watch_not_busy_is_ok_whatever_the_silence() {
    assert_eq!(
        action(HealthInput {
            busy: false,
            ..silent(1.0)
        }),
        HealthAction::Ok
    );
    assert_eq!(
        action(HealthInput {
            busy: false,
            ..silent(10.0 * HOUR)
        }),
        HealthAction::Ok
    );
    // Even with a spent budget and an open call in the record, idle is idle.
    assert_eq!(
        action(HealthInput {
            busy: false,
            open_calls: 3.0,
            episode: HealthEpisode {
                probes: 2.0,
                recovers: 2.0,
                ..ep()
            },
            ..silent(10.0 * HOUR)
        }),
        HealthAction::Ok
    );
}

// describe: a dead child is evidence, not a clock

#[test]
fn ts_health_watch_dead_while_not_busy_is_still_recover_a_dead_child_cannot_take_the_next_prompt_either()
 {
    let v = verdict(HealthInput {
        busy: false,
        dead: true,
        ..silent(0.0)
    });
    assert_eq!(v.action, HealthAction::Recover);
    assert!(v.reason.contains("gone"));
}

#[test]
fn ts_health_watch_dead_outranks_opencalls_which_nothing_else_does() {
    assert_eq!(
        action(HealthInput {
            dead: true,
            open_calls: 4.0,
            ..silent(0.0)
        }),
        HealthAction::Recover
    );
    assert_eq!(
        action(HealthInput {
            dead: true,
            open_calls: 4.0,
            ..silent(10.0 * HOUR)
        }),
        HealthAction::Recover
    );
}

#[test]
fn ts_health_watch_dead_still_respects_the_recover_budget_so_a_wedged_child_is_not_a_respawn_loop()
{
    let v = verdict(HealthInput {
        dead: true,
        episode: HealthEpisode {
            recovers: HEALTH_DEFAULTS.max_recovers,
            ..ep()
        },
        ..silent(0.0)
    });
    assert_eq!(v.action, HealthAction::Quiet);
    assert!(v.reason.contains("stopped retrying"));
}

// describe: the ladder

#[test]
fn ts_health_watch_busy_and_silent_10s_is_ok() {
    assert_eq!(action(silent(10_000.0)), HealthAction::Ok);
}

#[test]
fn ts_health_watch_silent_91s_is_quiet_no_action() {
    assert_eq!(action(silent(91_000.0)), HealthAction::Quiet);
}

#[test]
fn ts_health_watch_silent_181s_with_no_open_call_is_probe() {
    let v = verdict(silent(181_000.0));
    assert_eq!(v.action, HealthAction::Probe);
    assert_eq!(v.silent_ms, 181_000.0);
    assert!(v.reason.contains("status"));
}

#[test]
fn ts_health_watch_silent_181s_with_one_open_call_is_quiet_and_the_reason_names_the_open_call() {
    let v = verdict(HealthInput {
        open_calls: 1.0,
        ..silent(181_000.0)
    });
    assert_eq!(v.action, HealthAction::Quiet);
    assert!(v.reason.contains("1 tool call is still running"));
}

#[test]
fn ts_health_watch_silent_421s_with_no_open_call_is_recover() {
    let v = verdict(silent(421_000.0));
    assert_eq!(v.action, HealthAction::Recover);
    assert!(v.reason.contains("respawning"));
}

#[test]
fn ts_health_watch_every_reason_is_a_non_empty_sentence() {
    for ms in [0.0, 91_000.0, 181_000.0, 421_000.0] {
        for open_calls in [0.0, 1.0] {
            let v = verdict(HealthInput {
                open_calls,
                ..silent(ms)
            });
            assert!(!v.reason.trim().is_empty());
        }
    }
}

// describe: ADR-0263: an open tool call is never killed on a clock

#[test]
fn ts_health_watch_busy_silent_500s_opencalls_1_is_quiet_and_not_recover() {
    let v = verdict(HealthInput {
        open_calls: 1.0,
        ..silent(500_000.0)
    });
    assert_eq!(v.action, HealthAction::Quiet);
    assert_ne!(v.action, HealthAction::Recover);
    assert!(v.reason.contains("tool call"));
}

#[test]
fn ts_health_watch_no_silence_at_all_escalates_past_quiet_while_a_call_is_open_3_minutes_or_10_hours()
 {
    for ms in [PROBE_MS, RECOVER_MS, 30.0 * 60_000.0, 10.0 * HOUR] {
        let v = verdict(HealthInput {
            open_calls: 1.0,
            ..silent(ms)
        });
        assert_eq!(v.action, HealthAction::Quiet);
    }
    // And an already-spent probe budget does not unlock it either.
    assert_eq!(
        action(HealthInput {
            open_calls: 2.0,
            episode: HealthEpisode {
                probes: 2.0,
                ..ep()
            },
            ..silent(10.0 * HOUR)
        }),
        HealthAction::Quiet
    );
}

#[test]
fn ts_health_watch_an_unreadable_open_call_count_is_treated_as_an_open_call_not_as_zero() {
    assert_eq!(
        action(HealthInput {
            open_calls: f64::NAN,
            ..silent(RECOVER_MS)
        }),
        HealthAction::Quiet
    );
    assert_eq!(
        action(HealthInput {
            open_calls: f64::INFINITY,
            ..silent(RECOVER_MS)
        }),
        HealthAction::Quiet
    );
}

// describe: thresholds are inclusive

#[test]
fn ts_health_watch_exactly_quietms_is_quiet_one_ms_under_is_ok() {
    assert_eq!(action(silent(QUIET_MS)), HealthAction::Quiet);
    assert_eq!(action(silent(QUIET_MS - 1.0)), HealthAction::Ok);
}

#[test]
fn ts_health_watch_exactly_probems_is_probe_one_ms_under_is_quiet() {
    assert_eq!(action(silent(PROBE_MS)), HealthAction::Probe);
    assert_eq!(action(silent(PROBE_MS - 1.0)), HealthAction::Quiet);
}

#[test]
fn ts_health_watch_exactly_recoverms_is_recover_one_ms_under_is_probe() {
    assert_eq!(action(silent(RECOVER_MS)), HealthAction::Recover);
    assert_eq!(action(silent(RECOVER_MS - 1.0)), HealthAction::Probe);
}

// describe: budgets: the harness asks twice and respawns twice, then stops

#[test]
fn ts_health_watch_probes_at_maxprobes_never_probes_again_and_escalation_still_happens_at_recoverms()
 {
    let spent = HealthEpisode {
        probes: HEALTH_DEFAULTS.max_probes,
        ..ep()
    };
    let v = verdict(HealthInput {
        episode: spent,
        ..silent(PROBE_MS)
    });
    assert_eq!(v.action, HealthAction::Quiet);
    assert!(v.reason.contains("already asked for status"));
    // Nagging loop check: no silence in the probe band ever yields `probe` again.
    let mut ms = PROBE_MS;
    while ms < RECOVER_MS {
        assert_ne!(
            action(HealthInput {
                episode: spent,
                ..silent(ms)
            }),
            HealthAction::Probe
        );
        ms += 10_000.0;
    }
    // The recover rung is still reachable: exhausting probes does not freeze the ladder.
    assert_eq!(
        action(HealthInput {
            episode: spent,
            ..silent(RECOVER_MS)
        }),
        HealthAction::Recover
    );
}

#[test]
fn ts_health_watch_recovers_at_maxrecovers_pins_at_quiet_and_says_the_harness_stopped_retrying() {
    let spent = HealthEpisode {
        recovers: HEALTH_DEFAULTS.max_recovers,
        ..ep()
    };
    let v = verdict(HealthInput {
        episode: spent,
        ..silent(RECOVER_MS)
    });
    assert_eq!(v.action, HealthAction::Quiet);
    assert!(v.reason.contains("stopped retrying"));
    assert!(v.reason.contains("manual restart"));
    // Respawn loop check: no silence, and no dead child, ever yields `recover` again.
    for ms in [RECOVER_MS, 10.0 * 60_000.0, HOUR, 10.0 * HOUR] {
        assert_ne!(
            action(HealthInput {
                episode: spent,
                ..silent(ms)
            }),
            HealthAction::Recover
        );
        assert_ne!(
            action(HealthInput {
                dead: true,
                episode: spent,
                ..silent(ms)
            }),
            HealthAction::Recover
        );
    }
}

#[test]
fn ts_health_watch_a_budget_the_caller_left_unusable_is_spent_not_infinite() {
    let cfg = HealthConfig {
        max_probes: f64::NAN,
        max_recovers: f64::NAN,
        ..HEALTH_DEFAULTS
    };
    assert_eq!(
        health_verdict(&silent(PROBE_MS), &cfg).action,
        HealthAction::Quiet
    );
    assert_eq!(
        health_verdict(&silent(RECOVER_MS), &cfg).action,
        HealthAction::Quiet
    );
}

// describe: HEALTH_ACTION_GAP_MS: a fast poll cannot fire twice on one session

#[test]
fn ts_health_watch_a_would_be_probe_inside_the_gap_is_quiet() {
    let e = HealthEpisode {
        probes: 1.0,
        last_action_at: NOW - (HEALTH_ACTION_GAP_MS - 1.0),
        ..ep()
    };
    let v = verdict(HealthInput {
        episode: e,
        ..silent(PROBE_MS)
    });
    assert_eq!(v.action, HealthAction::Quiet);
    assert!(v.reason.contains("waiting before acting again"));
}

#[test]
fn ts_health_watch_a_would_be_recover_inside_the_gap_is_quiet_even_for_a_dead_child() {
    let e = HealthEpisode {
        recovers: 1.0,
        last_action_at: NOW - 1.0,
        ..ep()
    };
    assert_eq!(
        action(HealthInput {
            episode: e,
            ..silent(RECOVER_MS)
        }),
        HealthAction::Quiet
    );
    assert_eq!(
        action(HealthInput {
            dead: true,
            episode: e,
            ..silent(0.0)
        }),
        HealthAction::Quiet
    );
}

#[test]
fn ts_health_watch_past_the_gap_the_action_fires_again() {
    let e = HealthEpisode {
        probes: 1.0,
        last_action_at: NOW - HEALTH_ACTION_GAP_MS,
        ..ep()
    };
    assert_eq!(
        action(HealthInput {
            episode: e,
            ..silent(PROBE_MS)
        }),
        HealthAction::Probe
    );
}

#[test]
fn ts_health_watch_an_action_we_cannot_time_holds_and_a_fresh_episode_is_not_muzzled() {
    // Counters say we acted but the stamp is garbage: fail closed and wait.
    let blind = HealthEpisode {
        probes: 1.0,
        last_action_at: f64::NAN,
        ..ep()
    };
    assert_eq!(
        action(HealthInput {
            episode: blind,
            ..silent(PROBE_MS)
        }),
        HealthAction::Quiet
    );
    // newEpisode has no action stamp at all, so the first probe is allowed immediately.
    assert_eq!(
        action(HealthInput {
            episode: new_episode(NOW),
            ..silent(PROBE_MS)
        }),
        HealthAction::Probe
    );
}

#[test]
fn ts_health_watch_the_gap_never_suppresses_ok() {
    let e = HealthEpisode {
        probes: 1.0,
        last_action_at: NOW,
        ..ep()
    };
    assert_eq!(
        action(HealthInput {
            episode: e,
            ..silent(1_000.0)
        }),
        HealthAction::Ok
    );
    assert_eq!(
        action(HealthInput {
            busy: false,
            episode: e,
            ..silent(1_000.0)
        }),
        HealthAction::Ok
    );
}

// describe: an unusable clock never authorizes a destructive action

const BROKEN: [f64; 5] = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, -HOUR];

#[test]
fn ts_health_watch_a_broken_lastactivityat_or_now_yields_ok_and_never_throws() {
    for bad in BROKEN {
        let frames = [
            HealthInput {
                last_activity_at: bad,
                ..silent(0.0)
            },
            HealthInput {
                now: bad,
                ..silent(0.0)
            },
            HealthInput {
                last_activity_at: bad,
                now: bad,
                ..silent(0.0)
            },
        ];
        for frame in frames {
            let v = verdict(frame);
            assert_eq!(v.action, HealthAction::Ok);
            assert_eq!(v.silent_ms, 0.0);
            assert!(v.reason.contains("unreadable"));
        }
    }
}

#[test]
fn ts_health_watch_a_broken_clock_outranks_even_a_dead_child_unreadable_input_is_reported_not_acted_on()
 {
    assert_eq!(
        action(HealthInput {
            dead: true,
            last_activity_at: f64::NAN,
            ..silent(0.0)
        }),
        HealthAction::Ok
    );
    assert_eq!(
        action(HealthInput {
            dead: true,
            now: f64::NAN,
            ..silent(0.0)
        }),
        HealthAction::Ok
    );
}

#[test]
fn ts_health_watch_a_clock_that_runs_backwards_reads_as_zero_silence_not_as_a_stall() {
    assert_eq!(action(silent(-HOUR)), HealthAction::Ok);
    assert_eq!(
        verdict(HealthInput {
            last_activity_at: NOW + HOUR,
            ..silent(0.0)
        })
        .silent_ms,
        0.0
    );
}

#[test]
fn ts_health_watch_an_unusable_threshold_is_unreachable_so_an_escalation_nobody_configured_cannot_fire()
 {
    let cfg = HealthConfig {
        quiet_ms: f64::NAN,
        probe_ms: -1.0,
        recover_ms: f64::NAN,
        ..HEALTH_DEFAULTS
    };
    assert_eq!(
        health_verdict(&silent(10.0 * HOUR), &cfg).action,
        HealthAction::Ok
    );
}

// describe: episode bookkeeping

#[test]
fn ts_health_watch_newepisode_starts_empty_at_now_with_no_action_stamp() {
    assert_eq!(
        new_episode(NOW),
        HealthEpisode {
            probes: 0.0,
            recovers: 0.0,
            started_at: NOW,
            last_action_at: 0.0,
        }
    );
}

#[test]
fn ts_health_watch_onactivity_zeroes_both_counters_and_moves_startedat() {
    let worn = HealthEpisode {
        probes: 2.0,
        recovers: 2.0,
        started_at: NOW - HOUR,
        last_action_at: NOW - 1000.0,
    };
    let fresh = on_activity(&worn, NOW);
    assert_eq!(
        fresh,
        HealthEpisode {
            probes: 0.0,
            recovers: 0.0,
            started_at: NOW,
            last_action_at: 0.0,
        }
    );
    assert_eq!(worn.probes, 2.0);
}

#[test]
fn ts_health_watch_onprobe_and_onrecover_each_increment_exactly_one_counter_and_stamp_the_action() {
    let base = new_episode(NOW - HOUR);
    let probed = on_probe(&base, NOW);
    assert_eq!(
        probed,
        HealthEpisode {
            probes: 1.0,
            recovers: 0.0,
            started_at: NOW - HOUR,
            last_action_at: NOW,
        }
    );
    let recovered = on_recover(&probed, NOW + 1.0);
    assert_eq!(
        recovered,
        HealthEpisode {
            probes: 1.0,
            recovers: 1.0,
            started_at: NOW - HOUR,
            last_action_at: NOW + 1.0,
        }
    );
    assert_eq!(base.probes, 0.0);
}

#[test]
fn ts_health_watch_a_garbage_counter_cannot_mint_budget() {
    let junk = HealthEpisode {
        probes: f64::NAN,
        recovers: -5.0,
        started_at: NOW,
        last_action_at: NOW - HOUR,
    };
    assert_eq!(on_probe(&junk, NOW).probes, 1.0);
    assert_eq!(on_recover(&junk, NOW).recovers, 1.0);
    assert_eq!(
        action(HealthInput {
            episode: junk,
            ..silent(PROBE_MS)
        }),
        HealthAction::Probe
    );
}

#[test]
fn ts_health_watch_a_full_round_trip_quiet_probe_wait_out_the_gap_probe_then_recover_then_stop() {
    let at = |e: HealthEpisode, ms: f64, t: f64| -> HealthVerdict {
        verdict(HealthInput {
            busy: true,
            dead: false,
            last_activity_at: t - ms,
            now: t,
            open_calls: 0.0,
            compacting: false,
            episode: e,
        })
    };
    let mut e = new_episode(NOW - HOUR);

    assert_eq!(at(e, QUIET_MS, NOW).action, HealthAction::Quiet);
    assert_eq!(at(e, PROBE_MS, NOW).action, HealthAction::Probe);
    e = on_probe(&e, NOW);
    // inside the gap
    assert_eq!(
        at(e, PROBE_MS + 1_000.0, NOW + 1_000.0).action,
        HealthAction::Quiet
    );
    e = on_probe(&e, NOW + HEALTH_ACTION_GAP_MS);
    assert_eq!(
        at(e, RECOVER_MS, NOW + 2.0 * HEALTH_ACTION_GAP_MS).action,
        HealthAction::Recover
    );
    e = on_recover(&e, NOW + 2.0 * HEALTH_ACTION_GAP_MS);
    e = on_recover(&e, NOW + 3.0 * HEALTH_ACTION_GAP_MS);
    let stopped = at(e, RECOVER_MS, NOW + 10.0 * HEALTH_ACTION_GAP_MS);
    assert_eq!(stopped.action, HealthAction::Quiet);
    assert!(stopped.reason.contains("stopped retrying"));
    // Activity ends the episode and hands back a full budget.
    e = on_activity(&e, NOW + 11.0 * HEALTH_ACTION_GAP_MS);
    assert_eq!(
        at(e, RECOVER_MS, NOW + 12.0 * HEALTH_ACTION_GAP_MS).action,
        HealthAction::Recover
    );
}

// describe: operator-facing strings

#[test]
fn ts_health_watch_health_probe_note_asks_for_status_orders_the_model_to_continue_and_stays_short()
{
    assert!(HEALTH_PROBE_NOTE.chars().count() < 400);
    assert!(has_ci(HEALTH_PROBE_NOTE, "status"));
    assert!(has_ci(HEALTH_PROBE_NOTE, "continue"));
    assert!(has_ci(HEALTH_PROBE_NOTE, "not a stop order"));
    assert!(has_ci(HEALTH_PROBE_NOTE, "operator note"));
}

#[test]
fn ts_health_watch_healthlabel_is_non_empty_for_all_four_actions() {
    let labels: Vec<String> = [
        HealthAction::Ok,
        HealthAction::Quiet,
        HealthAction::Probe,
        HealthAction::Recover,
    ]
    .into_iter()
    .map(|action| {
        health_label(&HealthVerdict {
            action,
            silent_ms: 181_000.0,
            reason: "x".to_string(),
        })
    })
    .collect();
    for l in &labels {
        assert!(!l.trim().is_empty());
    }
    assert_eq!(labels.iter().collect::<HashSet<_>>().len(), 4);
}

#[test]
fn ts_health_watch_healthlabel_never_invents_a_duration_it_was_not_given() {
    let label = |action, silent_ms| {
        health_label(&HealthVerdict {
            action,
            silent_ms,
            reason: "x".to_string(),
        })
    };
    assert!(label(HealthAction::Quiet, f64::NAN).contains("unknown time"));
    assert!(label(HealthAction::Quiet, 45_000.0).contains("45s"));
    assert!(label(HealthAction::Recover, 421_000.0).contains("7m 1s"));
}

#[test]
fn ts_health_watch_no_operator_facing_string_contains_an_em_dash() {
    let with_ep = |e: HealthEpisode, ms: f64| HealthInput {
        episode: e,
        ..silent(ms)
    };
    let mut strings = vec![HEALTH_PROBE_NOTE.to_string()];
    let frames = [
        silent(0.0),
        HealthInput {
            busy: false,
            ..silent(0.0)
        },
        HealthInput {
            dead: true,
            ..silent(0.0)
        },
        HealthInput {
            dead: true,
            episode: HealthEpisode {
                recovers: 2.0,
                ..ep()
            },
            ..silent(0.0)
        },
        silent(QUIET_MS),
        silent(PROBE_MS),
        HealthInput {
            open_calls: 1.0,
            ..silent(PROBE_MS)
        },
        HealthInput {
            open_calls: 3.0,
            ..silent(PROBE_MS)
        },
        with_ep(
            HealthEpisode {
                probes: 1.0,
                ..ep()
            },
            PROBE_MS,
        ),
        with_ep(
            HealthEpisode {
                probes: 2.0,
                ..ep()
            },
            PROBE_MS,
        ),
        with_ep(
            HealthEpisode {
                probes: 1.0,
                last_action_at: NOW,
                ..ep()
            },
            PROBE_MS,
        ),
        silent(RECOVER_MS),
        with_ep(
            HealthEpisode {
                recovers: 1.0,
                ..ep()
            },
            RECOVER_MS,
        ),
        with_ep(
            HealthEpisode {
                recovers: 2.0,
                ..ep()
            },
            RECOVER_MS,
        ),
        HealthInput {
            last_activity_at: f64::NAN,
            ..silent(0.0)
        },
    ];
    for f in frames {
        let v = verdict(f);
        strings.push(health_label(&v));
        strings.push(v.reason);
    }
    for s in &strings {
        assert!(!s.contains('\u{2014}'));
    }
}
