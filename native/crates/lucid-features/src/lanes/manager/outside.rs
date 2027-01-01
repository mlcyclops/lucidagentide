// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Calls of a lane's omp that omp does not ask about itself: a web read, a web search, a call of a sub-agent, and the
//! check before a call in full auto-mode (`webRead`, `precheckCall` and `approveCall` of `desktop/fleet_lanes.ts`).
//! The waits block the caller's thread until the lane's card is answered or its time is up.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};

use lucid_session::agent_turn::{CHANGES_SETTINGS, WebRule, WebTarget, settings_refused};
use serde_json::Value;

use super::{Lane, LaneManager, locked, shown_part};
use crate::lanes::view::LaneEvent;

/// What the rules say about a web search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a new answer must be handled")]
pub enum WebSearch {
    /// It runs.
    Allow,
    /// The lane's card asks.
    Ask,
    /// It does not run.
    Block,
}

/// Whether web addresses may be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS record")]
pub struct WebAnswer {
    /// Whether the call may run.
    pub allow: bool,
    /// Why not, for the agent.
    pub reason: String,
    /// Every site is open in the lane, so it does not matter where one leads.
    pub any_site: bool,
}

impl WebAnswer {
    fn new(allow: bool, reason: impl Into<String>) -> Self {
        Self {
            allow,
            reason: reason.into(),
            any_site: false,
        }
    }
}

impl LaneManager {
    /// The lane's omp, or a sub-agent of it, wants to open web addresses, all of them or none. What a person allowed
    /// in this turn goes on, the rest is asked like any other call of the lane. Blocks.
    pub fn web_read(&self, lane_id: &str, tool: &str, targets: &[(String, bool)]) -> WebAnswer {
        let Some(lane) = self.inner.lane(lane_id) else {
            return WebAnswer::new(false, "LUCID does not know this lane");
        };
        let session = lane.state().session_id.clone().unwrap_or_default();
        let reference = lane.reference();
        let remote = lane.flags.remote.load(Ordering::SeqCst);
        for (url, direct) in targets {
            let target = WebTarget {
                url,
                direct: *direct,
            };
            // `Ok` is settled by the rules, `Err` is the site to ask about.
            let settled = |tell: bool| {
                match self.inner.host.web_rule(&reference, &session, target) {
                    WebRule::Refuse(reason) => {
                        if tell {
                            let summary = shown_part(&format!("{tool}: {url}"), 300);
                            let blocked = LaneEvent::Blocked {
                                summary,
                                reason: reason.clone(),
                            };
                            self.inner.emit(&lane, &blocked);
                        }
                        Ok(WebAnswer::new(false, reason))
                    }
                    WebRule::Allow if !remote => Ok(WebAnswer::new(true, "")),
                    // A remote lane's pairing decides about each, so the rules alone open nothing.
                    rule => {
                        if locked(&lane.opened).contains(url) {
                            Ok(WebAnswer::new(true, ""))
                        } else {
                            Err(rule)
                        }
                    }
                }
            };
            let answer = settled(true).unwrap_or_else(|_| {
                // One question at a time, each checked again when its turn comes.
                let _turn = locked(&lane.asking);
                settled(false)
                    .unwrap_or_else(|rule| self.ask_to_open(&lane, &session, tool, url, rule))
            });
            if !answer.allow {
                return answer;
            }
        }
        let any_site =
            !remote && lane.flags.auto.load(Ordering::SeqCst) && self.inner.host.any_site(&session);
        WebAnswer {
            any_site,
            ..WebAnswer::new(true, "")
        }
    }

    fn ask_to_open(
        &self,
        lane: &Arc<Lane>,
        session: &str,
        tool: &str,
        url: &str,
        rule: WebRule,
    ) -> WebAnswer {
        let (to, from) = mpsc::channel();
        let done = move |allow| {
            let _ = to.send(allow);
        };
        let id = format!("web-{}", self.inner.next.fetch_add(1, Ordering::Relaxed));
        if let WebRule::Ask(site) = rule {
            lane.turns.ask_site(session, &id, tool, site, done);
        } else {
            // The rules allow it, and a person decides anyway: asked as the call it is.
            let input = serde_json::json!({ "url": url });
            lane.turns
                .decide(session, &id, None, ("fetch", &input), done);
        }
        // A turn that ends drops the question: nobody said yes.
        if from.recv().unwrap_or(false) {
            locked(&lane.opened).insert(url.to_owned());
            WebAnswer::new(true, "")
        } else {
            let start = shown_part(url, 200);
            WebAnswer::new(
                false,
                format!("opening {start} was not allowed. Go on without it, or ask the user"),
            )
        }
    }

    /// Full auto-mode refuses a change of the settings, and the agent learns why before it makes the call.
    pub fn precheck_call(&self, lane_id: &str, tool: &str, input: &Value) -> WebAnswer {
        let Some(lane) = self.inner.lane(lane_id) else {
            return WebAnswer::new(false, "this agent is gone");
        };
        let refused = lane.flags.auto.load(Ordering::SeqCst)
            && settings_refused(tool, input, Path::new(&lane.cwd));
        if refused {
            WebAnswer::new(
                false,
                format!(
                    "{CHANGES_SETTINGS}, which full auto does not allow. Ask the user to do it"
                ),
            )
        } else {
            WebAnswer::new(true, "")
        }
    }

    /// A call of a sub-agent of this lane, or a web search, that omp does not ask about: decided as if omp had asked.
    /// Blocks.
    pub fn approve_call(&self, lane_id: &str, tool: &str, input: &Value) -> WebAnswer {
        let no = || {
            let reason =
                format!("this {tool} call was not allowed. Go on without it, or ask the user");
            WebAnswer::new(false, reason)
        };
        let Some(lane) = self.inner.lane(lane_id) else {
            return no();
        };
        let session = lane.state().session_id.clone();
        if tool == "web_search" {
            match self.inner.host.web_search(session.as_deref()) {
                WebSearch::Block => return no(),
                WebSearch::Allow if !lane.flags.remote.load(Ordering::SeqCst) => {
                    return WebAnswer::new(true, "");
                }
                WebSearch::Allow | WebSearch::Ask => {}
            }
        }
        let refused = self.precheck_call(lane_id, tool, input);
        let (to, from) = mpsc::channel();
        let id = format!("call-{}", self.inner.next.fetch_add(1, Ordering::Relaxed));
        let session = session.unwrap_or_default();
        lane.turns
            .decide(&session, &id, None, (tool, input), move |allow| {
                let _ = to.send(allow);
            });
        if from.recv().unwrap_or(false) {
            WebAnswer::new(true, "")
        } else if refused.allow {
            no()
        } else {
            refused
        }
    }
}
