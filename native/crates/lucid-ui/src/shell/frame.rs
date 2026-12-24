// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the frame remembers between frames and launches: the sidebar, the inspector and the text
//! zoom (`state` and the `localStorage` keys of app.ts), and the engine reads its chips show.

use egui::Ui;
use lucid_ui_kit::widgets::CommandPalette;
use lucid_ui_kit::widgets::format::fmt_num;
use serde_json::Value;

use crate::areas::context_meter::{LiveUsage, window_of};
use crate::areas::providers::picker::{ModelConfig, clean_model_name, fallback_models};
use crate::areas::settings::fetch::{Fetch, Load};
use crate::areas::settings::security::net_monitor::{NetMonitor, Probe};
use crate::areas::settings::security::net_status::OsNet;
use crate::areas::settings::security::perf_tier::Visibility;
use crate::areas::settings::security::sec_review::split_reviewed;
use crate::areas::{AreaCtx, ShellEvent, UiPrefs};

const SIDEBAR_KEY: &str = "lucid.sidebar-collapsed";
const SIDEBAR_W_KEY: &str = "lucid.sidebar-w";
const INSPECTOR_W_KEY: &str = "lucid.inspector-w";
const ZOOM_KEY: &str = "lucid.zoom";

/// Default widths and drag ranges (`--sidebar-w`, `--inspector-w`, `initResize`).
pub(super) const SIDEBAR_W: (f32, f32, f32) = (236.0, 180.0, 520.0);
pub(super) const INSPECTOR_W: (f32, f32, f32) = (440.0, 300.0, 720.0);

/// The size the app draws "100%" at (`ZOOM_BASE`, app.ts:23027).
const ZOOM_BASE: f32 = 1.08;
/// `Math.max(0.7, Math.min(1.8, ...))` and the step of the zoom buttons.
const ZOOM_RANGE: (f32, f32) = (0.7, 1.8);
pub(super) const ZOOM_STEP: f32 = 0.1;

/// How often the chips read the engine again: `adaptivePoll(4000, refresh)`.
const POLL_S: f64 = 4.0;

/// A tab of the inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Security,
    Memory,
}

/// The inspector: a narrow metrics rail, or open on a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Inspector {
    /// The tab it opens on.
    Rail(Tab),
    Open(Tab),
}

impl Inspector {
    pub(super) fn tab(self) -> Tab {
        match self {
            Self::Rail(t) | Self::Open(t) => t,
        }
    }
}

/// The frame's own state.
#[derive(Debug)]
pub(super) struct Frame {
    /// Read from the preferences on the first frame.
    loaded: bool,
    pub(super) sidebar: Pane,
    pub(super) inspector: Inspector,
    pub(super) inspector_w: f32,
    zoom: f32,
    /// The zoom buttons are pinned open by a press on the magnifier.
    pub(super) zoom_pinned: bool,
    pub(super) search: CommandPalette,
    model: Fetch,
    memory: Fetch,
    security: Fetch,
    net: NetMonitor,
    next_poll: f64,
    /// The running session's last `usage` sample.
    live: Option<LiveUsage>,
    /// The window was minimized last frame.
    hidden: bool,
}

/// The sessions sidebar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Pane {
    pub(super) open: bool,
    pub(super) width: f32,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            loaded: false,
            // Open on a first launch, so a past conversation is one click away.
            sidebar: Pane {
                open: true,
                width: SIDEBAR_W.0,
            },
            inspector: Inspector::Rail(Tab::Memory),
            inspector_w: INSPECTOR_W.0,
            zoom: 1.0,
            zoom_pinned: false,
            search: CommandPalette::default(),
            model: Fetch::new("/api/config"),
            memory: Fetch::new("/api/memory"),
            security: Fetch::new("/api/security"),
            net: NetMonitor::new(0.0),
            next_poll: 0.0,
            live: None,
            hidden: false,
        }
    }
}

/// A stored width inside `range`, or its default.
fn width(prefs: &dyn UiPrefs, key: &str, (default, min, max): (f32, f32, f32)) -> f32 {
    number(prefs, key).map_or(default, |w| w.clamp(min, max))
}

fn number(prefs: &dyn UiPrefs, key: &str) -> Option<f32> {
    let n: f32 = prefs.get(key)?.parse().ok()?;
    (n.is_finite() && n > 0.0).then_some(n)
}

/// The model the app starts with until the engine names one.
const FIRST_MODEL: &str = "claude-opus-5-5";

impl Frame {
    pub(super) fn load(&mut self, prefs: &dyn UiPrefs) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        self.sidebar = Pane {
            open: prefs.get(SIDEBAR_KEY).as_deref() != Some("1"),
            width: width(prefs, SIDEBAR_W_KEY, SIDEBAR_W),
        };
        self.inspector_w = width(prefs, INSPECTOR_W_KEY, INSPECTOR_W);
        if let Some(z) = number(prefs, ZOOM_KEY) {
            self.zoom = z.clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
        }
    }

    // Every write below is best effort, as the renderer's: a store that refuses costs only the
    // next launch its choice.

    /// `toggleSidebar(force)`.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that every caller has as a bool"
    )]
    pub(super) fn show_sidebar(&mut self, open: bool, prefs: &dyn UiPrefs) {
        if self.sidebar.open != open {
            self.sidebar.open = open;
            let _ = prefs.set(SIDEBAR_KEY, if open { "0" } else { "1" });
        }
    }

    pub(super) fn keep_widths(&self, prefs: &dyn UiPrefs) {
        for (key, w) in [
            (SIDEBAR_W_KEY, self.sidebar.width),
            (INSPECTOR_W_KEY, self.inspector_w),
        ] {
            let _ = prefs.set(key, &w.round().to_string());
        }
    }

    /// The zoom shown in the title bar; 1 is "100%".
    pub(super) fn zoom(&self) -> f32 {
        self.zoom
    }

    /// The scale to draw the window at.
    pub(super) fn scale(&self) -> f32 {
        self.zoom * ZOOM_BASE
    }

    pub(super) fn set_zoom(&mut self, zoom: f32, prefs: &dyn UiPrefs) {
        self.zoom = ((zoom * 100.0).round() / 100.0).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
        let _ = prefs.set(ZOOM_KEY, &self.zoom.to_string());
    }

    /// Reads what the chips show, on the renderer's refresh beat.
    pub(super) fn poll(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let now = ui.input(|i| i.time);
        let up = ctx.engine().is_running();
        // Back from being minimized, everything reads at once.
        let hidden = ui.input(|i| i.viewport().minimized == Some(true));
        let back = std::mem::replace(&mut self.hidden, hidden) && !hidden;
        if back {
            self.next_poll = now;
        }
        if up {
            let due = now >= self.next_poll;
            for read in [&mut self.model, &mut self.memory, &mut self.security] {
                // A failed first read asks again; a read in flight is never replaced.
                if due && !read.pending() && *read.state() != Load::Idle {
                    read.reload(ctx);
                }
                read.poll(ctx);
            }
            if due {
                self.next_poll = now + POLL_S;
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(POLL_S));
        }
        let (model, _) = self.model_id();
        // ponytail: egui does not report the OS connection; the probe itself notices a dead link.
        self.net.poll(
            ctx,
            &model,
            now * 1000.0,
            if hidden {
                Visibility::Hidden
            } else {
                Visibility::Visible
            },
            OsNet::Online,
            if back { Probe::Now } else { Probe::WhenDue },
        );
    }

    pub(super) fn net(&mut self) -> &mut NetMonitor {
        &mut self.net
    }

    /// The selected model's id, and its name on the chip (`modelLabel`).
    pub(super) fn model_id(&self) -> (String, String) {
        let config = match self.model.state() {
            Load::Failed(_) => fallback_models(),
            _ => data(&self.model)
                .map(ModelConfig::from_json)
                .unwrap_or_default(),
        };
        if config.current.is_empty() {
            // `state.model` before the engine named one (app.ts:351).
            return (FIRST_MODEL.to_owned(), FIRST_MODEL.to_owned());
        }
        let name = config
            .options
            .iter()
            .find(|o| o.value == config.current)
            .map_or_else(
                || config.current.rsplit('/').next().unwrap_or_default(),
                |o| clean_model_name(&o.name),
            )
            .to_owned();
        (config.current, name)
    }

    /// What waits for the user in the Security panel (`#railBadge`).
    pub(super) fn awaiting(&self) -> Awaiting {
        match self.security.state() {
            Load::Idle | Load::Loading => return Awaiting::Nothing,
            Load::Failed(_) => return Awaiting::Unknown,
            Load::Ready(_) => {}
        }
        // Without the live gate's list nothing here may read as "nothing waiting".
        let Some((d, live)) =
            data(&self.security).and_then(|d| Some((d, d["live"]["quarantined"].as_array()?)))
        else {
            return Awaiting::Unknown;
        };
        let rows = d["approvals"].as_array().map_or(&[][..], Vec::as_slice);
        let (active, _) = split_reviewed(rows, d["acks"]["artifacts"].as_object(), "artifact_id");
        match live.len() + active.len() {
            0 => Awaiting::Nothing,
            n => Awaiting::Items {
                n,
                blocked: !live.is_empty()
                    || active.iter().any(|a| a["trust_label"] == "quarantined"),
            },
        }
    }

    /// The metric tiles of the collapsed inspector (`renderMetricsRail`).
    pub(super) fn tiles(&self) -> Vec<Tile> {
        let session = data(&self.memory).and_then(|d| d.get("session"));
        let n = |k: &str| session.and_then(|s| s.get(k)).and_then(Value::as_f64);
        let (current, turns) = (n("current").unwrap_or(0.0), n("turns").unwrap_or(0.0));
        let hit = session
            .and_then(|s| s["cache"]["hit"].as_f64())
            .unwrap_or(0.0);
        let average = if turns > 0.0 { current / turns } else { 0.0 };
        let security = data(&self.security);
        let rows = |k: &str| security.and_then(|d| d[k].as_array());
        // No snapshot is unknown, not zero.
        let findings = rows("findings").map(|r| r.iter().filter_map(count_of).sum::<f64>());
        let held = rows("quarantine").map(Vec::len);
        let unknown = || "?".to_owned();
        vec![
            Tile {
                value: format!("{:.0}%", hit * 100.0),
                label: "savings",
                tip: "How much the prompt cache saves you. The AI re-reads the same background every turn; that repeated part is billed at about one-tenth the price - roughly 90% off. This is how much of this turn was that cheap repeat, so a higher number means a smaller bill.",
                alert: None,
            },
            Tile {
                value: fmt_num(average.round()),
                label: "avg/turn",
                tip: "Average tokens per turn",
                alert: None,
            },
            Tile {
                value: fmt_num(current),
                label: "context",
                tip: "Context tokens in use this turn",
                alert: None,
            },
            Tile {
                value: fmt_num(turns),
                label: "turns",
                tip: "Agent turns in this session",
                alert: None,
            },
            Tile {
                value: findings.map_or_else(unknown, fmt_num),
                label: "findings",
                tip: "Scanner findings so far",
                alert: findings.filter(|f| *f > 0.0).map(|_| "accent-2"),
            },
            Tile {
                value: held.map_or_else(unknown, |h| h.to_string()),
                label: "quarantined",
                tip: "Artifacts currently quarantined",
                alert: held.filter(|h| *h > 0).map(|_| "red"),
            },
        ]
    }

    /// What moves the context figure.
    pub(super) fn on_event(&mut self, event: &ShellEvent) {
        if let Some(live) = event.get::<LiveUsage>() {
            self.live = Some(*live);
            return;
        }
        match event {
            // Another session's figures, or a finished turn: read again now.
            ShellEvent::SessionOpened { .. } | ShellEvent::SessionReset => {
                self.live = None;
                self.memory = Fetch::new("/api/memory");
                self.next_poll = 0.0;
            }
            ShellEvent::TurnEnded => self.next_poll = 0.0,
            _ => {}
        }
    }

    /// Tokens in the context window and the window's size, `None` before either is known.
    pub(super) fn context_fill(&self) -> Option<(f64, f64)> {
        let listed = window_of(&self.model_id().0);
        let known = |of: Option<f64>| listed.or(of).filter(|w| *w > 0.0);
        if let Some(live) = self.live {
            return Some((live.used(), known(live.size())?));
        }
        let session = data(&self.memory)?.get("session")?;
        let n = |k: &str| session.get(k).and_then(Value::as_f64);
        Some((n("current")?, known(n("window"))?))
    }

    /// Whether the figure comes from the running turn.
    pub(super) fn context_is_live(&self) -> bool {
        self.live.is_some()
    }
}

/// What waits for review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Awaiting {
    Nothing,
    /// The engine gave no list that can be trusted.
    Unknown,
    Items {
        n: usize,
        /// Some of it is quarantined, not only suspicious.
        blocked: bool,
    },
}

/// One metric tile.
#[derive(Debug, Clone)]
pub(super) struct Tile {
    pub(super) value: String,
    pub(super) label: &'static str,
    pub(super) tip: &'static str,
    /// The token of a tile that needs a look (`.tile.attn`).
    pub(super) alert: Option<&'static str>,
}

fn count_of(row: &Value) -> Option<f64> {
    let n = row.get("n")?;
    n.as_f64().or_else(|| n.as_str()?.parse().ok())
}

/// `data` of an `{ ok: true, data }` reply.
fn data(read: &Fetch) -> Option<&Value> {
    let Load::Ready(v) = read.state() else {
        return None;
    };
    (v.get("ok") == Some(&Value::Bool(true))).then(|| v.get("data"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::areas::MemPrefs;

    #[test]
    fn the_frame_comes_back_as_it_was_left() {
        let prefs = MemPrefs::default();
        let mut f = Frame::default();
        f.load(&prefs);
        assert!(f.sidebar.open, "open on a first launch");
        f.show_sidebar(false, &prefs);
        f.sidebar.width = 300.4;
        f.keep_widths(&prefs);
        f.set_zoom(f.zoom() + ZOOM_STEP, &prefs);

        let mut again = Frame::default();
        again.load(&prefs);
        assert!(!again.sidebar.open);
        assert_eq!(again.sidebar.width, 300.0);
        assert_eq!(again.zoom(), 1.1);
    }

    #[test]
    fn stored_nonsense_falls_back_and_zoom_stays_in_range() {
        let prefs = MemPrefs::default();
        for (k, v) in [
            (SIDEBAR_W_KEY, "NaN"),
            (INSPECTOR_W_KEY, "9000"),
            (ZOOM_KEY, "-3"),
        ] {
            prefs.set(k, v).expect("set");
        }
        let mut f = Frame::default();
        f.load(&prefs);
        assert_eq!(f.sidebar.width, SIDEBAR_W.0);
        assert_eq!(f.inspector_w, INSPECTOR_W.2);
        assert_eq!(f.zoom(), 1.0);
        f.set_zoom(9.0, &prefs);
        assert_eq!(f.zoom(), 1.8);
        f.set_zoom(0.0, &prefs);
        assert_eq!(f.zoom(), 0.7);
    }
}
