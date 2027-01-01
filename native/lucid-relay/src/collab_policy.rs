// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The managed relay bind policy of `lucid-relay collab` (ADR-0193, P-COLLAB.6): desktop/managed_config.ts
// `authorizeRelayBind` over the machine policy file, with the same refusals and messages. An absent or unusable file
// is an unmanaged machine, as managedConfig() reads it. The Windows Group Policy registry is not read (PORTING.md).

use crate::codec::{js_number, parse_json, stringify};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The policy in force: the MDM's explicit LUCID_MANAGED_CONFIG file, else this platform's machine file.
pub fn managed_config(env: &HashMap<String, String>) -> Option<Value> {
    let explicit = env.get("LUCID_MANAGED_CONFIG").filter(|v| !v.is_empty()).map(PathBuf::from);
    let paths: Vec<PathBuf> = explicit.into_iter().chain([machine_path(env)]).collect();
    load(&paths)
}

fn machine_path(env: &HashMap<String, String>) -> PathBuf {
    if cfg!(windows) {
        let base = env.get("ProgramData").filter(|v| !v.is_empty()).map_or("C:\\ProgramData", String::as_str);
        Path::new(base).join("LucidAgentIDE").join("managed-config.json")
    } else if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/LucidAgentIDE/managed-config.json")
    } else {
        PathBuf::from("/etc/lucidagentide/managed-config.json")
    }
}

/// The first file that is trusted and holds a JSON object.
fn load(paths: &[PathBuf]) -> Option<Value> {
    paths.iter().filter(|p| trusted(p)).find_map(|p| {
        let raw = std::fs::read(p).ok()?;
        parse_json(&String::from_utf8_lossy(&raw)).filter(|v| v.is_object() || v.is_array())
    })
}

/// A file a non-admin could write (group or world writable) is not policy; Windows relies on the folder's ACL.
fn trusted(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o022 == 0)
    }
    #[cfg(not(unix))]
    {
        path.exists()
    }
}

/// Whether the policy lets the broker listen on `host:port`. Loopback is always allowed unless hosting is off; a
/// managed machine binds anything else only when `collab.allowedBinds` names it.
pub fn authorize_bind(host: &str, port: u16, managed: Option<&Value>) -> Result<(), String> {
    let Some(mc) = managed else { return Ok(()) };
    let org = match mc.get("orgName") {
        None | Some(Value::Null) => "your organization".to_owned(),
        Some(Value::String(name)) => name.clone(),
        Some(other) => stringify(other),
    };
    let collab = mc.get("collab");
    if collab.and_then(|c| c.get("allowServe")) == Some(&Value::Bool(false)) {
        return Err(format!("hosting a collaboration relay is disabled by {org}"));
    }
    let wanted = bare_host(host);
    if matches!(wanted.as_str(), "127.0.0.1" | "::1" | "localhost") {
        return Ok(());
    }
    match collab.and_then(|c| c.get("allowedBinds")).and_then(Value::as_array).filter(|b| !b.is_empty()) {
        Some(binds) if binds.iter().filter_map(Value::as_str).any(|entry| bind_matches(entry, &wanted, port)) => Ok(()),
        Some(_) => Err(format!("bind {host}:{port} is not in the managed relay allowlist ({org})")),
        None => Err(format!("binding the relay to a non-localhost address requires an admin allowlist ({org})")),
    }
}

/// Trimmed, lower-cased, without an IPv6 literal's brackets.
fn bare_host(host: &str) -> String {
    let h = host.trim().to_lowercase();
    let h = h.strip_prefix('[').unwrap_or(&h);
    h.strip_suffix(']').unwrap_or(h).to_owned()
}

/// An allowlist entry (`host`, `host:port` or `[v6]:port`): the hosts are equal, and so is a port it names.
fn bind_matches(entry: &str, host: &str, port: u16) -> bool {
    let (name, named_port) = split_host_port(entry.trim());
    !name.is_empty() && name.to_lowercase() == host && named_port.is_none_or(|p| p == f64::from(port))
}

fn split_host_port(entry: &str) -> (&str, Option<f64>) {
    if let Some((name, tail)) = entry.strip_prefix('[').and_then(|r| r.split_once(']')).filter(|(n, _)| !n.is_empty()) {
        if tail.is_empty() {
            return (name, None);
        }
        if let Some(digits) = tail.strip_prefix(':').filter(|d| !d.is_empty() && d.bytes().all(|c| c.is_ascii_digit())) {
            return (name, Some(js_number(digits)));
        }
    }
    // host:port only with exactly one colon; a bare IPv6 address has several and is the whole host.
    match entry.split_once(':') {
        Some((name, port)) if !port.contains(':') => (name, (!port.is_empty()).then(|| js_number(port))),
        _ => (entry, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn refusal(host: &str, port: u16, managed: &Value) -> String {
        authorize_bind(host, port, Some(managed)).expect_err("a refused bind")
    }

    // One test per refusal case of authorizeRelayBind (desktop/managed_config.ts), with its message.
    #[test]
    fn a_policy_that_forbids_hosting_refuses_even_loopback() {
        let mc = json!({ "orgName": "Acme", "collab": { "allowServe": false } });
        assert_eq!(refusal("127.0.0.1", 8790, &mc), "hosting a collaboration relay is disabled by Acme");
    }

    #[test]
    fn a_bind_outside_the_managed_allowlist_is_refused() {
        let mc = json!({ "orgName": "Acme", "collab": { "allowedBinds": ["10.0.0.5:8790", "relay.corp.internal", "[fd00::5]:8790", 7, null] } });
        assert_eq!(refusal("10.0.0.6", 8790, &mc), "bind 10.0.0.6:8790 is not in the managed relay allowlist (Acme)");
        assert_eq!(refusal("10.0.0.5", 9999, &mc), "bind 10.0.0.5:9999 is not in the managed relay allowlist (Acme)");
        for (host, port) in [("10.0.0.5", 8790), ("relay.corp.internal", 443), ("RELAY.corp.internal", 8443), ("fd00::5", 8790), ("[fd00::5]", 8790), ("127.0.0.1", 1)] {
            assert_eq!(authorize_bind(host, port, Some(&mc)), Ok(()), "{host}:{port}");
        }
    }

    #[test]
    fn a_managed_machine_without_an_allowlist_refuses_every_lan_bind() {
        let reason = "binding the relay to a non-localhost address requires an admin allowlist (your organization)";
        for mc in [json!({}), json!({ "collab": {} }), json!({ "collab": { "allowedBinds": [] } }), json!([])] {
            assert_eq!(refusal("10.0.0.5", 8790, &mc), reason, "{mc}");
            assert_eq!(refusal("0.0.0.0", 8790, &mc), reason, "{mc}");
            for host in ["127.0.0.1", "::1", "[::1]", " LocalHost "] {
                assert_eq!(authorize_bind(host, 8790, Some(&mc)), Ok(()), "{host}");
            }
        }
    }

    #[test]
    fn an_unmanaged_machine_binds_what_its_owner_asks() {
        assert_eq!(authorize_bind("0.0.0.0", 8790, None), Ok(()));
        assert_eq!(authorize_bind("10.0.0.5", 8790, None), Ok(()));
    }

    #[test]
    fn the_first_trusted_well_formed_policy_file_wins() {
        let dir = std::env::temp_dir().join(format!("lucid-collab-policy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, body: &str, mode: u32| {
            let path = dir.join(name);
            std::fs::write(&path, body).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            }
            #[cfg(not(unix))]
            let _ = mode;
            path
        };
        let broken = file("broken.json", "{", 0o644);
        let scalar = file("scalar.json", "true", 0o644);
        let good = file("good.json", r#"{"orgName":"Acme"}"#, 0o644);
        let later = file("later.json", r#"{"orgName":"Other"}"#, 0o644);
        let missing = dir.join("absent.json");
        assert_eq!(load(&[missing.clone(), broken.clone(), scalar.clone(), good.clone(), later.clone()]), Some(json!({ "orgName": "Acme" })));
        assert_eq!(load(&[missing, broken, scalar]), None);
        // A file another user could have written is not policy.
        #[cfg(unix)]
        {
            let writable = file("writable.json", r#"{"orgName":"Forged"}"#, 0o666);
            assert_eq!(load(&[writable, later]), Some(json!({ "orgName": "Other" })));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
