// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Meetings panel (`openMeetings`, app.ts): a thin client of the Lucid Meeting Hub. The list,
//! one meeting's notes, pairing, and the one write: marking an action item done.
//!
//! Nothing is read while the panel is closed: it reads on opening, on Refresh, on a search and
//! after a write. A call the engine does not answer is shown as that, never as an empty library.
//! What a state says is decided in [`crate::meetings`]; the calls and replies live here.

mod draw;
pub(crate) mod resize;

use std::sync::{Arc, Mutex, PoisonError};

use egui::Ui;
use lucid_api::knowledge::encode_uri_component;
use lucid_api::voice::{MeetingDetailReply, MeetingTodoReply, MeetingsPairReply, MeetingsView};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::{Area, AreaCtx, AreaId, EngineCall, EngineError};
use crate::meetings::{DetailPane, ListPane, detail_pane, list_pane};

/// The search box's pause (`meetSearchTimer`).
const DEBOUNCE: f64 = 0.22;
/// The engine gives the Hub 4 s; past this it is not answering.
const DEADLINE: f64 = 15.0;
const NO_ANSWER: &str = "The engine did not answer.";

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(Meetings::default())
}

/// A call under way: replies of an older one are dropped, and a late one gives up.
#[derive(Debug, Default)]
struct Flight {
    seq: u64,
    since: Option<f64>,
}

impl Flight {
    fn start(&mut self, now: f64) -> u64 {
        self.seq += 1;
        self.since = Some(now);
        self.seq
    }

    /// Whether `seq` is the call still waited for; it is no longer after this.
    fn take(&mut self, seq: u64) -> bool {
        let ours = seq == self.seq && self.since.is_some();
        if ours {
            self.since = None;
        }
        ours
    }

    /// True once, when the call ran out of time; its reply is dropped if it still comes.
    fn expired(&mut self, now: f64) -> bool {
        let late = self.since.is_some_and(|s| now - s >= DEADLINE);
        if late {
            self.since = None;
            self.seq += 1;
        }
        late
    }
}

enum Reply {
    List(u64, Result<MeetingsView, String>),
    Detail(u64, Result<MeetingDetailReply, String>),
    Mark(u64, Result<MeetingTodoReply, String>),
    Pair(u64, Result<MeetingsPairReply, String>),
    Stored(u64, Result<Value, String>),
}

/// The list as last read.
#[derive(Debug, Default)]
enum List {
    #[default]
    Unread,
    Read(Box<MeetingsView>),
    Failed(String),
}

/// [`std::fmt::Debug`] is written by hand: it never prints the pairing code, the search or a meeting's notes.
#[derive(Default)]
struct Meetings {
    query: String,
    list: List,
    /// What the list pane paints; rebuilt when the view, the search or the selection changes.
    pane: Option<ListPane>,
    selected: Option<String>,
    /// The selected meeting's reply; `None` while it is read.
    detail: Option<Result<MeetingDetailReply, String>>,
    /// What the detail pane paints.
    shown: Option<DetailPane>,
    code: String,
    list_call: Flight,
    detail_call: Flight,
    mark_call: Flight,
    pair_call: Flight,
    store_call: Flight,
    search_due: Option<f64>,
    /// The egui pass the panel was last drawn in: a gap means it was closed.
    drawn: Option<u64>,
    /// Kept to send from [`Area::background`].
    egui: Option<egui::Context>,
    inbox: Arc<Mutex<Vec<Reply>>>,
}

impl std::fmt::Debug for Meetings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Meetings")
            .field("selected", &self.selected.is_some())
            .field("detail_read", &self.detail.is_some())
            .field("code_len", &self.code.len())
            .field("drawn", &self.drawn)
            .finish_non_exhaustive()
    }
}

/// The `data` of an engine envelope as `T`.
fn data<T: DeserializeOwned>(reply: Result<String, EngineError>) -> Result<T, String> {
    let body = reply.map_err(|e| e.to_string())?;
    let mut v = lucid_base::json::parse(&body).map_err(|_| NO_ANSWER.to_owned())?;
    if v.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err(v
            .get("error")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("The engine refused.")
            .to_owned());
    }
    serde_json::from_value(v.get_mut("data").map(Value::take).unwrap_or_default())
        .map_err(|_| "The engine's answer was not readable.".to_owned())
}

fn toast(ctx: &AreaCtx<'_>, tone: ToastTone, title: &str, desc: impl Into<String>, ms: f64) {
    ctx.toast(ToastOpts::new(title, desc.into()).tone(tone).timeout(ms));
}

impl Meetings {
    fn send<T: DeserializeOwned + 'static>(
        &self,
        ui_ctx: &egui::Context,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        wrap: impl FnOnce(Result<T, String>) -> Reply + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        let repaint = ui_ctx.clone();
        ctx.engine().call(
            call,
            Box::new(move |r| {
                let reply = wrap(data(r));
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(reply);
                repaint.request_repaint();
            }),
        );
        // So the deadline passes even when nothing else happens.
        ui_ctx.request_repaint_after(std::time::Duration::from_secs_f64(DEADLINE));
    }

    fn read_list(&mut self, ui: &egui::Context, ctx: &AreaCtx<'_>, now: f64) {
        self.search_due = None;
        let seq = self.list_call.start(now);
        let mut path = "/api/meetings?limit=50".to_owned();
        if !self.query.is_empty() {
            path.push_str("&q=");
            path.push_str(&encode_uri_component(&self.query));
        }
        self.send(ui, ctx, EngineCall::get(path), move |r| Reply::List(seq, r));
    }

    fn read_detail(&mut self, ui: &egui::Context, ctx: &AreaCtx<'_>, now: f64) {
        let Some(file) = &self.selected else { return };
        let path = format!("/api/meetings/detail?file={}", encode_uri_component(file));
        let seq = self.detail_call.start(now);
        self.detail = None;
        self.shown = None;
        self.send(ui, ctx, EngineCall::get(path), move |r| {
            Reply::Detail(seq, r)
        });
    }

    fn select(&mut self, ui: &egui::Context, ctx: &AreaCtx<'_>, file: String, now: f64) {
        self.selected = Some(file);
        self.rebuild();
        self.read_detail(ui, ctx, now);
    }

    fn mark(&mut self, ui: &egui::Context, ctx: &AreaCtx<'_>, id: &str, now: f64) {
        // One write at a time, so a double press posts once.
        if self.mark_call.since.is_some() {
            return;
        }
        let seq = self.mark_call.start(now);
        let body = json!({ "id": id, "done": true }).to_string();
        self.send(
            ui,
            ctx,
            EngineCall::post("/api/meetings/todo", body),
            move |r| Reply::Mark(seq, r),
        );
    }

    fn pair(&mut self, ui: &egui::Context, ctx: &AreaCtx<'_>, now: f64) {
        if self.pair_call.since.is_some() || self.store_call.since.is_some() {
            return;
        }
        if self.code.len() != 6 {
            toast(
                ctx,
                ToastTone::Warn,
                "Six digits",
                "Mint a pairing code in the Hub dashboard and type all six digits.",
                4000.0,
            );
            return;
        }
        let body = json!({ "code": self.code }).to_string();
        // Never leave a credential-bearing code on screen.
        self.code.clear();
        let seq = self.pair_call.start(now);
        self.send(
            ui,
            ctx,
            EngineCall::post("/api/meetings/pair", body),
            move |r| Reply::Pair(seq, r),
        );
    }

    fn pair_failed(ctx: &AreaCtx<'_>, why: String) {
        toast(ctx, ToastTone::Danger, "Pairing failed", why, 6000.0);
    }

    fn session_only(ctx: &AreaCtx<'_>, why: &str) {
        toast(
            ctx,
            ToastTone::Warn,
            "Paired for this session only",
            format!(
                "The token could not be stored: {why} You will need to pair again next launch."
            ),
            7000.0,
        );
    }

    /// Applies the replies that came in and gives up on the late ones.
    fn land(&mut self, ui: &egui::Context, ctx: &AreaCtx<'_>, now: f64) {
        let replies =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for reply in replies {
            match reply {
                Reply::List(seq, r) => {
                    if self.list_call.take(seq) {
                        self.land_list(r);
                    }
                }
                Reply::Detail(seq, r) => {
                    if self.detail_call.take(seq) {
                        self.detail = Some(r);
                        self.rebuild();
                    }
                }
                Reply::Mark(seq, r) => {
                    if !self.mark_call.take(seq) {
                        continue;
                    }
                    match r {
                        Ok(done) if done.ok => {
                            self.read_list(ui, ctx, now);
                            self.read_detail(ui, ctx, now);
                        }
                        Ok(refused) => {
                            Self::mark_failed(
                                ctx,
                                refused.error.unwrap_or_else(|| {
                                    "The Meeting Hub did not answer.".to_owned()
                                }),
                            );
                            // A refusal can mean the Hub locked: reread, so open notes go with it.
                            self.read_list(ui, ctx, now);
                            self.read_detail(ui, ctx, now);
                        }
                        Err(why) => Self::mark_failed(ctx, why),
                    }
                }
                Reply::Pair(seq, r) => {
                    if !self.pair_call.take(seq) {
                        continue;
                    }
                    match r {
                        Ok(paired) if paired.ok && !paired.token.is_empty() => {
                            // The engine vault, where `credStore` puts it in the original.
                            let body = json!({
                                "ref": paired.vault_ref, "kind": "apikey",
                                "value": paired.token, "label": "Lucid Meeting Hub",
                            })
                            .to_string();
                            let seq = self.store_call.start(now);
                            self.send(
                                ui,
                                ctx,
                                EngineCall::post("/api/vault/put", body),
                                move |r| Reply::Stored(seq, r),
                            );
                        }
                        Ok(refused) => Self::pair_failed(
                            ctx,
                            refused
                                .error
                                .unwrap_or_else(|| "The Meeting Hub did not answer.".to_owned()),
                        ),
                        Err(why) => Self::pair_failed(ctx, why),
                    }
                }
                Reply::Stored(seq, r) => {
                    if !self.store_call.take(seq) {
                        continue;
                    }
                    match r {
                        Ok(_) => toast(
                            ctx,
                            ToastTone::Ok,
                            "Paired with the Meeting Hub",
                            "The token can read your meetings and mark their action items done. Stored encrypted by your OS; revoke it any time from the Hub.",
                            5000.0,
                        ),
                        Err(why) => Self::session_only(ctx, &why),
                    }
                    self.read_list(ui, ctx, now);
                }
            }
        }
        self.expire(ui, ctx, now);
    }

    fn mark_failed(ctx: &AreaCtx<'_>, why: String) {
        toast(ctx, ToastTone::Danger, "Couldn't mark it done", why, 5000.0);
    }

    fn expire(&mut self, ui: &egui::Context, ctx: &AreaCtx<'_>, now: f64) {
        if self.list_call.expired(now) {
            self.land_list(Err(NO_ANSWER.to_owned()));
        }
        if self.detail_call.expired(now) {
            self.detail = Some(Err(NO_ANSWER.to_owned()));
            self.rebuild();
        }
        if self.mark_call.expired(now) {
            Self::mark_failed(ctx, NO_ANSWER.to_owned());
        }
        if self.pair_call.expired(now) {
            Self::pair_failed(ctx, NO_ANSWER.to_owned());
        }
        if self.store_call.expired(now) {
            Self::session_only(ctx, NO_ANSWER);
            self.read_list(ui, ctx, now);
        }
    }

    fn land_list(&mut self, r: Result<MeetingsView, String>) {
        self.list = match r {
            Ok(view) => {
                // A locked Hub returns rows as metadata: the decrypted notes must not outlive the lock.
                if !view.paired
                    || view.locked
                    || !self
                        .selected
                        .as_ref()
                        .is_some_and(|s| view.rows.iter().any(|row| &row.filename == s))
                {
                    self.selected = None;
                    self.detail = None;
                    self.detail_call = Flight {
                        seq: self.detail_call.seq + 1,
                        since: None,
                    };
                }
                List::Read(Box::new(view))
            }
            Err(why) => List::Failed(why),
        };
        self.rebuild();
    }

    /// The two panes from what is known.
    fn rebuild(&mut self) {
        let view = match &self.list {
            List::Read(view) => Some(view),
            _ => None,
        };
        self.pane = view.map(|v| list_pane(v, &self.query, self.selected.as_deref()));
        let open = view.and_then(|v| v.open_todos.as_deref());
        self.shown = match (&self.selected, &self.detail) {
            (None, _) => Some(DetailPane::Pick),
            (Some(_), None) => None,
            (Some(_), Some(Ok(r))) => Some(detail_pane(Some(r), open)),
            (Some(_), Some(Err(why))) => Some(DetailPane::Error(why.clone())),
        };
    }

    /// The label beside the title (`#meetScopeLbl`).
    fn scope(&self) -> String {
        let List::Read(v) = &self.list else {
            return String::new();
        };
        if !v.installed {
            let refused = v.error.as_deref().is_some_and(|e| !e.is_empty());
            return if refused {
                "Hub address refused".into()
            } else {
                "Hub not running".into()
            };
        }
        if !v.paired {
            "not paired".into()
        } else if v.locked {
            "locked - metadata only".into()
        } else {
            format!("{} meeting{}", v.total, if v.total == 1 { "" } else { "s" })
        }
    }
}

impl Area for Meetings {
    fn id(&self) -> AreaId {
        AreaId::Meetings
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let egui = ui.ctx().clone();
        self.egui.get_or_insert_with(|| egui.clone());
        let now = ui.input(|i| i.time);
        self.land(&egui, ctx, now);
        let pass = egui.cumulative_pass_nr();
        let opened = self.drawn.is_none_or(|d| pass > d + 1);
        self.drawn = Some(pass);
        let due = opened || self.search_due.is_some_and(|due| now >= due);
        if due && ctx.engine().is_running() {
            self.read_list(&egui, ctx, now);
        }
        draw::panel(ui, ctx, self, now);
    }

    /// A pairing or a mark is finished and reported after the panel was closed.
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(egui) = self.egui.clone() {
            self.land(&egui, ctx, ctx.time());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::fmt::Write as _;

    #[test]
    fn debug_prints_neither_the_pairing_code_nor_the_notes() {
        let detail: MeetingDetailReply = serde_json::from_value(json!({
            "ok": true, "locked": false, "error": null,
            "meeting": {"filename": "m.md", "app": "zoom", "title": "t",
                "start": "2026-09-18T14:05:00", "end": "2026-09-18T14:47:00",
                "notes": "SECRET-NOTES", "todos": [], "hasVideo": false}
        }))
        .expect("detail");
        let m = Meetings {
            code: "424242".into(),
            selected: Some("m.md".into()),
            detail: Some(Ok(detail)),
            ..Meetings::default()
        };
        let mut out = String::new();
        write!(out, "{m:?}").expect("debug");
        assert!(!out.contains("424242"), "{out}");
        assert!(!out.contains("SECRET-NOTES"), "{out}");
    }
}
