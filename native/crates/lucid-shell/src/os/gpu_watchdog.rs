// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The zombie-SID GPU-sandbox watchdog (ADR-0246, P-GPUFIX.1; `desktop/gpu_watchdog.ts`), pure core. On repeated
//! fatal GPU child deaths before the first window renders, relaunch with `--disable-gpu-sandbox` and persist a flag
//! file so later launches apply the switch first. The event source is the web engine's GPU child (lucid-webview).

use std::path::{Path, PathBuf};

/// The Chromium switch that disables ONLY the GPU-process sandbox.
pub const GPU_SANDBOX_SWITCH: &str = "disable-gpu-sandbox";
/// Flag file under userData that makes the mitigation stick.
pub const GPU_SANDBOX_FLAG_FILE: &str = "gpu-sandbox-off.flag";
/// Relaunch on this many fatal GPU deaths.
pub const GPU_RELAUNCH_AFTER_DEATHS: u32 = 2;
/// `child-process-gone` reasons meaning the GPU child never became usable.
pub const GPU_FATAL_REASONS: [&str; 3] = ["launch-failed", "abnormal-exit", "crashed"];

/// The subset of the child-process-gone details consulted.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpuGoneDetails {
    /// Process type, "GPU" for the GPU child.
    pub kind: Option<String>,
    /// Why it went.
    pub reason: Option<String>,
    /// Exit code (a JS number: Windows NTSTATUS arrives signed).
    pub exit_code: Option<f64>,
}

/// What to do about one event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GpuAction {
    /// Not a fatal GPU death.
    Ignore,
    /// Write a log line only.
    Log,
    /// Relaunch with the GPU sandbox off.
    Relaunch,
}

impl GpuAction {
    /// The TS string form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ignore => "ignore",
            Self::Log => "log",
            Self::Relaunch => "relaunch",
        }
    }
}

/// The watchdog's view before an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GpuWatchdogInput {
    /// Fatal GPU deaths seen before this event.
    pub deaths_before: u32,
    /// The first window reached ready-to-show.
    pub window_rendered: bool,
    /// This instance already runs with the GPU sandbox off: never relaunch again.
    pub sandbox_off: bool,
}

/// A GPU child with a fatal reason.
pub fn is_fatal_gpu_death(d: &GpuGoneDetails) -> bool {
    d.kind.as_deref() == Some("GPU")
        && GPU_FATAL_REASONS.contains(&d.reason.as_deref().unwrap_or(""))
}

/// One event in: the action and the updated death count out.
pub fn decide_gpu_action(d: &GpuGoneDetails, s: GpuWatchdogInput) -> (GpuAction, u32) {
    if !is_fatal_gpu_death(d) {
        return (GpuAction::Ignore, s.deaths_before);
    }
    let deaths = s.deaths_before.saturating_add(1);
    if s.sandbox_off || s.window_rendered {
        return (GpuAction::Log, deaths);
    }
    (
        if deaths >= GPU_RELAUNCH_AFTER_DEATHS {
            GpuAction::Relaunch
        } else {
            GpuAction::Log
        },
        deaths,
    )
}

/// Exit code text: signed NTSTATUS as unsigned hex (`0xC0000022`), small codes decimal, absent or non-finite empty.
pub fn format_exit_code(exit_code: Option<f64>) -> String {
    let Some(c) = exit_code.filter(|c| c.is_finite()) else {
        return String::new();
    };
    if c < 0.0 || c > 65535.0 {
        // `c >>> 0`: ToUint32, truncate then wrap modulo 2^32.
        let wrapped = c.trunc().rem_euclid(4_294_967_296.0);
        format!("0x{:X}", super::whole_to_i64(wrapped))
    } else {
        format!("{c}")
    }
}

/// The engine.log line for a non-ignored GPU death. `when_iso` is `new Date().toISOString()`.
pub fn gpu_death_log_line(
    d: &GpuGoneDetails,
    deaths: u32,
    action: GpuAction,
    when_iso: &str,
) -> String {
    let code = format_exit_code(d.exit_code);
    let tail = if action == GpuAction::Relaunch {
        format!(
            "-> relaunching with --{GPU_SANDBOX_SWITCH} (zombie-SID mitigation, electron/electron#51761; renderer sandbox stays ON)"
        )
    } else {
        "-> logged".to_owned()
    };
    let code = if code.is_empty() {
        String::new()
    } else {
        format!(" exitCode={code}")
    };
    format!(
        "[gpu-watchdog] {when_iso} GPU child gone reason={}{code} death #{deaths} {tail}\n",
        d.reason.as_deref().unwrap_or("?")
    )
}

/// argv for the relaunch: the current args plus the switch, once.
pub fn relaunch_args(argv: &[String]) -> Vec<String> {
    let flag = format!("--{GPU_SANDBOX_SWITCH}");
    let mut out = argv.to_vec();
    if !argv.contains(&flag) {
        out.push(flag);
    }
    out
}

/// `<user_data>/gpu-sandbox-off.flag`.
pub fn gpu_flag_path(user_data: &Path) -> PathBuf {
    user_data.join(GPU_SANDBOX_FLAG_FILE)
}

/// The flag file's text.
pub fn gpu_flag_text(when_iso: &str, deaths: u32) -> String {
    format!(
        "GPU sandbox disabled {when_iso} after {deaths} GPU child deaths (zombie-SID mitigation, electron/electron#51761). Delete this file to re-enable the GPU sandbox.\n"
    )
}

/// Whether this launch runs with the GPU sandbox off: the switch in argv, or the flag file present.
pub fn gpu_sandbox_off(argv: &[String], user_data: &Path) -> bool {
    argv.iter().any(|a| a == &format!("--{GPU_SANDBOX_SWITCH}"))
        || gpu_flag_path(user_data).exists()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn details(v: &Value) -> GpuGoneDetails {
        GpuGoneDetails {
            kind: v["type"].as_str().map(str::to_owned),
            reason: v["reason"].as_str().map(str::to_owned),
            exit_code: v["exitCode"].as_f64(),
        }
    }

    #[test]
    fn golden_gpu() {
        let f: Value =
            serde_json::from_str(include_str!("../../../../fixtures/lucid-shell/os/gpu.json"))
                .expect("fixture");
        for r in f["decisions"].as_array().expect("decisions") {
            let d = details(&r["details"]);
            let s = GpuWatchdogInput {
                deaths_before: u32::try_from(r["deaths_before"].as_u64().expect("n")).expect("u32"),
                window_rendered: r["window_rendered"].as_bool().expect("b"),
                sandbox_off: r["sandbox_off"].as_bool().expect("b"),
            };
            let (action, deaths) = decide_gpu_action(&d, s);
            assert_eq!(action.as_str(), r["action"], "{r}");
            assert_eq!(
                u64::from(deaths),
                r["deaths"].as_u64().expect("deaths"),
                "{r}"
            );
            let log = (action != GpuAction::Ignore)
                .then(|| gpu_death_log_line(&d, deaths, action, "2026-01-02T03:04:05.000Z"));
            assert_eq!(log.as_deref(), r["log"].as_str(), "{r}");
        }
        for c in f["exit_codes"].as_array().expect("codes") {
            assert_eq!(format_exit_code(c["code"].as_f64()), c["text"], "{c}");
        }
        for c in f["relaunch"].as_array().expect("relaunch") {
            let argv: Vec<String> = serde_json::from_value(c["argv"].clone()).expect("argv");
            assert_eq!(Value::from(relaunch_args(&argv)), c["out"], "{c}");
        }
        assert_eq!(format_exit_code(None), "");
        assert_eq!(format_exit_code(Some(f64::NAN)), "");
    }

    // gpu_watchdog.test.ts "LOOP GUARD: with the sandbox already off, repeated deaths only log, never relaunch"
    #[test]
    fn loop_guard() {
        let d = GpuGoneDetails {
            kind: Some("GPU".into()),
            reason: Some("crashed".into()),
            exit_code: None,
        };
        let mut deaths = 0;
        for _ in 0..5 {
            let (a, n) = decide_gpu_action(
                &d,
                GpuWatchdogInput {
                    deaths_before: deaths,
                    window_rendered: false,
                    sandbox_off: true,
                },
            );
            assert_eq!(a, GpuAction::Log);
            deaths = n;
        }
        assert_eq!(deaths, 5);
    }

    #[test]
    fn flag_file_turns_sandbox_off() {
        let dir = crate::os::test_dir::TempDir::new();
        assert!(!gpu_sandbox_off(&[], &dir.0));
        assert!(gpu_sandbox_off(&["--disable-gpu-sandbox".into()], &dir.0));
        std::fs::write(gpu_flag_path(&dir.0), gpu_flag_text("t", 2)).expect("write");
        assert!(gpu_sandbox_off(&[], &dir.0));
    }
}
