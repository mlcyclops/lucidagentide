// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The models a card's select offers (`getModelOptions`): the whole list of `/api/config`, without what
//! lockdown forbids or is unavailable.

use std::sync::{Arc, Mutex, PoisonError};

use super::policy::{Policy, PolicyReads};
use super::spawn::{ModelOption, fleet_model_options, parse_models};
use crate::areas::omp_lists::{FRESH_CONFIG, list_is_old};
use crate::areas::{AreaCtx, EngineCall};

/// How long (s) after a failed read the list is read again.
const RETRY_S: f64 = 10.0;

/// A landed read: its list, `None` when it failed, and whether omp's own list is still to come.
#[derive(Debug)]
struct Landed {
    /// The list and the session's current model.
    list: Option<(Vec<ModelOption>, String)>,
    old: bool,
}

/// The list and its read, kept on the fleet between frames.
#[derive(Debug, Default)]
pub(crate) struct CardModels {
    /// When the list is read next, in `egui` input time (s); `None` while nothing is due.
    due: Option<f64>,
    read_once: bool,
    inbox: Arc<Mutex<Option<Landed>>>,
    /// The unfiltered list; `None` until a read answered.
    all: Option<Vec<ModelOption>>,
    offered: Vec<ModelOption>,
    /// The model the session runs on.
    current: String,
    /// The [`PolicyReads::changes`] that `offered` was filtered with.
    policy_seen: u64,
}

impl CardModels {
    /// The labelled list, `None` until the engine named a model.
    pub(crate) fn offered(&self) -> Option<&[ModelOption]> {
        let known = self.all.as_ref().is_some_and(|all| !all.is_empty());
        known.then_some(&self.offered)
    }

    /// The model the session runs on, "" until a read answered.
    pub(crate) fn current(&self) -> &str {
        &self.current
    }

    /// A schedule's model choices as `(value, label)` (`modelOptionsHtml`): a picked model that
    /// is no longer offered stays listed.
    pub(crate) fn choices(&self, picked: &str) -> Vec<(String, String)> {
        let offered = self.offered().unwrap_or_default();
        let gone = !picked.is_empty() && !offered.iter().any(|o| o.value == picked);
        gone.then(|| (picked.to_owned(), picked.to_owned()))
            .into_iter()
            .chain(offered.iter().map(|o| (o.value.clone(), o.label.clone())))
            .collect()
    }

    /// The list may have changed: the next pump reads it again.
    pub(crate) fn reread(&mut self) {
        self.read_once = false;
    }

    /// Reads the list when due and lands the answer.
    pub(crate) fn pump(&mut self, now: f64, ctx: &AreaCtx<'_>, policy: &PolicyReads) {
        if !std::mem::replace(&mut self.read_once, true) || self.due.is_some_and(|t| now >= t) {
            self.due = None;
            // A new inbox, so a late answer to an older read never lands.
            self.inbox = Arc::default();
            self.read(ctx, "/api/config");
        }
        let landed = self
            .inbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let news = landed.is_some();
        if let Some(l) = landed {
            match l.list {
                Some((list, current)) => {
                    self.all = Some(list);
                    self.current = current;
                }
                None => self.due = Some(now + RETRY_S),
            }
            if l.old {
                self.read(ctx, FRESH_CONFIG);
            }
        }
        if news || self.policy_seen != policy.changes() {
            self.policy_seen = policy.changes();
            self.offered = match (policy.state(), &self.all) {
                (Policy::Known(rules), Some(all)) => fleet_model_options(
                    &all.iter()
                        .filter(|o| rules.allows(&o.value))
                        .cloned()
                        .collect::<Vec<_>>(),
                ),
                _ => Vec::new(),
            };
        }
    }

    fn read(&self, ctx: &AreaCtx<'_>, path: &str) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get(path),
            Box::new(move |r| {
                let body = r.ok();
                let landed = Landed {
                    old: body.as_deref().is_some_and(list_is_old),
                    list: body.and_then(|b| parse_models(&b)),
                };
                *inbox.lock().unwrap_or_else(PoisonError::into_inner) = Some(landed);
            }),
        );
    }
}
