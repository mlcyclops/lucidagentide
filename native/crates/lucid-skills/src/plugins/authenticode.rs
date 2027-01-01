// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A daemon plugin's Windows programs carry a valid Authenticode signature of the publisher: the port of
//! `desktop/plugins/authenticode.ts`. The path reaches PowerShell in a variable, never in the command, and
//! PowerShell is named by its absolute path. Anything but a clean "valid, by the publisher" refuses.

use std::collections::HashMap;
use std::hash::BuildHasher;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use lucid_base::child::run_held;
use lucid_base::exe_path::powershell_exe;
use lucid_session::util::{js_trim, slice_utf16};
use serde_json::Value;

/// The subject name a signature must be made under.
pub const AUTHENTICODE_PUBLISHER_CN: &str = "TECHLEAD 187 LLC";
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
const OUTPUT_MAX: usize = 64 * 1024;

const SCRIPT: &str = "$ErrorActionPreference = 'Stop'; \
$s = Get-AuthenticodeSignature -LiteralPath $env:LUCID_AUTHENTICODE_PATH; \
$subject = if ($s.SignerCertificate) { $s.SignerCertificate.Subject } else { '' }; \
[pscustomobject]@{ status = $s.Status.ToString(); subject = $subject } | ConvertTo-Json -Compress";

/// Whether the file is a Windows program a daemon would load or run.
pub fn needs_authenticode(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    // `/\.(exe|dll)$/i`: the name itself may be only the ending.
    [".exe", ".dll"].iter().any(|end| lower.ends_with(end))
}

/// `authenticodeVerdict` over the JSON of `Get-AuthenticodeSignature`. The CN is exactly the publisher.
///
/// # Errors
/// Why the file is refused.
pub fn authenticode_verdict(stdout: &str) -> Result<(), String> {
    let unreadable = || "could not read the signature check's output".to_owned();
    let parsed = lucid_base::json::parse(js_trim(stdout)).map_err(|_| unreadable())?;
    if !parsed.is_object() && !parsed.is_array() {
        return Err(unreadable());
    }
    let field = |name: &str| parsed.get(name).and_then(Value::as_str).unwrap_or("");
    let status = field("status");
    if status != "Valid" {
        let status = if status.is_empty() { "unknown" } else { status };
        return Err(format!("Authenticode status is {status}"));
    }
    let cn = field("subject")
        .split(',')
        .map(js_trim)
        .find_map(|rdn| {
            let (key, value) = rdn.split_at_checked(3)?;
            key.eq_ignore_ascii_case("CN=").then_some(value)
        })
        .map(|cn| {
            cn.strip_prefix('"')
                .and_then(|inner| inner.strip_suffix('"'))
                .unwrap_or(cn)
        });
    if cn == Some(AUTHENTICODE_PUBLISHER_CN) {
        return Ok(());
    }
    let signer = cn
        .filter(|c| !c.is_empty())
        .map_or_else(|| "an unknown subject".to_owned(), |c| format!("\"{c}\""));
    Err(format!(
        "signed by {signer}, not {AUTHENTICODE_PUBLISHER_CN}"
    ))
}

/// The real check of one file (Windows only). `env` names the system folder.
///
/// # Errors
/// Why the file is refused, a check that cannot run included.
pub fn probe_authenticode<S: BuildHasher>(
    env: &HashMap<String, String, S>,
    file: &Path,
) -> Result<(), String> {
    let mut command = Command::new(powershell_exe(env));
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            SCRIPT,
        ])
        .env("LUCID_AUTHENTICODE_PATH", file);
    let done = run_held(command, PROBE_TIMEOUT, OUTPUT_MAX)
        .map_err(|e| format!("signature check could not run: {e}"))?;
    if done.code != Some(0) {
        let code = done
            .code
            .map_or_else(|| "a signal".to_owned(), |c| c.to_string());
        let said = String::from_utf8_lossy(&done.stderr);
        return Err(format!(
            "signature check failed ({code}): {}",
            slice_utf16(js_trim(&said), 200)
        ));
    }
    authenticode_verdict(&String::from_utf8_lossy(&done.stdout))
}
