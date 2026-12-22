// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/parent_watch.ts` (P-PORTGUARD.2): the engine's parent-death watchdog, pure core.
//! It runs inside the engine (`dev.ts`), which watches `LUCID_MAIN_PID`; the shell's side of the contract
//! is setting that variable ([`super::launch::engine_env`]). Ported so a Rust engine host can reuse it.

#![expect(
    clippy::float_cmp,
    reason = "pids and ports are JS numbers compared exactly, as the TypeScript `===` does"
)]

use super::js;

/// What to watch once the env names a parent (`parent_watch.ts:22`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParentWatch {
    /// The pid whose death must end the engine (a JS safe integer).
    pub pid: f64,
    /// Poll period in ms, clamped to 100..=60000.
    pub interval_ms: f64,
}

const DEFAULT_INTERVAL_MS: f64 = 2000.0;
const MIN_INTERVAL_MS: f64 = 100.0;
const MAX_INTERVAL_MS: f64 = 60_000.0;

/// `parentWatchConfig` (`parent_watch.ts:42`): None (watchdog off) unless `LUCID_MAIN_PID` is a positive
/// safe integer other than `self_pid`. `get` reads one env var. Values go through JS `Number()`, so
/// `" 0x10 "` is pid 16 and `"1e3"` is 1000.
pub fn parent_watch_config<'a>(
    get: impl Fn(&str) -> Option<&'a str>,
    self_pid: u32,
) -> Option<ParentWatch> {
    let pid = get("LUCID_MAIN_PID").map_or(f64::NAN, js::number);
    if !js::is_safe_integer(pid) || pid <= 0.0 || pid == f64::from(self_pid) {
        return None;
    }
    let raw = get("LUCID_PARENT_WATCH_MS").map_or(f64::NAN, js::number);
    let interval_ms = if raw.is_finite() && raw > 0.0 {
        raw.trunc().clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS)
    } else {
        DEFAULT_INTERVAL_MS
    };
    Some(ParentWatch { pid, interval_ms })
}

/// The outcome of a signal-0 probe of the parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ProbeResult {
    /// The pid is addressable.
    Exists,
    /// ESRCH: no such process.
    NoSuchProcess,
    /// EPERM: exists, owned by someone else.
    PermissionDenied,
    /// The probe itself failed.
    Failed,
}

/// `parentAlive` (`parent_watch.ts:63`): fail-safe, ONLY a definite "no such process" is death.
pub fn parent_alive(probe: ProbeResult) -> bool {
    probe != ProbeResult::NoSuchProcess
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    #[test]
    fn golden_config() {
        let cases: Value = serde_json::from_str(include_str!(
            "../../../../fixtures/lucid-shell/engine/parent_watch.json"
        ))
        .expect("fixture");
        for c in cases.as_array().expect("cases") {
            let env = c["env"].as_object().expect("env");
            let self_pid = u32::try_from(c["selfPid"].as_u64().expect("self")).expect("self");
            let got = parent_watch_config(|k| env.get(k).and_then(Value::as_str), self_pid);
            let want = c["config"].as_object().map(|w| ParentWatch {
                pid: w["pid"].as_f64().expect("pid"),
                interval_ms: w["intervalMs"].as_f64().expect("ms"),
            });
            assert_eq!(got, want, "{c}");
        }
        assert!(
            parent_alive(ProbeResult::PermissionDenied)
                && parent_alive(ProbeResult::Failed)
                && !parent_alive(ProbeResult::NoSuchProcess)
        );
    }
}
