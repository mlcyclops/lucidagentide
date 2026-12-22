// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The staged-prompt strip and its controls (port of `paintQueueStrip`, `removeStaged`, `moveStaged`,
//! `editStaged`, `copyStaged`, `steerStaged`, `openStagedMenu` of `desktop/renderer/lane_view.ts` and
//! `pushStagedParallel` / `pushToNewLane` of `fleet_grid.ts`). Every control is the POST the renderer's bridge
//! sends; replies land in [`Lanes`]'s event inbox and settle there on the next frame, where the follow-up POST
//! (if any) goes out. The view is optimistic until the next status poll, which is the truth.

use serde_json::{Value as Json, json};

use std::sync::{Arc, Mutex};

use super::super::super::{AreaCtx, EngineCall, EngineError};
use super::super::model::dock::Role;
use super::super::model::lane_view_model::{
    LaneActivity, LaneImage, MAX_ATTACHMENTS, QueueDir, lane_stages, move_queued,
};
use super::super::wire::Lane;
use super::push;
use super::transcript::TurnRow;
use super::{Card, Lanes};

/// One staged prompt as the status poll carries it (`LaneView.queued[n]`): a clipped preview and counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Staged {
    /// Preview text (the engine clips it).
    pub(crate) text: String,
    /// Image count.
    pub(crate) images: usize,
    /// Staged file count.
    pub(crate) files: usize,
}

/// Reads `LaneView.queued`.
pub(crate) fn parse_queued(v: &Json) -> Vec<Staged> {
    let n = |q: &Json, k: &str| {
        q.get(k)
            .and_then(Json::as_u64)
            .and_then(|x| usize::try_from(x).ok())
            .unwrap_or(0)
    };
    v.get("queued")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .map(|q| Staged {
            text: q
                .get("text")
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_owned(),
            images: n(q, "images"),
            files: n(q, "files"),
        })
        .collect()
}

/// A staged item read whole (`StagedLanePromptView`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    text: String,
    images: Vec<LaneImage>,
    attachments: Vec<String>,
}

fn item_of(d: &Json) -> Option<Item> {
    let it = d.get("item")?;
    Some(Item {
        text: it.get("text").and_then(Json::as_str)?.to_owned(),
        images: it
            .get("images")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(|i| {
                Some(LaneImage {
                    mime_type: i.get("mimeType")?.as_str()?.to_owned(),
                    data: i.get("data")?.as_str()?.to_owned(),
                })
            })
            .collect(),
        attachments: it
            .get("attachments")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .map(str::to_owned)
            .collect(),
    })
}

/// A control the user pressed this frame; it runs on the next [`Lanes::poll`], which holds the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    /// The x.
    Remove(usize),
    /// Run earlier / later.
    Move(usize, QueueDir),
    /// Update: back into the composer.
    Update(usize),
    /// Copy prompt; `true` also removes it.
    Copy(usize, bool),
    /// Steer running turn.
    Steer(usize),
    /// Push now.
    Push(usize),
}

/// What a reply asks the card to do next.
#[derive(Debug)]
pub(crate) enum Ev {
    /// Update's take: the item, or the refusal.
    Take(Result<Item, String>),
    /// The taken item went back on the queue, or why not.
    Readd(Item, Result<(), String>),
    /// A whole read of item n, for the action that asked.
    Peek(Action, Result<Item, String>),
    /// Copy and remove's remove of item n landed (`true`: the item was still there).
    CopyRemoved(Item, usize, bool),
    /// Steer's note was taken into item n's running turn, or why not.
    Steered(Item, usize, Result<(), String>),
    /// The parallel lane for item n started (id, folder, branch), or was refused (reason, code).
    Spawned(
        Item,
        usize,
        String,
        push::Source,
        Result<(String, String, String), (String, Option<String>)>,
    ),
    /// Push number n's new lane took its prompt, or why not.
    Prompted(u64, Result<(), String>),
    /// The pushed item n left this queue (`true`), with the notice to show.
    PushRemoved(String, Item, usize, bool),
}

/// `{ ok: true, data }` -> data; the bridge's `post()` keeps only `data`.
fn data(r: Result<String, EngineError>) -> Option<Json> {
    let mut v: Json = serde_json::from_str(&r.ok()?).ok()?;
    (v.get("ok").and_then(Json::as_bool) == Some(true))
        .then(|| v.get_mut("data").map(Json::take))?
}

/// A `{ ok, item?, reason? }` answer.
fn item_reply(d: Option<Json>) -> Result<Item, String> {
    let d = d.ok_or_else(|| "the engine did not answer".to_owned())?;
    if d.get("ok").and_then(Json::as_bool) == Some(true)
        && let Some(i) = item_of(&d)
    {
        return Ok(i);
    }
    Err(d
        .get("reason")
        .and_then(Json::as_str)
        .unwrap_or("the engine did not answer")
        .to_owned())
}

fn ok_of(d: Option<&Json>) -> bool {
    d.and_then(|d| d.get("ok")).and_then(Json::as_bool) == Some(true)
}

fn reason_of(d: Option<&Json>, fallback: &str) -> String {
    d.and_then(|d| d.get("reason"))
        .and_then(Json::as_str)
        .unwrap_or(fallback)
        .to_owned()
}

pub(crate) fn images_json(images: &[LaneImage]) -> Json {
    images
        .iter()
        .map(|i| json!({ "mimeType": i.mime_type, "data": i.data }))
        .collect()
}

/// The lane is busy: a staged prompt waits (`laneStages`). A polled card never streams itself.
pub(crate) fn busy(lane: &Lane) -> push::Source {
    if lane_stages(LaneActivity {
        streaming: false,
        status: &lane.status,
    }) {
        push::Source::Busy
    } else {
        push::Source::Idle
    }
}

/// The event inbox replies land in.
type Events = Arc<Mutex<Vec<(String, Ev)>>>;

/// Sends `body` to `path` and turns the reply into an event for `lane`.
fn post(
    ctx: &AreaCtx<'_>,
    events: &Events,
    lane: &str,
    path: &str,
    body: &Json,
    then: impl FnOnce(Result<String, EngineError>) -> Option<Ev> + Send + 'static,
) {
    let inbox = Arc::clone(events);
    let lane = lane.to_owned();
    ctx.engine().call(
        EngineCall::post(path, body.to_string()),
        Box::new(move |r| {
            if let Some(ev) = then(r) {
                super::lock(&inbox).push((lane, ev));
            }
        }),
    );
}

/// `shown` without item `i`.
fn without(shown: &[Staged], i: usize) -> Vec<Staged> {
    shown
        .iter()
        .enumerate()
        .filter(|(n, _)| *n != i)
        .map(|(_, s)| s.clone())
        .collect()
}

/// `shown` without the row `item` stands for (its preview is a clipped prefix of the full text), else row `i`.
fn without_item(shown: &[Staged], item: &Item, i: usize) -> Vec<Staged> {
    let at = shown
        .iter()
        .position(|s| item.text.starts_with(s.text.trim_end_matches('\u{2026}')))
        .unwrap_or(i);
    without(shown, at)
}

/// A `{ laneId, index, expect }` remove guarded by the item's text.
fn remove_body(lane: &str, i: usize, text: &str) -> Json {
    json!({ "laneId": lane, "index": i, "expect": text })
}

/// What a settle step may touch.
struct Step<'a, 'c> {
    ctx: &'a AreaCtx<'c>,
    events: &'a Events,
    lane: &'a Lane,
    lanes: &'a [Lane],
    now: f64,
}

impl Lanes {
    /// Runs the controls pressed since the last frame.
    pub(super) fn run_actions(&mut self, ctx: &AreaCtx<'_>, lanes: &[Lane], now: f64) {
        let events = Arc::clone(&self.events);
        for (id, act) in std::mem::take(&mut self.actions) {
            let Some(lane) = lanes.iter().find(|l| l.id == id) else {
                continue;
            };
            let card = self.cards.entry(id.clone()).or_default();
            // Hold from the send, not the click: a status asked in between may still list the item.
            if !matches!(act, Action::Copy(_, false)) {
                card.held_at = Some(now);
            }
            let shown = card
                .queued
                .clone()
                .unwrap_or_else(|| lane.card.queued.clone());
            let at = |i: usize| json!({ "laneId": id, "index": i });
            match act {
                Action::Remove(i) => {
                    card.queued = Some(without(&shown, i));
                    // The next poll corrects a failed remove.
                    post(ctx, &events, &id, "/api/fleet/queue/remove", &at(i), |_| None);
                }
                Action::Move(i, dir) => {
                    let Some(next) = move_queued(&shown, i, dir) else {
                        continue;
                    };
                    card.queued = Some(next);
                    let d = if dir == QueueDir::Earlier { -1 } else { 1 };
                    let body = json!({ "laneId": id, "index": i, "dir": d });
                    post(ctx, &events, &id, "/api/fleet/queue/move", &body, |_| None);
                }
                Action::Update(_) if card.has_draft() => card.note(
                    now,
                    "Update never overwrites a draft. Send, stage or clear this agent's composer, then press Update.",
                ),
                Action::Update(i) if i < shown.len() => {
                    card.queued = Some(without(&shown, i));
                    post(ctx, &events, &id, "/api/fleet/queue/take", &at(i), |r| {
                        Some(Ev::Take(item_reply(data(r))))
                    });
                }
                Action::Steer(_) if busy(lane) == push::Source::Idle => card.note(
                    now,
                    "Nothing is running to steer. Staged prompts run in order when this agent goes idle.",
                ),
                Action::Push(_) if card.pushing => card.note(
                    now,
                    "A parallel agent pushed from this one is still starting. Push the next prompt once it runs.",
                ),
                Action::Copy(i, _) | Action::Steer(i) | Action::Push(i) if i < shown.len() => {
                    card.pushing |= matches!(act, Action::Push(_));
                    post(ctx, &events, &id, "/api/fleet/queue/peek", &at(i), move |r| {
                        Some(Ev::Peek(act, item_reply(data(r))))
                    });
                }
                Action::Update(_) | Action::Copy(..) | Action::Steer(_) | Action::Push(_) => {}
            }
        }
    }

    /// Settles the replies that landed: notes, the composer, and the follow-up POSTs.
    pub(super) fn settle(&mut self, ctx: &AreaCtx<'_>, lanes: &[Lane], now: f64) {
        let events = Arc::clone(&self.events);
        let landed = std::mem::take(&mut *super::lock(&events));
        for (id, ev) in landed {
            let Some(lane) = lanes.iter().find(|l| l.id == id) else {
                continue;
            };
            let s = Step {
                ctx,
                events: &events,
                lane,
                lanes,
                now,
            };
            match ev {
                Ev::Take(_) | Ev::Readd(..) => {
                    on_update(&s, self.cards.entry(id).or_default(), ev);
                }
                Ev::Peek(Action::Copy(..) | Action::Steer(_), _)
                | Ev::CopyRemoved(..)
                | Ev::Steered(..) => {
                    // Copy and remove: the remove goes out once the view wrote the copy (`copyStaged`).
                    if let Ev::Peek(Action::Copy(i, true), Ok(item)) = &ev {
                        self.after_copy = Some((id.clone(), *i, item.clone()));
                    }
                    let card = self.cards.entry(id).or_default();
                    if let Some(t) = on_copy_or_steer(&s, card, ev) {
                        self.copy_out = Some(t);
                    }
                }
                Ev::Spawned(item, i, name, src, Ok((new_id, new_cwd, branch))) => {
                    let full = push::parallel_push_prompt(
                        &lane.name, &lane.cwd, &branch, &new_cwd, &item.text,
                    );
                    // FLEET-874: the new card shows the full prompt as its user turn at once; backfill matches it
                    // by key, so the recorded turn is never painted twice.
                    self.cards
                        .entry(new_id.clone())
                        .or_default()
                        .log
                        .push_user(&full, item.images.len());
                    let mut body = json!({ "laneId": new_id, "text": full });
                    if !item.images.is_empty() {
                        body["images"] = images_json(&item.images);
                    }
                    if !item.attachments.is_empty() {
                        body["attachments"] = json!(item.attachments);
                    }
                    // Accepted once the new lane reports a turn on a status poll, or its prompt reply comes back
                    // clean, whichever is first; the reply alone would hold the chip for the whole pushed turn.
                    self.push_seq += 1;
                    let seq = self.push_seq;
                    self.cards.entry(id.clone()).or_default().accept = Some(Accept {
                        seq,
                        new_id,
                        full,
                        item,
                        i,
                        name,
                        branch,
                        src,
                    });
                    post(ctx, &events, &id, "/api/fleet/prompt", &body, move |r| {
                        Some(Ev::Prompted(seq, first_event(r)))
                    });
                }
                Ev::Prompted(seq, res) => {
                    let card = self.cards.entry(id).or_default();
                    // An answer settles only its own push: an older one's late reply is not this one's.
                    let Some(acc) = card.accept.take_if(|a| a.seq == seq) else {
                        continue;
                    };
                    match res {
                        Ok(()) => accept(ctx, &events, lane, &acc),
                        Err(why) => {
                            card.pushing = false;
                            let r = format!(
                                "the new agent {} started but did not take the prompt: {why}",
                                acc.name
                            );
                            card.note(
                                now,
                                &push::parallel_push_refusal(&r, None, acc.item.images.len()),
                            );
                            // The turn the new card showed at once was never taken: drop it, or later
                            // transcripts would not fit the card and be dropped.
                            if let Some(c) = self.cards.get_mut(&acc.new_id) {
                                c.log.drop_user(&acc.full);
                            }
                        }
                    }
                }
                _ => on_push(&s, self.cards.entry(id).or_default(), ev),
            }
        }
    }
}

/// Update's replies: the item into the composer, or back on the queue when a draft came first.
fn on_update(s: &Step<'_, '_>, card: &mut Card, ev: Ev) {
    let (id, now) = (s.lane.id.as_str(), s.now);
    match ev {
        Ev::Take(Err(why)) => {
            card.queued = None;
            card.note(now, &format!("Not updated: {why}."));
        }
        Ev::Take(Ok(item)) if card.has_draft() => {
            // Typed into while the take was in flight: the item goes back on the end of the queue.
            let mut body =
                json!({ "laneId": id, "text": item.text, "stageId": push::new_stage_id() });
            if !item.images.is_empty() {
                body["images"] = images_json(&item.images);
            }
            if !item.attachments.is_empty() {
                body["attachments"] = json!(item.attachments);
            }
            post(s.ctx, s.events, id, "/api/fleet/queue", &body, move |r| {
                let d = data(r);
                let res = if ok_of(d.as_ref()) {
                    Ok(())
                } else {
                    Err(reason_of(d.as_ref(), "no answer"))
                };
                Some(Ev::Readd(item, res))
            });
        }
        Ev::Take(Ok(item)) => {
            card.draft.clone_from(&item.text);
            card.images.clone_from(&item.images);
            card.focus = true;
            if let Some(n) = missing_files_note(item.attachments.len()) {
                card.note(now, &n);
            }
        }
        Ev::Readd(_, Ok(())) => {
            card.queued = None;
            card.note(now, "Your composer got a draft first, so the staged prompt went back on the end of the queue.");
        }
        Ev::Readd(item, Err(why)) => {
            card.queued = None;
            let joined: Vec<&str> = [card.draft.trim(), item.text.as_str()]
                .into_iter()
                .filter(|t| !t.is_empty())
                .collect();
            card.draft = joined.join("\n\n");
            card.images.extend(item.images);
            card.images.truncate(MAX_ATTACHMENTS);
            let lost = missing_files_note(item.attachments.len())
                .map_or_else(String::new, |n| format!(" {n}"));
            card.note(now, &format!("Could not re-stage it ({why}), so it was added after your draft in the composer.{lost}"));
        }
        _ => {}
    }
}

/// Copy and Steer's replies. Returns text for the clipboard.
fn on_copy_or_steer(s: &Step<'_, '_>, card: &mut Card, ev: Ev) -> Option<String> {
    let (id, now) = (s.lane.id.as_str(), s.now);
    match ev {
        Ev::Peek(Action::Copy(..), Err(why)) => {
            card.queued = None;
            card.note(now, &format!("Not copied: {why}."));
        }
        Ev::Peek(Action::Steer(_), Err(why)) => {
            card.queued = None;
            card.note(now, &format!("Not steered: {why}."));
        }
        Ev::Peek(Action::Copy(_, false), Ok(item)) => {
            let stay = match (item.images.is_empty(), item.attachments.is_empty()) {
                (false, false) => "images and files",
                (false, true) => "images",
                (true, false) => "files",
                (true, true) => "",
            };
            card.note(
                now,
                &if stay.is_empty() {
                    "Copied. Paste it into any prompt bar.".to_owned()
                } else {
                    format!("Copied the prompt text. Its {stay} stay with the staged prompt.")
                },
            );
            return Some(item.text);
        }
        Ev::Peek(Action::Copy(_, true), Ok(item)) => {
            // The clipboard write comes first; the remove follows once it is written (`remove_after_copy`).
            return Some(item.text);
        }
        Ev::CopyRemoved(_, _, false) => {
            card.queued = None;
            card.note(
                now,
                "Copied. It had already left the queue (it ran or was removed).",
            );
        }
        Ev::CopyRemoved(item, i, true) => {
            // Out of the shown list until a status asked after this lands (it may still list the item).
            let shown = card
                .queued
                .clone()
                .unwrap_or_else(|| s.lane.card.queued.clone());
            card.queued = Some(without_item(&shown, &item, i));
            card.held_at = Some(now);
            let n = item.images.len();
            let imgs = if n > 0 {
                format!(
                    "; its {n} image{} removed with it",
                    if n == 1 { " was" } else { "s were" }
                )
            } else {
                String::new()
            };
            let files = missing_files_note(item.attachments.len())
                .map_or_else(String::new, |f| format!(" {f}"));
            card.note(now, &format!("Copied and removed. Paste it into a prompt bar to edit or keep it{imgs}.{files}"));
        }
        Ev::Peek(Action::Steer(_), Ok(item)) if !item.images.is_empty() => {
            card.note(now, "Steer is text only. This prompt carries images, so it stays staged and runs as a turn of its own.");
        }
        Ev::Peek(Action::Steer(_), Ok(item)) if !item.attachments.is_empty() => {
            card.note(now, "Steer is text only. This prompt carries files, so it stays staged and runs as a turn of its own.");
        }
        Ev::Peek(Action::Steer(i), Ok(item)) => {
            let shown = card
                .queued
                .clone()
                .unwrap_or_else(|| s.lane.card.queued.clone());
            card.queued = Some(without(&shown, i));
            let body = json!({ "target": id, "text": item.text, "live": true });
            post(s.ctx, s.events, id, "/api/interject", &body, move |r| {
                Some(Ev::Steered(item, i, interject_reply(r)))
            });
        }
        Ev::Steered(item, i, Ok(())) => {
            post(
                s.ctx,
                s.events,
                id,
                "/api/fleet/queue/remove",
                &remove_body(id, i, &item.text),
                |_| None,
            );
        }
        Ev::Steered(_, _, Err(why)) => {
            card.queued = None;
            card.note(
                now,
                &format!(
                    "Not steered: {why}. It stays staged and runs as this agent's next prompt."
                ),
            );
        }
        _ => {}
    }
    None
}

/// `/api/interject`'s answer (the bridge reads the whole envelope: a refusal carries `error`).
fn interject_reply(r: Result<String, EngineError>) -> Result<(), String> {
    let v: Option<Json> = r.ok().and_then(|b| serde_json::from_str(&b).ok());
    if v.as_ref().and_then(|v| v.get("ok")).and_then(Json::as_bool) == Some(true) {
        return Ok(());
    }
    Err(v
        .as_ref()
        .and_then(|v| v.get("error"))
        .and_then(Json::as_str)
        .filter(|e| !e.is_empty())
        .unwrap_or("the engine refused the note")
        .to_owned())
}

/// Push now's replies: spawn the parallel lane, hand it the prompt, then take the item off this queue.
fn on_push(s: &Step<'_, '_>, card: &mut Card, ev: Ev) {
    let (lane, now) = (s.lane, s.now);
    let id = lane.id.as_str();
    match ev {
        Ev::Peek(Action::Push(_), Err(why)) => {
            card.pushing = false;
            card.note(now, &format!("Not pushed: {why}."));
        }
        Ev::Peek(Action::Push(i), Ok(item)) => {
            let names: Vec<&str> = s.lanes.iter().map(|l| l.name.as_str()).collect();
            let name = push::push_lane_name(&lane.name, &names);
            let src = busy(lane);
            card.note(
                now,
                &push::parallel_push_notice(&lane.name, &name, None, src),
            );
            let mut body = json!({ "cwd": push::main_checkout_cwd(&lane.cwd), "name": name, "worktree": true });
            if !lane.card.model.is_empty() {
                body["model"] = json!(lane.card.model);
            }
            post(s.ctx, s.events, id, "/api/fleet/spawn", &body, move |r| {
                Some(Ev::Spawned(item, i, name, src, spawn_reply(r)))
            });
        }
        Ev::Spawned(item, _, _, _, Err((why, code))) => {
            card.pushing = false;
            card.note(
                now,
                &push::parallel_push_refusal(&why, code.as_deref(), item.images.len()),
            );
        }
        Ev::PushRemoved(notice, item, i, gone) => {
            card.pushing = false;
            // Out of the shown list until a status asked after this lands (it may still list the item).
            let shown = card
                .queued
                .clone()
                .unwrap_or_else(|| lane.card.queued.clone());
            card.queued = Some(without_item(&shown, &item, i));
            card.held_at = Some(now);
            card.note(
                now,
                &if gone {
                    notice
                } else {
                    format!(
                        "{notice} {} had already started it as its next turn, so it runs in both.",
                        lane.name
                    )
                },
            );
        }
        _ => {}
    }
}

/// A pushed prompt waiting for the new lane to take it.
#[derive(Debug)]
pub(crate) struct Accept {
    seq: u64,
    new_id: String,
    full: String,
    item: Item,
    i: usize,
    name: String,
    branch: String,
    src: push::Source,
}

/// The new lane took the prompt: the item leaves the source's queue, guarded by its text.
fn accept(ctx: &AreaCtx<'_>, events: &Events, lane: &Lane, a: &Accept) {
    let notice = push::parallel_push_notice(&lane.name, &a.name, Some(&a.branch), a.src);
    let id = lane.id.as_str();
    post(
        ctx,
        events,
        id,
        "/api/fleet/queue/remove",
        &remove_body(id, a.i, &a.item.text),
        {
            let (item, i) = (a.item.clone(), a.i);
            move |r| Some(Ev::PushRemoved(notice, item, i, ok_of(data(r).as_ref())))
        },
    );
}

impl Lanes {
    /// Copy and remove: once the view wrote the copy, the guarded remove goes out.
    pub(super) fn remove_after_copy(&mut self, ctx: &AreaCtx<'_>) {
        if !std::mem::take(&mut self.copy_written) {
            return;
        }
        let Some((id, i, item)) = self.after_copy.take() else {
            return;
        };
        let body = remove_body(&id, i, &item.text);
        post(
            ctx,
            &self.events,
            &id,
            "/api/fleet/queue/remove",
            &body,
            move |r| Some(Ev::CopyRemoved(item, i, ok_of(data(r).as_ref()))),
        );
    }

    /// On a status poll: a pushed lane that reports a turn (working, or turns run) took its prompt.
    pub(super) fn accept_started(&mut self, ctx: &AreaCtx<'_>, lanes: &[Lane]) {
        for (id, card) in &mut self.cards {
            let started = card.accept.as_ref().is_some_and(|a| {
                lanes
                    .iter()
                    .any(|l| l.id == a.new_id && (l.status == "working" || l.turns > 0))
            });
            if !started {
                continue;
            }
            if let (Some(acc), Some(lane)) =
                (card.accept.take(), lanes.iter().find(|l| &l.id == id))
            {
                accept(ctx, &self.events, lane, &acc);
            }
        }
    }
}

/// `/api/fleet/spawn`'s answer: the new lane's id and folder and its branch, or the refusal and its code.
fn spawn_reply(
    r: Result<String, EngineError>,
) -> Result<(String, String, String), (String, Option<String>)> {
    let d = data(r);
    match d.as_ref() {
        Some(d) if ok_of(Some(d)) => {
            let at = |p: &[&str]| {
                p.iter()
                    .try_fold(d, |v, k| v.get(k))
                    .and_then(Json::as_str)
                    .unwrap_or("")
                    .to_owned()
            };
            let (id, cwd, branch) = (
                at(&["lane", "id"]),
                at(&["lane", "cwd"]),
                at(&["worktree", "branch"]),
            );
            // `pushToNewLane`: an ok without the lane or its worktree is a refusal.
            if id.is_empty() || branch.is_empty() {
                return Err((reason_of(Some(d), "the engine refused the agent"), None));
            }
            Ok((id, cwd, branch))
        }
        _ => Err((
            reason_of(d.as_ref(), "the engine refused the agent"),
            d.as_ref()
                .and_then(|d| d.get("code"))
                .and_then(Json::as_str)
                .map(str::to_owned),
        )),
    }
}

/// The new lane's prompt reply: its first NDJSON event decides whether the prompt was taken.
fn first_event(r: Result<String, EngineError>) -> Result<(), String> {
    let body = r.map_err(|e| e.to_string())?;
    // A heartbeat is not the turn: skip `ping` lines.
    let first = body
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<Json>(l).ok())
        .find(|e| e.get("type").and_then(Json::as_str) != Some("ping"));
    match first {
        Some(e) if e.get("type").and_then(Json::as_str) == Some("error") => Err(e
            .get("message")
            .and_then(Json::as_str)
            .unwrap_or("error")
            .to_owned()),
        Some(_) => Ok(()),
        None => Err("the stream closed before the turn started".to_owned()),
    }
}

/// `missingFilesNote`: this card has no file bar yet, so staged files never come back to it.
fn missing_files_note(n: usize) -> Option<String> {
    match n {
        0 => None,
        1 => Some("1 attached file is no longer available; add it again.".to_owned()),
        _ => Some(format!(
            "{n} attached files are no longer available; add them again."
        )),
    }
}

impl super::transcript::LaneLog {
    /// Appends a user turn the card sent itself (a pushed prompt).
    pub(crate) fn push_user(&mut self, text: &str, images: usize) {
        let id = self.next_id("t");
        self.turns.push(TurnRow {
            id,
            role: Role::User,
            text: text.to_owned(),
            thinking: None,
            tools: Vec::new(),
            error: None,
            images,
        });
    }
}

impl super::transcript::LaneLog {
    /// Drops the last user turn reading `text` (a pushed prompt the new lane refused).
    pub(crate) fn drop_user(&mut self, text: &str) {
        if let Some(at) = self
            .turns
            .iter()
            .rposition(|t| t.role == Role::User && t.text == text)
        {
            self.turns.remove(at);
        }
    }
}

impl Card {
    /// `setLaneNote`: a transient card notice, never part of the transcript or its copy text.
    pub(super) fn note(&mut self, now: f64, text: &str) {
        self.note = Some((text.to_owned(), now));
        // `setLaneNote` scrolls the pane to its end so the note is seen.
        self.jump = Some(f32::MAX);
    }

    /// The composer holds a draft that an Update must not overwrite.
    pub(super) fn has_draft(&self) -> bool {
        !self.draft.trim().is_empty() || !self.images.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_heartbeat_is_not_acceptance() {
        let ping_then_error =
            Ok("{\"type\":\"ping\"}\n{\"type\":\"error\",\"message\":\"file gone\"}\n".to_owned());
        assert_eq!(first_event(ping_then_error), Err("file gone".to_owned()));
        assert_eq!(
            first_event(Ok("{\"type\":\"ping\"}\n".to_owned())),
            Err("the stream closed before the turn started".to_owned())
        );
        assert_eq!(
            first_event(Ok("{\"type\":\"token\",\"text\":\"x\"}".to_owned())),
            Ok(())
        );
    }

    #[test]
    fn spawn_ok_without_lane_is_a_refusal() {
        let bare = Ok(r#"{"ok":true,"data":{"ok":true}}"#.to_owned());
        assert_eq!(
            spawn_reply(bare),
            Err(("the engine refused the agent".to_owned(), None))
        );
        let full = Ok(r#"{"ok":true,"data":{"ok":true,"lane":{"id":"l","cwd":"/w"},"worktree":{"branch":"b"}}}"#.to_owned());
        assert_eq!(spawn_reply(full), Ok(("l".into(), "/w".into(), "b".into())));
    }
}
