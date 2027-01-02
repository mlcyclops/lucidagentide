// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The import of a chat export, one at a time, as a job of its own thread: the request answers at once, and the app
//! asks how far it is. The job holds a guard while it runs, so that the group keeps its owner until it has ended.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use lucid_base::path_guard::path_within;
use lucid_vault::personal::adapters::{self, UNRECOGNIZED, Vendor};
use lucid_vault::personal::distiller::Extractor;
use lucid_vault::personal::export::AuditEvent;
use lucid_vault::personal::importer::{self, MODEL_IMPORT_CAP, Options, Tick};
use lucid_vault::personal::ops;
use lucid_vault::personal::{Error, Object, Text, Value};
use tokio::runtime::Handle;

use super::{GROUP, Personal, count, is_true, js_trim, no, text, yes};
use crate::log::log;
use crate::usage::js::now_ms;

/// After a stop that the job does not follow in this time, it counts as stopped.
const CANCEL_GRACE_MS: i64 = 15_000;
/// How long a job waits for a change of owners that is under way.
const GUARD_WAIT: Duration = Duration::from_secs(30);
/// The export is read by recursion, as deep as it nests.
const STACK: usize = 16 << 20;

const CHOOSE: &str = "Choose your exported folder, .json, or .zip.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Running,
    Done,
    Failed,
    Cancelled,
}

impl State {
    const fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// The last import of this program.
pub(super) struct Job {
    id: String,
    state: State,
    vendor: Option<Text>,
    at: Tick,
    started: i64,
    updated: i64,
    cancel: Arc<AtomicBool>,
    asked_to_stop: Option<i64>,
    result: Option<Object>,
    error: Option<Value>,
    thread: Option<JoinHandle<()>>,
}

impl Job {
    /// Counts a stop that took too long as done.
    fn give_up(&mut self, now: i64) {
        if self.state == State::Running
            && self
                .asked_to_stop
                .is_some_and(|at| now - at >= CANCEL_GRACE_MS)
        {
            self.state = State::Cancelled;
            self.updated = now;
        }
    }

    fn stop(&mut self, now: i64) {
        self.asked_to_stop = Some(now);
        self.updated = now;
        self.cancel.store(true, Ordering::Relaxed);
    }

    fn view(&self) -> Object {
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "a time in milliseconds is far below 2^53"
        )]
        let time = |ms: i64| Value::Number(ms as f64);
        let mut view = Object::new()
            .with("jobId", self.id.as_str())
            .with("state", self.state.name());
        if let Some(vendor) = &self.vendor {
            view.set("vendor", vendor.clone());
        }
        let mut view = view
            .with("messages", count(self.at.messages))
            .with("totalMessages", count(self.at.total_messages))
            .with("conversations", count(self.at.conversations))
            .with("totalConversations", count(self.at.total_conversations))
            .with("learned", count(self.at.learned))
            .with("blocked", count(self.at.blocked))
            .with("startedAt", time(self.started))
            .with("updatedAt", time(self.updated));
        if let Some(at) = self.asked_to_stop {
            view.set("cancelRequestedAt", time(at));
        }
        if let Some(result) = &self.result {
            view.set("result", result.clone());
        }
        if let Some(error) = &self.error {
            view.set("error", error.clone());
        }
        view
    }
}

/// What a request asked to have imported.
struct Wanted {
    path: String,
    /// As posted; `None` for not named.
    vendor: Option<Value>,
    model: bool,
}

impl Personal {
    fn job(&self) -> MutexGuard<'_, Option<Job>> {
        self.job.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `{ok:true,jobId}`, or why no import began.
    pub(super) fn start_import(&self, body: &Object) -> Object {
        let wanted = Wanted {
            path: text(body.get("path")).into_string(),
            vendor: body.get("vendor").filter(|v| **v != Value::Null).cloned(),
            model: is_true(body.get("model")),
        };
        let now = now_ms();
        let mut slot = self.job();
        if let Some(job) = slot.as_mut() {
            job.give_up(now);
            if job.state == State::Running {
                return no("An import is already running.");
            }
        }
        let Some(me) = self.me.upgrade() else {
            return no("LUCID is ending.");
        };
        let id = ops::snowflake();
        let cancel = Arc::new(AtomicBool::new(false));
        let vendor = match &wanted.vendor {
            Some(Value::String(s)) => Some(s.clone()),
            _ => None,
        };
        // Requests are answered on threads of the runtime.
        let runtime = Handle::current();
        let (job, flag) = (id.clone(), Arc::clone(&cancel));
        let thread = std::thread::Builder::new()
            .name("import".to_owned())
            .stack_size(STACK)
            .spawn(move || me.run_job(&runtime, &job, &wanted, &flag));
        let thread = match thread {
            Ok(thread) => thread,
            Err(e) => return no(format!("The import did not start: {e}")),
        };
        *slot = Some(Job {
            id: id.clone(),
            state: State::Running,
            vendor,
            at: Tick {
                conversations: 0,
                total_conversations: 0,
                messages: 0,
                total_messages: 0,
                learned: 0,
                blocked: 0,
            },
            started: now,
            updated: now,
            cancel,
            asked_to_stop: None,
            result: None,
            error: None,
            thread: Some(thread),
        });
        yes().with("jobId", id)
    }

    /// The job's thread.
    fn run_job(&self, runtime: &Handle, id: &str, wanted: &Wanted, cancel: &AtomicBool) {
        let guard = self.at_work.get().map(|at| {
            at.runtime
                .block_on(at.guards.take(&at.served, GROUP, GUARD_WAIT))
        });
        let result = if matches!(guard, Some(None)) {
            Err("LUCID is changing its engine. Try the import again.".to_owned())
        } else {
            let run = AssertUnwindSafe(|| self.import(runtime, id, wanted, cancel));
            catch_unwind(run).unwrap_or_else(|_| Err("The import failed.".to_owned()))
        };
        let mut slot = self.job();
        // A job that was given up may have a successor by now.
        let Some(job) = slot.as_mut().filter(|job| job.id == id) else {
            return;
        };
        let (ok, result) = match result {
            Ok(result) => (true, result),
            Err(why) => (false, no(why)),
        };
        if job.state == State::Running {
            job.state = if cancel.load(Ordering::Relaxed) {
                State::Cancelled
            } else if ok {
                State::Done
            } else {
                State::Failed
            };
        }
        if !ok && job.error.is_none() {
            job.error = result.get("error").cloned();
        }
        job.result = Some(result);
        job.updated = now_ms();
    }

    /// The path of an export, which lies inside the home folder.
    fn source(&self, path: &str) -> Result<String, String> {
        let raw = js_trim(path);
        if raw.is_empty() {
            return Err(CHOOSE.to_owned());
        }
        path_within(&self.home, raw).ok_or_else(|| {
            format!(
                "Choose a folder inside {}. Imports are confined to your home folder.",
                self.home
            )
        })
    }

    /// `importChatExport`: the result of the run, or the words for why there is none.
    fn import(
        &self,
        runtime: &Handle,
        id: &str,
        wanted: &Wanted,
        cancel: &AtomicBool,
    ) -> Result<Object, String> {
        let path = self.source(&wanted.path)?;
        let prefs = self.prefs()?;
        if !prefs.enabled {
            return Err(ops::OFF.to_owned());
        }
        let scope = ops::write_scope(prefs.view());
        let locked = || match scope {
            ops::Scope::Cui => {
                "Unlock the CUI store first (select CUI and enter its passphrase).".to_owned()
            }
            ops::Scope::Work | ops::Scope::Personal => "Unlock your store first.".to_owned(),
        };
        let key = self.keys().of(scope.store()).cloned().ok_or_else(locked)?;
        let data = importer::load_export_data(Path::new(&path))?;
        let hint = match &wanted.vendor {
            None => None,
            Some(Value::String(s)) => Some(
                s.as_str()
                    .and_then(Vendor::parse)
                    .ok_or_else(|| UNRECOGNIZED.to_owned())?,
            ),
            Some(_) => return Err(UNRECOGNIZED.to_owned()),
        };
        let parsed = adapters::parse_export(&data, hint)?;
        drop(data);
        if parsed.conversations.is_empty() {
            return Err("No conversations found in that export.".to_owned());
        }
        let done = {
            let graph = self
                .store
                .read(scope.store(), &key)
                .map_err(|e| e.to_string())?;
            importer::imported(&graph, parsed.vendor, scope)
        };
        let model = wanted.model && self.complete.is_some();
        let lost = AtomicBool::new(false);
        let ask = |system: &str, user: &str| {
            self.ask_model(runtime, system, user, Some(cancel), Some(&lost))
        };
        let extractor = if model {
            Extractor::Model(&ask)
        } else {
            Extractor::Heuristic
        };
        let options = Options {
            vendor: parsed.vendor,
            scope,
            extractor: &extractor,
            max_messages: model.then_some(MODEL_IMPORT_CAP),
            cancel: Some(cancel),
            halt: Some(&lost),
            scanner_wait: importer::SCANNER_WAIT,
            done: &done,
        };
        let run = importer::gather(&self.scanner, &parsed.conversations, &options, |at| {
            let mut slot = self.job();
            if let Some(job) = slot.as_mut().filter(|job| job.id == id) {
                job.at = at;
                job.updated = now_ms();
            }
        });
        let summary = if run.is_empty() {
            run.summary()
        } else {
            let keys = self.keys();
            if keys.of(scope.store()) != Some(&key) {
                return Err(locked());
            }
            self.store
                .update(scope.store(), &key, |graph| {
                    Ok::<_, Error>(run.remember(graph))
                })
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?
        };
        self.audit(AuditEvent::FactsImported, &run.audit_fields(&summary));
        if let Some(why) = run.failure() {
            return Err(why.to_owned());
        }
        if lost.load(Ordering::Relaxed) {
            return Err(format!(
                "The model could no longer be asked, so the import stopped after {} messages. What was learned up to \
                 there is saved.",
                summary.messages
            ));
        }
        Ok(yes()
            .with("vendor", summary.vendor.as_str())
            .with("conversations", count(summary.conversations))
            .with("messages", count(summary.messages))
            .with("learned", count(summary.learned))
            .with("blocked", count(summary.blocked))
            .with("skipped", count(summary.skipped))
            .with("extractor", summary.extractor())
            .with("cancelled", summary.cancelled))
    }

    /// `estimateChatExport`: what an import would read.
    pub(super) fn estimate(&self, path: &str) -> Object {
        let estimate = self.source(path).and_then(|path| {
            let data = importer::load_export_data(Path::new(&path))?;
            let parsed = adapters::parse_export(&data, None)?;
            Ok(importer::estimate(&parsed))
        });
        match estimate {
            Ok(estimate) => yes()
                .with("vendor", estimate.vendor.as_str())
                .with("conversations", count(estimate.conversations))
                .with("userMessages", count(estimate.user_messages))
                .with("userChars", count(estimate.user_chars)),
            Err(why) => no(why),
        }
    }

    /// The last job, `null` when there is none or `id` names another.
    pub(super) fn import_status(&self, id: Option<&str>) -> Value {
        let mut slot = self.job();
        let Some(job) = slot.as_mut() else {
            return Value::Null;
        };
        job.give_up(now_ms());
        if id.is_some_and(|id| !id.is_empty() && id != job.id) {
            return Value::Null;
        }
        job.view().into()
    }

    /// Asks the running job to stop; asked again, it counts as stopped at once.
    pub(super) fn cancel_import(&self, id: Option<&str>) -> Object {
        let now = now_ms();
        let mut slot = self.job();
        let job = slot.as_mut().filter(|job| {
            job.state == State::Running && id.is_none_or(|id| id.is_empty() || id == job.id)
        });
        let Some(job) = job else {
            return Object::new().with("ok", false);
        };
        if job.asked_to_stop.is_some() {
            job.state = State::Cancelled;
            job.updated = now;
        } else {
            job.stop(now);
        }
        yes()
    }

    /// Stops the job's thread and waits up to `wait` for it. Blocks.
    pub(super) fn stop_import(&self, wait: Duration) {
        let thread = {
            let mut slot = self.job();
            let Some(job) = slot.as_mut() else {
                return;
            };
            if job.state == State::Running {
                job.stop(now_ms());
            }
            job.thread.take()
        };
        let Some(thread) = thread else {
            return;
        };
        let until = Instant::now() + wait;
        while !thread.is_finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        if !wait.is_zero() && !thread.is_finished() {
            log(format_args!("personal: an import did not stop in time"));
        }
    }
}
