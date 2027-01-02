// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What Lucid suggests asking, and how he gets better at it (`desktop/renderer/lucid_recs.ts`,
//! the suggestion wiring of `ask_lucid_panel.ts` and `recSignalsForLucid` in `app.ts`).
//!
//! The pure part builds suggestions from a [`RecContext`], ranks them against a learned
//! [`RecMemory`] and moves that memory on a use or a miss. [`Recs`] is the panel's state: it
//! reads the context from the engine's GET routes, draws the chips above the composer and keeps
//! the memory in egui's persisted memory under [`REC_MEMORY_KEY`].

use std::sync::{Arc, Mutex};

use egui::{Button, Id, RichText, TextStyle, TextWrapMode, Ui, UiBuilder, WidgetText, vec2};
use lucid_ui_kit::widgets::tip_text::tip_value;
use lucid_ui_kit::widgets::tooltip;
use serde_json::{Value as Json, json};

use super::dock::null_overflows;
use crate::areas::{AreaCtx, EngineCall, EngineError};

/// Height of a suggestion chip.
const CHIP_H: f32 = 28.0;

/// Most characters of a chip label.
pub const LABEL_MAX: usize = 46;
/// Chips shown above the composer.
pub const SHOWN: usize = 3;
/// Questions the welcome lists.
pub const WELCOME: usize = 4;
/// Seconds between trail samples (`REC_SAMPLE_MS`).
pub const SAMPLE_S: f64 = 20.0;
/// Surfaces the trail keeps.
pub const TRAIL_MAX: usize = 12;
/// Passed-over ids remembered.
pub const MISSED_IDS_MAX: usize = 40;
/// Storage key of the learned memory (the Electron app's localStorage key).
pub const REC_MEMORY_KEY: &str = "lucid.asklucid.recs.v1";
/// Seconds a set must be on screen before hiding it untouched counts as a miss.
pub const MISS_AFTER_S: f64 = 4.0;
/// Tooltip of the "Something else" chip.
pub const SOMETHING_ELSE_TIP: &str =
    "None of these help. Lucid looks more closely at what is on your screen and tries again.";

/// Lowest learned weight.
pub const WEIGHT_MIN: f64 = 0.4;
/// Highest learned weight.
pub const WEIGHT_MAX: f64 = 1.6;
/// Weight a used kind gains.
pub const WEIGHT_USED: f64 = 0.15;
/// Weight a missed kind loses.
pub const WEIGHT_MISSED: f64 = 0.1;
/// Multiplier of screen, preview and trail suggestions while following closely.
pub const WEIGHT_CLOSE_SCREEN: f64 = 1.8;

/// What a suggestion is about.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecKind {
    /// An agent waits on approval.
    Approval,
    /// An agent failed.
    Failure,
    /// A question from Lucid's last reply.
    Followup,
    /// A surface on the screen.
    Screen,
    /// The Preview panel's page.
    Preview,
    /// The orbit goal.
    Orbit,
    /// The working agents.
    Lane,
    /// The main session.
    Session,
    /// The other sessions.
    Sessions,
    /// The knowledge graph.
    Knowledge,
    /// The surface the user keeps returning to.
    Trail,
    /// A feature not used yet.
    Feature,
}

impl RecKind {
    /// Every kind, in the order of `BASE_PRIORITY`.
    pub const ALL: [Self; 12] = [
        Self::Approval,
        Self::Failure,
        Self::Followup,
        Self::Screen,
        Self::Preview,
        Self::Orbit,
        Self::Lane,
        Self::Session,
        Self::Sessions,
        Self::Knowledge,
        Self::Trail,
        Self::Feature,
    ];

    /// The TS name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approval => "approval",
            Self::Failure => "failure",
            Self::Followup => "followup",
            Self::Screen => "screen",
            Self::Preview => "preview",
            Self::Orbit => "orbit",
            Self::Lane => "lane",
            Self::Session => "session",
            Self::Sessions => "sessions",
            Self::Knowledge => "knowledge",
            Self::Trail => "trail",
            Self::Feature => "feature",
        }
    }

    /// The kind named `s`.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }

    /// How much the kind matters before anything is learned (`BASE_PRIORITY`).
    pub fn base_priority(self) -> f64 {
        match self {
            Self::Approval => 100.0,
            Self::Failure => 90.0,
            Self::Followup => 85.0,
            Self::Screen => 70.0,
            Self::Preview => 65.0,
            Self::Orbit => 60.0,
            Self::Lane => 55.0,
            Self::Session => 50.0,
            Self::Sessions => 42.0,
            Self::Knowledge => 40.0,
            Self::Trail => 38.0,
            Self::Feature => 20.0,
        }
    }

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|k| *k == self)
            .unwrap_or_default()
    }
}

/// One suggestion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rec {
    /// Stable for the same suggestion about the same thing, so a missed one is not shown twice.
    pub id: String,
    /// What it is about.
    pub kind: RecKind,
    /// The chip, one line.
    pub label: String,
    /// What is asked when the chip is pressed.
    pub question: String,
}

/// A fleet agent as the suggestions see it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecLane {
    /// Its name.
    pub name: String,
    /// Its status text.
    pub status: String,
    /// It waits on an approval.
    pub waiting: bool,
}

/// A visible surface (from the screen digest).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecSurface {
    /// What it is ("Settings", "Dialog").
    pub kind: String,
    /// Its title.
    pub title: String,
}

/// The orbit goal.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecOrbit {
    /// Its title.
    pub title: String,
    /// Its status.
    pub status: String,
    /// It is blocked.
    pub blocked: bool,
    /// How many tasks it has.
    pub tasks: usize,
}

/// What the app knows right now (`RecSignals`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecContext {
    /// The visible surfaces, top first.
    pub surfaces: Vec<RecSurface>,
    /// The page showing in the Preview panel.
    pub preview_title: Option<String>,
    /// The fleet agents.
    pub lanes: Vec<RecLane>,
    /// The orbit goal.
    pub orbit: Option<RecOrbit>,
    /// The main session's title.
    pub session_title: String,
    /// A turn is running in the main session.
    pub streaming: bool,
    /// How many other sessions this workspace has.
    pub other_sessions: usize,
    /// The knowledge graph holds something.
    pub knowledge: bool,
}

/// Surfaces that are always there and not worth a suggestion of their own.
const CHROME: [&str; 8] = [
    "Title bar",
    "Status bar",
    "Navigation rail",
    "Sidebar",
    "Chat",
    "Inspector",
    "Menu",
    "Guided tour",
];

fn is_chrome(kind: &str) -> bool {
    CHROME.contains(&kind)
}

/// JS `\s`: Rust's whitespace without U+0085, plus U+FEFF.
fn js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// `text` on one line, cut to `max` UTF-16 units with an ellipsis (`short`).
// quirk: a cut through a surrogate pair keeps a lone surrogate in JS; here it becomes U+FFFD.
pub fn short(text: &str, max: usize) -> String {
    let mut s = String::with_capacity(text.len());
    for word in text.split(js_space).filter(|w| !w.is_empty()) {
        if !s.is_empty() {
            s.push(' ');
        }
        s.push_str(word);
    }
    if s.encode_utf16().count() <= max {
        return s;
    }
    let head: Vec<u16> = s.encode_utf16().take(max.saturating_sub(1)).collect();
    let mut out = String::from_utf16_lossy(&head);
    out.push('\u{2026}');
    out
}

fn slug(text: &str) -> String {
    let mut s = String::new();
    for c in text.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            s.push(c);
        } else if !s.ends_with('-') {
            s.push('-');
        }
    }
    let s = s.strip_prefix('-').unwrap_or(&s);
    let s = s.strip_suffix('-').unwrap_or(s);
    // quirk: cut after trimming, so a slug may end in "-".
    s.chars().take(40).collect()
}

fn failed(status: &str) -> bool {
    let s = status.to_ascii_lowercase();
    ["error", "fail", "dead", "stuck"]
        .iter()
        .any(|w| s.contains(w))
}

fn working(status: &str) -> bool {
    let s = status.to_ascii_lowercase();
    ["work", "busy", "run"].iter().any(|w| s.contains(w))
}

fn rec(kind: RecKind, key: &str, label: &str, question: String) -> Rec {
    Rec {
        id: format!("{}:{}", kind.as_str(), slug(key)),
        kind,
        label: short(label, LABEL_MAX),
        question,
    }
}

fn surface_rec(s: &RecSurface) -> Rec {
    let what = if !s.title.is_empty() && s.title != s.kind {
        format!("{} \"{}\"", s.kind, short(&s.title, 60))
    } else {
        s.kind.clone()
    };
    let label = match (s.kind.as_str(), s.title.as_str()) {
        ("Dialog", "") => "Explain this dialog".to_owned(),
        ("Dialog", title) => format!("Explain: {title}"),
        (kind, _) => format!("Explain: {kind}"),
    };
    rec(
        RecKind::Screen,
        &format!("{} {}", s.kind, s.title),
        &label,
        format!(
            "Explain what I am looking at in the {what}: what it shows, and what I can do here."
        ),
    )
}

/// Every suggestion the context supports, unranked. `close` adds one for each open surface.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the TS signature, candidates(sig, close)"
)]
pub fn candidates(sig: &RecContext, close: bool) -> Vec<Rec> {
    let mut out = Vec::new();
    for l in &sig.lanes {
        let n = &l.name;
        if l.waiting {
            out.push(rec(
                RecKind::Approval,
                n,
                &format!("What is {n} waiting on?"),
                format!("What is agent \"{n}\" waiting for, and should I approve it?"),
            ));
        } else if failed(&l.status) {
            out.push(rec(
                RecKind::Failure,
                n,
                &format!("Why did {n} fail?"),
                format!("Why did agent \"{n}\" fail, and what would you do about it?"),
            ));
        }
    }
    let surfaces = sig.surfaces.iter().filter(|s| !is_chrome(&s.kind));
    let take = if close { usize::MAX } else { 1 };
    out.extend(surfaces.take(take).map(surface_rec));
    if let Some(p) = &sig.preview_title {
        out.push(rec(
            RecKind::Preview,
            p,
            "Review what the preview shows",
            "Look at the page in the Preview panel and tell me what stands out, including any script errors.".to_owned(),
        ));
    }
    if let Some(o) = &sig.orbit {
        let t = &o.title;
        out.push(if o.blocked {
            rec(
                RecKind::Orbit,
                &format!("blocked {t}"),
                "What is blocking the orbit goal?",
                format!(
                    "What is blocking the Fleet Orbit goal \"{t}\", and what would unblock it?"
                ),
            )
        } else {
            rec(
                RecKind::Orbit,
                t,
                "Where does the orbit goal stand?",
                format!(
                    "Where does the Fleet Orbit goal \"{t}\" stand, and which task should move next?"
                ),
            )
        });
    }
    session_recs(sig, &mut out);
    out
}

/// The lane, session, sessions and knowledge suggestions, in the TS order.
fn session_recs(sig: &RecContext, out: &mut Vec<Rec>) {
    let busy = sig.lanes.iter().filter(|l| working(&l.status)).count();
    if busy > 0 {
        let label = if busy == 1 {
            "What is my agent working on?".to_owned()
        } else {
            format!("What are my {busy} agents working on?")
        };
        out.push(rec(
            RecKind::Lane,
            "working",
            &label,
            "What is each working agent doing right now, in one line each?".to_owned(),
        ));
    }
    let t = &sig.session_title;
    if sig.streaming {
        out.push(rec(
            RecKind::Session,
            "streaming",
            "What is the main session doing?",
            "What is the main session working on right now, judging by what is on my screen?"
                .to_owned(),
        ));
    } else if !t.is_empty() {
        out.push(rec(
            RecKind::Session,
            t,
            &format!("Where does \"{t}\" stand?"),
            format!("Summarize where the session \"{t}\" stands and what the next step is."),
        ));
    }
    if sig.other_sessions > 0 {
        out.push(rec(
            RecKind::Sessions,
            "others",
            "Catch me up on my other sessions",
            "Catch me up on my other recent sessions: what each was about and where it stopped."
                .to_owned(),
        ));
    }
    if sig.knowledge {
        out.push(if t.is_empty() {
            rec(
                RecKind::Knowledge,
                "project",
                "What does the knowledge graph hold?",
                "What does the knowledge graph hold about this project?".to_owned(),
            )
        } else {
            rec(
                RecKind::Knowledge,
                t,
                "What does the graph know about this?",
                format!("What does the knowledge graph hold that is relevant to \"{t}\"?"),
            )
        });
    }
}

/// What was learned about the suggestions.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RecMemory {
    /// A multiplier per kind (indexed like [`RecKind::ALL`]), 1 when nothing is learned.
    pub weights: [Option<f64>; 12],
    /// Misses in a row.
    pub misses: u32,
    /// Suggestions passed over during the current run of misses, newest last.
    pub missed_ids: Vec<String>,
}

impl RecMemory {
    /// The learned multiplier of `kind`.
    pub fn weight(&self, kind: RecKind) -> f64 {
        self.weights[kind.index()].unwrap_or(1.0)
    }

    /// The stored text (`JSON.stringify`, weights in [`RecKind::ALL`] order).
    pub fn to_json(&self) -> String {
        let mut w = serde_json::Map::new();
        for k in RecKind::ALL {
            if let Some(v) = self.weights[k.index()] {
                w.insert(k.as_str().to_owned(), json!(v));
            }
        }
        json!({ "weights": w, "misses": self.misses, "missedIds": self.missed_ids }).to_string()
    }
}

/// The memory stored as `text`; anything unreadable is dropped field by field (`parseMemory`).
pub fn parse_memory(text: Option<&str>) -> RecMemory {
    let raw = text.filter(|t| !t.is_empty()).and_then(|t| {
        serde_json::from_str::<Json>(t)
            .or_else(|_| serde_json::from_str::<Json>(&null_overflows(t)))
            .ok()
    });
    let r = raw.as_ref().and_then(Json::as_object);
    let field = |k: &str| r.and_then(|r| r.get(k));
    let mut m = RecMemory::default();
    if let Some(w) = field("weights").and_then(Json::as_object) {
        for k in RecKind::ALL {
            if let Some(v) = w.get(k.as_str()).and_then(Json::as_f64) {
                m.weights[k.index()] = Some(v.clamp(WEIGHT_MIN, WEIGHT_MAX));
            }
        }
    }
    if let Some(v) = field("misses").and_then(Json::as_f64) {
        // `Math.round` rounds halves up; the clamp keeps it in 0..=50.
        let n = (v + 0.5).floor();
        m.misses = (0..50).find(|k| f64::from(*k) >= n).unwrap_or(50);
    }
    if let Some(ids) = field("missedIds").and_then(Json::as_array) {
        let ids: Vec<String> = ids
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        m.missed_ids = ids[ids.len().saturating_sub(MISSED_IDS_MAX)..].to_vec();
    }
    m
}

fn bump(m: &RecMemory, kinds: impl IntoIterator<Item = RecKind>, by: f64) -> [Option<f64>; 12] {
    let mut w = m.weights;
    let mut seen = [false; 12];
    for k in kinds {
        let i = k.index();
        if !std::mem::replace(&mut seen[i], true) {
            w[i] = Some((w[i].unwrap_or(1.0) + by).clamp(WEIGHT_MIN, WEIGHT_MAX));
        }
    }
    w
}

/// The user pressed `used`: its kind gains weight and the run of misses ends (`noteUsed`).
pub fn note_used(m: &RecMemory, used: &Rec) -> RecMemory {
    RecMemory {
        weights: bump(m, [used.kind], WEIGHT_USED),
        misses: 0,
        missed_ids: Vec::new(),
    }
}

/// `shown` was passed over: its kinds lose weight and its suggestions are set aside (`noteMiss`).
pub fn note_miss(m: &RecMemory, shown: &[Rec]) -> RecMemory {
    if shown.is_empty() {
        return m.clone();
    }
    let mut ids: Vec<String> = m
        .missed_ids
        .iter()
        .filter(|id| !shown.iter().any(|s| &s.id == *id))
        .cloned()
        .chain(shown.iter().map(|s| s.id.clone()))
        .collect();
    ids.drain(..ids.len().saturating_sub(MISSED_IDS_MAX));
    RecMemory {
        weights: bump(m, shown.iter().map(|s| s.kind), -WEIGHT_MISSED),
        misses: (m.misses + 1).min(50),
        missed_ids: ids,
    }
}

/// The user typed their own question: the run of misses ends, weights stay (`noteOwnQuestion`).
pub fn note_own_question(m: &RecMemory) -> RecMemory {
    RecMemory {
        weights: m.weights,
        misses: 0,
        missed_ids: Vec::new(),
    }
}

/// How closely Lucid follows the screen.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Follow {
    /// No misses.
    Normal,
    /// One or two misses: every open surface and the trail.
    Close,
    /// Three misses in a row: a feature not tried leads.
    Lost,
}

impl Follow {
    /// The TS name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Close => "close",
            Self::Lost => "lost",
        }
    }
}

/// The follow mode of `m` (`followMode`).
pub fn follow_mode(m: &RecMemory) -> Follow {
    match m.misses {
        0 => Follow::Normal,
        1 | 2 => Follow::Close,
        _ => Follow::Lost,
    }
}

/// `trail` with the surface `kind` the user is on added (`pushTrail`).
pub fn push_trail(trail: &[String], kind: &str) -> Vec<String> {
    let mut t = trail.to_vec();
    if !kind.is_empty() && !is_chrome(kind) {
        t.push(kind.to_owned());
        t.drain(..t.len().saturating_sub(TRAIL_MAX));
    }
    t
}

/// A suggestion about the surface the user keeps returning to, when it is not open (`trailRec`).
pub fn trail_rec(trail: &[String], open: &[RecSurface]) -> Option<Rec> {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for k in trail {
        match counts.iter_mut().find(|(c, _)| c == k) {
            Some((_, n)) => *n += 1,
            None => counts.push((k, 1)),
        }
    }
    let mut best = None;
    let mut most = 1; // at least two visits
    for (k, c) in counts {
        // "Dialog" and "Window" name an unnamed region, not a place to go back to.
        let named = !matches!(k, "Dialog" | "Window");
        if named && c > most && !open.iter().any(|s| s.kind == k) {
            best = Some(k);
            most = c;
        }
    }
    best.map(|b| {
        rec(
            RecKind::Trail,
            b,
            &format!("A walkthrough of {b}?"),
            format!("I keep coming back to the {b}. Walk me through what it is for and the two or three things most worth doing there."),
        )
    })
}

/// Options of [`rank`].
#[derive(Debug, Clone, Copy, Default)]
pub struct RankOptions<'a> {
    /// How many to pick; [`SHOWN`] when None.
    pub max: Option<usize>,
    /// Suggestions that fill the row when the contextual ones run dry.
    pub fallback: &'a [Rec],
    /// The trail of recent surfaces.
    pub trail: Option<&'a [String]>,
}

/// The suggestions to show, best first (`rank`).
pub fn rank(sig: &RecContext, m: &RecMemory, opts: RankOptions<'_>) -> Vec<Rec> {
    let max = opts.max.unwrap_or(SHOWN);
    let mode = follow_mode(m);
    let close = mode != Follow::Normal;
    let mut pool = candidates(sig, close);
    if close {
        pool.extend(opts.trail.and_then(|t| trail_rec(t, &sig.surfaces)));
    }
    let score = |r: &Rec| {
        let boost = close && matches!(r.kind, RecKind::Screen | RecKind::Preview | RecKind::Trail);
        r.kind.base_priority() * m.weight(r.kind) * if boost { WEIGHT_CLOSE_SCREEN } else { 1.0 }
    };
    let missed = |r: &Rec| m.missed_ids.contains(&r.id);
    let mut fresh: Vec<(f64, Rec)> = pool
        .into_iter()
        .filter(|r| !missed(r))
        .map(|r| (score(&r), r))
        .collect();
    // Stable: ties keep their order.
    fresh.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut taken = vec![false; fresh.len()];
    let mut picked: Vec<Rec> = Vec::new();
    let mut kinds = [false; 12];
    for (i, (_, r)) in fresh.iter().enumerate() {
        if picked.len() < max && !kinds[r.kind.index()] {
            picked.push(r.clone());
            kinds[r.kind.index()] = true;
            taken[i] = true;
        }
    }
    for (i, (_, r)) in fresh.iter().enumerate() {
        if picked.len() < max && !taken[i] {
            picked.push(r.clone());
        }
    }
    let extra: Vec<&Rec> = opts
        .fallback
        .iter()
        .filter(|r| !missed(r) && !picked.iter().any(|p| p.id == r.id))
        .collect();
    if mode == Follow::Lost
        && let Some(first) = extra.first()
    {
        picked.insert(0, (*first).clone());
        picked.truncate(max);
        return picked;
    }
    for r in extra {
        if picked.len() < max {
            picked.push(r.clone());
        }
    }
    picked
}

/// Follow-up questions from a reply, as suggestions (`followupRecs`).
pub fn followup_recs(questions: &[String]) -> Vec<Rec> {
    questions
        .iter()
        .map(|q| rec(RecKind::Followup, q, q, q.clone()))
        .collect()
}

/// One question of the welcome: a suggestion, or one of the fixed questions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WelcomeItem {
    /// What the button reads.
    pub text: String,
    /// The suggestion behind it, when it is one.
    pub rec: Option<Rec>,
}

/// The welcome's questions: what is going on first, then the fixed ones, [`WELCOME`] in all
/// (`fillWelcome`).
pub fn welcome_items(recs: &[Rec], fixed: &[&str]) -> Vec<WelcomeItem> {
    let mut out: Vec<WelcomeItem> = recs
        .iter()
        .take(WELCOME)
        .map(|r| WelcomeItem {
            // HTML folds whitespace in a button's text; a lane name or title with a newline
            // would otherwise break the button into two lines.
            text: if r.question.encode_utf16().count() <= 90 {
                short(&r.question, usize::MAX)
            } else {
                r.label.clone()
            },
            rec: Some(r.clone()),
        })
        .collect();
    for s in fixed {
        if out.len() < WELCOME {
            out.push(WelcomeItem {
                text: (*s).to_owned(),
                rec: None,
            });
        }
    }
    out
}

// ── the context from the engine ──────────────────────────────────────────────────────────────

/// The GET routes the context is read from, in the order [`context_from_bodies`] takes them.
pub const CONTEXT_PATHS: [&str; 5] = [
    "/api/fleet/status",
    "/api/fleet/goal",
    "/api/kb/list",
    "/api/sessions",
    "/api/session/busy",
];

/// `getData`: the `data` of a JSON body, else None.
fn data(body: Option<&str>) -> Option<Json> {
    let mut v = serde_json::from_str::<Json>(body?).ok()?;
    Some(v.get_mut("data")?.take()).filter(|d| !d.is_null())
}

fn truthy(v: Option<&Json>) -> bool {
    match v {
        None | Some(Json::Null) => false,
        Some(Json::Bool(b)) => *b,
        Some(Json::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Json::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

fn str_of<'a>(v: &'a Json, k: &str) -> &'a str {
    v.get(k).and_then(Json::as_str).unwrap_or_default()
}

/// The lanes of a `/api/fleet/status` body; None for a `lanes` that is not an array (or holds
/// `null`), and the panel then shows no suggestions.
pub fn lanes_from_fleet(body: Option<&str>) -> Option<Vec<RecLane>> {
    let d = data(body);
    let lanes = match d.as_ref().and_then(|d| d.get("lanes")) {
        None | Some(Json::Null) => return Some(Vec::new()),
        Some(Json::Array(a)) if !a.iter().any(Json::is_null) => a,
        Some(_) => return None,
    };
    let lanes = lanes
        .iter()
        .map(|l| {
            let status = str_of(l, "status").to_owned();
            let name = str_of(l, "name");
            let lower = status.to_ascii_lowercase();
            RecLane {
                name: if name.is_empty() { "an agent" } else { name }.to_owned(),
                waiting: truthy(l.get("pendingApproval"))
                    || lower.contains("approval")
                    || lower.contains("waiting"),
                status,
            }
        })
        .collect();
    Some(lanes)
}

/// The orbit goal of a `/api/fleet/goal` body.
pub fn orbit_from_goal(body: Option<&str>) -> Option<RecOrbit> {
    let d = data(body)?;
    let g = d.get("goal")?;
    let title = g
        .get("title")
        .and_then(Json::as_str)
        .filter(|t| !t.is_empty())?;
    let status = str_of(g, "status");
    Some(RecOrbit {
        title: title.to_owned(),
        status: status.to_owned(),
        blocked: truthy(g.get("blockedReason")) || status == "blocked",
        tasks: g.get("tasks").and_then(Json::as_array).map_or(0, Vec::len),
    })
}

/// Whether a `/api/kb/list` body lists a knowledge graph.
pub fn knowledge_from_kb(body: Option<&str>) -> bool {
    data(body)
        .as_ref()
        .and_then(|d| d.get("kgs"))
        .and_then(Json::as_array)
        .is_some_and(|k| !k.is_empty())
}

/// The context the engine can give, from the bodies of [`CONTEXT_PATHS`] (None: the call failed).
/// Surfaces and the preview are the screen's, not the engine's: they stay empty here. None when
/// the app's reading would throw (see [`lanes_from_fleet`]): no suggestions then.
pub fn context_from_bodies(bodies: [Option<&str>; 5]) -> Option<RecContext> {
    let [fleet, goal, kb, sessions, busy] = bodies;
    let rows = data(sessions)
        .and_then(|mut d| d.get_mut("sessions").map(Json::take))
        .and_then(|s| match s {
            Json::Array(a) => Some(a),
            _ => None,
        })
        .unwrap_or_default();
    let busy = data(busy);
    let main = busy
        .as_ref()
        .and_then(|b| b.get("sessionId"))
        .and_then(Json::as_str)
        .filter(|s| !s.is_empty());
    let active = main.and_then(|id| rows.iter().find(|r| str_of(r, "id") == id));
    Some(RecContext {
        lanes: lanes_from_fleet(fleet)?,
        orbit: orbit_from_goal(goal),
        knowledge: knowledge_from_kb(kb),
        session_title: active
            .map(|r| str_of(r, "title").to_owned())
            .unwrap_or_default(),
        // quirk: the app reads its own chat's streaming flag; here the engine's switch blocker
        // (a turn running in the main session) stands in for it.
        streaming: truthy(busy.as_ref().and_then(|b| b.get("busy"))),
        // The app counts the sidebar's rows less the active one; this counts the listed sessions.
        other_sessions: rows.len() - usize::from(active.is_some()),
        ..RecContext::default()
    })
}

// ── the panel's state ────────────────────────────────────────────────────────────────────────

type Slot = Arc<Mutex<Option<Result<String, EngineError>>>>;

/// Who asked a question.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// The user typed it (or picked a fixed question).
    Own,
    /// A suggestion asked it.
    Rec,
}

/// What the user picked in the chip row.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picked {
    /// A suggestion: ask its question.
    Rec(Rec),
    /// "Something else": the set was a miss.
    SomethingElse,
}

/// The suggestions of the panel: the set on screen, the learned memory and the context reads.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent flags of the TS panel state"
)]
#[derive(Debug, Default)]
pub struct Recs {
    memory: RecMemory,
    loaded: bool,
    dirty: bool,
    shown: Vec<Rec>,
    engaged: bool,
    shown_at: f64,
    now: f64,
    want_refresh: bool,
    fetch: Option<[Slot; 5]>,
    /// The visible surfaces, top first, as the shell's screen digest reads them.
    pub surfaces: Vec<RecSurface>,
    /// The page showing in the Preview panel.
    pub preview_title: Option<String>,
    sampled_at: Option<f64>,
    /// The surfaces sampled while following closely (see [`push_trail`]); cleared on Normal.
    pub trail: Vec<String>,
    /// Features not used yet, as suggestions (the onboarding catalog's).
    pub fallback: Vec<Rec>,
}

impl Recs {
    /// The set on screen.
    pub fn shown(&self) -> &[Rec] {
        &self.shown
    }

    /// The learned memory.
    pub fn memory(&self) -> &RecMemory {
        &self.memory
    }

    /// How closely Lucid follows the screen now.
    pub fn follow(&self) -> Follow {
        follow_mode(&self.memory)
    }

    /// While following closely, notes the surface the user is on every [`SAMPLE_S`] seconds.
    /// The seconds until the next sample, or `None` while not following.
    pub fn sample(&mut self, now: f64) -> Option<f64> {
        if self.follow() == Follow::Normal {
            self.sampled_at = None;
            return None;
        }
        let due = self.sampled_at.map_or(0.0, |at| at + SAMPLE_S - now);
        if due > 0.0 {
            return Some(due);
        }
        self.sampled_at = Some(now);
        let kind = self.surfaces.first().map_or("", |s| s.kind.as_str());
        self.trail = push_trail(&self.trail, kind);
        Some(SAMPLE_S)
    }

    /// Reads a fresh set on the next frame (`refreshRecs`).
    pub fn refresh(&mut self) {
        self.want_refresh = true;
    }

    fn save(&mut self, next: RecMemory) {
        let before = self.follow();
        self.memory = next;
        self.dirty = true;
        if self.follow() == Follow::Normal && before != Follow::Normal {
            self.trail.clear(); // `followScreenForLucid("normal")`
        }
    }

    fn show_set(&mut self, recs: Vec<Rec>) {
        self.shown = recs;
        self.engaged = false;
        self.shown_at = self.now;
    }

    /// The panel was hidden: a set left untouched for [`MISS_AFTER_S`] is a miss (`settleShown`).
    pub fn settle(&mut self) {
        if !self.shown.is_empty() && !self.engaged && self.now - self.shown_at >= MISS_AFTER_S {
            let next = note_miss(&self.memory, &self.shown);
            self.save(next);
        }
        self.engaged = true;
    }

    /// A question went out; `own` when the user typed it rather than pressed a chip.
    pub fn asked(&mut self, own: Asked) {
        if own == Asked::Own {
            let next = note_own_question(&self.memory);
            self.save(next);
        }
        self.engaged = true;
    }

    /// A chip was pressed.
    pub fn used(&mut self, r: &Rec) {
        let next = note_used(&self.memory, r);
        self.save(next);
    }

    /// An answer landed: its follow-ups replace the set, else a fresh one is read.
    pub fn answered(&mut self, followups: &[String]) {
        if followups.is_empty() {
            self.refresh();
        } else {
            self.show_set(followup_recs(followups));
        }
    }

    /// Per frame: loads and saves the memory and lands the context reads.
    ///
    /// # Panics
    ///
    /// When a reply slot's lock was poisoned by a panicking engine callback.
    pub fn tick(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, now: f64) {
        self.now = now;
        if !self.loaded {
            self.loaded = true;
            let text = ui.data_mut(|d| d.get_persisted::<String>(Id::unique(REC_MEMORY_KEY)));
            self.memory = parse_memory(text.as_deref());
            self.want_refresh = true; // the panel's first show (`onShow`)
        }
        self.flush(ui);
        if std::mem::take(&mut self.want_refresh) {
            let slots: [Slot; 5] = Default::default();
            for (path, slot) in CONTEXT_PATHS.iter().zip(&slots) {
                let sink = Arc::clone(slot);
                ctx.engine().call(
                    EngineCall::get(*path),
                    Box::new(move |r| *sink.lock().expect("lock poisoned") = Some(r)),
                );
            }
            self.fetch = Some(slots);
        }
        let Some(slots) = &self.fetch else { return };
        let bodies: Vec<Option<Result<String, EngineError>>> = slots
            .iter()
            .map(|s| s.lock().expect("lock poisoned").clone())
            .collect();
        if bodies.iter().any(Option::is_none) {
            return;
        }
        self.fetch = None;
        let ok = |i: usize| bodies[i].as_ref().and_then(|r| r.as_deref().ok());
        let Some(mut sig) = context_from_bodies([ok(0), ok(1), ok(2), ok(3), ok(4)]) else {
            self.show_set(Vec::new()); // `if (!sig) { showRecs([]); return; }`
            return;
        };
        sig.surfaces.clone_from(&self.surfaces);
        sig.preview_title.clone_from(&self.preview_title);
        let set = rank(
            &sig,
            &self.memory,
            RankOptions {
                max: None,
                fallback: &self.fallback,
                trail: Some(&self.trail),
            },
        );
        self.show_set(set);
    }

    /// Writes changed memory to egui's persisted memory (TS `saveMemory` writes at once). The
    /// window calls this every frame, so a miss noted on hide is kept while the panel is not drawn.
    pub fn flush(&mut self, ui: &Ui) {
        if std::mem::take(&mut self.dirty) {
            let text = self.memory.to_json();
            ui.data_mut(|d| d.insert_persisted(Id::unique(REC_MEMORY_KEY), text));
        }
    }

    /// Whether context reads are still out.
    pub fn is_fetching(&self) -> bool {
        self.fetch.is_some() || self.want_refresh
    }

    /// Draws the chips after "Brief me" in the quick row; `busy` disables asking.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "busy mirrors the panel's own flag"
    )]
    pub fn chips_ui(&mut self, ui: &mut Ui, busy: bool, red: egui::Color32) -> Option<Picked> {
        let mut picked = None;
        let full = ui.available_width().max(1.0);
        let pad = ui.spacing().button_padding.x * 2.0;
        // The row itself places a chip of a known size, on a new row when it does not fit on this one. A
        // nested `Ui` that wraps on its own would let the chips run out of the panel.
        let chip = |ui: &mut Ui, key: &str, text: RichText, tip: &str| {
            let galley = WidgetText::from(text.clone()).into_galley(
                ui,
                Some(TextWrapMode::Extend),
                f32::INFINITY,
                // What a `Button` draws its text with.
                TextStyle::Body,
            );
            let w = (galley.size().x + pad).min(full);
            let (_, rect) = ui.allocate_space(vec2(w, CHIP_H));
            let mut slot = ui.new_child(UiBuilder::new().id_salt(key).max_rect(rect));
            let button = Button::new(text).wrap_mode(TextWrapMode::Truncate);
            tooltip(slot.add_sized(rect.size(), button), tip).clicked()
        };
        for r in &self.shown {
            let mut text = RichText::new(&r.label);
            if matches!(r.kind, RecKind::Approval | RecKind::Failure) {
                text = text.color(red);
            }
            // Keyed by the question, not by position: a set replaced between press and release
            // cannot turn the press into a click on the chip that took its place.
            let hit = chip(ui, &r.question, text, &tip_value(&r.question, None));
            if hit && !busy {
                picked = Some(Picked::Rec(r.clone()));
            }
        }
        if !self.shown.is_empty() {
            let text = RichText::new("Something else");
            if chip(ui, "something-else", text, SOMETHING_ELSE_TIP) {
                picked = Some(Picked::SomethingElse);
            }
        }
        match &picked {
            Some(Picked::Rec(r)) => self.used(r),
            Some(Picked::SomethingElse) => {
                let next = note_miss(&self.memory, &self.shown);
                self.save(next);
                self.refresh();
            }
            None => {}
        }
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surfaces_are_sampled_every_20_s_only_while_following() {
        let mut r = Recs {
            surfaces: vec![RecSurface {
                kind: "Settings".to_owned(),
                title: String::new(),
            }],
            ..Recs::default()
        };
        assert_eq!(r.sample(0.0), None, "not following");
        r.memory.misses = 1;
        assert_eq!(r.sample(1.0), Some(SAMPLE_S));
        assert_eq!(r.sample(11.0), Some(10.0));
        assert_eq!(r.sample(21.0), Some(SAMPLE_S));
        assert_eq!(r.trail, ["Settings", "Settings"]);
    }

    #[test]
    fn short_cuts_utf16_units_with_an_ellipsis() {
        assert_eq!(short("  a \t b\u{feff}c  ", 10), "a b c");
        assert_eq!(short("abcdef", 4), "abc\u{2026}");
        assert_eq!(short("a\u{85}b", 9), "a\u{85}b");
    }

    #[test]
    fn slug_trims_once_then_cuts() {
        assert_eq!(slug("  Hello, World!! "), "hello-world");
        assert_eq!(slug(&"ab ".repeat(20)).len(), 40);
    }
}
