// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/net_status.test.ts` (10 tests), then characterization tests of the
//! functions it does not reach.

use lucid_base::net_status::{
    FailureCause, MAX_AUTO_RESEND, NetSample, NetState, NetTone, NetView, OsNet, ProbeOpts,
    Readiness, STARTUP_GRACE_MS, StandbyInput, StandbyVerdict, classify_turn_failure,
    effective_state, fmt_latency, host_of, net_label, probe_target_for, readiness_pending,
    should_hold_toast, standby_verdict, summarize_net,
};

fn ok(ms: f64) -> NetSample {
    NetSample {
        at: 0.0,
        ok: true,
        ms: Some(ms),
    }
}

fn miss() -> NetSample {
    NetSample {
        at: 0.0,
        ok: false,
        ms: None,
    }
}

fn healthy() -> NetView {
    summarize_net(&[ok(80.0), ok(90.0), ok(85.0)], "api.anthropic.com")
}

fn down() -> NetView {
    summarize_net(&[ok(80.0), miss(), miss()], "api.anthropic.com")
}

fn state(samples: &[NetSample]) -> NetState {
    summarize_net(samples, "h").state
}

#[test]
fn ts_net_status_summary_one_failed_first_probe_is_still_checking_two_in_a_row_is_offline() {
    assert_eq!(state(&[]), NetState::Checking);
    assert_eq!(state(&[miss()]), NetState::Checking);
    assert_eq!(down().state, NetState::Offline);
    assert!(!down().stable);
}

#[test]
fn ts_net_status_summary_a_lone_drop_after_answers_is_unstable_loss_over_the_window_is_unstable_a_slow_median_is_slow()
 {
    assert_eq!(state(&[ok(80.0), ok(80.0), miss()]), NetState::Unstable);
    assert_eq!(
        state(&[ok(80.0), miss(), ok(80.0), ok(80.0)]),
        NetState::Unstable
    );
    let slow = summarize_net(&[ok(1200.0), ok(900.0), ok(1500.0)], "h");
    assert_eq!(slow.state, NetState::Slow);
    assert!(slow.stable);
    assert_eq!(healthy().state, NetState::Online);
    assert_eq!(healthy().median_ms, Some(85.0));
}

#[test]
fn ts_net_status_summary_stable_needs_the_last_three_probes_answered_and_the_window_is_bounded() {
    assert!(!summarize_net(&[miss(), ok(80.0), ok(80.0)], "h").stable);
    assert!(summarize_net(&[miss(), ok(80.0), ok(80.0), ok(80.0)], "h").stable);
    let mut after = vec![miss(); 10];
    after.extend([ok(90.0); 6]);
    assert_eq!(state(&after), NetState::Online);
    let mut many = vec![miss(); 30];
    many.extend([ok(50.0); 10]);
    let view = summarize_net(&many, "h");
    assert_eq!(view.samples, 12);
    assert_eq!(view.history.len(), 12);
}

#[test]
fn ts_net_status_the_reported_case_omp_s_initialize_timing_out_on_a_healthy_link_is_startup_not_the_model()
 {
    for reason in [
        "acp: initialize timed out after 20000ms",
        "acp: session/new timed out after 30000ms",
        "acp: initialize timed out after 20000ms (inside the Windows AppContainer sandbox)",
    ] {
        assert_eq!(
            classify_turn_failure(Some(reason), Some(&healthy()), OsNet::Up),
            FailureCause::Starting,
            "{reason}"
        );
    }
}

#[test]
fn ts_net_status_network_evidence_wins_over_any_reason_transport_errors_are_the_network() {
    let overloaded = Some("429 overloaded_error");
    assert_eq!(
        classify_turn_failure(overloaded, Some(&healthy()), OsNet::Down),
        FailureCause::Network
    );
    assert_eq!(
        classify_turn_failure(overloaded, Some(&down()), OsNet::Up),
        FailureCause::Network
    );
    assert_eq!(
        classify_turn_failure(
            Some("getaddrinfo ENOTFOUND api.anthropic.com"),
            Some(&healthy()),
            OsNet::Up
        ),
        FailureCause::Network
    );
    assert_eq!(
        classify_turn_failure(Some("fetch failed"), None, OsNet::Up),
        FailureCause::Network
    );
    assert_eq!(
        classify_turn_failure(None, Some(&down()), OsNet::Up),
        FailureCause::Network
    );
}

#[test]
fn ts_net_status_a_real_provider_failure_on_a_healthy_link_still_blames_the_model_a_missing_omp_is_not_starting()
 {
    for reason in [
        Some("529 overloaded_error: Overloaded"),
        None,
        Some("acp: agent process failed to start: Executable not found"),
        Some("acp: session/prompt timed out after 600000ms"),
    ] {
        assert_eq!(
            classify_turn_failure(reason, Some(&healthy()), OsNet::Up),
            FailureCause::Model,
            "{reason:?}"
        );
    }
}

fn input(view: &NetView) -> StandbyInput<'_> {
    StandbyInput {
        cause: FailureCause::Network,
        view: Some(view),
        os: OsNet::Up,
        models_ready: true,
        waited_ms: 1000.0,
        attempts: 0,
    }
}

fn flags(v: StandbyVerdict) -> (bool, bool) {
    (v.resend, v.give_up)
}

#[test]
fn ts_net_status_standby_waits_while_the_link_is_down_resends_once_stable_gives_up_after_the_budget()
 {
    let (healthy, down) = (healthy(), down());
    assert_eq!(flags(standby_verdict(&input(&down))), (false, false));
    let offline = StandbyInput {
        os: OsNet::Down,
        ..input(&healthy)
    };
    assert!(!standby_verdict(&offline).resend);
    assert!(standby_verdict(&input(&healthy)).resend);
    let spent = StandbyInput {
        attempts: MAX_AUTO_RESEND,
        ..input(&healthy)
    };
    assert_eq!(flags(standby_verdict(&spent)), (false, true));
}

#[test]
fn ts_net_status_standby_a_startup_hold_waits_for_the_model_list_but_not_past_the_grace_period() {
    let healthy = healthy();
    let base = StandbyInput {
        cause: FailureCause::Starting,
        models_ready: false,
        waited_ms: 2000.0,
        ..input(&healthy)
    };
    assert!(!standby_verdict(&base).resend);
    let late = StandbyInput {
        waited_ms: STARTUP_GRACE_MS,
        ..base
    };
    assert!(standby_verdict(&late).resend);
    let ready = StandbyInput {
        models_ready: true,
        ..base
    };
    assert!(standby_verdict(&ready).resend);
}

#[test]
fn ts_net_status_toast_hold_only_warn_danger_during_an_outage_and_never_a_security_notice() {
    let (healthy, down) = (healthy(), down());
    let held = |tone: &str, title: &str, desc: &str, view: &NetView, online: bool| {
        should_hold_toast(Some(tone), title, desc, Some(view), online.into())
    };
    let (title, desc) = ("Push not delivered", "the backend is unreachable");
    assert!(held("warn", title, desc, &down, true));
    assert!(held("warn", title, desc, &healthy, false));
    assert!(!held("warn", title, desc, &healthy, true));
    assert!(!held("ok", title, desc, &down, true));
    assert!(!held(
        "danger",
        "Tool call blocked",
        "hidden Unicode quarantined",
        &down,
        true
    ));
    assert!(!held("warn", "Approval needed", "x", &down, true));
}

#[test]
fn ts_net_status_probe_target_a_model_id_selects_a_fixed_host_and_can_never_name_a_url() {
    let target = |model| probe_target_for(model, ProbeOpts::default());
    assert_eq!(target("claude-opus-5-5"), "https://api.anthropic.com");
    assert_eq!(target("gpt-6-astra"), "https://api.openai.com");
    let gov = ProbeOpts {
        asksage_base: Some("https://gov.example/server"),
        ..ProbeOpts::default()
    };
    assert_eq!(
        probe_target_for("asksage/gpt-5.6", gov),
        "https://gov.example/server"
    );
    assert_eq!(
        target("http://169.254.169.254/latest"),
        "http://www.msftconnecttest.com/connecttest.txt"
    );
    let managed = ProbeOpts {
        override_url: Some("https://proxy.corp/ping"),
        ..ProbeOpts::default()
    };
    assert_eq!(
        probe_target_for("claude-opus-5-5", managed),
        "https://proxy.corp/ping"
    );
}

#[test]
fn char_net_status_probe_opts_debug_hides_the_urls() {
    let opts = ProbeOpts {
        override_url: Some("https://user:hunter2@proxy.corp/ping"),
        asksage_base: None,
    };
    assert!(!format!("{opts:?}").contains("hunter2"));
}

#[test]
fn char_net_status_an_empty_override_or_base_is_no_override() {
    let empty = ProbeOpts {
        override_url: Some(""),
        asksage_base: Some(""),
    };
    assert_eq!(
        probe_target_for("asksage/claude", empty),
        "https://api.anthropic.com"
    );
}

#[test]
fn char_net_status_latency_is_ms_under_a_second_and_rounds_ties_like_to_fixed() {
    for (ms, text) in [
        (None, "--"),
        (Some(f64::NAN), "--"),
        (Some(f64::INFINITY), "--"),
        (Some(84.4), "84 ms"),
        (Some(999.6), "1000 ms"),
        (Some(1000.0), "1.0 s"),
        (Some(1250.0), "1.3 s"),
        (Some(1750.0), "1.8 s"),
        (Some(2350.0), "2.4 s"),
    ] {
        assert_eq!(fmt_latency(ms), text, "{ms:?}");
    }
}

#[test]
fn char_net_status_the_label_follows_the_effective_state() {
    let view = healthy();
    assert_eq!(effective_state(None, OsNet::Up), NetState::Checking);
    assert_eq!(effective_state(Some(&view), OsNet::Down), NetState::Offline);
    let online = net_label(Some(&view), OsNet::Up);
    assert_eq!(online.tone, NetTone::Ok);
    assert_eq!(online.text, "85 ms");
    assert_eq!(online.detail, "Round trip to api.anthropic.com is 85 ms.");
    let offline = net_label(Some(&view), OsNet::Down);
    assert_eq!(offline.tone, NetTone::Bad);
    assert_eq!(
        offline.detail,
        "This computer reports no network connection."
    );
    let unstable = net_label(
        Some(&summarize_net(&[ok(80.0), ok(80.0), miss()], "")),
        OsNet::Up,
    );
    assert_eq!(unstable.text, "Unstable 33% loss");
    assert!(unstable.detail.starts_with("Some checks are not answered."));
    assert_eq!(net_label(None, OsNet::Up).tone, NetTone::Idle);
}

#[test]
fn char_net_status_readiness_names_the_first_thing_still_loading() {
    let mut r = Readiness::default();
    assert_eq!(readiness_pending(r), Some("Connecting to the LUCID engine"));
    r.engine = true;
    assert_eq!(readiness_pending(r), Some("Waiting for a stable network"));
    r.network = true;
    assert_eq!(readiness_pending(r), Some("Loading models"));
    r.models = true;
    assert_eq!(readiness_pending(r), Some("Loading settings"));
    r.settings = true;
    assert_eq!(readiness_pending(r), None);
}

#[test]
fn char_net_status_host_of_gives_the_url_host_or_the_input_back() {
    assert_eq!(
        host_of("https://API.Anthropic.com/v1?x=1"),
        "api.anthropic.com"
    );
    assert_eq!(
        host_of("http://user:pw@proxy.corp:8080/ping"),
        "proxy.corp:8080"
    );
    assert_eq!(host_of("https://proxy.corp:443/"), "proxy.corp");
    assert_eq!(host_of("http://[::1]:5319/"), "[::1]:5319");
    assert_eq!(host_of("mailto:a@b"), "");
    assert_eq!(host_of("not a url"), "not a url");
}
