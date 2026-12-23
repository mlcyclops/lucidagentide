// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! "Review changes" for a Fleet lane (`desktop/renderer/lane_review_panel.ts`, P-DIFFNOTE.1,
//! ADR-0782): the card's Changes button opens a dialog with what the lane changed
//! (`GET /api/fleet/review`) and a notes list beside it. Notes are kept per lane in the engine's
//! preference store (`review_notes_store.ts`, P-PERSIST.1) and go to the lane as one prompt
//! (`POST /api/fleet/review/send`), which the engine composes, scans and stages.

mod commit;
mod model;
mod store;
mod view;

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher as _;
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Id, Response, Role, Ui, WidgetInfo};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use std::fmt::Write as _;

use serde_json::Value as Json;

use super::super::{AreaCtx, EngineCall};
use model::{Anchor, Loaded, ReviewView, data, row_json};
use store::{Lanes, Note};

/// Width the card head keeps for the Changes button.
pub(super) const CHANGES_W: f32 = 28.0;
/// The egui temp-data key a Changes press leaves for [`Review::ui`].
const OPEN_REQ: &str = "fleet-review-open";

/// The card's Changes button (`data-fleet-changes`). A press asks the area to open the review of
/// `lane_id`; the button gets focus back when the dialog closes.
pub(super) fn changes_button(ui: &mut Ui, lane_id: &str, name: &str) -> Response {
    let resp = ui.add(
        egui::Button::new("\u{b1}")
            .frame(false)
            .min_size(egui::vec2(CHANGES_W - 4.0, 22.0)),
    );
    let enabled = resp.enabled();
    resp.widget_info(|| {
        WidgetInfo::labeled(
            Role::Button,
            enabled,
            "Review and commit this agent's changes",
        )
    });
    if resp.clicked() {
        let req = (lane_id.to_owned(), name.to_owned(), resp.id);
        ui.ctx()
            .data_mut(|d| d.insert_temp(Id::unique(OPEN_REQ), req));
    }
    tooltip(
        resp,
        "Changes|Opens what this agent changed: send it line notes as one prompt, or commit its staged files",
    )
}

/// A row selection inside one hunk, with the row the drag began on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sel {
    at: Anchor,
    anchor: usize,
}

/// The open note box: a new note on a range, or a note edited in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoteBox {
    New(Anchor),
    Edit(u64),
}

/// How the footer message reads (`data-tone`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Tone {
    #[default]
    Plain,
    Warn,
}

/// The open dialog (`Open` in the TS).
#[derive(Debug, Default)]
struct Open {
    lane: String,
    name: String,
    /// The Changes button: focus goes back to it.
    opener: Option<Id>,
    /// The review read this dialog waits for.
    seq: u64,
    /// The read whose diff is shown: row ids carry it, so a press never lands on a reloaded row.
    shown: u64,
    /// The notes are not read back yet; the review read starts once they are.
    wait_prefs: bool,
    /// The line under the title: loading, the summary or why nothing shows.
    base: String,
    review: Option<ReviewView>,
    sel: Option<Sel>,
    /// A drag in progress; `true` when it began on a gutter "+".
    drag: Option<bool>,
    note_box: Option<NoteBox>,
    draft: String,
    /// The box's field takes focus next frame.
    focus_box: bool,
    sending: bool,
    /// `(signature, stage id)`: a retry of the same batch stages once.
    stage: Option<(String, String)>,
    msg: String,
    tone: Tone,
    /// Scroll this range into view next frame.
    scroll_to: Option<Anchor>,
    /// The gutter "+" the arrow keys moved to `(file, hunk, row)`.
    key_row: Option<(usize, usize, usize)>,
    /// The commit panel over the dialog.
    commit: Option<commit::Panel>,
}

/// Replies landed since the last frame.
#[derive(Debug, Default)]
struct Inbox {
    prefs_pending: bool,
    /// `Ok(stored text)` or `Err` when the read failed.
    prefs: Option<Result<Option<String>, ()>>,
    review: Option<(u64, Loaded)>,
    /// `Ok` or the engine's reason (`None`: it did not answer).
    /// Each answered batch with its own lane and note ids.
    sent: Vec<(InFlight, Result<(), Option<String>>)>,
}

/// A batch the engine is staging: lane, lane name and the note ids sent.
#[derive(Debug)]
struct InFlight {
    lane: String,
    name: String,
    ids: Vec<u64>,
}

/// Review changes state, kept for the life of the Fleet area.
#[derive(Debug, Default)]
pub(super) struct Review {
    lanes: Lanes,
    /// The stored notes were read back: saving no longer risks writing over them.
    hydrated: bool,
    /// Lanes the fleet had before the notes were read back; applied once they are.
    live_before: Option<Vec<String>>,
    next_id: u64,
    open: Option<Open>,
    /// Lanes whose notes the engine is staging: one batch per lane at a time.
    sending: Vec<String>,
    /// The opener to focus once the modal layer is gone, and frames left to try.
    refocus: Option<(Id, u8)>,
    inbox: Arc<Mutex<Inbox>>,
}

fn lock(m: &Mutex<Inbox>) -> std::sync::MutexGuard<'_, Inbox> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `encodeURIComponent`.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// `newStageId`: 32 hex digits.
fn stage_id() -> String {
    let s = RandomState::new();
    format!("{:016x}{:016x}", s.hash_one(1_u8), s.hash_one(2_u8))
}

fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

impl Review {
    /// `pruneLaneReviewNotes`: the lanes of a status poll taken once the engine brought its lanes
    /// back. Notes of every other lane go, never those under the open dialog.
    pub(super) fn prune<'a>(
        &mut self,
        ids: impl Iterator<Item = &'a str> + Clone,
        ctx: &AreaCtx<'_>,
    ) {
        if !self.hydrated {
            if !self
                .live_before
                .as_ref()
                .is_some_and(|v| v.iter().map(String::as_str).eq(ids.clone()))
            {
                self.live_before = Some(ids.map(str::to_owned).collect());
            }
            return;
        }
        let open = self.open.as_ref().map(|o| o.lane.as_str());
        if store::keep_live(&mut self.lanes, |l| {
            open == Some(l) || ids.clone().any(|i| i == l)
        }) {
            self.save(ctx);
        }
    }

    fn notes(&mut self, lane: &str) -> &mut Vec<Note> {
        let at = self.lanes.iter().position(|(id, _)| id == lane);
        let at = at.unwrap_or_else(|| {
            self.lanes.push((lane.to_owned(), Vec::new()));
            self.lanes.len() - 1
        });
        &mut self.lanes[at].1
    }

    fn notes_of(&self, lane: &str) -> &[Note] {
        self.lanes
            .iter()
            .find(|(id, _)| id == lane)
            .map_or(&[], |(_, n)| n.as_slice())
    }

    /// `saveNotes`: `lane` moves to the newest place, then everything is written.
    fn touch_and_save(&mut self, lane: &str, ctx: &AreaCtx<'_>) {
        if let Some(at) = self.lanes.iter().position(|(id, _)| id == lane) {
            let l = self.lanes.remove(at);
            if !l.1.is_empty() {
                self.lanes.push(l);
            }
        }
        self.save(ctx);
    }

    fn save(&self, ctx: &AreaCtx<'_>) {
        // Deliberate: nothing is written until the stored notes were read, so a failed read never
        // replaces them with this window's (the TS keeps a localStorage mirror for that).
        if !self.hydrated {
            return;
        }
        let value = store::serialize(&self.lanes, store::PREF_MAX).map_or(Json::Null, Json::String);
        let body = serde_json::json!({ "key": store::KEY, "value": value }).to_string();
        ctx.engine()
            .call(EngineCall::post("/api/ui/prefs", body), Box::new(|_| {}));
    }

    /// Opens the review of `lane` (`openLaneReview`). A second open of the same lane keeps it.
    fn open(&mut self, lane: String, name: String, opener: Option<Id>, ctx: &AreaCtx<'_>) {
        if self.open.as_ref().is_some_and(|o| o.lane == lane) {
            return;
        }
        self.open = Some(Open {
            lane,
            name,
            opener,
            base: "Reading the agent's changes...".to_owned(),
            ..Open::default()
        });
        if self.hydrated {
            self.load(ctx);
            return;
        }
        if let Some(o) = &mut self.open {
            o.wait_prefs = true;
        }
        if lock(&self.inbox).prefs_pending {
            return;
        }
        lock(&self.inbox).prefs_pending = true;
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get("/api/ui/prefs"),
            Box::new(move |r| {
                let got = r.ok().as_deref().and_then(data).map(|d| {
                    d.get("prefs")
                        .and_then(|p| p.get(store::KEY))
                        .and_then(Json::as_str)
                        .map(str::to_owned)
                });
                let mut i = lock(&inbox);
                i.prefs_pending = false;
                i.prefs = Some(got.ok_or(()));
            }),
        );
    }

    /// Asks for the open lane's changes (`load`).
    fn load(&mut self, ctx: &AreaCtx<'_>) {
        self.next_id += 1;
        let seq = self.next_id;
        let Some(o) = &mut self.open else { return };
        o.seq = seq;
        o.wait_prefs = false;
        "Reading the agent's changes...".clone_into(&mut o.base);
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get(format!("/api/fleet/review?laneId={}", encode(&o.lane))),
            Box::new(move |r| {
                let loaded = r.map_or(Loaded::NoAnswer, |b| model::parse_review(&b));
                let mut i = lock(&inbox);
                // Only the newest read counts: an older answer landing later never replaces it.
                if i.review.as_ref().is_none_or(|(s, _)| *s < seq) {
                    i.review = Some((seq, loaded));
                }
            }),
        );
    }

    /// Closes the dialog; focus goes back to the button that opened it.
    fn close(&mut self, ui: &Ui) {
        if let Some(Open {
            opener: Some(id), ..
        }) = self.open.take()
        {
            // The modal layer keeps focus this frame and the next: ask until it lands.
            self.refocus = Some((id, 3));
            ui.memory_mut(|m| m.request_focus(id));
        }
    }

    fn set_msg(&mut self, text: &str, tone: Tone) {
        if let Some(o) = &mut self.open {
            text.clone_into(&mut o.msg);
            o.tone = tone;
        }
    }

    /// Lands replies, opens a requested review and draws the dialog.
    pub(super) fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let req = ui.ctx().data_mut(|d| {
            let id = Id::unique(OPEN_REQ);
            let req = d.get_temp::<(String, String, Id)>(id);
            d.remove::<(String, String, Id)>(id);
            req
        });
        if let Some((lane, name, opener)) = req {
            self.open(lane, name, Some(opener), ctx);
        }
        self.land(ui, ctx);
        // A dialog reopened during its lane's send shows it sending too.
        if let Some(o) = &mut self.open {
            o.sending = self.sending.contains(&o.lane);
        }
        if let Some((id, left)) = self.refocus.take()
            && left > 0
            && !ui.memory(|m| m.has_focus(id))
        {
            ui.memory_mut(|m| m.request_focus(id));
            self.refocus = Some((id, left - 1));
            ui.ctx().request_repaint();
        }
        if self.open.is_some() {
            view::dialog(ui, ctx, self);
        }
    }

    fn land(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let (prefs, review, sent) = {
            let mut i = lock(&self.inbox);
            (i.prefs.take(), i.review.take(), std::mem::take(&mut i.sent))
        };
        if let Some(Ok(raw)) = &prefs {
            self.hydrate(raw.as_deref(), ctx);
        }
        if prefs.is_some() && self.open.as_ref().is_some_and(|o| o.wait_prefs) {
            self.load(ctx);
        }
        if let Some((seq, loaded)) = review {
            self.land_review(seq, loaded, ctx);
        }
        for (flight, r) in sent {
            self.land_sent(&flight, r, ui, ctx);
        }
    }

    /// Reads the stored notes back. Lanes this window changed meanwhile keep this window's notes.
    fn hydrate(&mut self, raw: Option<&str>, ctx: &AreaCtx<'_>) {
        // Only a lane with notes was changed here: an empty entry (a review read before the
        // stored notes landed) must not hide that lane's stored notes.
        self.lanes.retain(|(_, n)| !n.is_empty());
        let touched = !self.lanes.is_empty();
        let mut stored = store::parse(raw, &mut self.next_id);
        stored.retain(|(id, _)| !self.lanes.iter().any(|(l, _)| l == id));
        stored.append(&mut self.lanes);
        self.lanes = stored;
        self.hydrated = true;
        let pruned = self.live_before.take().is_some_and(|live| {
            let open = self.open.as_ref().map(|o| o.lane.as_str());
            store::keep_live(&mut self.lanes, |l| {
                open == Some(l) || live.iter().any(|i| i == l)
            })
        });
        if touched || pruned {
            self.save(ctx);
        }
    }

    fn land_review(&mut self, seq: u64, loaded: Loaded, ctx: &AreaCtx<'_>) {
        let Some(o) = self.open.as_mut().filter(|o| o.seq == seq) else {
            return;
        };
        o.sel = None;
        if matches!(o.note_box, Some(NoteBox::New(_))) {
            o.note_box = None;
        }
        let view = match loaded {
            Loaded::NoAnswer => {
                o.review = None;
                "The engine did not answer. Press Reload to try again.".clone_into(&mut o.base);
                return;
            }
            Loaded::Refused(reason) => {
                o.review = None;
                o.base = reason;
                return;
            }
            Loaded::View(v) => v,
        };
        o.base = format!(
            "{}: {}{}",
            plural(view.files.len(), "file"),
            view.base_label,
            if view.truncated {
                ". The diff is long; only its first part is shown."
            } else {
                "."
            }
        );
        let lane = o.lane.clone();
        let notes = self.notes(&lane);
        let removed = store::rematch(&view, notes);
        let ids: Vec<u64> = notes.iter().map(|n| n.id).collect();
        let Some(o) = &mut self.open else { return };
        o.review = Some(view);
        o.shown = seq;
        if removed > 0 {
            if let Some(NoteBox::Edit(id)) = o.note_box
                && !ids.contains(&id)
            {
                o.note_box = None;
            }
            self.touch_and_save(&lane, ctx);
            self.set_msg(
                &if removed == 1 {
                    "1 note no longer matches the changes and was removed.".to_owned()
                } else {
                    format!("{removed} notes no longer match the changes and were removed.")
                },
                Tone::Warn,
            );
        }
    }

    /// Saves the open box (`saveBox`, `saveEdit`).
    fn save_box(&mut self, ctx: &AreaCtx<'_>) {
        let Some(o) = &mut self.open else { return };
        let text = o.draft.trim().to_owned();
        let lane = o.lane.clone();
        match o.note_box {
            None => {}
            Some(NoteBox::Edit(id)) => {
                if text.is_empty() {
                    self.set_msg("A note cannot be empty. Delete it instead.", Tone::Warn);
                    return;
                }
                o.note_box = None;
                o.draft.clear();
                if let Some(n) = self.notes(&lane).iter_mut().find(|n| n.id == id) {
                    n.text = text;
                    self.touch_and_save(&lane, ctx);
                }
                self.set_msg("", Tone::Plain);
            }
            Some(NoteBox::New(at)) => {
                if text.is_empty() {
                    self.set_msg("Write the note first, or press Esc to cancel.", Tone::Warn);
                    return;
                }
                let Some(f) = o.review.as_ref().and_then(|r| r.files.get(at.file)) else {
                    return;
                };
                let rows = f.hunks[at.hunk].rows[at.from..=at.to].to_vec();
                let path = f.path.clone();
                o.note_box = None;
                o.sel = None;
                o.draft.clear();
                self.next_id += 1;
                let id = self.next_id;
                self.notes(&lane).push(Note {
                    id,
                    path,
                    rows,
                    text,
                    at: Some(at),
                    restored: false,
                });
                self.touch_and_save(&lane, ctx);
                self.set_msg("", Tone::Plain);
            }
        }
    }

    /// Opens the box on the selection (`openBox`).
    fn open_box(&mut self) {
        if let Some(o) = &mut self.open
            && o.note_box.is_none()
            && let Some(s) = o.sel
        {
            o.note_box = Some(NoteBox::New(s.at));
            o.draft.clear();
            o.focus_box = true;
        }
    }

    fn delete(&mut self, id: u64, ctx: &AreaCtx<'_>) {
        let Some(o) = &mut self.open else { return };
        if o.note_box == Some(NoteBox::Edit(id)) {
            o.note_box = None;
        }
        let lane = o.lane.clone();
        self.notes(&lane).retain(|n| n.id != id);
        self.touch_and_save(&lane, ctx);
    }

    /// Sends the open lane's notes as one prompt (`send`).
    fn send(&mut self, ctx: &AreaCtx<'_>) {
        let Some(o) = &self.open else { return };
        if self.sending.contains(&o.lane) || o.note_box.is_some() {
            return;
        }
        let lane = o.lane.clone();
        let notes = self.notes_of(&lane);
        if notes.is_empty() {
            return;
        }
        let mut payload = String::from("[");
        for (k, n) in notes.iter().enumerate() {
            if k > 0 {
                payload.push(',');
            }
            let _ = write!(
                payload,
                r#"{{"path":{},"rows":["#,
                Json::from(n.path.as_str())
            );
            for (j, r) in n.rows.iter().enumerate() {
                if j > 0 {
                    payload.push(',');
                }
                row_json(r, &mut payload);
            }
            let _ = write!(payload, r#"],"text":{}}}"#, Json::from(n.text.as_str()));
        }
        payload.push(']');
        let ids = notes.iter().map(|n| n.id).collect();
        let Some(o) = &mut self.open else { return };
        let stage = match o.stage.take() {
            Some((sig, id)) if sig == payload => id,
            _ => stage_id(),
        };
        let body = format!(
            r#"{{"laneId":{},"notes":{payload},"stageId":"{stage}"}}"#,
            Json::from(lane.as_str())
        );
        o.stage = Some((payload, stage));
        o.sending = true;
        o.msg.clear();
        self.sending.push(lane.clone());
        let flight = InFlight {
            lane,
            name: o.name.clone(),
            ids,
        };
        let inbox = Arc::clone(&self.inbox);
        // Deliberate: one call. The TS bridge retries with growing timeouts; the Engine owns timing.
        ctx.engine().call(
            EngineCall::post("/api/fleet/review/send", body),
            Box::new(move |r| {
                let d = r.ok().as_deref().and_then(data);
                let got = match d {
                    None => Err(None),
                    Some(d) if d.get("ok").and_then(Json::as_bool) == Some(true) => Ok(()),
                    Some(d) => Err(d.get("reason").and_then(Json::as_str).map(str::to_owned)),
                };
                lock(&inbox).sent.push((flight, got));
            }),
        );
    }

    fn land_sent(
        &mut self,
        flight: &InFlight,
        r: Result<(), Option<String>>,
        ui: &Ui,
        ctx: &AreaCtx<'_>,
    ) {
        self.sending.retain(|l| *l != flight.lane);
        let here = self.open.as_ref().is_some_and(|o| o.lane == flight.lane);
        if let Some(o) = self.open.as_mut().filter(|_| here) {
            o.sending = false;
        }
        if let Err(reason) = r {
            if here {
                let text = reason.filter(|r| !r.is_empty()).map_or_else(
                        || "Not sent: the engine did not answer in time. Your notes are kept; press Send again and they are sent once.".to_owned(),
                        |r| {
                            let r = r.trim_end();
                            let r = r.strip_suffix(['.', '!']).unwrap_or(r);
                            format!("Not sent: {r}. Your notes are kept.")
                        },
                    );
                self.set_msg(&text, Tone::Warn);
            }
            return;
        }
        self.notes(&flight.lane)
            .retain(|n| !flight.ids.contains(&n.id));
        self.touch_and_save(&flight.lane, ctx);
        if here {
            self.close(ui);
        }
        // PORT-QUIRK: the TS then calls `deps.revealLane` to bring the lane's card up; the Rust
        // grid cannot scroll a card into view yet, so the toast is all that shows.
        ctx.toast(
            ToastOpts::new(
                format!(
                    "Sent {} to {}",
                    plural(flight.ids.len(), "note"),
                    flight.name
                ),
                "They went as one prompt on the agent's queue and run when it is free.",
            )
            .tone(ToastTone::Ok)
            .timeout(6000.0),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_like_encode_uri_component() {
        assert_eq!(encode("lane-1_a.b"), "lane-1_a.b");
        assert_eq!(encode("a b/c&d\u{e9}"), "a%20b%2Fc%26d%C3%A9");
    }

    #[test]
    fn stage_ids_are_32_hex_and_fresh() {
        let a = stage_id();
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(a, stage_id());
    }
}
