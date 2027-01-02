// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The turn HUD under a reply (app.ts P10.1 `.hud`): an icon, the MM:SS clock, the phase line, the
//! estimated output tokens, the context and cost figure, the Details toggle over the progress strip,
//! and the Check-in card. Times are egui seconds (`ui.input(|i| i.time)`), so tests step them.

use egui::{Align, Layout, Sense, Ui, vec2};
use lucid_ui_kit::look::{look, reduced_motion};
use lucid_ui_kit::paint::{alpha, paint_icon};
use lucid_ui_kit::parts::thread::boxed;
use lucid_ui_kit::type_scale::{CAPTION, LABEL, MICRO, TINY};
use lucid_ui_kit::widgets::format::{fmt_num, fmt_usd};
use lucid_ui_kit::widgets::tooltip;
use serde_json::Value as Json;

use super::events::ChatEvent;
use super::stall::{SlowPending, slow_phase_label};
use super::steps::{ToolCall, describe_tool};
use super::subagent::human_ms;
use super::turn_end::{Remedies, Remedy};
use super::views::common::{
    HUD, PartSize, animate, caps, close_button, named, part_button, text_width,
};
use crate::areas::AreaCtx;

/// The note the Check-in card's button sends into the running turn (app.ts `STATUS_ASK`).
pub const STATUS_ASK: &str = "Please give a brief status update: what is finished, what you are doing now, what remains. Then continue.";

/// app.ts `STREAMING_MS`: a signal this fresh reads "signal just now".
const STREAMING_MS: f64 = 5_000.0;
/// app.ts `QUIET_MS`: from here a silent turn with no open call says "(quiet)".
const QUIET_MS: f64 = 30_000.0;
/// How long the phase crossfade takes, seconds.
const SWAP_S: f64 = 0.18;

/// The coarse kind of a prompt, for the phase lines (app.ts `Intent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Intent {
    /// Build or change code.
    Code,
    /// Fix a failure.
    Debug,
    /// Find something.
    Search,
    /// Tests.
    Test,
    /// Explain something.
    Explain,
    /// Anything else.
    General,
}

/// Which phase a line is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LineKind {
    /// Before anything streams.
    Warm,
    /// While the model reasons.
    Think,
    /// While the answer streams.
    Write,
}

fn is_w(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Where `p` starts in `t` after a JS `\b`; each yields the rest of `t` after the match.
fn starts<'a>(t: &'a str, p: &'a str) -> impl Iterator<Item = &'a str> {
    t.match_indices(p)
        .filter(|(i, _)| t[..*i].chars().next_back().is_none_or(|c| !is_w(c)))
        .map(move |(i, _)| &t[i + p.len()..])
}

/// `\bp\b` in `t`.
fn word(t: &str, p: &str) -> bool {
    starts(t, p).any(|rest| rest.chars().next().is_none_or(|c| !is_w(c)))
}

fn any_word(t: &str, words: &[&str]) -> bool {
    words.iter().any(|w| word(t, w))
}

/// app.ts `classifyIntent`.
#[must_use]
pub fn classify_intent(text: &str) -> Intent {
    let t = text.to_lowercase();
    let t = t.as_str();
    let debug = any_word(
        t,
        &[
            "fix",
            "bug",
            "error",
            "broken",
            "crash",
            "fail",
            "fails",
            "failed",
            "failing",
            "debug",
            "stack trace",
            "stacktrace",
        ],
    ) || [
        "isn't working",
        "isnt working",
        "doesn't work",
        "doesnt work",
    ]
    .iter()
    .any(|p| t.contains(p));
    if debug {
        return Intent::Debug;
    }
    if any_word(
        t,
        &[
            "test", "tests", "jest", "vitest", "pytest", "spec", "coverage",
        ],
    ) {
        return Intent::Test;
    }
    if any_word(t, &["find", "search", "where", "locate", "grep"])
        || t.contains("look for")
        || t.contains("which file")
    {
        return Intent::Search;
    }
    if any_word(
        t,
        &[
            "build",
            "create",
            "make",
            "write",
            "implement",
            "add",
            "code",
            "app",
            "game",
            "function",
            "component",
            "refactor",
            "generate",
            "script",
            "feature",
        ],
    ) {
        return Intent::Code;
    }
    if any_word(
        t,
        &[
            "explain",
            "how",
            "what",
            "why",
            "describe",
            "compare",
            "overview",
            "understand",
        ],
    ) || starts(t, "summar").next().is_some()
        || t.contains("tell me")
    {
        return Intent::Explain;
    }
    Intent::General
}

/// app.ts `PHASE_LINES[kind][intent]`.
fn lines(kind: LineKind, intent: Intent) -> &'static [&'static str] {
    use Intent as I;
    match (kind, intent) {
        (LineKind::Warm, I::Code) => &[
            "Cooking up something great\u{2026}",
            "Spinning up the build\u{2026}",
            "Sketching the approach\u{2026}",
            "Rolling up my sleeves\u{2026}",
        ],
        (LineKind::Warm, I::Debug) => &[
            "Sizing up the problem\u{2026}",
            "Putting on my detective hat\u{2026}",
            "Reading the symptoms\u{2026}",
        ],
        (LineKind::Warm, I::Search) => &[
            "Casing the codebase\u{2026}",
            "Getting my bearings\u{2026}",
            "Lining up the search\u{2026}",
        ],
        (LineKind::Warm, I::Test) => &[
            "Prepping the test bench\u{2026}",
            "Lining up the checks\u{2026}",
            "Warming up the harness\u{2026}",
        ],
        (LineKind::Warm, I::Explain) => &[
            "Gathering my thoughts\u{2026}",
            "Pulling the threads together\u{2026}",
            "Framing the answer\u{2026}",
        ],
        (LineKind::Warm, I::General) => &[
            "Warming up\u{2026}",
            "Getting oriented\u{2026}",
            "On it\u{2026}",
            "Spinning up\u{2026}",
        ],
        (LineKind::Think, I::Code) => &[
            "Thinking through the design\u{2026}",
            "Weighing the approach\u{2026}",
            "Planning the build\u{2026}",
        ],
        (LineKind::Think, I::Debug) => &[
            "Tracing the root cause\u{2026}",
            "Reasoning about the failure\u{2026}",
            "Following the clues\u{2026}",
        ],
        (LineKind::Think, I::Search) => &[
            "Working out where to look\u{2026}",
            "Mapping it out\u{2026}",
            "Narrowing it down\u{2026}",
        ],
        (LineKind::Think, I::Test) => &[
            "Reasoning about edge cases\u{2026}",
            "Planning the checks\u{2026}",
        ],
        (LineKind::Think, I::Explain) => &[
            "Organizing the explanation\u{2026}",
            "Connecting the ideas\u{2026}",
            "Thinking it through\u{2026}",
        ],
        (LineKind::Think, I::General) => &[
            "Thinking it through\u{2026}",
            "Reasoning it out\u{2026}",
            "Mulling it over\u{2026}",
            "Working it out\u{2026}",
        ],
        (LineKind::Write, I::Code) => &[
            "Cooking up something great\u{2026}",
            "Writing the code\u{2026}",
            "Building it out\u{2026}",
            "Wiring it together\u{2026}",
        ],
        (LineKind::Write, I::Debug) => &[
            "Walking through the fix\u{2026}",
            "Writing up the fix\u{2026}",
            "Laying out the solution\u{2026}",
        ],
        (LineKind::Write, I::Search) => &[
            "Writing up what I found\u{2026}",
            "Pulling the findings together\u{2026}",
        ],
        (LineKind::Write, I::Test) => {
            &["Writing the tests\u{2026}", "Laying out the checks\u{2026}"]
        }
        (LineKind::Write, I::Explain) => &[
            "Writing it up\u{2026}",
            "Putting it into words\u{2026}",
            "Composing the answer\u{2026}",
        ],
        (LineKind::Write, I::General) => &[
            "Putting it together\u{2026}",
            "Writing it up\u{2026}",
            "Drafting the reply\u{2026}",
        ],
    }
}

/// One line of `kind` for `intent`. app.ts picks at random; `seed` picks here, so a turn's lines
/// are stable and tests can name them.
#[must_use]
pub fn pick_line(kind: LineKind, intent: Intent, seed: usize) -> &'static str {
    let pool = lines(kind, intent);
    pool.get(seed % pool.len()).copied().unwrap_or_default()
}

/// app.ts `COARSE_KINDS`: ACP kinds that name nothing.
fn coarse(n: &str) -> bool {
    matches!(
        n,
        "edit"
            | "execute"
            | "read"
            | "search"
            | "fetch"
            | "think"
            | "other"
            | "tool"
            | "run"
            | "delete"
            | "move"
    )
}

/// app.ts `phaseForTool`: the category line of a call that does not say what it does.
#[must_use]
pub fn phase_for_tool(name: &str, detail: &str) -> String {
    let n = name.to_lowercase();
    let d = detail.to_lowercase();
    let has = |xs: &[&str]| xs.iter().any(|x| n.contains(x));
    let line = if has(&["read", "grep", "glob", "search", "find", "list"]) || n.starts_with("ls") {
        "Searching the codebase\u{2026}"
    } else if has(&["edit", "write", "notebook", "patch", "apply", "create"]) {
        "Editing files\u{2026}"
    } else if has(&["bash", "shell", "run", "exec", "command"]) {
        if any_word(&d, &["test", "jest", "vitest", "pytest", "build", "tsc"]) {
            "Running tests\u{2026}"
        } else {
            "Running commands\u{2026}"
        }
    } else if has(&["fetch", "web", "http", "browse"]) {
        "Searching the web\u{2026}"
    } else if coarse(&n) || n.is_empty() {
        "Processing\u{2026}"
    } else {
        return format!("Using {name}\u{2026}");
    };
    line.to_owned()
}

/// app.ts `fmtClock`: whole seconds as `MM:SS`.
#[must_use]
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "floored and clamped to 0 first"
)]
pub fn fmt_clock(ms: f64) -> String {
    let s = if ms.is_finite() {
        (ms / 1000.0).floor().max(0.0) as u64
    } else {
        0
    };
    format!("{:02}:{:02}", s / 60, s % 60)
}

/// `estimateTokens` (`harness/metrics/token_speed.ts`): ASCII word runs plus every other
/// non-space UTF-16 unit, as the JS regex `/\w+|[^\s\w]/g` counts them.
#[must_use]
pub fn estimate_tokens(text: &str) -> u64 {
    let mut n = 0u64;
    let mut in_word = false;
    for c in text.chars() {
        if is_w(c) {
            if !in_word {
                n += 1;
            }
            in_word = true;
        } else {
            in_word = false;
            if !c.is_whitespace() {
                n += u64::try_from(c.len_utf16()).unwrap_or(1);
            }
        }
    }
    n
}

/// The parts of the engine's progress view the HUD reads (`turn_progress.ts` `ProgressView`).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Progress {
    /// How long the turn has run.
    pub elapsed_ms: f64,
    /// Since the last streamed event.
    pub last_signal_ms: f64,
    /// Calls settled.
    pub steps_done: usize,
    /// Calls open.
    pub steps_open: usize,
    /// `idle`, `streaming`, `working`, `stuck`, `dead`, ...
    pub state: String,
    /// The liveness pill text.
    pub label: String,
    /// The sentence under it.
    pub detail: String,
    /// The engine can end what the stuck call started.
    pub can_stop_call: bool,
    /// An open call flat this long (shown in the quiet default too).
    pub flat_ms: Option<f64>,
    /// How far along the turn is against the recent ones, in percent.
    pub percent: Option<f64>,
    /// How long those took.
    pub typical_ms: Option<f64>,
    /// It runs longer than they did.
    pub overrun: bool,
}

impl Progress {
    /// Reads the `progress` field of a `progress` event line.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let v: Json = serde_json::from_str(raw).ok()?;
        let p = v.get("progress")?;
        let num = |k: &str| p.get(k).and_then(Json::as_f64).unwrap_or(0.0);
        let l = p.get("liveness");
        let ls = |k: &str| {
            l.and_then(|l| l.get(k))
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        Some(Self {
            elapsed_ms: num("elapsedMs"),
            last_signal_ms: num("lastSignalMs"),
            steps_done: p
                .get("stepsDone")
                .and_then(Json::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0),
            steps_open: p
                .get("stepsOpen")
                .and_then(Json::as_array)
                .map_or(0, Vec::len),
            state: ls("state"),
            label: ls("label"),
            detail: ls("detail"),
            can_stop_call: l.and_then(|l| l.get("canStopCall")).and_then(Json::as_bool)
                == Some(true),
            flat_ms: l.and_then(|l| l.get("flatMs")).and_then(Json::as_f64),
            percent: p["estimate"]["percent"].as_f64(),
            typical_ms: p["estimate"]["typicalMs"].as_f64(),
            overrun: p["estimate"]["overrun"].as_bool().unwrap_or(false),
        })
    }

    fn running(&self) -> bool {
        self.state != "idle" && self.state != "dead"
    }

    /// `agedProgress`: the sample moved on by `age_ms` of local time while the worker runs.
    #[must_use]
    pub fn aged(&self, age_ms: f64) -> Self {
        let mut p = self.clone();
        if p.running() && age_ms.is_finite() && age_ms >= 0.0 {
            p.elapsed_ms += age_ms;
            p.last_signal_ms += age_ms;
        }
        p
    }

    /// `progressLine` with the estimate off: "42 s · step 4".
    #[must_use]
    pub fn line(&self) -> String {
        let steps = self.steps_done + self.steps_open;
        if steps > 0 {
            format!("{} \u{b7} step {steps}", human_ms(self.elapsed_ms))
        } else {
            human_ms(self.elapsed_ms)
        }
    }

    /// `ringView`, the experimental estimate off: the share of the ring that is filled, and its tip.
    #[must_use]
    pub fn ring(&self) -> (Option<f64>, String) {
        let steps = self.steps_done + self.steps_open;
        let step = if steps > 0 {
            format!(", step {steps}")
        } else {
            String::new()
        };
        let so_far = format!("{} so far{step}.", human_ms(self.elapsed_ms));
        let tip = match (self.state.as_str(), self.percent, self.typical_ms) {
            ("dead", ..) => format!(
                "Progress: stopped|The agent process exited; the conversation is kept. {so_far}"
            ),
            ("stuck", ..) => format!(
                "Progress: likely stuck|The running tool call is {}. LUCID will not stop it on its own. {so_far}",
                self.label
            ),
            (_, Some(_), Some(ms)) if self.overrun => format!(
                "Progress: longer than usual|This turn is running longer than your recent turns (typically {}). That is often fine for a bigger task. {so_far}",
                human_ms(ms)
            ),
            (_, Some(p), Some(_)) => format!(
                "Progress: about {p:.0}%|Measured against how long your recent turns took on this machine, so it is a guide, not a promise. {so_far}"
            ),
            _ => {
                return (
                    None,
                    format!(
                        "Progress|Working. This machine has not finished enough turns yet to show how far along a turn is; the ring fills in once it has. {so_far}"
                    ),
                );
            }
        };
        (self.percent, tip)
    }

    /// The age words beside the liveness pill.
    #[must_use]
    pub fn signal(&self) -> String {
        if !self.running() {
            String::new()
        } else if self.last_signal_ms < STREAMING_MS {
            "signal just now".to_owned()
        } else {
            let quiet = if self.last_signal_ms >= QUIET_MS && self.steps_open == 0 {
                " (quiet)"
            } else {
                ""
            };
            format!("last signal {} ago{quiet}", human_ms(self.last_signal_ms))
        }
    }
}

/// Settings, Working status (app.ts `statusDetail()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Detail {
    /// The quiet default: the strip opens only with Details.
    #[default]
    Quiet,
    /// Full detail: the strip stays open, and settled.
    Full,
}

/// What the HUD asks of the area.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum HudAction {
    /// Check-in's "Ask agent for a status update".
    AskStatus,
    /// "Restart agent" on a dead or likely stuck turn.
    Restart,
    /// "Stop command" on a likely stuck tool call.
    StopCall,
}

/// The leading mark of the status strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Running,
    Done,
    Refused,
}

/// One turn's HUD.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent flags of one turn"
)]
pub struct Hud {
    started: f64,
    ended: Option<f64>,
    /// The provider refused the turn: it ended, and it is not done.
    refused: Option<()>,
    phase: String,
    phase_at: f64,
    think_line: &'static str,
    write_line: &'static str,
    saw_tool: bool,
    out_tokens: u64,
    context: f64,
    cost: f64,
    /// The engine's last progress sample and when it came; once set, the strip is in use.
    progress: Option<(Progress, f64)>,
    detail_open: bool,
    detail: Detail,
    pending: Vec<SlowPending>,
    checkin_open: bool,
    /// The card opened on this frame's click, which therefore does not close it.
    checkin_fresh: bool,
    remedies: Remedies,
}

impl Hud {
    /// The HUD of a turn sent with `prompt` at `now`; `seed` picks its phase lines.
    #[must_use]
    pub fn new(prompt: &str, seed: usize, now: f64) -> Self {
        let intent = classify_intent(prompt);
        Self {
            started: now,
            ended: None,
            refused: None,
            phase: pick_line(LineKind::Warm, intent, seed).to_owned(),
            phase_at: f64::NEG_INFINITY,
            think_line: pick_line(LineKind::Think, intent, seed),
            write_line: pick_line(LineKind::Write, intent, seed),
            saw_tool: false,
            out_tokens: 0,
            context: 0.0,
            cost: 0.0,
            progress: None,
            detail_open: false,
            detail: Detail::Quiet,
            pending: Vec::new(),
            checkin_open: false,
            checkin_fresh: false,
            remedies: Remedies::default(),
        }
    }

    /// The startup card's Restart agent is waiting for the engine.
    pub(super) fn restarting(&self) -> bool {
        self.remedies.busy(Remedy::Restart)
    }

    /// Restarts the agent process.
    pub(super) fn restart(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        self.remedies.ask(Remedy::Restart, ctx, now);
    }

    /// Lands the engine's answers to Restart agent and Stop command.
    pub(super) fn poll(&mut self, ctx: &AreaCtx<'_>, now: f64, restarted: Option<&str>) {
        self.remedies.poll(ctx, now, restarted);
    }

    /// Sends what one of the trouble buttons asked for.
    pub(super) fn run(&mut self, action: &HudAction, ctx: &AreaCtx<'_>, now: f64) {
        match action {
            HudAction::Restart => self.restart(ctx, now),
            HudAction::StopCall => self.remedies.ask(Remedy::StopCall, ctx, now),
            HudAction::AskStatus => {}
        }
    }

    /// Applies Settings, Working status.
    pub fn set_detail(&mut self, detail: Detail) {
        self.detail = detail;
    }

    fn full(&self) -> bool {
        self.detail == Detail::Full
    }

    /// The phase line.
    #[must_use]
    pub fn phase(&self) -> &str {
        &self.phase
    }

    /// Open calls the last progress sample counted while the worker runs (app.ts `liveTurn.open`).
    #[must_use]
    pub fn open_calls(&self) -> usize {
        self.progress
            .as_ref()
            .filter(|(p, _)| p.running())
            .map_or(0, |(p, _)| p.steps_open)
    }

    /// The turn settled.
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.ended.is_some()
    }

    /// Milliseconds the turn has run (frozen once settled).
    #[must_use]
    pub fn elapsed_ms(&self, now: f64) -> f64 {
        (self.ended.unwrap_or(now) - self.started) * 1000.0
    }

    /// Moves the clock's start to `started_ms_ago` before `now` (a snapshot's `startedAt`).
    pub fn restart_from(&mut self, started_ms_ago: f64, now: f64) {
        if started_ms_ago.is_finite() && started_ms_ago >= 0.0 {
            self.started = now - started_ms_ago / 1000.0;
        }
    }

    /// app.ts `setPhase`: a change starts the crossfade.
    pub fn set_phase(&mut self, p: impl Into<String>, now: f64) {
        let p = p.into();
        if p != self.phase {
            self.phase = p;
            self.phase_at = now;
        }
    }

    /// Open calls the last `slow` event (or snapshot) named.
    pub fn set_pending(&mut self, pending: Vec<SlowPending>) {
        self.pending = pending;
    }

    /// The HUD's share of one stream event (app.ts `onEvent`).
    pub fn apply(&mut self, e: &ChatEvent, now: f64) {
        if self.ended.is_some() {
            return;
        }
        match e {
            ChatEvent::Token(t) => {
                self.out_tokens += estimate_tokens(t);
                if !self.saw_tool {
                    self.set_phase(self.write_line, now);
                }
            }
            ChatEvent::Thinking(t) => {
                self.out_tokens += estimate_tokens(t);
                if !self.saw_tool {
                    self.set_phase(self.think_line, now);
                }
            }
            ChatEvent::Tool {
                name,
                detail,
                input,
                intent,
                ..
            } => {
                self.saw_tool = true;
                let d = describe_tool(&ToolCall {
                    name,
                    kind: Some(name),
                    title: Some(detail),
                    intent: intent.as_deref(),
                    input: input.as_deref(),
                    path: None,
                });
                let line = if d.informative {
                    d.doing
                } else {
                    phase_for_tool(name, detail)
                };
                self.set_phase(line, now);
            }
            ChatEvent::Subagent { agent, .. } => {
                self.saw_tool = true;
                self.set_phase(format!("Delegating to {agent}\u{2026}"), now);
            }
            ChatEvent::Permission { .. } => self.set_phase("Needs approval", now),
            ChatEvent::Progress(raw) => {
                if let Some(p) = Progress::parse(raw) {
                    self.progress = Some((p, now));
                    // The view after a stop says whether a call can be stopped (`paintProgress`).
                    self.remedies.stopped = false;
                }
            }
            ChatEvent::Waiting(raw) => {
                let v: Json = serde_json::from_str(raw).unwrap_or_default();
                let w = &v["wait"];
                let name = w["on"]["name"].as_str().unwrap_or_default();
                let file = w["file"].as_str().unwrap_or_default();
                self.set_phase(format!("Waiting for {name} to finish with {file}"), now);
            }
            ChatEvent::Usage { used, cost, .. } => {
                self.context = *used;
                self.cost = *cost;
            }
            ChatEvent::Slow { waited_ms, pending } => {
                self.pending = pending
                    .iter()
                    .map(|p| SlowPending {
                        label: p.label.clone(),
                        elapsed_ms: p.elapsed_ms,
                    })
                    .collect();
                self.set_phase(slow_phase_label(*waited_ms, &self.pending), now);
            }
            ChatEvent::Health { action, .. } => self.set_phase(
                if action == "recover" {
                    "Recovering the session"
                } else {
                    "Checking on the session"
                },
                now,
            ),
            ChatEvent::Connection { message, .. } => self.set_phase(message.clone(), now),
            ChatEvent::NoResponse { .. } => self.set_phase("", now),
            _ => {}
        }
    }

    /// app.ts `finishHud`: the clock stops, the phase reads Done, the strip settles.
    pub fn finish(&mut self, now: f64) {
        if self.ended.is_some() {
            return;
        }
        self.set_phase("Done", now);
        self.ended = Some(now);
        self.detail_open = false;
    }

    /// The turn that just finished was refused by the provider: the strip says so.
    pub fn refuse(&mut self, now: f64) {
        self.set_phase("Refused", now);
        self.refused = Some(());
    }

    /// Context tokens, output tokens and the cost in dollars, as last reported.
    pub(super) fn usage(&self) -> (f64, u64, f64) {
        (self.context, self.out_tokens, self.cost)
    }

    /// `· N tokens out`, empty before the first token.
    #[must_use]
    pub fn tokens_text(&self) -> String {
        if self.out_tokens > 0 {
            #[expect(
                clippy::as_conversions,
                clippy::cast_precision_loss,
                reason = "a token count stays far below 2^52"
            )]
            let n = self.out_tokens as f64;
            format!("\u{b7} {} tokens out", fmt_num(n))
        } else {
            String::new()
        }
    }

    /// `· N context · ~$X.XX`, empty until a usage event.
    #[must_use]
    pub fn meta_text(&self) -> String {
        if self.context > 0.0 {
            format!(
                "\u{b7} {} context \u{b7} ~{}",
                fmt_num(self.context),
                fmt_usd(self.cost)
            )
        } else {
            String::new()
        }
    }

    /// The strip shows (app.ts `syncStrip`).
    fn strip_open(&self) -> bool {
        self.progress.is_some() && (self.full() || self.detail_open)
    }

    /// The Details toggle shows.
    fn details_shown(&self) -> bool {
        self.progress.is_some() && !self.full() && self.ended.is_none()
    }

    /// The liveness words the Check-in card adds (quiet default: only dead, stuck or flat).
    fn alive(&self) -> String {
        match &self.progress {
            Some((p, _))
                if self.full()
                    || p.state == "dead"
                    || p.state == "stuck"
                    || p.flat_ms.is_some() =>
            {
                p.label.clone()
            }
            _ => String::new(),
        }
    }

    /// The strip's lines: progress line, then liveness pill and signal.
    #[must_use]
    pub fn strip_lines(&self, now: f64) -> Option<(String, String)> {
        let settled_full = self.full() && self.ended.is_some() && self.progress.is_some();
        if !self.strip_open() && !settled_full {
            return None;
        }
        if let Some(end) = self.ended {
            return Some((
                format!("done in {}", human_ms((end - self.started) * 1000.0)),
                "done".to_owned(),
            ));
        }
        let (p, at) = self.progress.as_ref()?;
        let p = p.aged((now - at) * 1000.0);
        let signal = p.signal();
        let alive = if signal.is_empty() {
            p.label.clone()
        } else {
            format!("{} \u{b7} {signal}", p.label)
        };
        Some((p.line(), alive))
    }

    /// The Check-in card's lines; `staged` is the count of prompts staged behind the turn.
    #[must_use]
    pub fn checkin_lines(&self, now: f64, staged: usize) -> Vec<String> {
        let mut out = vec![if self.ended.is_none() {
            format!("Elapsed: {}", fmt_clock(self.elapsed_ms(now)))
        } else {
            "The turn has ended.".to_owned()
        }];
        let alive = self.alive();
        let now_line = if self.phase.is_empty() {
            "Now: warming up".to_owned()
        } else {
            format!("Now: {}", self.phase)
        };
        out.push(if alive.is_empty() {
            now_line
        } else {
            format!("{now_line} ({alive})")
        });
        if self.pending.is_empty() {
            out.push("No slow tool calls reported yet.".to_owned());
        } else {
            out.push("Waiting on:".to_owned());
            out.extend(
                self.pending
                    .iter()
                    .map(|p| format!("{} \u{b7} {}", p.label, fmt_clock(p.elapsed_ms))),
            );
        }
        out.push(format!("Staged prompts: {staged}"));
        out
    }

    /// Draws the HUD line, the strip and the Check-in card. Ticks once a second while running.
    pub fn ui(&mut self, ui: &mut Ui, staged: usize) -> Option<HudAction> {
        let now = ui.input(|i| i.time);
        let running = self.ended.is_none();
        if running {
            let ms = self.elapsed_ms(now);
            let to_next = 1.0 - (ms / 1000.0).fract();
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(to_next.max(0.05)));
        }
        let swap = ((now - self.phase_at) / SWAP_S).clamp(0.0, 1.0);
        if swap < 1.0 {
            animate(
                ui,
                egui::Rect::from_min_size(ui.cursor().min, vec2(1.0, 20.0)),
                0,
            );
        }
        self.line_ui(ui, now, swap);
        let mut act = if let Some((line, alive)) = self.strip_lines(now) {
            self.strip_ui(ui, &line, &alive, now);
            self.trouble_buttons(ui)
        } else {
            self.trouble_row(ui)
        };
        if self.checkin_open {
            ui.add_space(12.0);
            act = self.checkin_ui(ui, now, staged).or(act);
        }
        act
    }

    /// What is wrong, if the user can act on it: a gone agent process, or (while the turn runs) a
    /// tool call marked likely stuck.
    fn trouble(&self) -> Option<&Progress> {
        let (p, _) = self.progress.as_ref()?;
        match p.state.as_str() {
            "dead" => Some(p),
            "stuck" if self.ended.is_none() => Some(p),
            _ => None,
        }
    }

    /// Stop command (a stuck call the engine can end) and Restart agent.
    fn trouble_buttons(&self, ui: &mut Ui) -> Option<HudAction> {
        let p = self.trouble()?;
        let stop = p.state == "stuck" && p.can_stop_call && !self.remedies.stopped;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            self.remedy_buttons(ui, stop)
        })
        .inner
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "whether Stop command shows"
    )]
    fn remedy_buttons(&self, ui: &mut Ui, stop: bool) -> Option<HudAction> {
        let l = look(ui.ctx());
        let mut act = None;
        let button = |ui: &mut Ui, busy: bool, label: &str, tip: &str| {
            ui.add_enabled_ui(!busy, |ui| {
                let r = part_button(ui, &l.button, None, label, PartSize::Fit);
                if tip.is_empty() {
                    r.clicked()
                } else {
                    tooltip(r, tip).clicked()
                }
            })
            .inner
        };
        if stop {
            let busy = self.remedies.busy(Remedy::StopCall);
            let label = if busy {
                "Stopping\u{2026}"
            } else {
                "Stop command"
            };
            let tip = "Stop command|Ends only the processes this tool call started. The agent is told why and continues; the turn keeps running.";
            if button(ui, busy, label, tip) {
                act = Some(HudAction::StopCall);
            }
        }
        let busy = self.restarting();
        let label = if busy {
            "Restarting\u{2026}"
        } else {
            "Restart agent"
        };
        if button(ui, busy, label, "") {
            act = Some(HudAction::Restart);
        }
        act
    }

    /// `.hud-dead`: the quiet line that stands in for the strip while it is closed.
    fn trouble_row(&self, ui: &mut Ui) -> Option<HudAction> {
        let p = self.trouble()?;
        let stuck = p.state == "stuck";
        let note = if stuck {
            format!(
                "The running tool call is {}. It may be waiting on something that will never answer.",
                p.label
            )
        } else {
            "The agent process exited. Restart it here; the conversation is kept.".to_owned()
        };
        let stop = stuck && p.can_stop_call && !self.remedies.stopped;
        let l = look(ui.ctx());
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(alpha(l.red, 0.08))
            .stroke(egui::Stroke::new(1.0, alpha(l.red, 0.45)))
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let buttons = if stop { 220.0 } else { 110.0 };
                    let room = (ui.available_width() - buttons).max(40.0);
                    let g = CAPTION.one_line(ui.ctx(), &note, l.red_txt, room);
                    let (rect, r) = ui.allocate_exact_size(g.size(), Sense::hover());
                    named(&r, egui::Role::Label, &note);
                    ui.painter().galley(rect.min, g, l.red_txt);
                    let _ = tooltip(r, if stuck { &p.detail } else { &note });
                    self.remedy_buttons(ui, stop)
                })
                .inner
            })
            .inner
    }

    /// `.hud`: glyph, clock, phase, tokens, context and, while the turn runs, Details and Check in, in one
    /// line from the left. Only the phase gives way in a narrow window.
    #[expect(
        clippy::too_many_lines,
        reason = "one line, measured and then drawn left to right"
    )]
    fn line_ui(&mut self, ui: &mut Ui, now: f64, swap: f64) {
        const GAP: f32 = 6.0;
        let l = look(ui.ctx());
        let running = self.ended.is_none();
        ui.spacing_mut().item_spacing.x = GAP;
        let clock = fmt_clock(self.elapsed_ms(now));
        let details = if self.detail_open {
            "Hide details"
        } else {
            "Details"
        };
        let out_ink = if running { l.accent_2 } else { l.txt_2 };
        let facts = [(self.tokens_text(), out_ink), (self.meta_text(), l.txt_2)];
        let words = |ui: &Ui, t: &str| text_width(ui, HUD, t);
        // `.hud-more`, `.hud-checkin`: the same quiet pill, in the line's mono.
        let mut push = l.queued_push.clone();
        push.text = push.text.mono();
        push.pad.left = 8.0;
        push.pad.right = 8.0;
        let push = &push;
        let pill = |ui: &mut Ui, label: &str, tip: &str| {
            let b = part_button(ui, push, None, label, PartSize::Fit);
            tooltip(b, tip).clicked()
        };
        let button_w =
            |ui: &Ui, t: &str| text_width(ui, push.text, t) + push.margin().sum().x + 2.0 * GAP;
        let mut facts_w = 12.0 + GAP + words(ui, &clock) + GAP + words(ui, "\u{b7}") + GAP;
        for (t, _) in facts.iter().filter(|(t, _)| !t.is_empty()) {
            facts_w += words(ui, t) + GAP;
        }
        let ring = self
            .progress
            .as_ref()
            .filter(|_| running)
            .map(|(p, at)| p.aged((now - at) * 1000.0));
        let mut tools_w = 0.0;
        if running {
            tools_w += button_w(ui, "Check in");
        }
        if self.details_shown() {
            tools_w += button_w(ui, details);
        }
        if ring.is_some() {
            tools_w += RING + 8.0 + GAP;
        }
        let room = ui.available_width();
        let phase_w = words(ui, &self.phase).ceil();
        // The phase gives way first; once little of it would be left, the buttons take a line of their own.
        let one_line = room - facts_w - tools_w - GAP >= phase_w.min(PHASE_MIN);
        let taken = if one_line { facts_w + tools_w } else { facts_w };
        let h = if running { 18.0 } else { 12.0 };
        let phase = self.phase.clone();
        let done = self.ended.is_some();
        let refused = self.refused;
        let mut tools = |ui: &mut Ui, first: f32| {
            ui.add_space(first);
            if self.details_shown()
                && pill(
                    ui,
                    details,
                    "Details|How far along the turn is, whether the agent is alive, and who else is working in this folder",
                )
            {
                self.detail_open = !self.detail_open;
            }
            if running {
                ui.add_space(if self.details_shown() { GAP } else { 0.0 });
                if pill(
                    ui,
                    "Check in",
                    "Check in|A quick status card: elapsed time, current phase, pending work, staged prompts",
                ) {
                    self.checkin_open = !self.checkin_open;
                    self.checkin_fresh = self.checkin_open;
                }
            }
            if let Some(p) = &ring {
                ui.add_space(8.0);
                ring_ui(ui, p);
            }
        };
        let line = Layout::left_to_right(Align::Center);
        ui.allocate_ui_with_layout(vec2(room, h), line, |ui| {
            let mark = match (done, refused) {
                (_, Some(())) => Mark::Refused,
                (true, None) => Mark::Done,
                (false, None) => Mark::Running,
            };
            Self::status_icon(ui, mark);
            HUD.line_label(ui, &clock, l.txt_2);
            HUD.line_label(ui, "\u{b7}", alpha(l.txt_2, 0.6));
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                reason = "an opacity in 0..=1"
            )]
            let ink = l.txt_2.gamma_multiply(swap as f32);
            if !phase.is_empty() {
                // "Refused" is the outcome: it keeps its width, the counters after it give way.
                let w = if refused.is_some() {
                    phase_w
                } else {
                    phase_w.min((room - taken - GAP).max(30.0))
                };
                ui.allocate_ui_with_layout(vec2(w, h), line, |ui| {
                    ui.set_min_width(w);
                    HUD.line_label(ui, &phase, ink);
                });
            }
            for (t, ink) in facts.iter().filter(|(t, _)| !t.is_empty()) {
                HUD.line_label(ui, t, *ink);
            }
            if one_line {
                tools(ui, GAP);
            }
        });
        if !one_line {
            ui.add_space(6.0);
            ui.allocate_ui_with_layout(vec2(room, h), line, |ui| tools(ui, 0.0));
        }
    }

    /// `.hud-progress`: the bar, the progress line, the liveness pill and the age of the last signal.
    fn strip_ui(&self, ui: &mut Ui, line: &str, alive: &str, now: f64) {
        let l = look(ui.ctx());
        ui.add_space(6.0);
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 3.0), Sense::hover());
        ui.painter().rect_filled(bar, 2.0, alpha(l.tint, 0.08));
        let fill = if self.ended.is_some() {
            bar
        } else {
            // No estimate is shown by default, so the bar only says that it runs (`barSlide`).
            let t = if reduced_motion(ui.ctx()) {
                0.0
            } else {
                #[expect(
                    clippy::as_conversions,
                    clippy::cast_possible_truncation,
                    reason = "a share of the slide, 0 to 1"
                )]
                let t = (now / 1.6).fract() as f32;
                animate(ui, bar, 40);
                t
            };
            let w = bar.width() * 0.3;
            let x = bar.left() + w * (-1.0 + 4.4 * t);
            egui::Rect::from_min_size(egui::pos2(x, bar.top()), vec2(w, 3.0)).intersect(bar)
        };
        if fill.is_positive() {
            ui.painter().rect_filled(fill, 2.0, l.accent_2);
        }
        ui.add_space(4.0);
        CAPTION.line(1.68).mono().line_label(ui, line, l.txt_3);
        ui.add_space(3.0);
        let state = self
            .progress
            .as_ref()
            .map_or("idle", |(p, _)| p.state.as_str());
        let (ink, tone, fill, edge) = match state {
            _ if self.ended.is_some() => (l.txt_2, l.tint, 0.06, 0.0),
            "streaming" | "working" => (l.green_txt, l.green, 0.12, 0.35),
            "thinking" | "quiet" | "probing" | "recovering" | "waiting" => {
                (l.amber_txt, l.amber, 0.12, 0.4)
            }
            "dead" | "stuck" => (l.red_txt, l.red, 0.14, 0.5),
            _ => (l.txt_2, l.tint, 0.06, 0.0),
        };
        let style = MICRO.line(1.68).mono();
        let g = style.one_line(ui.ctx(), alive, ink, ui.available_width() - 16.0);
        let (rect, r) = ui.allocate_exact_size(g.size() + vec2(16.0, 4.0), Sense::hover());
        named(&r, egui::Role::Label, alive);
        let edge = if edge > 0.0 {
            alpha(tone, edge)
        } else {
            l.line_soft
        };
        ui.painter().rect(
            rect,
            9.0,
            alpha(tone, fill),
            egui::Stroke::new(1.0, edge),
            egui::StrokeKind::Inside,
        );
        ui.painter().galley(rect.min + vec2(8.0, 2.0), g, ink);
    }

    /// The leading mark: a breathing bolt while the turn runs, a check once settled.
    fn status_icon(ui: &mut Ui, mark: Mark) {
        let (rect, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
        let l = look(ui.ctx());
        match mark {
            Mark::Done => {
                paint_icon(ui.painter(), rect, "check", l.green);
                return;
            }
            Mark::Refused => {
                paint_icon(ui.painter(), rect, "alertBadge", l.red);
                return;
            }
            Mark::Running => {}
        }
        let share = if reduced_motion(ui.ctx()) {
            1.0
        } else {
            animate(ui, rect, 60);
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                reason = "a share of the pulse, 0 to 1"
            )]
            let t = (ui.input(|i| i.time) / 1.5).fract() as f32;
            0.7 + 0.3 * (t * std::f32::consts::TAU).cos()
        };
        paint_icon(ui.painter(), rect, "bolt", alpha(l.accent_2, share));
    }

    /// `.checkin-card`.
    fn checkin_ui(&mut self, ui: &mut Ui, now: f64, staged: usize) -> Option<HudAction> {
        // A menu over the card takes Esc first.
        if !egui::Popup::is_any_open(ui.ctx())
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.checkin_open = false;
            return None;
        }
        let mut act = None;
        let l = look(ui.ctx());
        let title = TINY.weight(700.0).spacing(0.6).upper();
        let lines = self.checkin_lines(now, staged);
        let most = (ui.available_width() - l.checkin.margin().sum().x).min(420.0);
        let width = lines
            .iter()
            .map(|t| text_width(ui, LABEL, t))
            .fold(254.0, f32::max)
            .min(most);
        let card = ui.scope(|ui| {
            boxed(ui, &l.checkin, None, |ui| {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    caps(ui, title, "Check-in", l.txt_4);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if close_button(ui, "Close") {
                            self.checkin_open = false;
                        }
                    });
                });
                ui.add_space(4.0);
                for t in &lines {
                    ui.add_space(1.0);
                    LABEL.line_label(ui, t, l.txt_2);
                    ui.add_space(1.0);
                }
                ui.add_space(6.0);
                let ask = "Ask agent for a status update";
                if part_button(ui, &l.button, Some(("send", 11.0)), ask, PartSize::Fit).clicked() {
                    self.checkin_open = false;
                    act = Some(HudAction::AskStatus);
                }
            });
        });
        // app.ts `checkinAway`: a click elsewhere closes the card. The Check in button toggles it.
        let away = ui.input(|i| {
            i.pointer.any_click()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !card.response.rect.contains(p))
        });
        if away && !std::mem::take(&mut self.checkin_fresh) {
            self.checkin_open = false;
        }
        act
    }
}

/// The least of the phase worth keeping on one line with the buttons.
const PHASE_MIN: f32 = 120.0;
/// `.hud-ring svg`: 15px of a 22-unit box.
const RING: f32 = 15.0;

/// `.hud-ring`: how far along the turn is, once this machine knows how long turns take.
fn ring_ui(ui: &mut Ui, p: &Progress) {
    let l = look(ui.ctx());
    let (share, tip) = p.ring();
    let (rect, r) = ui.allocate_exact_size(vec2(RING, RING), Sense::hover());
    let unit = RING / 22.0;
    let bad = matches!(p.state.as_str(), "dead" | "stuck");
    let line = |c| egui::Stroke::new(2.6 * unit, c);
    let paint = ui.painter();
    let (track, arc) = if bad {
        (l.red, l.red)
    } else {
        (l.line_strong, l.green)
    };
    paint.circle_stroke(rect.center(), 8.0 * unit, line(track));
    if let Some(pct) = share {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "a percentage"
        )]
        let end = (pct.clamp(0.0, 100.0) / 100.0) as f32 * std::f32::consts::TAU;
        let points = (0..=24_u8)
            .map(|i| {
                let a = end * f32::from(i) / 24.0 - std::f32::consts::FRAC_PI_2;
                rect.center() + vec2(a.cos(), a.sin()) * 8.0 * unit
            })
            .collect::<Vec<_>>();
        paint.add(egui::Shape::line(points, line(arc)));
    }
    let _ = tooltip(r, &tip);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intents_match_app_ts() {
        assert_eq!(classify_intent("Fix the crash"), Intent::Debug);
        assert_eq!(classify_intent("it doesn't work"), Intent::Debug);
        assert_eq!(classify_intent("run the vitest suite"), Intent::Test);
        assert_eq!(classify_intent("which file has main"), Intent::Search);
        assert_eq!(classify_intent("Build a game"), Intent::Code);
        assert_eq!(classify_intent("Summarize this"), Intent::Explain);
        assert_eq!(classify_intent("prefix suffix"), Intent::General);
        assert_eq!(classify_intent("hello"), Intent::General);
    }

    #[test]
    fn the_next_progress_view_decides_about_stop_command_again() {
        let stuck = ChatEvent::parse(
            r#"{"type":"progress","progress":{"elapsedMs":4000,"lastSignalMs":1000,"stepsDone":0,"stepsOpen":[],"liveness":{"state":"stuck","label":"quiet for 5 m","detail":"d","canStopCall":true}}}"#,
        )
        .expect("progress");
        let mut h = Hud::new("hi", 0, 0.0);
        h.apply(&stuck, 1.0);
        h.remedies.stopped = true;
        h.apply(&stuck, 2.0);
        assert!(!h.remedies.stopped, "another call of the turn got stuck");
    }

    #[test]
    fn phase_and_figures() {
        assert_eq!(phase_for_tool("bash", "npm test"), "Running tests\u{2026}");
        assert_eq!(phase_for_tool("Read", ""), "Searching the codebase\u{2026}");
        assert_eq!(phase_for_tool("other", ""), "Processing\u{2026}");
        assert_eq!(phase_for_tool("kg", ""), "Using kg\u{2026}");
        assert_eq!(fmt_clock(65_999.0), "01:05");
        assert_eq!(fmt_clock(-5.0), "00:00");
        assert_eq!(estimate_tokens("Hello, world! \u{1F600}"), 6);
        let mut h = Hud::new("hi", 0, 0.0);
        h.apply(&ChatEvent::Token("one two".into()), 0.5);
        h.apply(
            &ChatEvent::Usage {
                used: 12_345.0,
                size: 200_000.0,
                cost: 0.125,
            },
            0.5,
        );
        assert_eq!(h.tokens_text(), "\u{b7} 2 tokens out");
        assert_eq!(h.meta_text(), "\u{b7} 12.3k context \u{b7} ~$0.13");
        assert_eq!(h.phase(), "Putting it together\u{2026}");
        h.apply(
            &ChatEvent::parse(r#"{"type":"health","action":"recover","reason":""}"#)
                .expect("health"),
            1.0,
        );
        assert_eq!(h.phase(), "Recovering the session");
        h.apply(
            &ChatEvent::parse(r#"{"type":"tool","name":"bash","detail":"npm test"}"#)
                .expect("tool"),
            1.0,
        );
        assert_eq!(
            h.phase(),
            "npm test",
            "an informative title is the doing line"
        );
    }

    #[test]
    fn checkin_counts_staged_and_consumes_esc() {
        let mut h = Hud::new("x", 0, 0.0);
        assert_eq!(
            h.checkin_lines(0.0, 2).last().map(String::as_str),
            Some("Staged prompts: 2")
        );
        h.checkin_open = true;
        let mut harness = egui_kittest::Harness::new_ui_state(
            |ui, (h, left): &mut (Hud, bool)| {
                h.ui(ui, 0);
                *left |= ui.input(|i| i.key_pressed(egui::Key::Escape));
            },
            (h, false),
        );
        harness.run();
        harness.key_press(egui::Key::Escape);
        harness.run();
        let (h, left) = harness.state();
        assert!(!h.checkin_open);
        assert!(!left, "Esc consumed by the card");
    }

    #[test]
    fn settled_strip_closes_in_quiet_and_stays_in_full() {
        let progress = r#"{"type":"progress","progress":{"elapsedMs":4000,"lastSignalMs":40000,"stepsDone":2,"stepsOpen":[],"liveness":{"state":"quiet","label":"no sign of life for 40 s","detail":"d"}}}"#;
        let mut h = Hud::new("x", 0, 0.0);
        h.apply(&ChatEvent::Progress(progress.into()), 0.0);
        assert!(h.strip_lines(0.0).is_none(), "quiet default: closed");
        h.detail_open = true;
        assert_eq!(
            h.strip_lines(1.0),
            Some((
                "5 s \u{b7} step 2".to_owned(),
                "no sign of life for 40 s \u{b7} last signal 41 s ago (quiet)".to_owned()
            ))
        );
        h.finish(12.0);
        assert_eq!(h.phase(), "Done");
        assert!(h.strip_lines(12.0).is_none(), "quiet: closes with the turn");
        h.set_detail(Detail::Full);
        assert_eq!(
            h.strip_lines(20.0),
            Some(("done in 12 s".to_owned(), "done".to_owned()))
        );
    }
}
