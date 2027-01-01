// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The loopback port range plugins live in (`desktop/plugins/ports.ts`), and each plugin's home port, kept in
//! `plugins/ports.json` (`pickPort` of `runtime.ts`). A plugin's browser storage is keyed by its origin, so its
//! port moves only when something else holds it.

use std::collections::HashSet;
use std::net::TcpListener;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use lucid_base::atomic_file::write_atomic;
use lucid_base::port_guard::{format_squatter, owner_probe_spec, parse_owner_probe};
use lucid_cli::repo::Env;
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};
use url::Url;

use crate::log::log;

/// The first port of the range.
pub const PORT_MIN: u16 = 47100;
/// The last one.
pub const PORT_MAX: u16 = 47899;
const SPAN: u16 = PORT_MAX - PORT_MIN + 1;

/// The plugin origin of `url` (http on localhost or 127.0.0.1, a port in the plugin range), or `None`.
pub fn plugin_origin(url: &str) -> Option<String> {
    let u = Url::parse(url).ok()?;
    let local = matches!(u.host_str(), Some("localhost" | "127.0.0.1"));
    let in_range = u.port().is_some_and(|p| (PORT_MIN..=PORT_MAX).contains(&p));
    (u.scheme() == "http" && local && in_range).then(|| u.origin().ascii_serialization())
}

/// The plugin's preferred port: a stable hash of its id into the range.
pub fn preferred_port(id: &str) -> u16 {
    let hash = Sha256::digest(id.as_bytes());
    let head = hash.first_chunk::<4>().copied().unwrap_or_default();
    let offset = u32::from_be_bytes(head) % u32::from(SPAN);
    PORT_MIN + u16::try_from(offset).unwrap_or_default()
}

/// Whether nothing listens on the loopback `port`.
pub fn port_free(port: u16) -> bool {
    let _one = super::sockets_and_programs();
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// Who holds `port`, best effort.
async fn describe_holder(port: u16, env: &Env) -> String {
    let platform = lucid_cli::sandbox::host_platform();
    let unknown = || "unknown holder".to_owned();
    let Some(spec) = owner_probe_spec(platform, port, env) else {
        return unknown();
    };
    let mut command = tokio::process::Command::new(&spec.cmd);
    command
        .args(&spec.args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(lucid_base::owned_child::NO_WINDOW);
    let ran = tokio::time::timeout(Duration::from_secs(3), command.output()).await;
    let Ok(Ok(output)) = ran else {
        return unknown();
    };
    if !output.status.success() {
        return unknown();
    }
    let seen = parse_owner_probe(platform, &String::from_utf8_lossy(&output.stdout));
    let lines = format_squatter(seen.as_ref()).join(" ");
    lines.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The home ports in `file`. Anything that is no object reads as none.
fn read_ports(file: &Path) -> Map<String, Value> {
    std::fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_str(&String::from_utf8_lossy(&bytes)).ok())
        .and_then(|value| match value {
            Value::Object(ports) => Some(ports),
            _ => None,
        })
        .unwrap_or_default()
}

/// A stored port of the range. Anything else counts as none stored.
fn stored(value: &Value) -> Option<u16> {
    let n = value.as_f64().filter(|n| n.fract() == 0.0)?;
    (PORT_MIN..=PORT_MAX).find(|p| (f64::from(*p) - n).abs() < 0.5)
}

/// The port `id` gets: its home port in `plugins_root/ports.json` (else its preferred one), or the next free one
/// that is no other plugin's home. The choice is written down. The caller lets one choice happen at a time.
///
/// # Errors
///
/// No port of the range is free.
pub async fn pick_port(plugins_root: &Path, id: &str, env: &Env) -> Result<u16, String> {
    let file = plugins_root.join("ports.json");
    let mut ports = read_ports(&file);
    let home = ports.get(id).and_then(stored);
    let want = home.unwrap_or_else(|| preferred_port(id));
    // Another plugin's home port stays its own, also while that plugin is stopped.
    let taken: HashSet<u16> = ports
        .iter()
        .filter(|(key, _)| *key != id)
        .filter_map(|(_, value)| stored(value))
        .collect();
    let mut want_busy = false;
    for i in 0..SPAN {
        let port = PORT_MIN + (want - PORT_MIN + i) % SPAN;
        if taken.contains(&port) {
            continue;
        }
        if !port_free(port) {
            want_busy |= port == want;
            continue;
        }
        // A port never moves silently.
        if want_busy {
            let holder = describe_holder(want, env).await;
            log(format_args!(
                "[plugins] {id}: port {want} is held by {holder}; using {port}"
            ));
        }
        if home != Some(port) {
            ports.insert(id.to_owned(), Value::from(port));
            let text = serde_json::to_string_pretty(&ports).unwrap_or_default();
            // The port works this session also when it cannot be written down.
            let _ = std::fs::create_dir_all(plugins_root)
                .and_then(|()| write_atomic(&file, text.as_bytes()).map(drop));
        }
        return Ok(port);
    }
    Err(format!("no free loopback port in {PORT_MIN}-{PORT_MAX}"))
}
