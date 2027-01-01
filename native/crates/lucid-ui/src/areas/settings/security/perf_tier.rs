// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the pure half of `desktop/renderer/perf_tier.ts` (P-PERF.2, ADR-0129; P-VIZ.GPU1,
//! ADR-0651; P-VIZ.NOFLASH1): the render tier, the poll backoff, the graph knobs, the node cap and
//! the frame-time governor. The battery and reduced-motion sampler is the host's job.

use std::collections::HashSet;
use std::sync::LazyLock;

use super::gpu_probe::GpuClass;
use crate::areas::UiPrefs;

/// The preference the performance mode is kept under.
const PERF_KEY: &str = "lucid.perfMode";

/// A render tier, weakest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum PerfTier {
    /// Stop discretionary rendering.
    Minimal,
    /// Calm graph, capped nodes.
    Reduced,
    /// Everything.
    Full,
    /// Above full (Visualize only).
    Ultra,
    /// The top (never picked by Auto).
    Cinematic,
}

/// Every tier, weakest first.
pub const PERF_TIERS: [PerfTier; 5] = [
    PerfTier::Minimal,
    PerfTier::Reduced,
    PerfTier::Full,
    PerfTier::Ultra,
    PerfTier::Cinematic,
];

impl PerfTier {
    /// The wire word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Reduced => "reduced",
            Self::Full => "full",
            Self::Ultra => "ultra",
            Self::Cinematic => "cinematic",
        }
    }

    fn idx(self) -> usize {
        PERF_TIERS.iter().position(|t| *t == self).unwrap_or(0)
    }
}

/// `auto` or an explicit tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PerfMode {
    /// Derive from the machine.
    Auto,
    /// The user's choice.
    Fixed(PerfTier),
}

/// Fail-safe normalize of a persisted mode: anything unknown is `Auto`.
pub fn normalize_perf_mode(raw: Option<&str>) -> PerfMode {
    PERF_TIERS
        .iter()
        .find(|t| Some(t.as_str()) == raw)
        .map_or(PerfMode::Auto, |t| PerfMode::Fixed(*t))
}

/// ultra and cinematic read as full outside Visualize.
pub fn base_tier(t: PerfTier) -> PerfTier {
    if matches!(t, PerfTier::Ultra | PerfTier::Cinematic) {
        PerfTier::Full
    } else {
        t
    }
}

/// One tier down (minimal stays).
pub fn step_down_tier(t: PerfTier) -> PerfTier {
    PERF_TIERS[t.idx().saturating_sub(1)]
}

/// `t`, never above `cap`.
pub fn cap_tier(t: PerfTier, cap: Option<PerfTier>) -> PerfTier {
    match cap {
        Some(c) if t > c => c,
        _ => t,
    }
}

/// Whether the machine runs on battery.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Power {
    /// Plugged in, or unknown.
    Ac,
    /// Discharging, with the level when known (0..1).
    Battery(Option<f64>),
}

/// The machine signals.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PerfSignals {
    /// Power.
    pub power: Power,
    /// Logical cores, when known.
    pub cores: Option<f64>,
    /// The OS asks for reduced motion.
    pub reduced_motion: bool,
    /// The GPU class, when known.
    pub gpu: Option<GpuClass>,
}

/// The active tier: an explicit mode wins; Auto degrades only on evidence.
pub fn resolve_tier(mode: PerfMode, s: &PerfSignals) -> PerfTier {
    if let PerfMode::Fixed(t) = mode {
        return t;
    }
    if s.gpu == Some(GpuClass::Software) {
        return PerfTier::Minimal;
    }
    if let Power::Battery(level) = s.power {
        return if level.is_some_and(|l| l <= 0.2) {
            PerfTier::Minimal
        } else {
            PerfTier::Reduced
        };
    }
    if s.cores.is_some_and(|c| c > 0.0 && c <= 4.0) || s.reduced_motion {
        return PerfTier::Reduced;
    }
    if s.gpu == Some(GpuClass::Discrete) {
        PerfTier::Ultra
    } else {
        PerfTier::Full
    }
}

/// The active tier under the performance mode kept in `prefs`. Of the machine signals only the cores are known here.
pub(crate) fn tier_of(prefs: &dyn UiPrefs) -> PerfTier {
    static CORES: LazyLock<Option<f64>> = LazyLock::new(|| {
        let n = std::thread::available_parallelism().ok()?;
        u32::try_from(n.get()).ok().map(f64::from)
    });
    resolve_tier(
        normalize_perf_mode(prefs.get(PERF_KEY).as_deref()),
        &PerfSignals {
            power: Power::Ac,
            cores: *CORES,
            reduced_motion: false,
            gpu: None,
        },
    )
}

/// Frames ignored after a mount (ms).
pub const GOVERNOR_SETTLE_MS: f64 = 2000.0;
/// Busy rendering measured per check (ms).
pub const GOVERNOR_WINDOW_MS: f64 = 3000.0;
/// A frame misses past this many times its budget.
pub const GOVERNOR_SLACK: f64 = 1.75;
/// The check misses past this share of slow frames.
pub const GOVERNOR_MISS_SHARE: f64 = 0.5;
/// Longer gaps are stalls (ms).
pub const GOVERNOR_STALL_MS: f64 = 250.0;
const GOVERNOR_MIN_FRAMES: f64 = 10.0;
/// Missed checks in a row before a miss.
pub const GOVERNOR_MISS_WINDOWS: u32 = 2;
/// Auto steps down at most once in this long (ms).
pub const GOVERNOR_STEP_GAP_MS: f64 = GOVERNOR_SETTLE_MS + 2.0 * GOVERNOR_WINDOW_MS;

/// A governor verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GovernorVerdict {
    /// Still measuring.
    Pending,
    /// The tier holds.
    Ok,
    /// Step down.
    Miss,
}

impl GovernorVerdict {
    /// The wire word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Ok => "ok",
            Self::Miss => "miss",
        }
    }
}

/// A gap too long to be a frame rate.
pub fn is_stall(frame_ms: f64) -> bool {
    frame_ms > GOVERNOR_STALL_MS
}

/// A frame past its budget.
pub fn is_slow_frame(frame_ms: f64, budget_ms: f64) -> bool {
    frame_ms > budget_ms * GOVERNOR_SLACK
}

/// One check's verdict.
pub fn window_verdict(frames: f64, slow: f64, sum_ms: f64) -> GovernorVerdict {
    if sum_ms < GOVERNOR_WINDOW_MS || frames < GOVERNOR_MIN_FRAMES {
        GovernorVerdict::Pending
    } else if slow / frames > GOVERNOR_MISS_SHARE {
        GovernorVerdict::Miss
    } else {
        GovernorVerdict::Ok
    }
}

fn tier_work(t: PerfTier) -> f64 {
    match t {
        PerfTier::Minimal => 0.3,
        PerfTier::Reduced => 0.55,
        PerfTier::Full => 1.0,
        PerfTier::Ultra => 1.7,
        PerfTier::Cinematic => 2.4,
    }
}

/// Where a miss lands: the highest lower tier whose scaled frames fit its budget, else minimal.
pub fn supported_tier(
    current: PerfTier,
    mean_ms: f64,
    budget_ms: impl Fn(PerfTier) -> f64,
) -> PerfTier {
    for i in (1..current.idx()).rev() {
        let t = PERF_TIERS[i];
        if !is_slow_frame(mean_ms * tier_work(t) / tier_work(current), budget_ms(t)) {
            return t;
        }
    }
    PerfTier::Minimal
}

/// Whether Auto may step down at `now` (last step at `last_step_at`).
pub fn may_step_down(now: f64, last_step_at: f64) -> bool {
    now - last_step_at >= GOVERNOR_STEP_GAP_MS
}

/// The governor's counters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GovernorStats {
    /// Verdict.
    pub verdict: GovernorVerdict,
    /// Frames in the current check.
    pub frames: f64,
    /// Mean frame time.
    pub mean_ms: f64,
    /// Slow share.
    pub slow_share: f64,
    /// Last budget.
    pub budget_ms: f64,
}

/// Measures busy frame intervals and gives one verdict per mount (`createFrameGovernor`).
#[derive(Debug, Clone)]
pub struct FrameGovernor {
    verdict: GovernorVerdict,
    settle_until: f64,
    frames: f64,
    slow: f64,
    sum_ms: f64,
    budget: f64,
    missed: u32,
}

impl FrameGovernor {
    /// A governor mounted at `started_at`.
    pub fn new(started_at: f64) -> Self {
        Self {
            verdict: GovernorVerdict::Pending,
            settle_until: started_at + GOVERNOR_SETTLE_MS,
            frames: 0.0,
            slow: 0.0,
            sum_ms: 0.0,
            budget: 0.0,
            missed: 0,
        }
    }

    fn restart(&mut self) {
        self.frames = 0.0;
        self.slow = 0.0;
        self.sum_ms = 0.0;
    }

    /// One busy frame.
    pub fn sample(&mut self, now: f64, frame_ms: f64, budget_ms: f64) -> GovernorVerdict {
        if self.verdict != GovernorVerdict::Pending || now < self.settle_until || frame_ms <= 0.0 {
            return self.verdict;
        }
        if is_stall(frame_ms) {
            self.restart();
            return self.verdict;
        }
        self.frames += 1.0;
        self.sum_ms += frame_ms;
        self.budget = budget_ms;
        if is_slow_frame(frame_ms, budget_ms) {
            self.slow += 1.0;
        }
        match window_verdict(self.frames, self.slow, self.sum_ms) {
            GovernorVerdict::Ok => self.verdict = GovernorVerdict::Ok,
            GovernorVerdict::Miss => {
                self.missed += 1;
                if self.missed >= GOVERNOR_MISS_WINDOWS {
                    self.verdict = GovernorVerdict::Miss;
                } else {
                    self.restart();
                }
            }
            GovernorVerdict::Pending => {}
        }
        self.verdict
    }

    /// The frames from `now` are not representative: re-settle and start the checks over.
    pub fn hold(&mut self, now: f64) {
        if self.verdict != GovernorVerdict::Pending {
            return;
        }
        self.settle_until = self.settle_until.max(now + GOVERNOR_SETTLE_MS);
        self.missed = 0;
        self.restart();
    }

    /// The verdict.
    pub fn verdict(&self) -> GovernorVerdict {
        self.verdict
    }

    /// The counters.
    pub fn stats(&self) -> GovernorStats {
        let f = self.frames;
        GovernorStats {
            verdict: self.verdict,
            frames: f,
            mean_ms: if f > 0.0 { self.sum_ms / f } else { 0.0 },
            slow_share: if f > 0.0 { self.slow / f } else { 0.0 },
            budget_ms: self.budget,
        }
    }
}

/// The window's visibility, for [`poll_delay`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Visibility {
    /// Shown.
    Visible,
    /// Hidden.
    Hidden,
}

/// Poll cadence: battery tiers stretch 4x, a hidden window 4x more.
pub fn poll_delay(base_ms: f64, tier: PerfTier, vis: Visibility) -> f64 {
    base_ms
        * if base_tier(tier) == PerfTier::Full {
            1.0
        } else {
            4.0
        }
        * if vis == Visibility::Hidden { 4.0 } else { 1.0 }
}

/// Graph knobs per tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphTierOpts {
    /// Calm mode.
    pub force_calm: bool,
    /// Force-sim frame budget.
    pub settle_frames: u32,
    /// Node cap.
    pub node_cap: Option<usize>,
}

/// The knobs for `tier`.
pub fn graph_opts(tier: PerfTier) -> GraphTierOpts {
    if base_tier(tier) == PerfTier::Full {
        GraphTierOpts {
            force_calm: false,
            settle_frames: 480,
            node_cap: None,
        }
    } else if tier == PerfTier::Reduced {
        GraphTierOpts {
            force_calm: true,
            settle_frames: 240,
            node_cap: Some(400),
        }
    } else {
        GraphTierOpts {
            force_calm: true,
            settle_frames: 120,
            node_cap: Some(250),
        }
    }
}

/// A graph node (`id`, connection `count`).
#[derive(Debug, Clone, PartialEq)]
pub struct CapNode {
    /// Id.
    pub id: String,
    /// Connections.
    pub count: f64,
}

/// Keeps the `cap` most-connected nodes (stable on ties) and the edges between them; returns the
/// kept node and edge indices and how many nodes were dropped.
pub fn cap_graph(
    nodes: &[CapNode],
    edges: &[(String, String)],
    cap: Option<usize>,
) -> (Vec<usize>, Vec<usize>, usize) {
    let all = || (0..nodes.len()).collect::<Vec<_>>();
    let Some(cap) = cap.filter(|c| nodes.len() > *c) else {
        return (all(), (0..edges.len()).collect(), 0);
    };
    let mut order = all();
    order.sort_by(|a, b| nodes[*b].count.total_cmp(&nodes[*a].count));
    let keep: HashSet<&str> = order[..cap].iter().map(|i| nodes[*i].id.as_str()).collect();
    let kept_nodes = all()
        .into_iter()
        .filter(|i| keep.contains(nodes[*i].id.as_str()))
        .collect();
    let kept_edges = (0..edges.len())
        .filter(|i| keep.contains(edges[*i].0.as_str()) && keep.contains(edges[*i].1.as_str()))
        .collect();
    (kept_nodes, kept_edges, nodes.len() - cap)
}
