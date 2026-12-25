// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/orphan_engine.ts` (P-PORTGUARD.3, ADR-0382; P-PORTGUARD.4, ADR-0458): reap our OWN
//! orphaned engine, only when the owner probe attributes the listener to a LUCID engine, and never
//! without the user's choice.

#![expect(
    clippy::float_cmp,
    reason = "pids and ports are JS numbers compared exactly, as the TypeScript `===` does"
)]

use super::js;
use super::port_guard::SquatterInfo;
use super::{CommandSpec, system32_exe};

/// Who holds the engine port (`orphan_engine.ts:28`).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum PortHolder {
    /// Nothing listening.
    Free,
    /// A LUCID engine whose parent app is gone: offered for reaping.
    Ours {
        /// The orphan's pid.
        pid: f64,
        /// Why it was attributed to LUCID.
        evidence: String,
    },
    /// A LUCID engine whose parent app is alive: another live instance, never reaped.
    Live {
        /// The engine's pid.
        pid: f64,
        /// Its live parent.
        parent_pid: f64,
        /// Why it was attributed to LUCID.
        evidence: String,
    },
    /// Some other program.
    Foreign,
    /// No usable attribution.
    Unknown,
}

/// The packaged TypeScript engine, and the program in front of it (`lucid-engine`, the crate): that one holds the port
/// clients know, so it is what a probe of that port finds.
const ENGINES: [&str; 2] = ["lucid-engine", "lucid-engine-rs"];

/// `/^lucid-engine(?:\.exe)?$/i`, and the same for `lucid-engine-rs`.
fn engine_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ENGINES.contains(&n.strip_suffix(".exe").unwrap_or(&n))
}

/// `/[\\/]lucid-engine(?:\.exe)?(?:["'\s]|$)/i`, and the same for `lucid-engine-rs`.
fn engine_in_command(command: &str) -> bool {
    let c = command.to_ascii_lowercase();
    let ends_ok = |rest: &str| {
        rest.is_empty() || rest.starts_with(['"', '\'']) || rest.starts_with(js::is_ws)
    };
    c.match_indices(['/', '\\']).any(|(at, _)| {
        let program = |name| {
            let rest = c[at + 1..].strip_prefix(name)?;
            Some(rest.strip_prefix(".exe").is_some_and(ends_ok) || ends_ok(rest))
        };
        ENGINES.into_iter().any(|name| program(name) == Some(true))
    })
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `/\bbun(?:\.exe)?["']?\s+run\s+["']?desktop[\\/]dev\.ts\b/i`
fn dev_fallback(command: &str) -> bool {
    fn skip_quote(s: &str) -> &str {
        s.strip_prefix(['"', '\'']).unwrap_or(s)
    }
    /// `\s+`
    fn ws1(s: &str) -> Option<&str> {
        let t = s.trim_start_matches(js::is_ws);
        (t.len() < s.len()).then_some(t)
    }
    let c = command.to_ascii_lowercase();
    let after_bun = |s: &str| -> bool {
        let Some(s) = ws1(skip_quote(s)) else {
            return false;
        };
        let Some(s) = s.strip_prefix("run") else {
            return false;
        };
        let Some(s) = ws1(s) else { return false };
        let Some(s) = skip_quote(s).strip_prefix("desktop") else {
            return false;
        };
        let Some(s) = s.strip_prefix(['/', '\\']) else {
            return false;
        };
        s.strip_prefix("dev.ts")
            .is_some_and(|r| !r.starts_with(is_word))
    };
    c.match_indices("bun").any(|(at, _)| {
        if c[..at].chars().next_back().is_some_and(is_word) {
            return false;
        }
        let rest = &c[at + 3..];
        rest.strip_prefix(".exe").is_some_and(after_bun) || after_bun(rest)
    })
}

/// `classifyPortHolder` (`orphan_engine.ts:48`). `self_pid` is never an orphan; `is_alive` says whether a
/// pid runs (a LUCID engine with a live parent is `Live`).
pub fn classify_port_holder(
    observed: Option<&SquatterInfo>,
    self_pid: u32,
    is_alive: impl Fn(f64) -> bool,
) -> PortHolder {
    let Some(o) = observed else {
        return PortHolder::Unknown;
    };
    let me = f64::from(self_pid);
    let Some(pid) = o.pid.filter(|&p| js::is_integer(p) && p > 0.0 && p != me) else {
        return PortHolder::Unknown;
    };
    let evidence = match (&o.name, &o.command) {
        (Some(name), _) if !name.is_empty() && engine_name(js::trim(name)) => {
            format!("process name {name}")
        }
        (_, Some(cmd)) if !cmd.is_empty() && (engine_in_command(cmd) || dev_fallback(cmd)) => {
            format!("command {cmd}")
        }
        _ => return PortHolder::Foreign,
    };
    if let Some(parent_pid) = o
        .parent_pid
        .filter(|&p| js::is_integer(p) && p > 0.0 && p != me && is_alive(p))
    {
        return PortHolder::Live {
            pid,
            parent_pid,
            evidence,
        };
    }
    PortHolder::Ours { pid, evidence }
}

/// The Windows tree kill of an orphan (`reapSpec`, `orphan_engine.ts:66`); None on POSIX, where the
/// caller signals the pid (SIGTERM, SIGKILL after 3s).
pub fn reap_spec(platform: &str, pid: f64, system_root: Option<&str>) -> Option<CommandSpec> {
    (platform == "win32").then(|| {
        CommandSpec::new(
            system32_exe("taskkill.exe", system_root),
            vec!["/PID".into(), js::fmt_num(pid), "/T".into(), "/F".into()],
        )
    })
}

/// Who holds a busy default port, for `LUCID_PORT_ROLL_HOLDER` and engine.log (`rollOffBusyPort`,
/// `desktop/main.ts:698-699`).
pub fn roll_holder(observed: Option<&SquatterInfo>, holder: &PortHolder) -> String {
    let who = observed.map_or_else(
        || "a program that could not be identified".to_owned(),
        |o| {
            format!(
                "{} (pid {})",
                o.name.as_deref().unwrap_or("unknown program"),
                o.pid.map_or_else(|| "unknown".to_owned(), js::fmt_num)
            )
        },
    );
    if matches!(holder, PortHolder::Live { .. }) {
        format!("another running LUCID engine, {who}")
    } else {
        who
    }
}

/// The warning shown before anything is killed (`orphan_engine.ts:71`). Buttons are
/// `["Stop it and continue", "Quit"]`, default 0, cancel 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrphanDialog {
    /// Window title.
    pub title: String,
    /// Main message.
    pub message: String,
    /// Detail text (also written to engine.log).
    pub detail: String,
    /// Button labels.
    pub buttons: [&'static str; 2],
    /// Default button index.
    pub default_id: usize,
    /// Cancel button index.
    pub cancel_id: usize,
}

/// `orphanDialog` (`orphan_engine.ts:75`).
pub fn orphan_dialog(
    port: u16,
    product_name: &str,
    observed: &SquatterInfo,
    evidence: &str,
) -> OrphanDialog {
    let pid = observed.pid.map_or_else(|| "null".to_owned(), js::fmt_num);
    let started = observed
        .started_at
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|s| format!(" since {s}"))
        .unwrap_or_default();
    OrphanDialog {
        title: format!("An older {product_name} engine is still running"),
        message: format!(
            "A {product_name} engine from a previous session (process {pid}{started}) is still holding port {port}. It was left behind when {product_name} closed unexpectedly, and any agent session it was running is already over. Stop it now so this {product_name} can start?"
        ),
        detail: [
            format!("Identified as ours by {evidence}."),
            format!("- PID: {pid}"),
            format!("- Name: {}", observed.name.as_deref().unwrap_or("unknown")),
            format!("- Started: {}", observed.started_at.as_deref().unwrap_or("unknown")),
            format!("- Command: {}", observed.command.as_deref().unwrap_or("unknown")),
            String::new(),
            "Stop it and continue: ends that process and the omp session under it, then starts normally.".to_owned(),
            format!("Quit: leaves it running; end it yourself and relaunch {product_name}."),
        ]
        .join("\n"),
        buttons: ["Stop it and continue", "Quit"],
        default_id: 0,
        cancel_id: 1,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::engine::port_guard::tests::squatter;

    fn fixture() -> Value {
        serde_json::from_str(include_str!(
            "../../../../fixtures/lucid-shell/engine/orphan.json"
        ))
        .expect("fixture")
    }

    #[test]
    fn the_program_in_front_of_the_engine_is_an_engine_too() {
        for name in ["lucid-engine", "lucid-engine-rs", "Lucid-Engine-RS.EXE"] {
            assert!(engine_name(name), "{name}");
        }
        for command in [
            "/opt/x/bin/lucid-engine-rs --port 5319",
            r#""C:\x\lucid-engine-rs.exe" --port 5319"#,
            "/opt/x/bin/lucid-engine-rs",
        ] {
            assert!(engine_in_command(command), "{command}");
        }
        for name in [
            "lucid-engine-r",
            "lucid-engine-rs2",
            "lucid-engine.exe.exe",
            "engine-rs",
            "",
        ] {
            assert!(!engine_name(name), "{name}");
            assert!(!engine_in_command(&format!("/bin/{name} x")), "{name}");
        }
    }

    #[test]
    fn golden_classify() {
        for c in fixture()["classify"].as_array().expect("cases") {
            let alive: Vec<f64> = serde_json::from_value(c["alive"].clone()).expect("alive");
            let self_pid = u32::try_from(c["selfPid"].as_u64().expect("self")).expect("self");
            let got = classify_port_holder(squatter(&c["observed"]).as_ref(), self_pid, |p| {
                alive.contains(&p)
            });
            let h = &c["holder"];
            let ev = || h["evidence"].as_str().expect("evidence").to_owned();
            let want = match h["kind"].as_str().expect("kind") {
                "unknown" => PortHolder::Unknown,
                "foreign" => PortHolder::Foreign,
                "ours" => PortHolder::Ours {
                    pid: h["pid"].as_f64().expect("pid"),
                    evidence: ev(),
                },
                "live" => PortHolder::Live {
                    pid: h["pid"].as_f64().expect("pid"),
                    parent_pid: h["parentPid"].as_f64().expect("pp"),
                    evidence: ev(),
                },
                k => panic!("kind {k}"),
            };
            assert_eq!(got, want, "{c}");
        }
    }

    #[test]
    fn roll_holder_names_the_program() {
        let o = SquatterInfo {
            pid: Some(7.0),
            name: None,
            ..SquatterInfo::default()
        };
        assert_eq!(
            roll_holder(Some(&o), &PortHolder::Foreign),
            "unknown program (pid 7)"
        );
        let live = PortHolder::Live {
            pid: 7.0,
            parent_pid: 9.0,
            evidence: String::new(),
        };
        assert_eq!(
            roll_holder(Some(&o), &live),
            "another running LUCID engine, unknown program (pid 7)"
        );
        assert_eq!(
            roll_holder(None, &PortHolder::Unknown),
            "a program that could not be identified"
        );
    }

    #[test]
    fn golden_reap_and_dialog() {
        let f = fixture();
        for c in f["reapSpec"].as_array().expect("cases") {
            let got = reap_spec(
                c["platform"].as_str().expect("p"),
                c["pid"].as_f64().expect("pid"),
                None,
            );
            let want = c["spec"].as_object().map(|s| {
                CommandSpec::new(
                    s["cmd"].as_str().expect("cmd"),
                    serde_json::from_value(s["args"].clone()).expect("args"),
                )
            });
            assert_eq!(got, want);
        }
        for c in f["dialog"].as_array().expect("cases") {
            let i = &c["input"];
            let d = orphan_dialog(
                u16::try_from(i["port"].as_u64().expect("port")).expect("port"),
                i["productName"].as_str().expect("p"),
                &squatter(&i["observed"]).expect("observed"),
                i["evidence"].as_str().expect("e"),
            );
            let w = &c["dialog"];
            assert_eq!(
                (d.title.as_str(), d.message.as_str(), d.detail.as_str()),
                (
                    w["title"].as_str().expect("t"),
                    w["message"].as_str().expect("m"),
                    w["detail"].as_str().expect("d")
                )
            );
            assert_eq!(
                d.buttons.to_vec(),
                serde_json::from_value::<Vec<String>>(w["buttons"].clone()).expect("b")
            );
        }
    }
}
