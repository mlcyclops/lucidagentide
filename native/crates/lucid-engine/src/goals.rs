// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `goal-reads`: what the Goal Loop panel reads of the loops of the current workspace, the routes of
//! `desktop/dev.ts` over [`lucid_jobs::goal_memory`] and [`lucid_jobs::loop_runlog`]. It writes nothing: the loop,
//! and the moves of a report between its shelves, are the TypeScript engine's.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

use hyper::StatusCode;
use lucid_jobs::goal_memory::GoalStore;
use lucid_jobs::loop_runlog::{RunStats, aggregate_runs, run_record_line, summarize_run_stats};
use lucid_jobs::report_store::Shelf;
use lucid_policy::incident_store::engine_data_root;
use lucid_workspace::host_git::{HostGit, HostGitOptions};
use serde_json::{Map, Value, json};

use crate::local::{Asked, Asker, Local, Outcome, number};
use crate::log::log;
use crate::usage::git_exe;
use crate::workspace::Workspace;

/// Reports listed, and runs shown.
const MOST_REPORTS: usize = 50;
const RECENT_RUNS: usize = 10;
/// One git call of the scope picker.
const GIT_WAIT: Duration = Duration::from_secs(5);
const GIT_CAP: usize = 2 * 1024 * 1024;

/// The reads of the Goal Loop panel.
#[derive(Debug)]
pub struct GoalReads {
    home: PathBuf,
    workspace: Workspace,
    env: HashMap<String, String>,
    asker: Asker,
}

impl GoalReads {
    /// `folder` is the TypeScript engine's and `settings` the settings file; `env` is the environment git gets, before
    /// its cleaning.
    #[must_use]
    pub fn new(
        home: &Path,
        folder: &Path,
        settings: PathBuf,
        env: HashMap<String, String>,
    ) -> Self {
        Self {
            home: home.to_path_buf(),
            workspace: Workspace::new(home.to_path_buf(), folder.to_path_buf(), settings),
            env,
            asker: Asker::default(),
        }
    }

    fn resumable(store: &GoalStore) -> Outcome {
        let loops: Vec<Value> = store
            .list_resumable()
            .into_iter()
            .map(|l| {
                let mut row = json!({ "rel": l.rel, "goal": l.goal, "condition": l.condition });
                if let Some(command) = l.command {
                    row["command"] = command.into();
                }
                row["iterations"] = l.iterations.into();
                row["updatedAt"] = number(l.updated_at_ms);
                row
            })
            .collect();
        Outcome::data(&loops)
    }

    fn reports(store: &GoalStore, rel: Option<String>) -> Outcome {
        if let Some(rel) = rel.filter(|rel| !rel.is_empty()) {
            return store.read_report(&rel).map_or_else(
                |_| Outcome::json(&json!({ "ok": false, "error": "report not found" })),
                |markdown| Outcome::data(&json!({ "rel": rel, "markdown": markdown })),
            );
        }
        let reports: Vec<Value> = store
            .list_reports(MOST_REPORTS, Shelf::Active)
            .into_iter()
            .map(|r| {
                json!({ "rel": r.rel, "id": r.id, "goal": r.goal, "outcome": r.outcome,
                    "updatedAt": number(r.updated_at_ms) })
            })
            .collect();
        Outcome::data(&reports)
    }

    fn stats(store: &GoalStore) -> Outcome {
        let records = store.read_run_log();
        let stats = aggregate_runs(&records);
        let summary = summarize_run_stats(&stats);
        let recent: Result<Vec<Value>, _> = records
            .iter()
            .take(RECENT_RUNS)
            .map(|r| serde_json::from_str(&run_record_line(r)))
            .collect();
        match recent {
            Ok(recent) => Outcome::data(
                &json!({ "stats": stats_json(&stats), "summary": summary, "recent": recent }),
            ),
            Err(e) => Outcome::failed(&e),
        }
    }

    /// `loopScopes()`: the branches and worktrees a loop may be scoped to. A git that is not there, fails or is not
    /// run on this repository gives empty lists; the last is said in the log.
    fn scopes(&self, workspace: &Path) -> Outcome {
        let names = self.asker.saved_key_names().and_then(|saved| {
            self.workspace
                .provider_names(saved)
                .map_err(|e| e.to_string())
        });
        let git = HostGit {
            git: git_exe::find(&self.env)
                .map(PathBuf::from)
                .unwrap_or_default(),
            env: self
                .env
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<BTreeMap<_, _>>(),
            provider_names: names,
            data_root: engine_data_root(
                self.env.get("LUCID_DATA_ROOT").map(String::as_str),
                self.home.to_str(),
            ),
        };
        let mut refused = None;
        let mut lines = |args: &[&str]| -> Vec<String> {
            let ran = git.run(
                workspace,
                args,
                &HostGitOptions {
                    timeout: GIT_WAIT,
                    cap: GIT_CAP,
                    ..HostGitOptions::default()
                },
            );
            if !ran.ok || ran.capped {
                refused = ran.refused;
                return Vec::new();
            }
            ran.out
                .split('\n')
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let current = lines(&["rev-parse", "--abbrev-ref", "HEAD"])
            .into_iter()
            .next()
            .unwrap_or_default();
        let branches = lines(&["branch", "--format=%(refname:short)"]);
        let worktrees: Vec<String> = lines(&["worktree", "list", "--porcelain"])
            .iter()
            .filter_map(|l| l.strip_prefix("worktree "))
            .map(|w| w.trim().to_owned())
            .collect();
        if let Some(why) = refused {
            log(format_args!("/api/goal/scopes gives empty lists: {why}"));
        }
        Outcome::data(&json!({ "current": current, "branches": branches, "worktrees": worktrees }))
    }
}

/// `RunStats` as the engine sends it.
fn stats_json(s: &RunStats) -> Value {
    let by_type: Map<String, Value> = s
        .tools_by_type
        .iter()
        .map(|(k, v)| (k.clone(), number(*v)))
        .collect();
    let blockers: Vec<Value> = s
        .top_blockers
        .iter()
        .map(|b| json!({ "reason": b.reason, "count": b.count }))
        .collect();
    json!({
        "runs": s.runs,
        "succeeded": s.succeeded,
        "successRate": number(s.success_rate),
        "avgItersToSucceed": number(s.avg_iters_to_succeed),
        "avgDurationMs": number(s.avg_duration_ms),
        "totalTools": number(s.total_tools),
        "toolsByType": by_type,
        "totalAdded": number(s.total_added),
        "totalRemoved": number(s.total_removed),
        "totalErrors": number(s.total_errors),
        "totalSpendUsd": number(s.total_spend_usd),
        "topBlockers": blockers,
    })
}

impl Local for GoalReads {
    fn group(&self) -> &'static str {
        "goal-reads"
    }

    fn needs_workspace(&self) -> bool {
        true
    }

    fn asker(&self) -> Option<&Asker> {
        Some(&self.asker)
    }

    fn answer(&self, asked: &Asked<'_>, _body: &[u8]) -> Outcome {
        let workspace = match self.workspace.current() {
            Ok(workspace) => workspace,
            Err(e) => return Outcome::failed(&e),
        };
        let store = GoalStore::new(&workspace).with_home(&self.home);
        match asked.path {
            "/api/goal/resumable" => Self::resumable(&store),
            "/api/goal/reports" => Self::reports(&store, asked.param("rel")),
            "/api/goal/stats" => Self::stats(&store),
            "/api/goal/scopes" => self.scopes(&workspace),
            _ => Outcome::error(StatusCode::NOT_FOUND, "not found"),
        }
    }
}
