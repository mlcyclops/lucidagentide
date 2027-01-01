// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The omp process that answers beside the chat (`util` of `desktop/acp_backend.ts`), for every group of this program
//! that asks a model. It has no tools. What only the TypeScript engine holds, the models it offers and what its agents
//! did, comes from it one view at a time ([`InternalCalls::side_view`]).

mod ask;
mod assist;
mod host;

use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::hash::Hasher;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use lucid_base::scanner_sidecar::{GatePolicy, Limits as ScanLimits, Scanner, scan_and_decide};
use lucid_models::short_answers::{Answer, Limits, Progress, Question, ShortAnswers};
use serde::Deserialize;
use serde_json::Value;
use tokio::runtime::Handle;

pub use ask::Ask;
pub use assist::{Assist, Post, Transport};
pub use host::Config;
use host::Shared;

use crate::SCAN_WAIT;
use crate::internal::{GateDecision, GateKind, InternalCalls};
use crate::local::Writer;
use crate::log::log;
use crate::settings::SettingsGroup;

/// The models as the TypeScript engine has them (`checkerModelInfo()`), and the buddy's pick. Empty: none.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Models {
    /// What omp offers.
    pub options: Vec<ModelOption>,
    /// The one of the main chat.
    pub current: String,
    /// The one picked for a check.
    pub recommended: String,
    /// The newest small one of the current provider.
    pub newest: String,
    /// The mid-tier one of a buddy.
    pub buddy: String,
}

/// One model omp offers.
#[derive(Debug, Clone, Default, Deserialize)]
#[non_exhaustive]
pub struct ModelOption {
    /// `provider/model`.
    pub value: String,
}

/// What is being done with the process.
#[derive(Default)]
struct Use {
    /// Questions that run or wait for their turn.
    asking: usize,
    last: Option<Instant>,
    /// Of the keys, the lock and the folder that the process was started for; 0: none yet.
    stamp: u64,
    /// The task that ends an unused process runs.
    watched: bool,
}

/// One process for the short questions of all groups.
pub struct Side {
    shared: Arc<Shared>,
    short: ShortAnswers,
    used: Mutex<Use>,
    scanner: Scanner,
}

impl fmt::Debug for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Side").finish_non_exhaustive()
    }
}

impl Side {
    /// Starts nothing. `runtime` serves the calls to the TypeScript engine and the proxy of the sandbox.
    #[must_use]
    pub fn new(
        config: Config,
        vault: lucid_vault::engine_vault::EngineVault,
        settings: Arc<SettingsGroup>,
        calls: InternalCalls,
        runtime: Handle,
    ) -> Arc<Self> {
        let scanner = Scanner::new(
            config.env.clone(),
            config.repo.root.clone(),
            ScanLimits {
                timeout: SCAN_WAIT,
                ..ScanLimits::default()
            },
        );
        let shared = Arc::new(Shared::new(config, vault, settings, calls, runtime));
        let short = ShortAnswers::new(
            Box::new(host::Host(Arc::clone(&shared))),
            Limits::default(),
            None,
        );
        Arc::new(Self {
            shared,
            short,
            used: Mutex::default(),
            scanner,
        })
    }

    /// A view of the TypeScript engine. Blocks, so not on a thread of the runtime.
    ///
    /// # Errors
    /// Why it cannot be had.
    pub fn view(&self, view: &str, arg: &str) -> Result<Value, String> {
        let asked = self.shared.calls.side_view(view, arg);
        self.shared
            .runtime
            .block_on(asked)
            .map_err(|e| e.to_string())
    }

    /// The models of now, which the rule for the next question is made of. Blocks.
    pub fn models(&self) -> Models {
        let models: Models = self
            .view("models", "")
            .and_then(|view| serde_json::from_value(view).map_err(|e| e.to_string()))
            .unwrap_or_else(|why| {
                log(format_args!("side: the models are not known: {why}"));
                Models::default()
            });
        let offered = models.options.iter().map(|o| o.value.clone()).collect();
        self.shared.offer(offered);
        models
    }

    /// The model a question goes to when `asked` was wanted (`completionModel` of `desktop/acp_backend.ts`):
    /// without a lock or a list of the organization the one asked for; else a permitted one, `asked` before the chat's
    /// `current`.
    ///
    /// # Errors
    /// None is permitted, or the rule cannot be read; in the user's words.
    pub fn pin(&self, asked: Option<&str>, current: &str) -> Result<Option<String>, String> {
        let asked = asked.filter(|m| !m.is_empty());
        let chat = asked.or(Some(current).filter(|m| !m.is_empty()));
        let rule = self.shared.rule(chat)?;
        if !rule.restricts() {
            return Ok(asked.map(str::to_owned));
        }
        rule.for_turn().map_err(str::to_owned)
    }

    /// Whether the user or the organization keeps questions to the locked routes. True when that cannot be read.
    #[must_use]
    pub fn locked(&self) -> bool {
        self.shared.locked()
    }

    /// Whether the rule lets `model` answer.
    #[must_use]
    pub fn permits(&self, model: &str) -> bool {
        let only = [model.to_owned()];
        self.shared
            .rule_of(&only, None)
            .is_ok_and(|rule| !rule.permitted().is_empty())
    }

    /// The stored key of this name.
    #[must_use]
    pub fn key(&self, name: &str) -> Option<String> {
        self.shared.key(name)
    }

    /// The gate's verdict on a block of text; `Err`: why it may not go on, also when it cannot be scanned.
    ///
    /// # Errors
    /// The reason of the block.
    pub fn scan(&self, text: &str) -> Result<(), String> {
        let decision = scan_and_decide(&self.scanner, text, &GatePolicy::default());
        if decision.block() {
            Err(decision.reason().to_owned())
        } else {
            Ok(())
        }
    }

    /// Records a question that the rule refused. `tool` is the route's name for it.
    pub fn refused(&self, tool: &str, reason: &str) {
        self.shared.refused(tool, reason);
    }

    /// Asks, and waits for the answer. Blocks; `progress` is called on this thread.
    pub fn ask(self: &Arc<Self>, question: &Question, progress: impl FnMut(Progress)) -> Answer {
        let busy = self.begin();
        let answer = self.short.ask(question, progress);
        drop(busy);
        answer
    }

    /// Opens a session for `model` ahead of the next question. Returns at once.
    pub fn warm(self: &Arc<Self>, model: Option<String>) {
        let side = Arc::clone(self);
        self.shared.runtime.spawn_blocking(move || {
            let _busy = side.begin();
            side.short.warm(model.as_deref());
        });
    }

    /// Writes a sign of life every `every` for as long as the stream's own writer is there.
    fn ping(&self, writer: &Writer, every: Duration) {
        let writer = writer.weak();
        self.shared.runtime.spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                let Some(writer) = writer.upgrade() else {
                    return;
                };
                writer.line(&serde_json::json!({ "type": "ping" }));
            }
        });
    }

    /// Ends the process for good, as the program does.
    pub fn close(&self) {
        self.short.close();
    }

    /// A process that was started before a change of the keys, the lock or the folder is ended first.
    fn begin(self: &Arc<Self>) -> Busy<'_> {
        let mut seen = DefaultHasher::new();
        self.shared.stamp(&mut seen);
        let stamp = seen.finish().max(1);
        let mut used = self.used();
        if used.stamp != 0 && used.stamp != stamp {
            self.short.restart();
        }
        used.stamp = stamp;
        used.asking += 1;
        if !used.watched {
            used.watched = true;
            let idle = self.shared.idle();
            self.shared.runtime.spawn(watch(Arc::downgrade(self), idle));
        }
        Busy(self)
    }

    fn used(&self) -> MutexGuard<'_, Use> {
        self.used.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends the process when no question was asked for `idle`.
    fn end_unused(&self, idle: Duration) {
        let mut used = self.used();
        let unused = used.asking == 0 && used.last.is_some_and(|last| last.elapsed() >= idle);
        if unused {
            used.last = None;
            self.short.restart();
        }
    }
}

/// One question is at the process.
struct Busy<'a>(&'a Side);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        let mut used = self.0.used();
        used.asking -= 1;
        used.last = Some(Instant::now());
    }
}

/// Looks now and then whether the process is still needed, until the group is gone.
async fn watch(side: Weak<Side>, idle: Duration) {
    let every = (idle / 4).clamp(Duration::from_millis(50), Duration::from_secs(30));
    loop {
        tokio::time::sleep(every).await;
        let Some(side) = side.upgrade() else {
            return;
        };
        // Ending a process waits for it.
        if tokio::task::spawn_blocking(move || side.end_unused(idle))
            .await
            .is_err()
        {
            return;
        }
    }
}

impl Shared {
    /// The audit's record of a question that the rule refused, as `desktop/dev.ts` writes it.
    fn refused(self: &Arc<Self>, tool: &str, reason: &str) {
        let (shared, tool) = (Arc::clone(self), tool.to_owned());
        let reason: String = reason.chars().take(200).collect();
        self.runtime.spawn(async move {
            let decision = GateDecision {
                kind: GateKind::Egress,
                decision: "block",
                severity: "high",
                tool,
                tier: None,
                reason,
                session_id: shared.calls.current_session().await.ok().flatten(),
                why: None,
            };
            if let Err(e) = shared.calls.record_decision(&decision).await {
                log(format_args!("side: a refusal is not in the audit: {e}"));
            }
        });
    }
}
