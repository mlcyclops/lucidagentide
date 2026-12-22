// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/port_guard.test.ts` (23 tests; the `test.each(["darwin", "linux"])` case is two tests).
#![expect(
    clippy::fn_params_excessive_bools,
    reason = "test helper mirrors the TS flag parameters"
)]
#![expect(
    clippy::missing_assert_message,
    reason = "the asserted expression is the failure message"
)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "test helper takes ownership like the TS callback"
)]

use std::collections::HashMap;

use lucid_base::exe_path::powershell_exe;
use lucid_base::port_guard::{
    HealthVerdict, PortIncidentInput, SquatterInfo, format_port_incident, health_verdict,
    owner_probe_spec, parse_owner_probe,
};
use serde_json::{Value, json};

const NONCE: &str = "a3f1c9e2-per-launch";

fn verdict(http_ok: bool, body: Value) -> HealthVerdict {
    health_verdict(NONCE, http_ok, Some(&body))
}

#[test]
fn ts_port_guard_matching_nonce_with_ok_true_is_ours() {
    assert_eq!(
        verdict(true, json!({ "ok": true, "nonce": NONCE })),
        HealthVerdict::Ours
    );
}

#[test]
fn ts_port_guard_no_http_success_yet_is_not_ready_regardless_of_body() {
    assert_eq!(health_verdict(NONCE, false, None), HealthVerdict::NotReady);
    assert_eq!(
        verdict(false, json!({ "ok": true, "nonce": NONCE })),
        HealthVerdict::NotReady
    );
}

#[test]
fn ts_port_guard_the_incident_ok_true_with_no_nonce_field_is_foreign_missing_nonce() {
    assert_eq!(
        verdict(true, json!({ "ok": true })),
        HealthVerdict::ForeignMissingNonce
    );
}

#[test]
fn ts_port_guard_ok_true_with_an_explicit_null_nonce_is_foreign_missing_nonce() {
    assert_eq!(
        verdict(true, json!({ "ok": true, "nonce": null })),
        HealthVerdict::ForeignMissingNonce
    );
}

#[test]
fn ts_port_guard_ok_true_with_a_different_nonce_is_foreign_wrong_nonce_impersonation_not_absence() {
    assert_eq!(
        verdict(true, json!({ "ok": true, "nonce": "someone-elses" })),
        HealthVerdict::ForeignWrongNonce
    );
    // A present-but-non-string nonce is also "wrong", not "missing": something TRIED to answer.
    assert_eq!(
        verdict(true, json!({ "ok": true, "nonce": 42 })),
        HealthVerdict::ForeignWrongNonce
    );
}

#[test]
fn ts_port_guard_fail_closed_a_200_with_a_non_object_body_is_foreign_missing_nonce_never_ours_or_not_ready()
 {
    assert_eq!(
        health_verdict(NONCE, true, None),
        HealthVerdict::ForeignMissingNonce
    );
    for body in [
        Value::Null,
        json!("ok"),
        json!(200),
        json!(true),
        json!(["ok"]),
    ] {
        assert_eq!(verdict(true, body), HealthVerdict::ForeignMissingNonce);
    }
}

#[test]
fn ts_port_guard_fail_closed_a_200_without_ok_true_is_foreign_missing_nonce_even_with_a_matching_nonce()
 {
    for body in [
        json!({ "nonce": NONCE }),
        json!({ "ok": false, "nonce": NONCE }),
        json!({ "ok": "true", "nonce": NONCE }),
    ] {
        assert_eq!(verdict(true, body), HealthVerdict::ForeignMissingNonce);
    }
}

fn base() -> PortIncidentInput {
    PortIncidentInput {
        port: 5319,
        product_name: "LUCID Agent IDE".into(),
        app_version: "1.14.1".into(),
        platform: "darwin".into(),
        engine_description: "LUCID engine (bin/lucid-engine, agent flavor)".into(),
        verdict: HealthVerdict::ForeignMissingNonce,
        observed: Some(SquatterInfo {
            pid: Some(40409),
            name: Some("bun".into()),
            started_at: Some("Wed Aug 27 09:14:02 2026".into()),
            command: Some("bun server.ts".into()),
            parent_pid: None,
        }),
    }
}

#[test]
fn ts_port_guard_carries_every_forensic_field_the_adr_0305_user_requirement_names() {
    let block = format_port_incident(&base());
    for want in [
        "5319",
        "LUCID Agent IDE",
        "1.14.1",
        "darwin",
        "LUCID engine (bin/lucid-engine, agent flavor)",
        "foreign-missing-nonce",
        "40409",
        "bun",
        "Wed Aug 27 09:14:02 2026",
        "bun server.ts",
    ] {
        assert!(block.contains(want), "{want}");
    }
}

#[test]
fn ts_port_guard_null_observed_says_attribution_failed_explicitly_instead_of_omitting_the_section()
{
    let block = format_port_incident(&PortIncidentInput {
        observed: None,
        ..base()
    });
    assert!(block.contains("attribution FAILED"));
    // The verdict and port survive even without attribution: the report stays actionable.
    assert!(block.contains("5319"));
    assert!(block.contains("foreign-missing-nonce"));
}

#[test]
fn ts_port_guard_partial_attribution_renders_unknown_per_field_rather_than_dropping_lines() {
    let block = format_port_incident(&PortIncidentInput {
        observed: Some(SquatterInfo {
            pid: Some(40409),
            ..Default::default()
        }),
        ..base()
    });
    assert!(block.contains("40409"));
    assert!(block.contains("unknown"));
    assert!(!block.contains("attribution FAILED"));
}

#[test]
fn ts_port_guard_win32_is_a_single_powershell_exe_no_profile_command_invocation_by_its_absolute_path()
 {
    let env = HashMap::new();
    let spec = owner_probe_spec("win32", 5319, &env).expect("win32 spec");
    assert_eq!(spec.cmd, powershell_exe(&env));
    assert_eq!(spec.args[0], "-NoProfile");
    assert_eq!(spec.args[1], "-Command");
    assert_eq!(spec.args.len(), 3);
    let script = &spec.args[2];
    for want in [
        "Get-NetTCPConnection",
        "-LocalPort 5319",
        "Get-Process",
        "ConvertTo-Json",
        // The argv is what identifies a squatter; Get-Process cannot supply it, so Win32_Process must be in the join.
        "Win32_Process",
        "CommandLine",
    ] {
        assert!(script.contains(want), "{want}");
    }
}

fn sh_pipeline(platform: &str) {
    let spec = owner_probe_spec(platform, 5320, &HashMap::new()).expect("posix spec");
    assert_eq!(spec.cmd, "sh");
    assert_eq!(spec.args[0], "-c");
    let script = &spec.args[1];
    assert!(script.contains("lsof -tnP -iTCP:5320 -sTCP:LISTEN"));
    assert!(script.contains("ps -p"));
}

#[test]
fn ts_port_guard_darwin_is_an_sh_c_lsof_to_ps_pipeline() {
    sh_pipeline("darwin");
}

#[test]
fn ts_port_guard_linux_is_an_sh_c_lsof_to_ps_pipeline() {
    sh_pipeline("linux");
}

#[test]
fn ts_port_guard_unknown_platforms_get_null_not_a_guessed_probe() {
    let env = HashMap::new();
    assert_eq!(owner_probe_spec("freebsd", 5319, &env), None);
    assert_eq!(owner_probe_spec("aix", 5319, &env), None);
    assert_eq!(owner_probe_spec("", 5319, &env), None);
}

// PowerShell 7 ConvertTo-Json: bare object, ISO-ish StartTime kept verbatim.
fn win_bare() -> String {
    json!({
        "Id": 40409,
        "ProcessName": "bun",
        "StartTime": "2026-08-27T09:14:02.0000000-07:00",
        "Path": "C:\\Users\\dev\\.bun\\bin\\bun.exe",
    })
    .to_string()
}

// Windows PowerShell 5.1 ConvertTo-Json: array form plus the \/Date(ms)\/ DateTime encoding.
const WIN_ARRAY: &str = concat!(
    r#"[{"Id":40409,"ProcessName":"bun","StartTime":"\/Date(1756300000000)\/","Path":"C:\\Users\\dev\\.bun\\bin\\bun.exe"},"#,
    r#"{"Id":999,"ProcessName":"other","StartTime":null,"Path":null}]"#
);

#[test]
fn ts_port_guard_win32_bare_object_convert_to_json_parses_with_the_iso_start_time_verbatim() {
    assert_eq!(
        parse_owner_probe("win32", &win_bare()),
        Some(SquatterInfo {
            pid: Some(40409),
            name: Some("bun".into()),
            started_at: Some("2026-08-27T09:14:02.0000000-07:00".into()),
            command: Some("C:\\Users\\dev\\.bun\\bin\\bun.exe".into()),
            parent_pid: None,
        })
    );
}

#[test]
fn ts_port_guard_win32_carries_the_listener_s_parent_pid_which_tells_a_live_instance_s_engine_from_an_orphan()
 {
    let with_parent = json!({ "Id": 30984, "ProcessName": "lucid-engine", "StartTime": null, "Path": "C:\\x\\lucid-engine.exe", "ParentProcessId": 28400 }).to_string();
    assert_eq!(
        parse_owner_probe("win32", &with_parent).unwrap().parent_pid,
        Some(28400)
    );
}

#[test]
fn ts_port_guard_win32_prefers_the_full_command_line_over_the_bare_image_path_argv_identifies_the_squatter()
 {
    let with_argv = json!({
        "Id": 20552,
        "ProcessName": "bun",
        "StartTime": "/Date(1756300000000)/",
        "Path": "C:\\Users\\dev\\.bun\\bin\\bun.exe",
        "CommandLine": "C:\\Users\\dev\\.bun\\bin\\bun.exe server.ts",
    })
    .to_string();
    assert_eq!(
        parse_owner_probe("win32", &with_argv)
            .unwrap()
            .command
            .as_deref(),
        Some("C:\\Users\\dev\\.bun\\bin\\bun.exe server.ts")
    );
}

#[test]
fn ts_port_guard_win32_falls_back_to_the_image_path_when_command_line_is_unreadable_or_empty() {
    let empty_argv = json!({ "Id": 1, "ProcessName": "bun", "StartTime": null, "Path": "C:\\bun.exe", "CommandLine": "" }).to_string();
    let null_argv = json!({ "Id": 1, "ProcessName": "bun", "StartTime": null, "Path": "C:\\bun.exe", "CommandLine": null }).to_string();
    for text in [empty_argv, null_argv] {
        assert_eq!(
            parse_owner_probe("win32", &text)
                .unwrap()
                .command
                .as_deref(),
            Some("C:\\bun.exe")
        );
    }
}

#[test]
fn ts_port_guard_win32_array_form_takes_the_first_entry_and_normalizes_date_ms_to_iso() {
    let info = parse_owner_probe("win32", WIN_ARRAY).expect("parsed");
    assert_eq!(info.pid, Some(40409));
    assert_eq!(info.name.as_deref(), Some("bun"));
    // new Date(1756300000000).toISOString()
    assert_eq!(info.started_at.as_deref(), Some("2025-08-27T13:06:40.000Z"));
    assert_eq!(
        info.command.as_deref(),
        Some("C:\\Users\\dev\\.bun\\bin\\bun.exe")
    );
}

#[test]
fn ts_port_guard_posix_ps_line_pid_ppid_five_token_lstart_command_with_spaces() {
    assert_eq!(
        parse_owner_probe(
            "linux",
            " 40409     1 Wed Aug 27 09:14:02 2026 bun server.ts --port 5319\n"
        ),
        Some(SquatterInfo {
            pid: Some(40409),
            name: Some("bun".into()),
            started_at: Some("Wed Aug 27 09:14:02 2026".into()),
            command: Some("bun server.ts --port 5319".into()),
            parent_pid: Some(1),
        })
    );
}

#[test]
fn ts_port_guard_posix_ps_pads_single_digit_days_with_an_extra_space_the_parse_still_lands() {
    let info = parse_owner_probe(
        "darwin",
        "312 77 Mon Sep  7 08:00:00 2026 /usr/local/bin/node dist/index.js",
    )
    .expect("parsed");
    assert_eq!(info.pid, Some(312));
    assert_eq!(info.started_at.as_deref(), Some("Mon Sep 7 08:00:00 2026"));
    assert_eq!(info.name.as_deref(), Some("node"));
    assert_eq!(
        info.command.as_deref(),
        Some("/usr/local/bin/node dist/index.js")
    );
}

#[test]
fn ts_port_guard_empty_stdout_is_null_on_every_platform_probe_found_nothing() {
    for platform in ["win32", "darwin", "linux"] {
        assert_eq!(parse_owner_probe(platform, ""), None);
        assert_eq!(parse_owner_probe(platform, "  \n "), None);
    }
}

#[test]
fn ts_port_guard_garbage_is_null_never_a_half_filled_squatter_info() {
    assert_eq!(parse_owner_probe("win32", "not json at all"), None);
    assert_eq!(parse_owner_probe("win32", "\"just a string\""), None);
    // no Id: not our script's shape
    assert_eq!(
        parse_owner_probe("win32", "{\"ProcessName\":\"bun\"}"),
        None
    );
    assert_eq!(parse_owner_probe("linux", "ps: illegal option -- q"), None);
    // pid with no lstart/command
    assert_eq!(parse_owner_probe("darwin", "40409"), None);
    assert_eq!(
        parse_owner_probe("freebsd", "40409 Wed Aug 27 09:14:02 2026 bun server.ts"),
        None
    );
}
