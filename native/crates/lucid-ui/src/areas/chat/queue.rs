// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! P-INTERJECT.2: the composer's staged-prompt queue, pure. While a turn streams, the composer stages
//! prompts: "hold" items wait for the turn to end (the first one auto-fires), "push" items went into the
//! running turn and stay as a visible record. Also the P-PUSH.PAR1 parallel-push rules and the
//! P-FLEET stage-id helpers. Port of `desktop/renderer/queue_model.ts`.
//!
//! Items are shared as `Arc<QueuedItem>` because Update re-stages by identity (`before`), as the TS
//! does with object references.

use std::fmt::{self, Write as _};
use std::sync::Arc;

use super::composer::attachments::{Attachment, ImageBlock};

/// How a staged item travels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum QueueMode {
    /// Waits for the turn to end; the first hold item fires as the next prompt.
    Hold,
    /// Was interjected mid-turn; kept only as a record.
    Push,
}

/// One staged prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedItem {
    /// Trimmed prompt text (may be empty when images are attached).
    pub text: String,
    /// Hold or push.
    pub mode: QueueMode,
    /// P-QUEUE-IMG.1 (ADR-0469): the images staged with THIS prompt; empty means text only.
    pub atts: Vec<Attachment>,
}

/// A shared, identity-comparable queue entry.
pub type QueueEntry = Arc<QueuedItem>;

/// Default queue cap.
pub const DEFAULT_QUEUE_CAP: usize = 8;

/// Options for [`add_queued`].
#[derive(Debug, Clone, Default)]
pub struct AddOpts {
    /// The item's own images.
    pub atts: Vec<Attachment>,
    /// Re-stage just ahead of this entry (by identity); appended when absent from the queue or `None`.
    pub before: Option<QueueEntry>,
    /// Queue cap; [`DEFAULT_QUEUE_CAP`] when `None`.
    pub cap: Option<usize>,
}

/// Why [`add_queued`] refused. `Display` is the user-facing reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum QueueRefusal {
    /// Neither text nor images.
    Empty,
    /// Text-only duplicate of the last item (double-Enter).
    Duplicate,
    /// The queue holds `cap` items.
    Full(usize),
}

impl fmt::Display for QueueRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("empty prompt"),
            Self::Duplicate => f.write_str("already staged (same as the last item)"),
            Self::Full(cap) => write!(f, "queue is full ({cap} staged)"),
        }
    }
}

impl std::error::Error for QueueRefusal {}

/// Stage a prompt; returns the new queue (the input is never mutated, the caller swaps it in).
///
/// # Errors
/// [`QueueRefusal`] for an empty prompt, a text-only duplicate of the last item, or a full queue.
pub fn add_queued(
    items: &[QueueEntry],
    text: &str,
    mode: QueueMode,
    opts: AddOpts,
) -> Result<Vec<QueueEntry>, QueueRefusal> {
    let t = text.trim();
    let cap = opts.cap.unwrap_or(DEFAULT_QUEUE_CAP);
    if t.is_empty() && opts.atts.is_empty() {
        return Err(QueueRefusal::Empty);
    }
    if items.last().is_some_and(|l| l.text == t) && opts.atts.is_empty() {
        return Err(QueueRefusal::Duplicate);
    }
    if items.len() >= cap {
        return Err(QueueRefusal::Full(cap));
    }
    let item = Arc::new(QueuedItem {
        text: t.to_owned(),
        mode,
        atts: opts.atts,
    });
    let at = opts
        .before
        .and_then(|b| items.iter().position(|q| Arc::ptr_eq(q, &b)))
        .unwrap_or(items.len());
    let mut out = Vec::with_capacity(items.len() + 1);
    out.extend_from_slice(&items[..at]);
    out.push(item);
    out.extend_from_slice(&items[at..]);
    Ok(out)
}

/// A staged item pulled out for editing by Update.
#[derive(Debug, Clone)]
pub struct Edited {
    /// The item; its text and images go back into the composer.
    pub item: QueueEntry,
    /// The queue without it.
    pub rest: Vec<QueueEntry>,
    /// The item that followed it, for [`AddOpts::before`].
    pub before: Option<QueueEntry>,
}

/// Why Update refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum EditRefusal {
    /// No item at that index.
    Gone,
    /// A "push" record, already in the running turn.
    Pushed,
    /// The composer holds a draft (text or images), which is never overwritten.
    Draft,
}

/// P-QUEUE-IMG.1 (ADR-0469): Update on staged item `i`. `draft_text`/`draft_atts` describe the composer.
///
/// # Errors
/// [`EditRefusal`]; nothing moves.
pub fn edit_queued(
    items: &[QueueEntry],
    i: usize,
    draft_text: &str,
    draft_atts: usize,
) -> Result<Edited, EditRefusal> {
    let item = items.get(i).ok_or(EditRefusal::Gone)?;
    if item.mode != QueueMode::Hold {
        return Err(EditRefusal::Pushed);
    }
    if !draft_text.trim().is_empty() || draft_atts > 0 {
        return Err(EditRefusal::Draft);
    }
    let rest = items
        .iter()
        .enumerate()
        .filter(|&(n, _)| n != i)
        .map(|(_, q)| Arc::clone(q))
        .collect();
    Ok(Edited {
        item: Arc::clone(item),
        rest,
        before: items.get(i + 1).cloned(),
    })
}

/// The engine's refusal code for a Push (`InterjectRefusal` plus `"unreachable"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum PushRefusalCode {
    /// No target given.
    NoTarget,
    /// Empty note.
    Empty,
    /// Note over the length cap.
    TooLong,
    /// Too many notes waiting.
    Cap,
    /// The target session is gone.
    UnknownTarget,
    /// The turn already ended.
    Idle,
    /// The engine did not answer.
    Unreachable,
}

/// ADR-0414: where a refused Push keeps the user's text. There is deliberately no "drop".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum PushKeep {
    /// Run it as the next prompt.
    Send,
    /// Keep it as a "next turn" item.
    Stage,
    /// Put it back in the composer.
    Composer,
}

/// The refused-Push decision and its toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushRecovery {
    /// Where the text goes.
    pub keep: PushKeep,
    /// Toast title.
    pub title: String,
    /// Toast body, quoting the engine's reason.
    pub desc: String,
}

/// `reason` with its first character uppercased and a period appended, or `fallback` when empty.
fn sentence(reason: &str, fallback: &str) -> String {
    let mut chars = reason.chars();
    match chars.next() {
        Some(c) => format!("{}{}.", c.to_uppercase(), chars.as_str()),
        None => fallback.to_owned(),
    }
}

/// The composer state a refused Push is decided against.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PushCtx {
    /// The composer holds text typed since (never clobbered).
    pub draft: bool,
    /// This composer's own stream has not settled, so a staged item fires when it does.
    pub own_turn_open: bool,
}

/// ADR-0414: the refused-Push decision.
#[must_use]
pub fn push_recovery(code: PushRefusalCode, reason: &str, ctx: PushCtx) -> PushRecovery {
    let PushCtx {
        draft,
        own_turn_open,
    } = ctx;
    let why = sentence(reason, "The note was refused.");
    let r = |keep, title: &str, tail: &str| PushRecovery {
        keep,
        title: title.to_owned(),
        desc: format!("{why} {tail}"),
    };
    match code {
        PushRefusalCode::Idle if own_turn_open => r(
            PushKeep::Stage,
            "The turn was finishing",
            "Your note is staged and runs as the next prompt when this one settles.",
        ),
        PushRefusalCode::Idle if draft => r(
            PushKeep::Stage,
            "The turn had already ended",
            "Your note is staged above the composer; press Send now to run it.",
        ),
        PushRefusalCode::Idle => r(
            PushKeep::Send,
            "Sent as a new prompt",
            "Your note was sent as the next prompt instead.",
        ),
        PushRefusalCode::Cap => r(
            PushKeep::Stage,
            "Push not delivered",
            "Your note is staged for the next turn instead; right-click it and choose Steer running turn once the agent reaches its next step.",
        ),
        PushRefusalCode::Unreachable => r(
            PushKeep::Stage,
            "Push not delivered",
            "Your note is staged for the next turn; nothing was lost.",
        ),
        _ if draft => r(
            PushKeep::Stage,
            "Push not delivered",
            "Your note is staged above the composer.",
        ),
        _ => r(
            PushKeep::Composer,
            "Push not delivered",
            "Your text is back in the composer.",
        ),
    }
}

/// The prompt to auto-fire when the turn ends: the FIRST hold item (by index) and the queue without
/// it. Push items are never returned. `None` leaves the queue as is.
#[must_use]
pub fn next_hold(items: &[QueueEntry]) -> Option<(QueueEntry, Vec<QueueEntry>)> {
    let i = items.iter().position(|q| q.mode == QueueMode::Hold)?;
    let rest = items
        .iter()
        .enumerate()
        .filter(|&(n, _)| n != i)
        .map(|(_, q)| Arc::clone(q))
        .collect();
    Some((Arc::clone(&items[i]), rest))
}

/// Who the staged prompt was waiting behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum SourceKind {
    /// The main composer's agent.
    Master,
    /// A fleet lane.
    Lane,
}

/// The agent a parallel push branches off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushSource {
    /// Master or lane.
    pub kind: SourceKind,
    /// Lane name (`"main"` for the master).
    pub name: String,
    /// Its working folder.
    pub cwd: String,
    /// Its model.
    pub model: String,
}

const WORKTREES_DIR_SUFFIX: &str = ".lucid-worktrees";

/// `seg` ends with the worktrees suffix (ASCII case-insensitive) and has something before it.
fn is_worktrees_dir(seg: &str) -> bool {
    let n = WORKTREES_DIR_SUFFIX.len();
    seg.len() > n
        && seg
            .get(seg.len() - n..)
            .is_some_and(|t| t.eq_ignore_ascii_case(WORKTREES_DIR_SUFFIX))
}

/// The source's MAIN checkout: `<repo>.lucid-worktrees/<slug>[/sub]` maps back to `<repo>[/sub]`,
/// repeatedly for nested worktrees. Other paths come back unchanged; separator style is kept
/// (backslash if the path has any).
#[must_use]
pub fn main_checkout_cwd(cwd: &str) -> String {
    let sep = if cwd.contains('\\') { "\\" } else { "/" };
    let mut parts: Vec<&str> = cwd.split(['\\', '/']).collect();
    while let Some(k) = (0..parts.len().saturating_sub(1))
        .rev()
        .find(|&i| is_worktrees_dir(parts[i]) && !parts[i + 1].is_empty())
    {
        let repo = &parts[k][..parts[k].len() - WORKTREES_DIR_SUFFIX.len()];
        parts.splice(k..k + 2, [repo]);
    }
    parts.join(sep)
}

/// The new lane's name: `<base>-push-<n>`, the smallest `n` no existing lane uses (case-insensitive).
/// The master pushes as `main`; a trailing `-push-<digits>` on the source is dropped first; an empty
/// name becomes `lane`.
#[must_use]
pub fn push_lane_name(kind: SourceKind, name: &str, existing: &[&str]) -> String {
    let raw = match kind {
        SourceKind::Master => "main",
        SourceKind::Lane => name.trim(),
    };
    let base = strip_push_suffix(raw);
    let base = if base.is_empty() { "lane" } else { base };
    let taken: Vec<String> = existing.iter().map(|n| n.trim().to_lowercase()).collect();
    let mut n = 1_u64;
    loop {
        let name = format!("{base}-push-{n}");
        if !taken.contains(&name.to_lowercase()) {
            return name;
        }
        n += 1;
    }
}

/// `s` without a trailing `/-push-\d+$/i`.
fn strip_push_suffix(s: &str) -> &str {
    let head = s.trim_end_matches(|c: char| c.is_ascii_digit());
    if head.len() == s.len() {
        return s;
    }
    let n = "-push-".len();
    match head.get(head.len().saturating_sub(n)..) {
        Some(t) if head.len() >= n && t.eq_ignore_ascii_case("-push-") => &head[..head.len() - n],
        _ => s,
    }
}

/// The text the new lane receives: a context preamble, a blank line, then `text` verbatim.
#[must_use]
pub fn parallel_push_prompt(
    src: &PushSource,
    branch: &str,
    path: Option<&str>,
    text: &str,
) -> String {
    let where_ = path
        .filter(|p| !p.is_empty())
        .map(|p| format!(" at {p}"))
        .unwrap_or_default();
    let who = match src.kind {
        SourceKind::Master => "the main LUCID agent".to_owned(),
        SourceKind::Lane => format!("agent \"{}\"", src.name),
    };
    let cwd = if src.cwd.is_empty() {
        "the main checkout of this repo"
    } else {
        &src.cwd
    };
    format!(
        "[LUCID parallel push] Another agent ({who}) is still working on its own task in {cwd}. \
         You are a separate agent in your own git worktree of the same repo{where_}, on branch {branch}. \
         Complete the request below independently on your branch. Do not edit files in, commit to, or run commands against the other agent's checkout.\n\n{text}"
    )
}

/// A toast's title and body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// Title.
    pub title: String,
    /// Body.
    pub desc: String,
}

/// What the user is told when Push now is pressed (`branch` `None`) and again once the lane runs.
/// `busy` false: the source is not mid-turn, said plainly.
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "TS boolean parameters kept (PORTING.md)"
)]
pub fn parallel_push_notice(
    src: &PushSource,
    lane: &str,
    branch: Option<&str>,
    busy: bool,
) -> Notice {
    let branch = branch.filter(|b| !b.is_empty());
    let where_ = match branch {
        Some(b) => format!("in its own worktree (branch {b})"),
        None => "in its own worktree".to_owned(),
    };
    let who = match src.kind {
        SourceKind::Master => "The main agent",
        SourceKind::Lane => &src.name,
    };
    let desc = if busy {
        format!(
            "{who} is still working on its current task. Your request is being actioned in parallel by a new agent, {lane}, {where_}."
        )
    } else {
        format!(
            "{who} is not running a turn right now. Your request is being actioned by a new agent, {lane}, {where_}."
        )
    };
    let title = if branch.is_some() {
        format!("Running in parallel: {lane}")
    } else {
        format!("Starting {lane} in parallel")
    };
    Notice { title, desc }
}

/// A fallback when no worktree is possible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum FallbackKind {
    /// Steer the running turn with a text note.
    Steer,
    /// Keep the item staged.
    Stage,
}

/// A fallback and its toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fallback {
    /// Steer or stage.
    pub kind: FallbackKind,
    /// Toast title.
    pub title: String,
    /// Toast body.
    pub desc: String,
}

/// Where Push now on a staged item goes, before any engine call.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum PushNowRoute {
    /// Nothing runs: the item is simply the next turn.
    Send,
    /// A turn runs and there is a folder to branch from.
    Parallel,
    /// No workspace folder: steer (text only) or stay staged.
    Fallback(Fallback),
}

/// Route Push now for an item with `images` images.
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "TS boolean parameters kept (PORTING.md)"
)]
pub fn push_now_route(running: bool, cwd: &str, images: usize) -> PushNowRoute {
    if !running {
        return PushNowRoute::Send;
    }
    if !cwd.trim().is_empty() {
        return PushNowRoute::Parallel;
    }
    let why = "No workspace folder is open, so there is no repo to give a parallel agent its own worktree.";
    PushNowRoute::Fallback(if images == 0 {
        steer_fallback(why)
    } else {
        stage_fallback(why, images)
    })
}

fn steer_fallback(why: &str) -> Fallback {
    Fallback {
        kind: FallbackKind::Steer,
        title: "Steering the running turn instead".to_owned(),
        desc: format!("{why} Your prompt goes into the running turn as a steer note."),
    }
}

fn stage_fallback(why: &str, images: usize) -> Fallback {
    let it = if images > 0 {
        "A steer note cannot carry images, so it"
    } else {
        "It"
    };
    Fallback {
        kind: FallbackKind::Stage,
        title: "Push now could not start a parallel agent".to_owned(),
        desc: format!("{why} {it} stays staged and runs as the next turn."),
    }
}

/// A refused parallel push. `code == Some("no-repo")`: steer a text-only item where `can_steer`
/// (the main composer); every other refusal stays staged quoting the engine's
/// reason (one trailing period dropped, then re-added).
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "TS boolean parameters kept (PORTING.md)"
)]
pub fn parallel_push_refusal(
    reason: Option<&str>,
    code: Option<&str>,
    can_steer: bool,
    images: usize,
) -> Fallback {
    let r = reason.unwrap_or_default().trim();
    let r = r.strip_suffix('.').unwrap_or(r);
    let why = sentence(r, "The engine did not answer.");
    if code == Some("no-repo") {
        return if can_steer && images == 0 {
            steer_fallback(&why)
        } else {
            stage_fallback(&why, images)
        };
    }
    Fallback {
        kind: FallbackKind::Stage,
        title: "Not pushed".to_owned(),
        desc: format!("{why} It stays staged and runs as the next turn."),
    }
}

/// "Steer running turn" is offered only for a text-only hold item while a turn runs.
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "TS boolean parameters kept (PORTING.md)"
)]
pub fn can_steer(hold: bool, running: bool, images: usize) -> bool {
    hold && running && images == 0
}

/// A lane's state for [`lane_drain_ready`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneDrainCtx<'a> {
    /// Its stream is open.
    pub streaming: bool,
    /// Staged prompts.
    pub queued: usize,
    /// Engine status (`awaiting-input`, `done`, `working`, ...).
    pub status: &'a str,
    /// A push from it is in flight.
    pub pushing: bool,
}

/// P-FLEET.L3 + P-PUSH.PAR1: a lane may run its next staged prompt only when idle (`awaiting-input` or
/// `done`, not streaming) with something staged and no push from it in flight.
#[must_use]
pub fn lane_drain_ready(c: LaneDrainCtx<'_>) -> bool {
    !c.streaming
        && c.queued > 0
        && !c.pushing
        && (c.status == "awaiting-input" || c.status == "done")
}

/// A lane view whose `queued` and `status` a stale poll must not overwrite.
pub trait LaneQueueView {
    /// Copy `queued` and `status` from `local` into `self`.
    fn keep_queue_and_status(&mut self, local: &Self);
}

/// P-FLEET.DRAIN1 (ADR-0644): the lane view to keep from a status poll. A poll asked before the last
/// drain keeps the local queue and status (else the drained prompt comes back and runs twice); all else
/// it carries is taken. A poll asked at or after the drain is the truth.
#[must_use]
pub fn poll_lane_view<V: LaneQueueView>(
    mut polled: V,
    local: &V,
    asked_at: f64,
    drain_at: f64,
) -> V {
    if asked_at < drain_at {
        polled.keep_queue_and_status(local);
    }
    polled
}

/// P-FLEET.STAGE1 (ADR-0609): per-attempt time budget of one stage request, ms.
pub const STAGE_ATTEMPT_MS: [u64; 3] = [10_000, 20_000, 30_000];

/// P-FLEET.STAGE1: a fresh stage id, 32 lowercase hex chars.
///
/// ponytail: not CSPRNG (no rand dep); ids are engine dedup keys, not secrets. Upgrade path: getrandom.
#[must_use]
pub fn new_stage_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let word = |salt: u64| {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(nanos);
        h.write_u64(salt);
        h.finish()
    };
    format!("{:016x}{:016x}", word(1), word(2))
}

/// Append `s` as a JSON string literal (`JSON.stringify` escaping).
fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// P-FLEET.STAGE1: what a lane composer is about to stage, as the TS `JSON.stringify([text,
/// ["mime:len", ...], fileIds])`. Images compare by type and base64 length, file ids exactly.
#[must_use]
pub fn stage_signature(text: &str, images: &[ImageBlock], file_ids: &[&str]) -> String {
    let mut out = String::from("[");
    push_json_str(&mut out, text);
    out.push_str(",[");
    for (i, im) in images.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        // Quirk kept: TS uses the UTF-16 length; base64 is ASCII so bytes match.
        push_json_str(
            &mut out,
            &format!("{}:{}", im.mime_type, im.data.encode_utf16().count()),
        );
    }
    out.push_str("],[");
    for (i, id) in file_ids.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        push_json_str(&mut out, id);
    }
    out.push_str("]]");
    out
}

/// A stage attempt's id and the draft signature it was minted for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageKey {
    /// Engine dedup id.
    pub id: String,
    /// [`stage_signature`] of the draft.
    pub sig: String,
}

/// P-FLEET.STAGE1: the stage id for this attempt: the previous key when the draft is unchanged (a
/// failed attempt may have landed), else a fresh one from `mint`.
#[must_use]
pub fn stage_key_for(
    prev: Option<&StageKey>,
    sig: &str,
    mint: impl FnOnce() -> String,
) -> StageKey {
    match prev {
        Some(p) if p.sig == sig => p.clone(),
        _ => StageKey {
            id: mint(),
            sig: sig.to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(text: &str, mode: QueueMode) -> QueueEntry {
        Arc::new(QueuedItem {
            text: text.into(),
            mode,
            atts: Vec::new(),
        })
    }
    fn hold(t: &str) -> QueueEntry {
        q(t, QueueMode::Hold)
    }
    fn push(t: &str) -> QueueEntry {
        q(t, QueueMode::Push)
    }
    fn texts(items: &[QueueEntry]) -> Vec<&str> {
        items.iter().map(|i| i.text.as_str()).collect()
    }
    fn add(items: &[QueueEntry], t: &str) -> Result<Vec<QueueEntry>, QueueRefusal> {
        add_queued(items, t, QueueMode::Hold, AddOpts::default())
    }
    fn img(id: &str) -> Attachment {
        Attachment {
            id: id.into(),
            data_url: format!("data:image/png;base64,{id}"),
            mime_type: "image/png".into(),
            name: None,
            bytes: id.len(),
        }
    }
    fn ids(a: &[Attachment]) -> Vec<&str> {
        a.iter().map(|x| x.id.as_str()).collect()
    }
    fn with_atts(atts: Vec<Attachment>) -> AddOpts {
        AddOpts {
            atts,
            ..AddOpts::default()
        }
    }

    #[test]
    fn add_trims_and_appends() {
        let items: Vec<QueueEntry> = Vec::new();
        let r = add(&items, "  fix the tests  ").expect("ok");
        assert_eq!(r, vec![hold("fix the tests")]);
        assert_eq!(items, Vec::<QueueEntry>::new());
    }

    #[test]
    fn add_refuses_empty() {
        for t in ["", "   ", "\n\t"] {
            assert_eq!(add(&[hold("a")], t), Err(QueueRefusal::Empty));
        }
    }

    #[test]
    fn add_refuses_duplicate_of_last_only() {
        assert_eq!(
            add(&[hold("a"), hold("b")], "b"),
            Err(QueueRefusal::Duplicate)
        );
        assert_eq!(add(&[hold("a"), hold("b")], "a").map(|v| v.len()), Ok(3));
        assert_eq!(
            add_queued(
                &[hold("same")],
                "  same  ",
                QueueMode::Push,
                AddOpts::default()
            ),
            Err(QueueRefusal::Duplicate)
        );
    }

    #[test]
    fn add_enforces_cap() {
        let mut items = Vec::new();
        for i in 0..8 {
            items = add(&items, &format!("p{i}")).expect("room");
        }
        let over = add(&items, "p8").expect_err("full");
        assert!(over.to_string().contains("full"));
        assert_eq!(over.to_string(), "queue is full (8 staged)");
        let tiny = add_queued(
            &[hold("x")],
            "y",
            QueueMode::Hold,
            AddOpts {
                cap: Some(1),
                ..AddOpts::default()
            },
        );
        assert_eq!(tiny, Err(QueueRefusal::Full(1)));
    }

    #[test]
    fn next_hold_first_hold() {
        let (item, rest) =
            next_hold(&[push("p1"), hold("h1"), hold("h2"), push("p2")]).expect("hold");
        assert_eq!(item, hold("h1"));
        assert_eq!(rest, vec![push("p1"), hold("h2"), push("p2")]);
    }

    #[test]
    fn next_hold_drains_in_order() {
        let mut items = vec![hold("first"), push("noise"), hold("second"), hold("third")];
        let mut fired = Vec::new();
        while let Some((item, rest)) = next_hold(&items) {
            fired.push(item.text.clone());
            items = rest;
        }
        assert_eq!(fired, ["first", "second", "third"]);
        assert_eq!(items, vec![push("noise")]);
    }

    #[test]
    fn next_hold_none_for_push_only_or_empty() {
        assert!(next_hold(&[push("a"), push("b")]).is_none());
        assert!(next_hold(&[]).is_none());
    }

    #[test]
    fn push_recovery_idle() {
        let r = |draft, own_turn_open| {
            push_recovery(
                PushRefusalCode::Idle,
                "the turn had already ended",
                PushCtx {
                    draft,
                    own_turn_open,
                },
            )
            .keep
        };
        assert_eq!(r(false, false), PushKeep::Send);
        assert_eq!(r(true, false), PushKeep::Stage);
        assert_eq!(r(false, true), PushKeep::Stage);
    }

    #[test]
    fn push_recovery_others() {
        use PushRefusalCode as C;
        assert_eq!(
            push_recovery(
                C::Cap,
                "8 earlier notes are still waiting",
                PushCtx::default()
            )
            .keep,
            PushKeep::Stage
        );
        assert_eq!(
            push_recovery(
                C::Unreachable,
                "LUCID could not reach its engine",
                PushCtx::default()
            )
            .keep,
            PushKeep::Stage
        );
        assert_eq!(
            push_recovery(
                C::UnknownTarget,
                "that session is no longer running",
                PushCtx::default()
            )
            .keep,
            PushKeep::Composer
        );
        assert_eq!(
            push_recovery(
                C::TooLong,
                "note too long (4001 chars; max 4000)",
                PushCtx::default()
            )
            .keep,
            PushKeep::Composer
        );
        assert_eq!(
            push_recovery(
                C::TooLong,
                "note too long (4001 chars; max 4000)",
                PushCtx {
                    draft: true,
                    own_turn_open: false
                }
            )
            .keep,
            PushKeep::Stage
        );
        assert_eq!(
            push_recovery(C::Empty, "", PushCtx::default()).desc,
            "The note was refused. Your text is back in the composer."
        );
    }

    #[test]
    fn push_recovery_quotes_reason() {
        use PushRefusalCode as C;
        for code in [
            C::Idle,
            C::Cap,
            C::UnknownTarget,
            C::TooLong,
            C::Unreachable,
        ] {
            let d = push_recovery(
                code,
                "8 earlier notes are still waiting for the agent's next tool step",
                PushCtx::default(),
            )
            .desc;
            assert!(d.contains("8 earlier notes are still waiting"), "{d}");
        }
    }

    #[test]
    fn images_ride_with_their_item() {
        let a = add_queued(
            &[],
            "look at this",
            QueueMode::Hold,
            with_atts(vec![img("a1"), img("a2")]),
        )
        .expect("a");
        let b = add_queued(
            &a,
            "and then this",
            QueueMode::Hold,
            with_atts(vec![img("b1")]),
        )
        .expect("b");
        let c = add(&b, "text only").expect("c");
        let (first, rest) = next_hold(&c).expect("1");
        let (second, rest) = next_hold(&rest).expect("2");
        let (third, _) = next_hold(&rest).expect("3");
        assert_eq!(ids(&first.atts), ["a1", "a2"]);
        assert_eq!(ids(&second.atts), ["b1"]);
        assert_eq!(third.atts, Vec::new());
    }

    #[test]
    fn image_only_and_same_words_with_images() {
        assert!(add_queued(&[], "", QueueMode::Hold, with_atts(vec![img("x")])).is_ok());
        assert!(add(&[], "   ").is_err());
        assert!(
            add_queued(
                &[hold("same")],
                "same",
                QueueMode::Hold,
                with_atts(vec![img("x")])
            )
            .is_ok()
        );
        assert!(add(&[hold("same")], "same").is_err());
    }

    #[test]
    fn update_hands_back_text_and_images() {
        let two = Arc::new(QueuedItem {
            text: "two".into(),
            mode: QueueMode::Hold,
            atts: vec![img("t1"), img("t2")],
        });
        let items = vec![hold("one"), two, hold("three")];
        let r = edit_queued(&items, 1, "", 0).expect("ok");
        assert_eq!(r.item.text, "two");
        assert_eq!(ids(&r.item.atts), ["t1", "t2"]);
        assert_eq!(texts(&r.rest), ["one", "three"]);
        assert_eq!(items.len(), 3);
    }

    #[test]
    fn update_refusals() {
        let items = vec![hold("one"), push("sent")];
        assert_eq!(
            edit_queued(&items, 0, "typing", 0).map(|_| ()),
            Err(EditRefusal::Draft)
        );
        assert_eq!(
            edit_queued(&items, 0, "  ", 1).map(|_| ()),
            Err(EditRefusal::Draft)
        );
        assert_eq!(
            edit_queued(&items, 1, "", 0).map(|_| ()),
            Err(EditRefusal::Pushed)
        );
        assert_eq!(
            edit_queued(&items, 5, "", 0).map(|_| ()),
            Err(EditRefusal::Gone)
        );
    }

    #[test]
    fn restage_keeps_slot() {
        let items = vec![hold("one"), hold("two"), hold("three")];
        let r = edit_queued(&items, 1, "", 0).expect("ok");
        let opts = AddOpts {
            atts: vec![img("n1")],
            before: r.before.clone(),
            cap: None,
        };
        let back = add_queued(&r.rest, "two, edited", QueueMode::Hold, opts).expect("back");
        assert_eq!(texts(&back), ["one", "two, edited", "three"]);
        assert_eq!(ids(&back[1].atts), ["n1"]);
        let drained: Vec<_> = r
            .rest
            .iter()
            .filter(|q| q.text != "three")
            .cloned()
            .collect();
        let opts = AddOpts {
            before: r.before,
            ..AddOpts::default()
        };
        assert_eq!(
            texts(&add_queued(&drained, "two, edited", QueueMode::Hold, opts).expect("x")),
            ["one", "two, edited"]
        );
        assert!(
            edit_queued(&items, 2, "", 0)
                .expect("last")
                .before
                .is_none()
        );
    }

    #[test]
    fn restage_anchor_is_identity_not_equal_text() {
        // An equal-text twin earlier in the queue is not the anchor.
        let anchor = hold("same");
        let items = vec![hold("same"), hold("x"), Arc::clone(&anchor)];
        let out = add_queued(
            &items,
            "new",
            QueueMode::Hold,
            AddOpts {
                before: Some(anchor),
                ..AddOpts::default()
            },
        )
        .expect("ok");
        assert_eq!(texts(&out), ["same", "x", "new", "same"]);
    }

    fn lane_src() -> PushSource {
        PushSource {
            kind: SourceKind::Lane,
            name: "api".into(),
            cwd: "C:\\work\\repo\\desktop".into(),
            model: "sonnet".into(),
        }
    }
    fn master_src() -> PushSource {
        PushSource {
            kind: SourceKind::Master,
            name: "main".into(),
            cwd: "/home/u/repo".into(),
            model: "opus".into(),
        }
    }

    #[test]
    fn main_checkout_paths() {
        for (i, o) in [
            ("C:\\work\\repo", "C:\\work\\repo"),
            ("/home/u/repo/src", "/home/u/repo/src"),
            ("", ""),
            (
                "C:\\work\\repo.lucid-worktrees\\api-3f2a1b",
                "C:\\work\\repo",
            ),
            (
                "C:\\work\\repo.lucid-worktrees\\api-3f2a1b\\desktop\\renderer",
                "C:\\work\\repo\\desktop\\renderer",
            ),
            (
                "/home/u/repo.lucid-worktrees/main-push-1-aa11bb/src",
                "/home/u/repo/src",
            ),
            (
                "/w/repo.lucid-worktrees/a-1.lucid-worktrees/b-2/x",
                "/w/repo/x",
            ),
            ("/w/repo.lucid-worktrees", "/w/repo.lucid-worktrees"),
            ("/w/.lucid-worktrees/x", "/w/.lucid-worktrees/x"),
        ] {
            assert_eq!(main_checkout_cwd(i), o, "{i}");
        }
    }

    #[test]
    fn lane_naming() {
        assert_eq!(push_lane_name(SourceKind::Lane, "api", &[]), "api-push-1");
        assert_eq!(
            push_lane_name(
                SourceKind::Lane,
                "api",
                &["api", "API-push-1", "api-push-3"]
            ),
            "api-push-2"
        );
        assert_eq!(
            push_lane_name(SourceKind::Master, "main", &["main-push-1"]),
            "main-push-2"
        );
        assert_eq!(
            push_lane_name(
                SourceKind::Lane,
                "api-push-2",
                &["api-push-1", "api-push-2"]
            ),
            "api-push-3"
        );
        assert_eq!(push_lane_name(SourceKind::Lane, "   ", &[]), "lane-push-1");
        assert_eq!(
            push_lane_name(SourceKind::Lane, "-push-4", &[]),
            "lane-push-1"
        );
    }

    #[test]
    fn prompt_preamble() {
        let text = "add a retry to the uploader\nwith backoff";
        let out = parallel_push_prompt(
            &lane_src(),
            "lucid/api-push-1-ab12cd",
            Some("C:\\work\\repo.lucid-worktrees\\api-push-1-ab12cd"),
            text,
        );
        assert!(out.ends_with(&format!("\n\n{text}")));
        for want in [
            "agent \"api\"",
            "still working on its own task in C:\\work\\repo\\desktop",
            "own git worktree",
            "branch lucid/api-push-1-ab12cd",
            "independently on your branch",
            "other agent's checkout",
        ] {
            assert!(out.contains(want), "{want}");
        }
        assert!(
            parallel_push_prompt(&master_src(), "b", None, "x").contains("the main LUCID agent")
        );
        assert!(!out.contains('\u{2014}'));
    }

    #[test]
    fn notices() {
        let now = parallel_push_notice(&lane_src(), "api-push-1", None, true);
        assert_eq!(
            now.desc,
            "api is still working on its current task. Your request is being actioned in parallel by a new agent, api-push-1, in its own worktree."
        );
        assert_eq!(now.title, "Starting api-push-1 in parallel");
        let later = parallel_push_notice(
            &master_src(),
            "main-push-1",
            Some("lucid/main-push-1-ff"),
            true,
        );
        assert_eq!(later.title, "Running in parallel: main-push-1");
        assert_eq!(
            later.desc,
            "The main agent is still working on its current task. Your request is being actioned in parallel by a new agent, main-push-1, in its own worktree (branch lucid/main-push-1-ff)."
        );
        assert!(
            !parallel_push_notice(&lane_src(), "api-push-1", None, false)
                .desc
                .contains("still working")
        );
    }

    #[test]
    fn routes() {
        assert_eq!(push_now_route(false, "", 0), PushNowRoute::Send);
        assert_eq!(push_now_route(true, "/repo", 0), PushNowRoute::Parallel);
        assert_eq!(push_now_route(true, "/repo", 2), PushNowRoute::Parallel);
        let PushNowRoute::Fallback(steer) = push_now_route(true, "  ", 0) else {
            panic!("fallback")
        };
        assert_eq!(steer.kind, FallbackKind::Steer);
        assert!(steer.desc.contains("No workspace folder is open"));
        let PushNowRoute::Fallback(stage) = push_now_route(true, "", 1) else {
            panic!("fallback")
        };
        assert_eq!(stage.kind, FallbackKind::Stage);
        assert!(stage.desc.contains("cannot carry images"));
    }

    #[test]
    fn refusals() {
        let reason =
            Some("\"C:\\x\" is not inside a git repository, so it cannot have its own worktree.");
        let s = parallel_push_refusal(reason, Some("no-repo"), true, 0);
        assert_eq!(s.kind, FallbackKind::Steer);
        assert!(s.desc.contains("not inside a git repository"));
        assert_eq!(
            parallel_push_refusal(reason, Some("no-repo"), false, 0).kind,
            FallbackKind::Stage
        );
        assert_eq!(
            parallel_push_refusal(reason, Some("no-repo"), true, 3).kind,
            FallbackKind::Stage
        );
        let cpu = parallel_push_refusal(Some("system CPU has been at 93% for 34s"), None, true, 0);
        assert_eq!(
            cpu,
            Fallback {
                kind: FallbackKind::Stage,
                title: "Not pushed".into(),
                desc:
                    "System CPU has been at 93% for 34s. It stays staged and runs as the next turn."
                        .into()
            }
        );
        assert!(
            parallel_push_refusal(None, None, true, 0)
                .desc
                .contains("The engine did not answer.")
        );
    }

    #[test]
    fn steer_offer() {
        assert!(can_steer(true, true, 0));
        assert!(!can_steer(true, false, 0));
        assert!(!can_steer(true, true, 1));
        assert!(!can_steer(false, true, 0));
    }

    #[test]
    fn drain_ready() {
        assert!(lane_drain_ready(LaneDrainCtx {
            streaming: false,
            queued: 2,
            status: "done",
            pushing: false
        }));
        assert!(lane_drain_ready(LaneDrainCtx {
            streaming: false,
            queued: 2,
            status: "awaiting-input",
            pushing: false
        }));
        assert!(!lane_drain_ready(LaneDrainCtx {
            streaming: false,
            queued: 2,
            status: "done",
            pushing: true
        }));
        assert!(!lane_drain_ready(LaneDrainCtx {
            streaming: false,
            queued: 2,
            status: "working",
            pushing: false
        }));
        assert!(!lane_drain_ready(LaneDrainCtx {
            streaming: false,
            queued: 2,
            status: "needs-approval",
            pushing: false
        }));
        assert!(!lane_drain_ready(LaneDrainCtx {
            streaming: true,
            queued: 2,
            status: "done",
            pushing: false
        }));
        assert!(!lane_drain_ready(LaneDrainCtx {
            streaming: false,
            queued: 0,
            status: "done",
            pushing: false
        }));
    }

    #[derive(Debug, Clone, PartialEq)]
    struct View {
        queued: Vec<&'static str>,
        status: &'static str,
        model: &'static str,
        usage: u32,
    }
    impl LaneQueueView for View {
        fn keep_queue_and_status(&mut self, local: &Self) {
            self.queued.clone_from(&local.queued);
            self.status = local.status;
        }
    }

    #[test]
    fn poll_view() {
        let local = View {
            queued: vec![],
            status: "working",
            model: "a",
            usage: 1,
        };
        let stale = View {
            queued: vec!["drained already"],
            status: "done",
            model: "b",
            usage: 2,
        };
        let v = poll_lane_view(stale.clone(), &local, 1_000.0, 1_500.0);
        assert_eq!(v.queued, Vec::<&str>::new());
        assert_eq!(v.status, "working");
        assert!(!lane_drain_ready(LaneDrainCtx {
            streaming: false,
            queued: v.queued.len(),
            status: v.status,
            pushing: false
        }));
        assert_eq!((v.model, v.usage), ("b", 2));
        assert_eq!(
            poll_lane_view(stale.clone(), &local, 1_500.0, 1_500.0),
            stale
        );
        assert_eq!(
            poll_lane_view(stale.clone(), &local, 2_000.0, 1_500.0),
            stale
        );
    }

    #[test]
    fn stage_ids() {
        let png = ImageBlock {
            data: "aGVsbG8=".into(),
            mime_type: "image/png".into(),
        };
        let mut n = 0;
        let mut mint = || {
            n += 1;
            format!("id-{n}")
        };
        let sig = |t: &str, im: &[ImageBlock], f: &[&str]| stage_signature(t, im, f);
        let first = stage_key_for(
            None,
            &sig("fix the build", std::slice::from_ref(&png), &["att-1"]),
            &mut mint,
        );
        assert_eq!(
            stage_key_for(
                Some(&first),
                &sig("fix the build", std::slice::from_ref(&png), &["att-1"]),
                &mut mint
            ),
            first
        );
        assert_ne!(
            stage_key_for(
                Some(&first),
                &sig("fix the build!", std::slice::from_ref(&png), &["att-1"]),
                &mut mint
            )
            .id,
            first.id
        );
        assert_ne!(
            stage_key_for(
                Some(&first),
                &sig("fix the build", &[], &["att-1"]),
                &mut mint
            )
            .id,
            first.id
        );
        assert_ne!(
            stage_key_for(
                Some(&first),
                &sig("fix the build", std::slice::from_ref(&png), &["att-2"]),
                &mut mint
            )
            .id,
            first.id
        );
        let s = sig("continue", &[], &[]);
        assert_ne!(
            stage_key_for(None, &s, &mut mint).id,
            stage_key_for(None, &s, &mut mint).id
        );
        assert_eq!(
            sig("a\"b\n", &[png], &["f"]),
            r#"["a\"b\n",["image/png:8"],["f"]]"#
        );
    }

    #[test]
    fn fresh_stage_ids_differ() {
        let a = new_stage_id();
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(a, new_stage_id());
    }

    mod golden {
        use super::*;
        use serde_json::Value as Json;

        fn fx(k: &str) -> Vec<Json> {
            let fx: Json = serde_json::from_str(include_str!(
                "../../../../../fixtures/lucid-ui/chat/queue.json"
            ))
            .expect("fixture");
            fx.get(k).and_then(Json::as_array).expect(k).clone()
        }
        fn st(j: &Json, k: &str) -> Option<String> {
            j.get(k).and_then(Json::as_str).map(str::to_owned)
        }
        fn flag(j: &Json, k: &str) -> bool {
            j.get(k).and_then(Json::as_bool).expect(k)
        }
        fn num(j: &Json, k: &str) -> usize {
            format!("{}", j.get(k).and_then(Json::as_f64).expect(k))
                .parse()
                .expect(k)
        }
        fn strs<'a>(j: &'a Json, k: &str) -> Vec<&'a str> {
            j.get(k)
                .and_then(Json::as_array)
                .expect(k)
                .iter()
                .filter_map(Json::as_str)
                .collect()
        }
        fn check_fb(f: &Fallback, o: &Json) {
            let kind = if f.kind == FallbackKind::Steer {
                "steer"
            } else {
                "stage"
            };
            assert_eq!(Some(kind.to_owned()), st(o, "kind"));
            assert_eq!(Some(f.title.clone()), st(o, "title"));
            assert_eq!(Some(f.desc.clone()), st(o, "desc"));
        }
        fn srcs() -> [PushSource; 2] {
            [
                PushSource {
                    kind: SourceKind::Lane,
                    name: "api".into(),
                    cwd: String::new(),
                    model: "m".into(),
                },
                PushSource {
                    kind: SourceKind::Master,
                    name: "main".into(),
                    cwd: "/r".into(),
                    model: "m".into(),
                },
            ]
        }

        #[test]
        fn main_checkout() {
            for c in fx("cwd") {
                assert_eq!(
                    Some(main_checkout_cwd(&st(&c, "in").expect("in"))),
                    st(&c, "out")
                );
            }
        }

        #[test]
        fn lane_names() {
            for c in fx("laneName") {
                let kind = if st(&c, "kind").as_deref() == Some("master") {
                    SourceKind::Master
                } else {
                    SourceKind::Lane
                };
                let name =
                    push_lane_name(kind, &st(&c, "name").expect("name"), &strs(&c, "existing"));
                assert_eq!(Some(name), st(&c, "out"));
            }
        }

        #[test]
        fn recovery() {
            use PushRefusalCode as C;
            for c in fx("recovery") {
                let code = match st(&c, "code").as_deref() {
                    Some("idle") => C::Idle,
                    Some("cap") => C::Cap,
                    Some("unreachable") => C::Unreachable,
                    Some("unknown-target") => C::UnknownTarget,
                    Some("too-long") => C::TooLong,
                    Some("empty") => C::Empty,
                    _ => C::NoTarget,
                };
                let ctx = PushCtx {
                    draft: flag(&c, "draft"),
                    own_turn_open: flag(&c, "own"),
                };
                let r = push_recovery(code, &st(&c, "reason").expect("reason"), ctx);
                let keep = match r.keep {
                    PushKeep::Send => "send",
                    PushKeep::Stage => "stage",
                    PushKeep::Composer => "composer",
                };
                let o = c.get("out").expect("out");
                assert_eq!(
                    (Some(keep.to_owned()), Some(r.title), Some(r.desc)),
                    (st(o, "keep"), st(o, "title"), st(o, "desc"))
                );
            }
        }

        #[test]
        fn refusal() {
            for c in fx("refusal") {
                let f = parallel_push_refusal(
                    st(&c, "reason").as_deref(),
                    st(&c, "code").as_deref(),
                    flag(&c, "canSteer"),
                    num(&c, "images"),
                );
                check_fb(&f, c.get("out").expect("out"));
            }
        }

        #[test]
        fn route() {
            for c in fx("route") {
                let o = c.get("out").expect("out");
                match push_now_route(
                    flag(&c, "running"),
                    &st(&c, "cwd").expect("cwd"),
                    num(&c, "images"),
                ) {
                    PushNowRoute::Send => assert_eq!(st(o, "kind").as_deref(), Some("send")),
                    PushNowRoute::Parallel => {
                        assert_eq!(st(o, "kind").as_deref(), Some("parallel"));
                    }
                    PushNowRoute::Fallback(f) => check_fb(&f, o),
                }
            }
        }

        #[test]
        fn notice_and_prompt() {
            let srcs = srcs();
            for c in fx("notice") {
                let nt = parallel_push_notice(
                    &srcs[num(&c, "src")],
                    "l-push-1",
                    st(&c, "branch").as_deref(),
                    flag(&c, "busy"),
                );
                let o = c.get("out").expect("out");
                assert_eq!(
                    (Some(nt.title), Some(nt.desc)),
                    (st(o, "title"), st(o, "desc"))
                );
            }
            for c in fx("prompt") {
                let out = parallel_push_prompt(
                    &srcs[num(&c, "src")],
                    "br",
                    st(&c, "path").as_deref(),
                    "do\nit",
                );
                assert_eq!(Some(out), st(&c, "out"));
            }
        }

        #[test]
        fn signature() {
            for c in fx("sig") {
                let images: Vec<ImageBlock> = c
                    .get("images")
                    .and_then(Json::as_array)
                    .expect("images")
                    .iter()
                    .map(|i| ImageBlock {
                        data: st(i, "data").expect("data"),
                        mime_type: st(i, "mimeType").expect("mime"),
                    })
                    .collect();
                assert_eq!(
                    Some(stage_signature(
                        &st(&c, "text").expect("text"),
                        &images,
                        &strs(&c, "ids")
                    )),
                    st(&c, "out")
                );
            }
        }

        #[test]
        fn add() {
            for c in fx("add") {
                let atts = if num(&c, "atts") > 0 {
                    vec![img("i")]
                } else {
                    Vec::new()
                };
                let opts = AddOpts {
                    atts,
                    before: None,
                    cap: Some(2),
                };
                let r = add_queued(
                    &[hold("b")],
                    &st(&c, "text").expect("text"),
                    QueueMode::Hold,
                    opts,
                );
                assert_eq!(r.is_ok(), flag(&c, "ok"));
                assert_eq!(r.as_ref().err().map(ToString::to_string), st(&c, "reason"));
                assert_eq!(r.map_or(1, |v| v.len()), num(&c, "len"));
            }
        }
    }
}
