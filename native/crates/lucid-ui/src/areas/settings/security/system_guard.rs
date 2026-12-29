// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/system_guard.ts` (P-SYSRES.1, ADR-0182): the resource-guard card and
//! the "System resources" panel body, reading `GET /api/system` (`desktop/dev.ts:4928`).

use egui::{Grid, RichText, Ui};
use lucid_base::number::to_fixed;
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{button, one_line_label};
use serde_json::Value;

use super::{Tone, js_num, js_round, pill};

/// The machine snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct SystemSnap {
    /// CPU model.
    pub cpu_model: String,
    /// Logical cores.
    pub cores: f64,
    /// Clock (MHz).
    pub speed_mhz: f64,
    /// CPU busy percent, when measured.
    pub cpu_busy_pct: Option<f64>,
    /// Total memory (MB).
    pub mem_total_mb: f64,
    /// Free memory (MB).
    pub mem_free_mb: f64,
}

/// One process row.
#[derive(Debug, Clone, PartialEq)]
pub struct SystemProc {
    /// Name.
    pub name: String,
    /// Instances.
    pub count: f64,
    /// Resident memory (MB).
    pub mem_mb: f64,
    /// CPU seconds, when the platform reports them.
    pub cpu_sec: Option<f64>,
}

/// The engine's resource verdict.
#[derive(Debug, Clone, PartialEq)]
pub struct SystemStatus {
    /// Snapshot.
    pub snap: SystemSnap,
    /// `ok`, `strained` or `blocked`.
    pub level: String,
    /// Why.
    pub reasons: Vec<String>,
    /// Top processes.
    pub procs: Vec<SystemProc>,
}

/// Shape gate (`isSystemStatus`). Fail-open: a malformed payload is `None` ("no evidence").
pub fn system_status(v: &Value) -> Option<SystemStatus> {
    let snap = v.get("snap").filter(|s| s.is_object())?;
    let verdict = v.get("verdict").filter(|s| s.is_object())?;
    let level = verdict
        .get("level")?
        .as_str()
        .filter(|l| ["ok", "strained", "blocked"].contains(l))?;
    let reasons = verdict.get("reasons")?.as_array()?;
    let procs = v.get("procs")?.as_array()?;
    let n = |o: &Value, k: &str| o.get(k).and_then(Value::as_f64);
    let s = |o: &Value, k: &str| o.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    Some(SystemStatus {
        snap: SystemSnap {
            cpu_model: s(snap, "cpuModel"),
            cores: n(snap, "cores").filter(|_| snap.get("cores").is_some_and(Value::is_number))?,
            speed_mhz: n(snap, "speedMHz").unwrap_or(0.0),
            cpu_busy_pct: n(snap, "cpuBusyPct"),
            mem_total_mb: n(snap, "memTotalMB")?,
            mem_free_mb: n(snap, "memFreeMB").unwrap_or(0.0),
        },
        level: level.to_owned(),
        reasons: reasons
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        procs: procs
            .iter()
            .map(|p| SystemProc {
                name: s(p, "name"),
                count: n(p, "count").unwrap_or(1.0),
                mem_mb: n(p, "memMB").unwrap_or(0.0),
                cpu_sec: n(p, "cpuSec"),
            })
            .collect(),
    })
}

/// 1536 -> "1.5 GB".
pub fn fmt_mem_mb(mb: f64) -> String {
    if mb >= 1024.0 {
        let g = mb / 1024.0;
        let v = if g >= 10.0 {
            js_round(g)
        } else {
            js_round(g * 10.0) / 10.0
        };
        return format!("{} GB", js_num(v));
    }
    format!("{} MB", js_num(js_round(mb).max(0.0)))
}

/// "Intel i5-7200U · 4 cores @ 2.5 GHz · 2.1 GB of 8 GB free · CPU 92%" (unknown parts drop out).
pub fn machine_line(s: &SystemSnap) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !s.cpu_model.is_empty() {
        parts.push(s.cpu_model.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    if s.cores > 0.0 {
        let speed = if s.speed_mhz > 0.0 {
            format!(" @ {} GHz", to_fixed(s.speed_mhz / 1000.0, 1))
        } else {
            String::new()
        };
        parts.push(format!("{} cores{speed}", js_num(s.cores)));
    }
    if s.mem_total_mb > 0.0 {
        parts.push(format!(
            "{} of {} free",
            fmt_mem_mb(s.mem_free_mb),
            fmt_mem_mb(s.mem_total_mb)
        ));
    }
    if let Some(c) = s.cpu_busy_pct {
        parts.push(format!("CPU {}%", js_num(c)));
    }
    parts.join(" \u{b7} ")
}

/// What a guard button asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GuardAction {
    /// Open the resource panel.
    ShowPanel,
    /// Re-check (or Refresh in the panel).
    Recheck,
}

/// The in-canvas blocked card (`guardBlockedHtml`); `feature` names what paused.
pub fn guard_blocked_ui(ui: &mut Ui, status: &SystemStatus, feature: &str) -> Option<GuardAction> {
    ui.label(
        RichText::new(format!(
            "The {feature} is paused - your system is under heavy load."
        ))
        .strong(),
    );
    ui.label("Building it now would spike an already-strained machine. Free up resources by closing heavy applications, then re-check. The agent keeps full access to your data - only this build is waiting.");
    for r in &status.reasons {
        ui.label(format!("\u{2022} {r}"));
    }
    one_line_label(ui, &machine_line(&status.snap));
    let mut out = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if button(ui, "Show what's using resources").clicked() {
            out = Some(GuardAction::ShowPanel);
        }
        if button(ui, "Re-check").clicked() {
            out = Some(GuardAction::Recheck);
        }
    });
    out
}

/// The "System resources" panel body (`resourcePanelBodyHtml`) with its Refresh button.
pub fn resource_panel_ui(ui: &mut Ui, p: &Palette, status: &SystemStatus) -> Option<GuardAction> {
    let mut out = None;
    ui.horizontal(|ui| {
        ui.label(RichText::new("System resources").strong());
        if button(ui, "Refresh").clicked() {
            out = Some(GuardAction::Recheck);
        }
    });
    ui.horizontal(|ui| {
        one_line_label(ui, &machine_line(&status.snap));
        let (t, s) = match status.level.as_str() {
            "blocked" => (Tone::Bad, "Heavy features paused"),
            "strained" => (Tone::Warn, "Strained"),
            _ => (Tone::Good, "Healthy"),
        };
        pill(ui, p, t, s);
    });
    for r in &status.reasons {
        ui.label(format!("\u{2022} {r}"));
    }
    let cpu = status.procs.iter().any(|x| x.cpu_sec.is_some());
    if status.procs.is_empty() {
        ui.label(RichText::new("Couldn't read the process list on this platform.").weak());
    } else {
        Grid::new("sysres")
            .striped(true)
            .num_columns(if cpu { 3 } else { 2 })
            .show(ui, |ui| {
                ui.label(RichText::new("Top processes by memory").weak());
                ui.label(RichText::new("RAM").weak());
                if cpu {
                    ui.label(RichText::new("CPU time").weak());
                }
                ui.end_row();
                for x in &status.procs {
                    let name = if x.count > 1.0 {
                        format!("{} \u{d7}{}", x.name, js_num(x.count))
                    } else {
                        x.name.clone()
                    };
                    one_line_label(ui, &name);
                    ui.label(fmt_mem_mb(x.mem_mb));
                    if cpu {
                        ui.label(
                            x.cpu_sec
                                .map(|c| format!("{}s CPU", js_num(c)))
                                .unwrap_or_default(),
                        );
                    }
                    ui.end_row();
                }
            });
    }
    ui.label(
        RichText::new(
            "Close what you don't need, then Refresh. LUCID re-checks before every heavy build.",
        )
        .weak(),
    );
    out
}
