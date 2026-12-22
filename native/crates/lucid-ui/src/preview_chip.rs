// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The one preview chip: its pending registry, wording, and the small motion and geometry decisions.
//!
//! Port of the second half of `desktop/renderer/preview_curtain.ts` (P-PREVIEW.CHIP1). The Agent Worlds
//! placement functions (`nodeOnStage`, `chipStackAt`, `chipCardAt`) are deferred with that area (ADR-R004).
//! The curtain's verdict is in [`crate::preview_curtain`].

/// Panel swing-out duration.
pub const SWING_MS: u64 = 380;

/// A chip is preparing or inviting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChipPhase {
    /// The page loads out of sight.
    Loading,
    /// The page rendered.
    Ready,
}

/// One pending chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurtainEntry {
    /// Preview tab: `agent` or `lane:<id>`. One entry per key.
    pub key: String,
    /// The target.
    pub path: String,
    /// File name or host.
    pub label: String,
    /// Loading or ready.
    pub phase: ChipPhase,
    /// Monotone order stamp.
    pub seq: u64,
    /// Page title.
    pub title: Option<String>,
    /// PNG data URL.
    pub thumb: Option<String>,
}

/// What a ready page brings; an empty string is absent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadyPage {
    /// Page title.
    pub title: String,
    /// PNG data URL.
    pub thumb: String,
}

/// What the single composer chip shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChipView<'a> {
    /// The entry named on the chip.
    pub head: Option<&'a CurtainEntry>,
    /// Other entries behind it.
    pub more: usize,
    /// Ready entries.
    pub ready: usize,
}

/// One chip's state on any surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipState {
    /// Loading or ready.
    pub phase: ChipPhase,
    /// File name or host.
    pub label: String,
    /// The target.
    pub path: String,
    /// Page title.
    pub title: Option<String>,
    /// PNG data URL.
    pub thumb: Option<String>,
    /// Invitations waiting behind this one.
    pub more: usize,
}

/// What a chip says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipText {
    /// Kicker line.
    pub k: &'static str,
    /// Name line.
    pub name: String,
    /// Accessible name.
    pub aria: String,
    /// Tooltip title.
    pub tip_title: &'static str,
    /// Tooltip body.
    pub tip_desc: String,
}

/// The performance tier (`perf_tier.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PerfTier {
    /// Weakest.
    Minimal,
    /// Battery saver.
    Reduced,
    /// Default.
    Full,
    /// Above full; reads as full outside Visualize.
    Ultra,
    /// Above ultra; reads as full outside Visualize.
    Cinematic,
}

/// How much the chip and swing animate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CurtainMotion {
    /// Everything.
    Full,
    /// Shimmer only.
    Calm,
    /// Nothing.
    Still,
}

/// The OS reduced-motion preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MotionPreference {
    /// No preference.
    NoPreference,
    /// Reduce motion.
    Reduce,
}

/// A rectangle in client pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub left: f64,
    /// Top edge.
    pub top: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// Adds or restarts an entry at the front, always `Loading`.
pub fn upsert_curtain(list: &[CurtainEntry], e: CurtainEntry) -> Vec<CurtainEntry> {
    let others: Vec<_> = list.iter().filter(|x| x.key != e.key).cloned().collect();
    let mut out = vec![CurtainEntry {
        phase: ChipPhase::Loading,
        ..e
    }];
    out.extend(others);
    out
}

/// Settles an entry: `Some` keeps it as ready, `None` (blank or error) retires it. A superseded path changes nothing.
pub fn settle_curtain(
    list: &[CurtainEntry],
    key: &str,
    path: &str,
    ready: Option<&ReadyPage>,
) -> Vec<CurtainEntry> {
    if list
        .iter()
        .find(|x| x.key == key)
        .is_none_or(|x| x.path != path)
    {
        return list.to_vec();
    }
    let Some(page) = ready else {
        return drop_curtain(list, key);
    };
    let mut out = list.to_vec();
    for x in out.iter_mut().filter(|x| x.key == key) {
        x.phase = ChipPhase::Ready;
        if !page.title.is_empty() {
            x.title = Some(page.title.clone());
        }
        if !page.thumb.is_empty() {
            x.thumb = Some(page.thumb.clone());
        }
    }
    out
}

/// Removes a tab's entry.
pub fn drop_curtain(list: &[CurtainEntry], key: &str) -> Vec<CurtainEntry> {
    list.iter().filter(|x| x.key != key).cloned().collect()
}

/// The newest ready entry, else the newest loading one.
pub fn chip_view(list: &[CurtainEntry]) -> ChipView<'_> {
    let mut ready = list.iter().filter(|x| x.phase == ChipPhase::Ready);
    let first = ready.next();
    let head = first.or_else(|| list.first());
    ChipView {
        head,
        more: list.len().saturating_sub(1),
        ready: usize::from(first.is_some()) + ready.count(),
    }
}

/// The file name (or host) to name a target by.
pub fn curtain_label(path: &str) -> String {
    let t = path.trim();
    let web = t.split_once("://").filter(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    });
    let Some((scheme, rest)) = web else {
        return t
            .split(['/', '\\'])
            .rfind(|s| !s.is_empty())
            .unwrap_or(t)
            .to_owned();
    };
    // Like `new URL(t).host`, which skips extra slashes before the authority.
    let authority = rest
        .trim_start_matches(['/', '\\'])
        .split(['/', '\\', '?', '#'])
        .next()
        .unwrap_or_default();
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host)
        .to_lowercase();
    let default_port = if scheme.eq_ignore_ascii_case("http") {
        ":80"
    } else {
        ":443"
    };
    let host = host.strip_suffix(default_port).unwrap_or(&host);
    if host.is_empty() { t } else { host }.to_owned()
}

/// How many hidden probe frames may run at once.
pub fn probe_concurrency(tier: PerfTier) -> usize {
    match tier {
        PerfTier::Full | PerfTier::Ultra | PerfTier::Cinematic => 3,
        PerfTier::Reduced => 2,
        PerfTier::Minimal => 1,
    }
}

/// Reduced motion first, then the tier.
pub fn curtain_motion(tier: PerfTier, motion: MotionPreference) -> CurtainMotion {
    match (motion, tier) {
        (MotionPreference::Reduce, _) | (_, PerfTier::Minimal) => CurtainMotion::Still,
        (_, PerfTier::Reduced) => CurtainMotion::Calm,
        _ => CurtainMotion::Full,
    }
}

/// For a new state `v` of a lane chip hidden while it showed `hidden`: what to paint, and whether the hide holds.
pub fn chip_after_hide(
    hidden: Option<&str>,
    v: Option<ChipState>,
) -> (Option<ChipState>, Option<&str>) {
    match (hidden, v) {
        (Some(page), Some(v)) if v.path == page => (None, hidden),
        (_, Some(v)) => (Some(v), None),
        (_, None) => (None, hidden),
    }
}

/// Whose chip a tab key feeds.
pub fn chip_target(key: &str) -> Option<&str> {
    if key == "agent" {
        return Some("main");
    }
    key.strip_prefix("lane:").filter(|id| !id.is_empty())
}

/// The composer chip's state.
pub fn head_chip(list: &[CurtainEntry]) -> Option<ChipState> {
    let ChipView { head, more, .. } = chip_view(list);
    head.map(|e| ChipState {
        phase: e.phase,
        label: e.label.clone(),
        path: e.path.clone(),
        title: e.title.clone().filter(|s| !s.is_empty()),
        thumb: e.thumb.clone().filter(|s| !s.is_empty()),
        more,
    })
}

/// One wording on every surface.
pub fn chip_text(v: &ChipState) -> ChipText {
    let name = v
        .title
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&v.label)
        .to_owned();
    let more = v.more;
    match v.phase {
        ChipPhase::Ready => {
            let (aria_more, tip_more) = if more == 0 {
                (String::new(), String::new())
            } else {
                (
                    format!(", {more} more waiting"),
                    format!(" {more} more waiting."),
                )
            };
            ChipText {
                k: "Preview ready",
                aria: format!("Open the preview of {name}{aria_more}"),
                tip_title: "Open the preview",
                tip_desc: format!(
                    "{name} rendered. Click to swing the Preview panel out on its own tab.{tip_more}"
                ),
                name,
            }
        }
        ChipPhase::Loading => ChipText {
            k: "Preparing preview",
            aria: format!("Preparing a preview of {name}"),
            tip_title: "Preparing a preview",
            tip_desc: format!(
                "{name} is loading out of sight. It appears here only if it renders; a blank or failed page is never shown."
            ),
            name,
        },
    }
}

/// The point of the panel nearest the clicked chip, as `(x, y)` inside the panel.
pub fn swing_origin(chip: Option<Rect>, panel: Rect) -> (f64, f64) {
    let Some(chip) = chip.filter(|_| panel.width > 0.0 && panel.height > 0.0) else {
        return (0.0, 0.0);
    };
    let x = chip.left + chip.width / 2.0 - panel.left;
    let y = chip.top + chip.height / 2.0 - panel.top;
    (
        x.max(0.0).min(panel.width).round(),
        y.max(0.0).min(panel.height).round(),
    )
}
