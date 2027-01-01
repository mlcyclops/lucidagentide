// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the frame remembers between frames and launches: the sidebar, the inspector and the text
//! zoom (`state` and the `localStorage` keys of app.ts), and the engine reads its chips show.

use egui::Ui;
use lucid_ui_kit::widgets::CommandPalette;
use lucid_ui_kit::widgets::format::fmt_num;
use serde_json::Value;

use super::memory::figures::pretty_model;
use crate::areas::context_meter::{GateBlocked, LiveUsage};
use crate::areas::fleet::MainMoved;
use crate::areas::providers::model_info::model_ctx;
use crate::areas::providers::picker::{
    CONFIG_CACHE_KEY, ModelConfig, clean_model_name, fallback_models, parse_cached,
};
use crate::areas::seen::Seen;
use crate::areas::settings::fetch::{Fetch, Load};
use crate::areas::settings::security::net_monitor::{Landed, NetMonitor, Probe, ReadyKey};
use crate::areas::settings::security::net_status::OsNet;
use crate::areas::settings::security::perf_tier::Visibility;
use crate::areas::settings::security::sec_review::split_reviewed;
use crate::areas::settings::security::usage_meter_seg::UsageMeter;
use crate::areas::{AreaCtx, ShellEvent, UiPrefs};
use crate::old_window::Returned;

const SIDEBAR_KEY: &str = "lucid.sidebar-collapsed";
const SIDEBAR_W_KEY: &str = "lucid.sidebar-w";
const INSPECTOR_W_KEY: &str = "lucid.inspector-w";
const ZOOM_KEY: &str = "lucid.zoom";

/// Below this window width in points the side columns fold. The smallest window at 100% is 870.
pub(super) const FOLD_BELOW: f32 = 760.0;
/// Default widths and drag ranges (`--sidebar-w`, `--inspector-w`, `initResize`).
pub(super) const SIDEBAR_W: (f32, f32, f32) = (236.0, 180.0, 520.0);
pub(super) const INSPECTOR_W: (f32, f32, f32) = (440.0, 300.0, 720.0);

/// The size the app draws "100%" at (`ZOOM_BASE`, app.ts:23027).
const ZOOM_BASE: f32 = 1.08;
/// `Math.max(0.7, Math.min(1.8, ...))` and the step of the zoom buttons.
const ZOOM_RANGE: (f32, f32) = (0.7, 1.8);
pub(super) const ZOOM_STEP: f32 = 0.1;

/// How often the dashboards are read while the inspector shows one: `adaptivePoll(4000, refresh)`.
const POLL_S: f64 = 4.0;
/// The same while only the counts of the rail show (`refreshNeeded`, `refreshBeat`).
const BEAT_S: f64 = 32.0;
/// How often the model list is asked for until one is there, and how many times (`config_warm.ts`).
const WARM_S: f64 = 1.5;
const WARM_TRIES: u32 = 6;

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
    /// `Some` while the window has no room for the side columns (a small window, text zoom, Ask
    /// Lucid at the right of a narrow one); the value says whether the sessions were opened by hand meanwhile.
    folded: Option<bool>,
    pub(super) inspector: Inspector,
    pub(super) inspector_w: f32,
    zoom: f32,
    /// The zoom buttons are pinned open by a press on the magnifier.
    pub(super) zoom_pinned: bool,
    pub(super) search: CommandPalette,
    model: Fetch,
    /// The model config of the last launch, or the one last kept.
    kept_model: Option<ModelConfig>,
    pub(super) memory: Fetch,
    pub(super) security: Fetch,
    /// Counts the refresh beats, for a panel that reads more on the same one.
    beat: u64,
    /// Read off the replies when they land, not every frame: the model's id and its name on the
    /// chip, and what waits in the Security panel (`#railBadge`).
    chip: (String, String),
    pub(super) awaiting: Awaiting,
    net: NetMonitor,
    usage: UsageMeter,
    /// When the dashboards were last read; `None` reads them now.
    last_poll: Option<f64>,
    /// Reads that are due: each goes out once none of its kind is under way, so that one asked for
    /// while an older read was out is not lost.
    owed: Owed,
    /// The same for the model, which changes only with what [`Self::on_event`] sees.
    model_poll: Option<f64>,
    /// How often no model list came yet.
    warm: u32,
    /// The running session's last `usage` sample.
    live: Option<LiveUsage>,
    seen: Seen,
    /// The engine ran last frame.
    up: bool,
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
            folded: None,
            inspector: Inspector::Rail(Tab::Memory),
            inspector_w: INSPECTOR_W.0,
            zoom: 1.0,
            zoom_pinned: false,
            search: CommandPalette::default(),
            model: Fetch::omp_list(),
            kept_model: None,
            memory: Fetch::new("/api/memory"),
            security: Fetch::new("/api/security"),
            beat: 0,
            chip: (FIRST_MODEL.to_owned(), FIRST_MODEL.to_owned()),
            awaiting: Awaiting::Nothing,
            net: NetMonitor::new(0.0),
            usage: UsageMeter::default(),
            last_poll: None,
            owed: Owed::default(),
            model_poll: None,
            warm: 0,
            live: None,
            seen: Seen::Front,
            up: false,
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

/// Which reads [`Frame::poll`] still has to send.
#[derive(Debug, Default, Clone, Copy)]
struct Owed {
    memory: bool,
    security: bool,
    model: bool,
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
        self.kept_model = prefs
            .get(CONFIG_CACHE_KEY)
            .and_then(|raw| parse_cached(&raw));
        self.chip = model_of(&self.model, self.kept_model.as_ref());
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
        // A folded window keeps the user's choice for when it is wide again.
        if let Some(peek) = &mut self.folded {
            *peek = open;
        } else if self.sidebar.open != open {
            self.sidebar.open = open;
            let _ = prefs.set(SIDEBAR_KEY, if open { "0" } else { "1" });
        }
    }

    /// Whether the window is too narrow for the side columns.
    pub(super) fn folded(&self) -> bool {
        self.folded.is_some()
    }

    /// Whether the sessions sidebar is drawn.
    pub(super) fn sidebar_shown(&self) -> bool {
        self.folded.unwrap_or(self.sidebar.open)
    }

    /// Folds or unfolds the side columns: `narrow` while the window has no room for them. On the
    /// way in the sessions hide and an open inspector goes back to its rail; both may be opened
    /// again, and the stored choice is left alone.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that every caller has as a bool"
    )]
    pub(super) fn fit(&mut self, narrow: bool) {
        if narrow == self.folded.is_some() {
            return;
        }
        self.folded = narrow.then_some(false);
        if narrow {
            self.inspector = Inspector::Rail(self.inspector.tab());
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

    /// The next poll reads now ("Refresh dashboards now").
    pub(super) fn refresh_now(&mut self) {
        self.last_poll = None;
        self.ask_model();
    }

    fn ask_model(&mut self) {
        self.model_poll = None;
        self.warm = 0;
    }

    /// Reads what the chips show: the model when it can have changed, the dashboards on the renderer's
    /// refresh beat.
    pub(super) fn poll(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let now = ui.input(|i| i.time);
        let seen = Seen::of(ui);
        // Back in front, everything reads at once.
        let came_back =
            std::mem::replace(&mut self.seen, seen) != Seen::Front && seen == Seen::Front;
        let up = ctx.engine().is_running();
        if came_back || (up && !std::mem::replace(&mut self.up, up)) {
            self.refresh_now();
        }
        self.up = up;
        if up {
            let every = match self.inspector {
                Inspector::Open(_) => POLL_S,
                Inspector::Rail(_) => BEAT_S,
            };
            if seen.due(ui, self.last_poll, every) {
                self.last_poll = Some(now);
                self.owed.memory = true;
                self.owed.security = true;
                self.beat += 1;
            }
            send_owed(&mut self.owed.memory, &mut self.memory, ctx);
            send_owed(&mut self.owed.security, &mut self.security, ctx);
            let ask = match self.model_poll {
                None => seen != Seen::Hidden,
                Some(_) if self.warm == 0 || self.warm > WARM_TRIES => false,
                at => seen.due(ui, at, WARM_S),
            };
            if ask {
                self.model_poll = Some(now);
                self.owed.model = true;
            }
            send_owed(&mut self.owed.model, &mut self.model, ctx);
            self.memory.land(ctx);
            if self.security.land(ctx) {
                self.awaiting = awaiting(&self.security);
            }
            if self.model.land(ctx) {
                self.keep_model(ctx.prefs());
                self.chip = model_of(&self.model, self.kept_model.as_ref());
                let listed = data(&self.model)
                    .is_some_and(|d| !ModelConfig::from_json(d).options.is_empty());
                self.warm = if listed { 0 } else { self.warm + 1 };
                if listed {
                    self.net
                        .set_ready(ReadyKey::Models, Landed::Yes, OsNet::Online, now * 1000.0);
                }
                ui.ctx().request_repaint();
            }
        }
        // ponytail: egui does not report the OS connection; the probe itself notices a dead link.
        let vis = if seen == Seen::Front {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        let probe = if came_back {
            Probe::Now
        } else {
            Probe::WhenDue
        };
        self.net
            .poll(ctx, &self.chip.0, now * 1000.0, vis, OsNet::Online, probe);
        ctx.set_net(self.net.view(), self.net.readiness(OsNet::Online));
        ui.ctx()
            .request_repaint_after(self.net.next_in(now * 1000.0));
        // `document.hidden`: a window that is only behind another still shows its bar.
        let vis = if seen == Seen::Hidden {
            Visibility::Hidden
        } else {
            Visibility::Visible
        };
        self.usage.poll(ctx, now * 1000.0, vis);
        ui.ctx()
            .request_repaint_after(self.usage.next_in(now * 1000.0));
    }

    pub(super) fn usage(&mut self) -> &mut UsageMeter {
        &mut self.usage
    }

    /// Settings answered: the network segment waits for them (`setNetReady("settings")`).
    pub(super) fn settings_ready(&mut self, now: f64) {
        self.net
            .set_ready(ReadyKey::Settings, Landed::Yes, OsNet::Online, now * 1000.0);
    }

    /// Keeps the engine's model config for the next launch, when it changed.
    fn keep_model(&mut self, prefs: &dyn UiPrefs) {
        let Some(d) = data(&self.model) else {
            return;
        };
        let now = ModelConfig::from_json(d);
        if now.current.is_empty() || self.kept_model.as_ref() == Some(&now) {
            return;
        }
        if let Some(entry) = d
            .as_array()
            .and_then(|a| a.iter().find(|c| c["id"] == "model"))
        {
            // Best effort, as `localStorage.setItem`.
            let _ = prefs.set(CONFIG_CACHE_KEY, &serde_json::json!([entry]).to_string());
        }
        self.kept_model = Some(now);
    }

    /// The model list changed: the badge reads it now rather than at the next beat.
    pub(super) fn reload_model(&mut self, ctx: &AreaCtx<'_>) {
        self.model.reload(ctx);
    }

    pub(super) fn net(&mut self) -> &mut NetMonitor {
        &mut self.net
    }

    /// The selected model's id, and its name on the chip.
    pub(super) fn model(&self) -> (&str, &str) {
        (&self.chip.0, &self.chip.1)
    }

    /// Which refresh beat the figures are from.
    pub(super) fn beat(&self) -> u64 {
        self.beat
    }

    /// The name of the model `value` (`modelLabel`), or its id while the list does not have it.
    pub(super) fn model_label(&self, value: &str) -> String {
        let listed = data(&self.model)
            .and_then(Value::as_array)
            .and_then(|a| a.iter().find(|c| c["id"] == "model"))
            .and_then(|m| m["options"].as_array())
            .and_then(|o| o.iter().find(|o| o["value"] == value))
            .and_then(|o| o["name"].as_str());
        let kept = self
            .kept_model
            .iter()
            .flat_map(|m| &m.options)
            .find(|o| o.value == value)
            .map(|o| o.name.as_str());
        listed
            .or(kept)
            .map_or_else(|| pretty_model(value), clean_model_name)
            .to_owned()
    }

    /// Puts freshly read budgets into the memory snapshot (`state.memory.budgets = budgets`). A
    /// snapshot already on its way still lands.
    pub(super) fn set_budgets(&mut self, budgets: Value) {
        self.memory.amend(|v| {
            if let Some(d) = v.get_mut("data").and_then(Value::as_object_mut) {
                d.insert("budgets".to_owned(), budgets);
            }
        });
    }

    /// The metric tiles of the collapsed inspector (`renderMetricsRail`).
    pub(super) fn tiles(&self) -> Vec<Tile> {
        let session = data(&self.memory).and_then(|d| d.get("session"));
        let n = |k: &str| session.and_then(|s| s.get(k)).and_then(Value::as_f64);
        // While a turn runs, its own figure, as the status bar.
        let current = self.live.map_or(n("current"), |l| Some(l.used()));
        let (current, turns) = (current.unwrap_or(0.0), n("turns").unwrap_or(0.0));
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
        if event.get::<GateBlocked>().is_some() {
            self.last_poll = None;
        }
        // The old window, or a move of the Agents rail, can leave Main on another model.
        if event.get::<Returned>().is_some() || event.get::<MainMoved>().is_some() {
            self.refresh_now();
        }
        match event {
            // Another session's figures, or a finished turn: read again now.
            ShellEvent::SessionOpened { .. }
            | ShellEvent::SessionReset
            | ShellEvent::WorkspaceOpened(_) => {
                self.live = None;
                self.memory = Fetch::new("/api/memory");
                self.refresh_now();
            }
            // omp may have moved to another model by itself.
            ShellEvent::TurnEnded => self.refresh_now(),
            _ => {}
        }
    }

    /// Tokens in the context window and the window's size, `None` before either is known.
    pub(super) fn context_fill(&self) -> Option<(f64, f64)> {
        // The model's real window over the reported one, which is wrong for gateway models.
        let listed = model_ctx(&self.chip.0)
            .and_then(|w| u32::try_from(w).ok())
            .map(f64::from);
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

/// Sends the read that is owed once none of its own is under way: one in flight is never replaced, and
/// another read that never answers does not hold it back. The first read is [`Fetch::land`]'s.
fn send_owed(owed: &mut bool, read: &mut Fetch, ctx: &AreaCtx<'_>) {
    if *owed && !read.pending() {
        *owed = false;
        if *read.state() != Load::Idle {
            read.reload(ctx);
        }
    }
}

/// The selected model's id, and its name on the chip (`modelLabel`).
fn model_of(read: &Fetch, kept: Option<&ModelConfig>) -> (String, String) {
    let config = match read.state() {
        Load::Failed(_) => kept.cloned().unwrap_or_else(fallback_models),
        _ => data(read)
            .map(ModelConfig::from_json)
            .or_else(|| kept.cloned())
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
fn awaiting(read: &Fetch) -> Awaiting {
    match read.state() {
        Load::Idle | Load::Loading => return Awaiting::Nothing,
        Load::Failed(_) => return Awaiting::Unknown,
        Load::Ready(_) => {}
    }
    // Without the live gate's list nothing here may read as "nothing waiting".
    let Some((d, live)) = data(read).and_then(|d| Some((d, d["live"]["quarantined"].as_array()?)))
    else {
        return Awaiting::Unknown;
    };
    let rows = d["approvals"].as_array().map_or(&[][..], Vec::as_slice);
    let (active, _) = split_reviewed(rows, d["acks"]["artifacts"].as_object(), "artifact_id");
    match live.len() + active.len() {
        0 => Awaiting::Nothing,
        n => Awaiting::Items {
            n,
            blocked: !live.is_empty() || active.iter().any(|a| a["trust_label"] == "quarantined"),
        },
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
    fn another_folder_drops_the_running_turns_figure() {
        let mut f = Frame::default();
        f.on_event(&ShellEvent::of(LiveUsage::new(420_000.0, 1_000_000.0)));
        assert!(f.context_is_live());
        f.on_event(&ShellEvent::WorkspaceOpened("/tmp/other".into()));
        assert!(!f.context_is_live(), "it was the old folder's session");
    }

    #[test]
    fn another_folder_starts_the_context_figure_over() {
        let mut f = Frame {
            live: Some(LiveUsage::new(800_000.0, 1_000_000.0)),
            ..Frame::default()
        };
        assert!(f.context_is_live());
        f.on_event(&ShellEvent::WorkspaceOpened("/w/other".into()));
        assert!(!f.context_is_live());
        assert_eq!(f.context_fill(), None);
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
