// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `usage` of the owner table, answered by this program: the usage ledger, the code activity, the
//! rate-limit budgets, the usage meter and the memory view, with the answers and the two files of
//! `tools/memory_data.ts`.
//!
//! `Usage::plan` says for one request what this program does with it. Some of the group stays with the TypeScript
//! engine, because it rests on what only that engine holds:
//!
//! - `/api/ratelimits` reads and writes a setting and calls the providers with the stored keys. Settings and keys
//!   belong to the groups `settings` and the vault.
//! - A report of rate-limit headers is signed by a held lane or carries the agent's token, and only the TypeScript
//!   engine can check either. It checks it and answers; this program keeps the reading.
//! - `/api/memory` when the summary of the harness memory cannot stand for its database (`memory.rs`).

mod activity;
mod budgets;
#[cfg(test)]
mod differential;
pub(crate) mod git_exe;
mod js;
mod ledger;
mod memory;
mod meter;
mod session;
mod sessions;
mod store;
#[cfg(test)]
mod testing;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hyper::body::Bytes;
use lucid_base::json;
use lucid_base::origin_guard::token_valid;
use lucid_models::usage_meter::{self, UsageMeterStore};
use serde_json::{Value, json};
use tokio::sync::Mutex as AsyncMutex;

use crate::engine::TOKENS;
use crate::log::log;

/// How long a usage or memory answer stands (`SNAP_TTL_MS` in `dev.ts`).
const SNAPSHOT: Duration = Duration::from_secs(8);
/// Memory answers kept, one per session.
const SNAPSHOTS: usize = 8;
/// The largest report of rate-limit headers that is read (`USAGE_REPORT_MAX` in `dev.ts`).
pub(crate) const REPORT_MAX: u64 = 64 * 1024;

/// What this program needs to know to answer for the group.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Config {
    /// The home folder, where omp and both engines keep their files.
    pub home: PathBuf,
    /// The process folder of the TypeScript engine.
    pub folder: PathBuf,
    /// The environment of this program. The tokens in it are dropped: no child gets them.
    pub env: HashMap<String, String>,
    /// The UI token of this start.
    pub ui_token: String,
    /// Where the two files of the group lie: `~/.omp/agent`, or a folder with copies of them.
    pub files: PathBuf,
}

impl Config {
    /// The configuration of an engine whose files lie where both engines look for them.
    pub fn new(
        home: PathBuf,
        folder: PathBuf,
        env: HashMap<String, String>,
        ui_token: String,
    ) -> Self {
        Self {
            files: home.join(".omp").join("agent"),
            home,
            folder,
            env,
            ui_token,
        }
    }
}

/// The names of the group's two files.
pub(crate) const FILES: [&str; 2] = ["lucid-usage-ledger.json", "lucid-code-activity.json"];

/// What happens with one request of the group.
#[derive(Debug, PartialEq)]
pub(crate) enum Plan {
    /// The TypeScript engine answers.
    Pass,
    /// The request has no UI token.
    Refuse,
    /// This program answers.
    Answer(Read),
    /// The TypeScript engine answers, and this program keeps the reading when it took it.
    Record,
}

/// What this program answers.
#[derive(Debug, PartialEq)]
pub(crate) enum Read {
    Usage,
    Activity,
    Recount,
    Budget,
    Limits,
    /// With the harness memory, which was read to decide that this program can answer.
    Memory(Value),
}

/// The parts of a request that decide.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Asked<'a> {
    pub(crate) method: &'a str,
    pub(crate) path: &'a str,
    pub(crate) query: Option<&'a str>,
    /// `x-lucid-token`.
    pub(crate) token: Option<&'a str>,
}

/// The group's state.
#[derive(Debug)]
pub struct Usage {
    home: String,
    ui_token: String,
    sessions: Mutex<sessions::Index>,
    ledger: Mutex<ledger::Ledger>,
    activity: activity::Activity,
    budgets: Mutex<budgets::Budgets>,
    memory: memory::Memory,
    meter: Arc<Mutex<Readings>>,
    /// The last answer of `/api/usage`; held while one is made, so that there is one at a time.
    report: AsyncMutex<Option<(Instant, Bytes)>>,
    snapshots: Mutex<Vec<(String, Instant, Bytes)>>,
    /// The last recount; held while one runs, and a second ask takes its result.
    counted: AsyncMutex<Bytes>,
    counts: AtomicU64,
}

/// The readings of the reports of rate-limit headers, with what puts them in the order they came in. Shared by every
/// `Usage` made on one meter.
#[derive(Debug, Default)]
pub(crate) struct Readings {
    store: UsageMeterStore,
    /// The number the next report gets when it comes in.
    arrivals: u64,
    /// Per reading key, the number of the report whose reading is kept.
    kept: HashMap<String, u64>,
}

#[cfg(test)]
impl Readings {
    /// The meter as `/api/usage/limits` shows it.
    pub(crate) fn shown(&self) -> String {
        meter::view(&self.store.view(now())).to_string()
    }
}

/// When a report of rate-limit headers came in: its number and the time.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Arrival {
    number: u64,
    at: f64,
}

impl Usage {
    /// The group on the files that `config` names. Reads nothing yet.
    pub fn new(config: Config) -> Self {
        Self::with_meter(config, Arc::default())
    }

    /// As [`Usage::new`], with the readings of the meter somewhere else.
    pub(crate) fn with_meter(config: Config, meter: Arc<Mutex<Readings>>) -> Self {
        let mut env = config.env;
        for token in TOKENS {
            env.retain(|name, _| !name.eq_ignore_ascii_case(token));
        }
        let env = Arc::new(env);
        let omp = config.home.join(".omp").join("agent");
        let [ledger, activity] = FILES.map(|name| config.files.join(name));
        // `process.cwd()`, which the engine compares with the folder a session ran in, has no links in it.
        #[cfg(unix)]
        let folder = config.folder.canonicalize().unwrap_or(config.folder);
        #[cfg(windows)]
        let folder = config.folder;
        Self {
            home: config.home.to_string_lossy().into_owned(),
            ui_token: config.ui_token,
            sessions: Mutex::new(sessions::Index::new(omp.join("sessions"))),
            ledger: Mutex::new(ledger::Ledger::new(ledger)),
            activity: activity::Activity::new(config.home.clone(), activity, Arc::clone(&env)),
            budgets: Mutex::new(budgets::Budgets::new(omp.join("agent.db"))),
            memory: memory::Memory::new(config.home, folder, env),
            meter,
            report: AsyncMutex::default(),
            snapshots: Mutex::default(),
            counted: AsyncMutex::default(),
            counts: AtomicU64::new(0),
        }
    }

    /// What happens with a request of the group. Reads at most the harness summary.
    pub(crate) fn plan(&self, asked: Asked<'_>) -> Plan {
        let read = match asked.path {
            "/api/usage" => Some(Read::Usage),
            "/api/usage/limits" => Some(Read::Limits),
            "/api/budget" => Some(Read::Budget),
            "/api/code-activity" => {
                let count = url::form_urlencoded::parse(asked.query.unwrap_or_default().as_bytes())
                    .find(|(name, _)| name == "count");
                Some(if count.is_some_and(|(_, v)| v == "1") {
                    Read::Recount
                } else {
                    Read::Activity
                })
            }
            "/api/usage/limits/report" if asked.method == "POST" => return Plan::Record,
            "/api/memory" => None,
            _ => return Plan::Pass,
        };
        if !token_valid(asked.token, &self.ui_token) {
            return Plan::Refuse;
        }
        match read {
            Some(read) => Plan::Answer(read),
            None => self
                .memory
                .harness()
                .map_or(Plan::Pass, |h| Plan::Answer(Read::Memory(h))),
        }
    }

    /// Notes that a report of rate-limit headers came in, before the TypeScript engine is asked.
    pub(crate) fn arrived(&self) -> Arrival {
        let mut readings = self.meter.lock().expect("lock poisoned");
        readings.arrivals += 1;
        Arrival {
            number: readings.arrivals,
            at: now(),
        }
    }

    /// Keeps the reading of a report the TypeScript engine took, as of when it came in. A report that came in
    /// before the one whose reading is kept for the same provider and auth is dropped: the engine records in the
    /// order reports come in, and their answers here may come in another order.
    pub(crate) fn record(&self, report: &[u8], arrival: Arrival) {
        let Ok(report) = json::from_slice::<Value>(report) else {
            return;
        };
        let provider = report.get("provider").and_then(Value::as_str);
        let auth = report
            .get("headers")
            .and_then(|h| usage_meter::parse_usage_headers(h, arrival.at));
        let (Some(provider), Some(parsed)) = (provider, auth) else {
            return;
        };
        let key = usage_meter::reading_key(provider.trim(), parsed.auth);
        let mut readings = self.meter.lock().expect("lock poisoned");
        if readings.kept.get(&key).is_some_and(|&n| n > arrival.number) {
            return;
        }
        if readings.store.record(&report, arrival.at) {
            readings.kept.insert(key, arrival.number);
        }
    }

    /// The reply body for `read`. `session` is the id of the session that is open, which only the memory view needs.
    pub(crate) async fn answer(self: &Arc<Self>, read: Read, session: Option<String>) -> Bytes {
        let done = match read {
            Read::Usage => self.usage().await,
            Read::Activity => self.blocking(|u| Ok(u.activity.cached())).await,
            Read::Recount => self.recount().await,
            Read::Budget => self.blocking(|u| Ok(u.budgets())).await,
            Read::Limits => {
                let readings = self.meter.lock().expect("lock poisoned");
                Ok(ok(&meter::view(&readings.store.view(now()))))
            }
            Read::Memory(harness) => self.memory_snapshot(harness, session).await,
        };
        done.unwrap_or_else(|why| {
            // Word for word what the engine answers, with the reason in the log only.
            log(format_args!("usage: {why}"));
            Bytes::from_static(br#"{"ok":false,"error":"internal error"}"#)
        })
    }

    /// Runs `work` where it may block.
    async fn blocking(
        self: &Arc<Self>,
        work: impl FnOnce(&Self) -> std::io::Result<Value> + Send + 'static,
    ) -> Result<Bytes, String> {
        let usage = Arc::clone(self);
        tokio::task::spawn_blocking(move || work(&usage).map(|data| ok(&data)))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
    }

    fn budgets(&self) -> Value {
        self.budgets.lock().expect("lock poisoned").read()
    }

    async fn usage(self: &Arc<Self>) -> Result<Bytes, String> {
        let mut kept = self.report.lock().await;
        if let Some((at, body)) = kept.as_ref()
            && at.elapsed() <= SNAPSHOT
        {
            return Ok(body.clone());
        }
        let at = Instant::now();
        let body = self
            .blocking(|u| {
                let mut sessions = u.sessions.lock().expect("lock poisoned");
                Ok(u.ledger
                    .lock()
                    .expect("lock poisoned")
                    .report(&mut sessions))
            })
            .await?;
        *kept = Some((at, body.clone()));
        Ok(body)
    }

    async fn recount(self: &Arc<Self>) -> Result<Bytes, String> {
        let before = self.counts.load(Ordering::Acquire);
        let mut counted = self.counted.lock().await;
        // One finished while this one waited for it.
        if self.counts.load(Ordering::Acquire) != before {
            return Ok(counted.clone());
        }
        let body = self
            .blocking(|u| {
                let files = u.sessions.lock().expect("lock poisoned").list();
                Ok(u.activity.count(&files))
            })
            .await?;
        counted.clone_from(&body);
        self.counts.fetch_add(1, Ordering::Release);
        Ok(body)
    }

    async fn memory_snapshot(
        self: &Arc<Self>,
        harness: Value,
        session: Option<String>,
    ) -> Result<Bytes, String> {
        let usage = Arc::clone(self);
        tokio::task::spawn_blocking(move || usage.snapshot(&harness, session.as_deref()))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
    }

    /// `memorySnapshotMemo`: the view of one session, kept for a while.
    fn snapshot(&self, harness: &Value, id: Option<&str>) -> std::io::Result<Bytes> {
        let files = self.sessions.lock().expect("lock poisoned").list();
        let named = id.and_then(|id| session::path_by_id(&files, id));
        let key = named.unwrap_or_default().to_owned();
        {
            let kept = self.snapshots.lock().expect("lock poisoned");
            if let Some((.., body)) = kept
                .iter()
                .find(|(k, at, _)| *k == key && at.elapsed() <= SNAPSHOT)
            {
                return Ok(body.clone());
            }
        }
        let at = Instant::now();
        let path = match named {
            Some(path) => Some(path).filter(|p| Path::new(p).exists()),
            None => session::newest_for(&files, self.memory.folder().to_str()),
        };
        let session = match path {
            Some(path) => self
                .memory
                .sessions
                .lock()
                .expect("lock poisoned")
                .snapshot(path, &self.home)?,
            None => Value::Null,
        };
        let body = ok(&json!({
            "session": session,
            "compaction": self.memory.compaction(),
            "budgets": self.budgets(),
            "harness": harness,
            "aiLoc": self.memory.ailoc(),
        }));
        let mut kept = self.snapshots.lock().expect("lock poisoned");
        kept.retain(|(k, at, _)| *k != key && at.elapsed() <= SNAPSHOT);
        kept.push((key, at, body.clone()));
        if kept.len() > SNAPSHOTS {
            kept.remove(0);
        }
        Ok(body)
    }
}

#[expect(
    clippy::cast_precision_loss,
    clippy::as_conversions,
    reason = "a time in milliseconds"
)]
fn now() -> f64 {
    js::now_ms() as f64
}

/// `{"ok":true,"data":...}`.
fn ok(data: &Value) -> Bytes {
    let mut body = br#"{"ok":true,"data":"#.to_vec();
    body.append(&mut js::stringify(data));
    body.push(b'}');
    body.into()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::usage::testing::Folder;

    fn session(home: &Path, id: &str) {
        let folder = home.join(".omp").join("agent").join("sessions").join("w");
        fs::create_dir_all(&folder).expect("made");
        let turn = r#"{"type":"message","message":{"usage":{"input":1}}}"#;
        fs::write(folder.join(format!("{id}.jsonl")), turn).expect("written");
    }

    fn usage(home: &Folder, env: &[(&str, &str)]) -> Arc<Usage> {
        let env = env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Arc::new(Usage::new(Config::new(
            home.0.clone(),
            home.0.clone(),
            env,
            String::new(),
        )))
    }

    fn parsed(body: &[u8]) -> Value {
        serde_json::from_slice(body).expect("JSON")
    }

    fn report(used: &str) -> Vec<u8> {
        json!({
            "provider": "anthropic",
            "headers": {
                "anthropic-ratelimit-unified-5h-utilization": used,
                "anthropic-ratelimit-unified-status": "allowed",
            },
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn a_report_answered_after_a_newer_one_does_not_replace_it() {
        let home = Folder::new();
        let usage = usage(&home, &[]);
        let older = usage.arrived();
        let newer = usage.arrived();
        usage.record(&report("0.9"), newer);
        usage.record(&report("0.1"), older);
        let shown = usage.meter.lock().expect("lock poisoned").shown();
        assert!(shown.contains("\"percent\":90"), "{shown}");
        assert!(!shown.contains("\"percent\":10"), "{shown}");
        let newest = usage.arrived();
        usage.record(&report("0.2"), newest);
        let shown = usage.meter.lock().expect("lock poisoned").shown();
        assert!(
            shown.contains("\"percent\":20") && !shown.contains("\"percent\":90"),
            "a later report replaces it: {shown}"
        );
    }

    #[tokio::test]
    async fn a_ledger_and_a_view_stand_for_a_while() {
        let home = Folder::new();
        session(&home.0, "a");
        let usage = usage(&home, &[]);
        let ledger = usage.answer(Read::Usage, None).await;
        let view = usage
            .answer(Read::Memory(Value::Null), Some("a".to_owned()))
            .await;
        assert_eq!(parsed(&ledger)["data"]["files"], 1);
        session(&home.0, "b");
        fs::write(
            home.0
                .join(".omp")
                .join("agent")
                .join("sessions")
                .join("w")
                .join("a.jsonl"),
            "",
        )
        .expect("emptied");
        assert_eq!(usage.answer(Read::Usage, None).await, ledger);
        assert_eq!(
            usage
                .answer(Read::Memory(Value::Null), Some("a".to_owned()))
                .await,
            view
        );
        let other = usage
            .answer(Read::Memory(Value::Null), Some("b".to_owned()))
            .await;
        assert_ne!(other, view, "each session has its own view");
    }

    #[tokio::test]
    async fn a_recount_that_waited_takes_the_one_that_ran() {
        let home = Folder::new();
        let usage = usage(&home, &[]);
        let running = Arc::clone(&usage);
        let mut held = running.counted.lock().await;
        let second = tokio::spawn({
            let usage = Arc::clone(&usage);
            async move { usage.answer(Read::Recount, None).await }
        });
        // It has read the number of counts and waits for the lock.
        tokio::time::sleep(Duration::from_millis(100)).await;
        *held = Bytes::from_static(b"the one that ran");
        usage.counts.fetch_add(1, Ordering::Release);
        drop(held);
        assert_eq!(second.await.expect("answered"), "the one that ran");
        assert_ne!(
            usage.answer(Read::Recount, None).await,
            "the one that ran",
            "a later ask counts"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_child_gets_no_token_of_this_program() {
        use std::os::unix::fs::PermissionsExt as _;
        let home = Folder::new();
        let bin = home.0.join(".bun").join("bin");
        fs::create_dir_all(&bin).expect("made");
        let seen = home.0.join("env");
        fs::write(
            bin.join("omp"),
            format!("#!/bin/sh\nenv > '{}'\n", seen.display()),
        )
        .expect("written");
        fs::set_permissions(bin.join("omp"), fs::Permissions::from_mode(0o755))
            .expect("executable");
        let env = [
            ("PATH", "/bin:/usr/bin"),
            ("LUCID_MAIN_TOKEN", "a"),
            ("LUCID_VAULT_MAIN_TOKEN", "b"),
            ("Lucid_Settings_Token", "c"),
            ("KEPT", "d"),
        ];
        let usage = usage(&home, &env);
        usage.memory.compaction();
        let got = fs::read_to_string(seen).expect("omp ran");
        assert!(got.contains("KEPT=d"), "{got}");
        assert!(!got.to_ascii_uppercase().contains("TOKEN"), "{got}");
    }
}
