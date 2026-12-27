// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! OS services behind the `lucid:*` IPC channels: the open-external and navigation policy, `lucid://` deep links,
//! single instance, native dialogs, open and reveal, OS notifications for the "Needs you" inbox, the admin window's
//! saved bounds, the run ledger and the crash and GPU markers.
//!
//! The pure decisions are ported one for one from `desktop/*.ts`; side effects sit behind the [`dialogs::Dialogs`],
//! [`opener::Opener`] and [`notifier::Notifier`] traits and the [`single_instance`] lock.

pub mod attention;
pub mod crash_dumps;
pub mod deep_link;
pub mod dialogs;
pub mod gpu_watchdog;
pub mod notifier;
pub mod opener;
pub mod run_ledger;
pub mod single_instance;
pub mod url_policy;
pub mod window_bounds;

use serde_json::Value;

/// JavaScript `typeof v === "number" && Number.isInteger(v)`: the value as `f64` when it is a whole number.
fn js_whole(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
        .filter(|n| n.is_finite() && n.fract() == 0.0)
}

/// A JSON number as JavaScript's `JSON.stringify` writes it: whole values without a fraction.
fn js_number(n: f64) -> Value {
    // 2^53: every whole f64 below it is exact in i64.
    const SAFE: f64 = 9_007_199_254_740_992.0;
    if n.fract() == 0.0 && n.abs() < SAFE {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "whole and below 2^53"
        )]
        Value::from(n as i64)
    } else {
        Value::from(n)
    }
}

/// A whole `f64` known to be in `i64` range, as `i64`.
fn whole_to_i64(n: f64) -> i64 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "callers pass range-checked whole values"
    )]
    let v = n as i64;
    v
}

#[cfg(test)]
pub(crate) mod test_dir {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT: AtomicU32 = AtomicU32::new(0);

    /// A fresh empty directory under the system temp dir, removed on drop.
    pub(crate) struct TempDir(pub(crate) PathBuf);
    impl TempDir {
        pub(crate) fn new() -> Self {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!("lucid-shell-os-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).expect("create temp dir");
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
