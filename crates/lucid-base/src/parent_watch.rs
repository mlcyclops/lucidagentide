//! The engine's parent-death watchdog, pure core (port of desktop/parent_watch.ts).

use std::collections::HashMap;

use crate::jsnode::js_number;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParentWatch {
    pub pid: u64,
    pub interval_ms: u64,
}

const DEFAULT_INTERVAL_MS: u64 = 2000;
const MIN_INTERVAL_MS: f64 = 100.0;
const MAX_INTERVAL_MS: f64 = 60_000.0;

/// Whether this engine has a parent to watch. None (watchdog off) for every standalone run.
pub fn parent_watch_config(env: &HashMap<String, String>, self_pid: u64) -> Option<ParentWatch> {
    let num = |k: &str| env.get(k).map_or(f64::NAN, |s| js_number(s));
    let pid = num("LUCID_MAIN_PID");
    let safe = pid.is_finite() && pid.fract() == 0.0 && pid.abs() <= 9_007_199_254_740_991.0;
    if !safe || pid <= 0.0 || pid == self_pid as f64 {
        return None;
    }
    let raw = num("LUCID_PARENT_WATCH_MS");
    let interval_ms = if raw.is_finite() && raw > 0.0 {
        raw.trunc().clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS) as u64
    } else {
        DEFAULT_INTERVAL_MS
    };
    Some(ParentWatch {
        pid: pid as u64,
        interval_ms,
    })
}

/// Is the watched parent still there? Only a definite ESRCH counts as death (fail-safe).
pub fn parent_alive(pid: u64, probe: impl FnOnce(u64) -> Result<(), Option<String>>) -> bool {
    match probe(pid) {
        Ok(()) => true,
        Err(code) => code.as_deref() != Some("ESRCH"),
    }
}
