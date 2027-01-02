// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure half of About, What's new and the update card: version order (`isNewerVersion`), the
//! bundled release notes (`release_notes.ts`), the launch decision (`shouldShowWhatsNew`), the
//! update card's text (`updateCardHtml`) and where the card parks (`place`).

use std::cmp::Ordering;
use std::sync::LazyLock;

use egui::{Rect, Vec2};
use serde_json::Value as Json;

/// The product website (`SITE_URL`), the link About shows.
pub const SITE_URL: &str = "https://lucid-agents.com/";
/// The documentation site root (`DOCS_BASE_URL`, `docs_links.ts`).
pub const DOCS_URL: &str = "https://docs.lucid-agents.com/";
/// Title of the toast after the upgrade popup closes (`WHATS_NEW_HINT`).
pub const WHATS_NEW_HINT_TITLE: &str = "What's new is saved in About";
/// Body of that toast.
pub const WHATS_NEW_HINT_DESC: &str = "Review these notes any time from About > What's new.";

/// The manifest as `release_notes.ts` ships it, exported by `export_about.ts`.
const MANIFEST: &str =
    include_str!("../../../../../../fixtures/lucid-ui/jobs/about/release_notes.json");

/// Which group a highlight sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed HighlightKind union")]
pub enum HighlightKind {
    /// "New features".
    Feature,
    /// "Agent Worlds".
    World,
}

/// One card of a release (`Highlight`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Highlight {
    /// Stable id, unique within its release.
    pub id: String,
    /// Card title.
    pub title: String,
    /// Card body.
    pub body: String,
    /// Bundled image path under `desktop/renderer/`.
    pub image: String,
    /// What the image shows.
    pub alt: String,
    /// Optional page on one of our sites.
    pub learn_more: Option<String>,
    /// Its group.
    pub kind: HighlightKind,
}

/// One release (`ReleaseNotes`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReleaseNotes {
    /// `APP_VERSION` of the release.
    pub version: String,
    /// Release date, YYYY-MM-DD.
    pub date: String,
    /// One-line title.
    pub title: String,
    /// Its cards.
    pub highlights: Vec<Highlight>,
    /// Nothing to show: skipped, recorded as seen.
    pub quiet: bool,
}

fn s(j: &Json, k: &str) -> String {
    j.get(k)
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_owned()
}

impl ReleaseNotes {
    /// Reads one manifest entry.
    pub fn from_json(j: &Json) -> Self {
        let highlights = j
            .get("highlights")
            .and_then(Json::as_array)
            .map(|hs| {
                hs.iter()
                    .map(|h| Highlight {
                        id: s(h, "id"),
                        title: s(h, "title"),
                        body: s(h, "body"),
                        image: s(h, "image"),
                        alt: s(h, "alt"),
                        learn_more: h.get("learnMore").and_then(Json::as_str).map(str::to_owned),
                        kind: if s(h, "kind") == "world" {
                            HighlightKind::World
                        } else {
                            HighlightKind::Feature
                        },
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            version: s(j, "version"),
            date: s(j, "date"),
            title: s(j, "title"),
            highlights,
            quiet: j.get("quiet").and_then(Json::as_bool).unwrap_or(false),
        }
    }

    fn shows(&self) -> bool {
        !self.quiet && !self.highlights.is_empty()
    }
}

/// The bundled manifest (`RELEASE_NOTES`), newest first.
pub fn release_notes() -> &'static [ReleaseNotes] {
    &NOTES
}

static NOTES: LazyLock<Vec<ReleaseNotes>> = LazyLock::new(|| {
    serde_json::from_str::<Json>(MANIFEST)
        .ok()
        .and_then(|j| {
            j.as_array()
                .map(|a| a.iter().map(ReleaseNotes::from_json).collect())
        })
        .unwrap_or_default()
});

/// `v?MAJOR.MINOR.PATCH(-PRE)?` after trimming, or `None`.
fn parse_version(v: &str) -> Option<([u64; 3], &str)> {
    let v = v.trim();
    let v = v.strip_prefix('v').unwrap_or(v);
    let (core, pre) = v.split_once('-').unwrap_or((v, ""));
    if v.contains('-')
        && (pre.is_empty()
            || !pre
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-'))
    {
        return None;
    }
    let mut n = [0_u64; 3];
    let mut parts = core.split('.');
    for slot in &mut n {
        let p = parts.next()?;
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *slot = p.parse().unwrap_or(u64::MAX);
    }
    parts.next().is_none().then_some((n, pre))
}

/// `String.localeCompare(.., { numeric: true })` for prerelease tags: digit runs by value,
/// punctuation before digits before letters, letters case-blind, then lowercase before uppercase.
fn locale_numeric_cmp(a: &str, b: &str) -> Ordering {
    fn chunks(s: &str) -> Vec<&str> {
        let mut out = Vec::new();
        let mut start = 0;
        let b = s.as_bytes();
        for i in 1..=b.len() {
            let split = i == b.len()
                || b[i].is_ascii_digit() != b[i - 1].is_ascii_digit()
                || !b[i].is_ascii_digit();
            if split {
                out.push(&s[start..i]);
                start = i;
            }
        }
        out
    }
    let class = |c: u8| match c {
        b'0'..=b'9' => 1,
        b'a'..=b'z' | b'A'..=b'Z' => 2,
        _ => 0,
    };
    let (ca, cb) = (chunks(a), chunks(b));
    for (x, y) in ca.iter().zip(&cb) {
        let (xb, yb) = (x.as_bytes()[0], y.as_bytes()[0]);
        let ord = if xb.is_ascii_digit() && yb.is_ascii_digit() {
            let (xt, yt) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
            xt.len().cmp(&yt.len()).then_with(|| xt.cmp(yt))
        } else {
            class(xb)
                .cmp(&class(yb))
                .then_with(|| xb.to_ascii_lowercase().cmp(&yb.to_ascii_lowercase()))
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    ca.len().cmp(&cb.len()).then_with(|| {
        // Tertiary: the first case difference, lowercase first. Chunk-wise, so digit runs that
        // differ only in leading zeros stay equal.
        ca.iter()
            .zip(&cb)
            .find(|(x, y)| x != y && x.as_bytes()[0].is_ascii_alphabetic())
            .map_or(Ordering::Equal, |(x, _)| {
                if x.as_bytes()[0].is_ascii_lowercase() {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
            })
    })
}

/// Whether `candidate` is a newer version than `installed` (`isNewerVersion`); unparsable is never newer.
pub fn is_newer_version(candidate: &str, installed: &str) -> bool {
    let (Some((a, ap)), Some((b, bp))) = (parse_version(candidate), parse_version(installed))
    else {
        return false;
    };
    if a != b {
        return a > b;
    }
    if ap == bp {
        return false;
    }
    if ap.is_empty() {
        return true;
    }
    if bp.is_empty() {
        return false;
    }
    locale_numeric_cmp(ap, bp) == Ordering::Greater
}

/// About > What's new (`latestNotes`): the newest release up to `current` with highlights.
pub fn latest_notes<'a>(current: &str, manifest: &'a [ReleaseNotes]) -> Vec<&'a ReleaseNotes> {
    let mut best: Option<&ReleaseNotes> = None;
    for n in manifest
        .iter()
        .filter(|n| n.shows() && !is_newer_version(&n.version, current))
    {
        if best.is_none_or(|b| is_newer_version(&n.version, &b.version)) {
            best = Some(n);
        }
    }
    best.into_iter().collect()
}

/// The releases to show after an upgrade from `seen` to `current` (`notesSince`), newest first.
/// With no `seen`, only `current` itself.
pub fn notes_since<'a>(
    seen: Option<&str>,
    current: &str,
    manifest: &'a [ReleaseNotes],
) -> Vec<&'a ReleaseNotes> {
    let mut out: Vec<&ReleaseNotes> = manifest
        .iter()
        .filter(|n| {
            n.shows()
                && !is_newer_version(&n.version, current)
                && seen.map_or(n.version == current, |s| is_newer_version(&n.version, s))
        })
        .collect();
    out.sort_by(|a, b| {
        if is_newer_version(&a.version, &b.version) {
            Ordering::Less
        } else if is_newer_version(&b.version, &a.version) {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    });
    out
}

/// What the launch knows (`WhatsNewInput`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct WhatsNewInput<'a> {
    /// The version last seen (engine `whatsNewSeen`, else `upgradedFrom`), if known.
    pub seen: Option<&'a str>,
    /// `APP_VERSION`.
    pub current: &'a str,
    /// A fresh install: record silently.
    pub first_run: bool,
    /// Onboarding, the tour or another modal is up: wait.
    pub onboarding_active: bool,
    /// Another launch notice already showed: keep the notes for next launch.
    pub notice_shown_this_launch: bool,
}

impl<'a> WhatsNewInput<'a> {
    /// An input for `current` with nothing seen and nothing in the way.
    pub fn new(current: &'a str) -> Self {
        Self {
            seen: None,
            current,
            first_run: false,
            onboarding_active: false,
            notice_shown_this_launch: false,
        }
    }
}

/// The launch decision (`WhatsNewDecision`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed WhatsNewDecision union")]
pub enum WhatsNewDecision {
    /// Open the popup and record `current`.
    Show,
    /// Record `current` silently.
    Record,
    /// Ask again shortly (app.ts retries after 1.5 s).
    Wait,
    /// Nothing to do this launch.
    None,
}

/// `shouldShowWhatsNew`.
pub fn should_show_whats_new(i: &WhatsNewInput<'_>, manifest: &[ReleaseNotes]) -> WhatsNewDecision {
    if i.first_run {
        return WhatsNewDecision::Record;
    }
    if i.seen
        .is_some_and(|s| !s.is_empty() && !is_newer_version(i.current, s))
    {
        return WhatsNewDecision::None;
    }
    let seen = i.seen.filter(|s| !s.is_empty());
    if notes_since(seen, i.current, manifest).is_empty() {
        return WhatsNewDecision::Record;
    }
    if i.notice_shown_this_launch {
        return WhatsNewDecision::None;
    }
    if i.onboarding_active {
        return WhatsNewDecision::Wait;
    }
    WhatsNewDecision::Show
}

/// Whether a Learn more link may show (`SAFE_LINK`): only our two sites.
pub fn safe_link(url: &str) -> bool {
    url.strip_prefix("https://")
        .map(|r| r.strip_prefix("docs.").unwrap_or(r))
        .is_some_and(|r| r.starts_with("lucid-agents.com/"))
}

/// The card's step (`UpdateCardPhase`), and the one the Rust app adds for installs it cannot replace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[expect(clippy::exhaustive_enums, reason = "the closed UpdateCardPhase union")]
pub enum UpdatePhase {
    /// Downloading.
    Download,
    /// Checking the signature.
    Verify,
    /// Ready to install.
    Ready,
    /// A new version this install does not put in itself; no steps and no bar.
    Available,
}

impl UpdatePhase {
    /// The three steps with their labels, in order (`PHASES`).
    pub const ALL: [(Self, &'static str); 3] = [
        (Self::Download, "Download"),
        (Self::Verify, "Verify"),
        (Self::Ready, "Ready"),
    ];
}

/// One state from the updater (`UpdateCardState`, IPC `lucid:updateCard`). The shell feeds it to
/// [`super::UpdateCard::set_state`]; `None` there hides the card.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct UpdateState {
    /// The step.
    pub phase: UpdatePhase,
    /// The version being installed.
    pub version: String,
    /// Progress, 0 to 1 (clamped when shown).
    pub fraction: f64,
    /// Time left, already worded by main.
    pub eta: Option<String>,
    /// A detail line (lanes running and the like).
    pub detail: Option<String>,
    /// Choice labels; the first is primary, the last is Later.
    pub choices: Vec<String>,
    /// The person asked for this check: only then does the card take focus.
    pub manual: bool,
}

impl UpdateState {
    /// A state with no eta, detail or choices.
    pub fn new(phase: UpdatePhase, version: impl Into<String>, fraction: f64) -> Self {
        Self {
            phase,
            version: version.into(),
            fraction,
            eta: None,
            detail: None,
            choices: Vec::new(),
            manual: false,
        }
    }

    /// Reads the IPC payload; `None` for `null` or a payload with no known phase.
    pub fn from_json(j: &Json) -> Option<Self> {
        let phase = match j.get("phase")?.as_str()? {
            "download" => UpdatePhase::Download,
            "verify" => UpdatePhase::Verify,
            "ready" => UpdatePhase::Ready,
            _ => return None,
        };
        let opt = |k: &str| {
            j.get(k)
                .and_then(Json::as_str)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
        };
        Some(Self {
            phase,
            version: s(j, "version"),
            fraction: j.get("fraction").and_then(Json::as_f64).unwrap_or(0.0),
            eta: opt("eta"),
            detail: opt("detail"),
            choices: j
                .get("choices")
                .and_then(Json::as_array)
                .map(|a| a.iter().map(|c| s(c, "label")).collect())
                .unwrap_or_default(),
            manual: j.get("manual").and_then(Json::as_bool).unwrap_or(false),
        })
    }

    /// The card title.
    pub fn title(&self) -> String {
        match self.phase {
            UpdatePhase::Ready => format!("LUCID {} is ready to install", self.version),
            UpdatePhase::Available => format!("LUCID {} is available", self.version),
            UpdatePhase::Download | UpdatePhase::Verify => {
                format!("Updating to LUCID {}", self.version)
            }
        }
    }

    /// Whole percent, clamped to 0..=100 (`Math.round`). NaN reads as 0.
    pub fn pct(&self) -> u8 {
        let f = if self.fraction.is_nan() {
            0.0
        } else {
            self.fraction.clamp(0.0, 1.0)
        };
        // Clamped to 0..=100 above, so the conversion always succeeds.
        (0..=100_u8)
            .find(|&p| f64::from(p) >= (f * 100.0).round())
            .unwrap_or(100)
    }
}

/// Screen-reader line when an unasked update reaches Ready (`announce`).
pub fn ready_announcement(version: &str) -> String {
    format!("Update {version} ready")
}

/// Gap from the window edge and from each avoided control (`EDGE`).
pub const CARD_EDGE: f32 = 18.0;

/// Where the card parks, as CSS offsets from the window's right or left and bottom edges.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct CardSpot {
    /// Distance from the right edge, when parked from the right.
    pub right: Option<f32>,
    /// Distance from the left edge, when parked from the left.
    pub left: Option<f32>,
    /// Distance from the bottom edge.
    pub bottom: f32,
}

impl CardSpot {
    /// The card's rect in a `view`-sized window for a `card`-sized card.
    pub fn rect(&self, card: Vec2, view: Vec2) -> Rect {
        let left = self
            .left
            .unwrap_or_else(|| view.x - self.right.unwrap_or(0.0) - card.x);
        Rect::from_min_size(egui::pos2(left, view.y - self.bottom - card.y), card)
    }
}

/// `place`: `None` (held) when no spot clears every `avoid` rect (Ask Lucid, the composer, the
/// rail), else the lowest spot, right side first, beside or above each. The open-overlay hold is
/// [`super::UpdateCard::ui_behind_modal`].
pub fn place_card(card: Vec2, view: Vec2, avoid: &[Rect]) -> Option<CardSpot> {
    let avoid: Vec<&Rect> = avoid
        .iter()
        .filter(|a| a.width() > 0.0 && a.height() > 0.0)
        .collect();
    let mut bottoms: Vec<f32> = std::iter::once(CARD_EDGE)
        .chain(avoid.iter().map(|a| view.y - a.top() + CARD_EDGE))
        .collect();
    bottoms.sort_by(f32::total_cmp);
    bottoms.dedup();
    let sides: Vec<(Option<f32>, Option<f32>)> = std::iter::once(CARD_EDGE)
        .chain(avoid.iter().map(|a| view.x - a.left() + CARD_EDGE))
        .map(|r| (Some(r), None))
        .chain(
            std::iter::once(CARD_EDGE)
                .chain(avoid.iter().map(|a| a.right() + CARD_EDGE))
                .map(|l| (None, Some(l))),
        )
        .collect();
    let overlaps = |a: &Rect, b: &Rect| {
        a.left() < b.right() && b.left() < a.right() && a.top() < b.bottom() && b.top() < a.bottom()
    };
    for bottom in bottoms {
        for &(right, left) in &sides {
            let spot = CardSpot {
                right,
                left,
                bottom,
            };
            let b = spot.rect(card, view);
            if b.left() >= 0.0
                && b.top() >= 0.0
                && b.right() <= view.x
                && b.bottom() <= view.y
                && !avoid.iter().any(|a| overlaps(a, &b))
            {
                return Some(spot);
            }
        }
    }
    None
}
