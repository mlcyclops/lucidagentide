// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The test runs with no way to any network: in a network namespace of its own that has loopback
//! only. It types a key and sends prompts, and none of that may reach a real provider.

use std::os::unix::process::CommandExt as _;
use std::process::Command;

/// Set for the second start of this program, inside the namespace.
const INSIDE: &str = "CORE_SMOKE_ALONE";

/// The network devices this process can see, loopback left out.
fn devices() -> Result<Vec<String>, String> {
    let text = std::fs::read_to_string("/proc/self/net/dev").map_err(|e| e.to_string())?;
    Ok(text
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(name, _)| name.trim().to_owned())
        .filter(|n| n != "lo")
        .collect())
}

/// Starts this program again without a network, or returns if it runs without one.
///
/// # Errors
/// There is a network and it cannot be left: the test must not run then.
pub(crate) fn enter() -> Result<(), String> {
    if std::env::var_os(INSIDE).is_some() {
        let seen = devices()?;
        return if seen.is_empty() {
            Ok(())
        } else {
            Err(format!("still on the network: {}", seen.join(", ")))
        };
    }
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let e = Command::new("unshare")
        .args([
            "--map-current-user",
            "--net",
            "--keep-caps",
            "--",
            "sh",
            "-c",
        ])
        .arg("ip link set lo up && exec setpriv --inh-caps=-all --ambient-caps=-all \"$0\" \"$@\"")
        .arg(me)
        .args(std::env::args_os().skip(1))
        .env(INSIDE, "1")
        .exec();
    Err(format!("no network namespace: unshare: {e}"))
}
