// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/report/repos` and `/repos/add`, and what the collector of `lucid_workspace` needs of this program.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use hyper::body::Bytes;
use hyper::{Method, StatusCode};
use lucid_base::exe_path::{is_executable, program_path};
use lucid_session::util::js_string;
use lucid_settings::change::Object;
use lucid_vault::env_name_policy::provider_config_envs;
use lucid_workspace::host_git::HostGit;
use lucid_workspace::repo_collect::{
    ReportHost, ReportRepo, SecurityEvent, add_report_repo, list_report_repos,
};
use lucid_workspace::report_copy::ReportCopies;
use serde::Serialize;
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::time::{Instant, timeout};

use super::{Answer, Reports, internal_error, json, posted, sorted};
use crate::internal::{CallError, ReachoutKind};
use crate::log::log;

/// How long the engine may take to name the saved keys.
const NAMES_WAIT: Duration = Duration::from_secs(30);
/// How long an audit record that the engine did not get is sent again.
const RECORD_WAIT: Duration = Duration::from_secs(120);
/// The longest reason of an audit record, in UTF-16 units (`REASON_MAX`, `desktop/internal_routes.ts`).
const REASON_MAX: usize = 300;
/// The list of the settings that names the repositories of reports.
const TRACKED: &str = "reportRepos";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Picker {
    repos: Vec<ReportRepo>,
    gh_auth: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct Listed {
    ok: bool,
    data: Picker,
}

fn lost(why: &dyn std::fmt::Display) {
    log(format_args!(
        "reports: a reach-out is not in the audit: {why}"
    ));
}

/// The collector's host for one request. Its calls block, on a thread of the runtime that may.
pub(super) struct Host<'a> {
    reports: &'a Reports,
    /// The settings as the file had them when the request came.
    settings: Object,
    workspace: String,
    names: Result<Vec<String>, String>,
    runtime: Handle,
}

impl Host<'_> {
    /// The folder Main works in.
    pub(super) fn workspace(&self) -> &str {
        &self.workspace
    }

    /// The report's git on the user's repositories, `None` without git.
    pub(super) fn host_git(&self) -> Option<HostGit> {
        Some(HostGit {
            git: self.git()?,
            env: self.env(),
            provider_names: self.provider_names(),
            data_root: self.data_root(),
        })
    }

    fn program(&self, name: &str) -> Option<PathBuf> {
        let platform = if cfg!(windows) {
            "win32"
        } else if cfg!(target_os = "macos") {
            "darwin"
        } else {
            "linux"
        };
        program_path(name, &self.reports.config.env, platform, is_executable).map(PathBuf::from)
    }
}

/// The strings of the list `key`.
fn strings(settings: &Object, key: &str) -> Vec<String> {
    settings
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

impl ReportHost for Host<'_> {
    fn git(&self) -> Option<PathBuf> {
        self.program(if cfg!(windows) { "git.exe" } else { "git" })
    }

    fn gh(&self) -> Option<PathBuf> {
        self.program(if cfg!(windows) { "gh.exe" } else { "gh" })
    }

    fn current_workspace(&self) -> String {
        self.workspace.clone()
    }

    fn recent_workspaces(&self) -> Vec<String> {
        strings(&self.settings, "recentWorkspaces")
    }

    fn report_repos(&self) -> Vec<String> {
        strings(&self.settings, TRACKED)
    }

    /// The change is made on the list the settings link reads, and stored once the engine has confirmed it.
    fn update_report_repos(&self, change: &mut dyn FnMut(&mut Vec<String>)) -> io::Result<()> {
        let Some(engine) = &self.reports.engine else {
            return Err(io::Error::other("there is no engine to store the setting"));
        };
        let (ask, asked) = mpsc::channel::<Vec<String>>();
        let (give, given) = mpsc::channel::<Vec<String>>();
        let link = engine.settings.clone();
        let stored = self.runtime.spawn(async move {
            link.change(move |settings| {
                // `change` is borrowed, so it runs on the caller's thread while this one waits.
                if ask.send(strings(settings, TRACKED)).is_ok()
                    && let Ok(list) = given.recv()
                {
                    settings.insert(TRACKED.to_owned(), Value::from(list));
                }
            })
            .await
        });
        if let Ok(mut list) = asked.recv() {
            change(&mut list);
            // It waits for the answer.
            let _ = give.send(list);
        }
        match self.runtime.block_on(stored) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(io::Error::other(e.to_string())),
            Err(e) => Err(io::Error::other(e)),
        }
    }

    fn copies(&self) -> &ReportCopies {
        &self.reports.copies
    }

    fn data_root(&self) -> Option<PathBuf> {
        self.reports.config.data_root()
    }

    fn env(&self) -> BTreeMap<String, String> {
        sorted(&self.reports.config.env)
    }

    fn provider_names(&self) -> Result<Vec<String>, String> {
        self.names.clone()
    }

    fn clone_repo(&self, url: &str) -> Result<String, String> {
        let Some(engine) = &self.reports.engine else {
            return Err("there is no engine to clone it".to_owned());
        };
        match self.runtime.block_on(engine.calls.clone_repository(url)) {
            Ok(folder) => Ok(folder.to_string_lossy().into_owned()),
            // The engine's own words, as its route gives them.
            Err(CallError::Refused(why)) => Err(why),
            Err(e) => Err(e.to_string()),
        }
    }

    fn emit(&self, event: &SecurityEvent) {
        let kind = match event.kind {
            "report_fetch" => ReachoutKind::ReportFetch,
            _ => ReachoutKind::ReportPrList,
        };
        let mut units = 0;
        let end = event.reason.find(|c: char| {
            units += c.len_utf16();
            units > REASON_MAX
        });
        let reason = &event.reason[..end.unwrap_or(event.reason.len())];
        let Some(engine) = &self.reports.engine else {
            return lost(&"there is no engine");
        };
        match self
            .runtime
            .block_on(engine.calls.record_reachout(kind, reason))
        {
            Ok(()) => {}
            // It did not get it, so it can be sent again. The engine is away while the owners change, which may wait
            // for this very report: a task of its own sends it once the engine is back.
            Err(CallError::NotSent(_)) => {
                let (calls, reason) = (engine.calls.clone(), reason.to_owned());
                self.runtime.spawn(async move {
                    let began = Instant::now();
                    loop {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        match calls.record_reachout(kind, &reason).await {
                            Err(CallError::NotSent(_)) if began.elapsed() < RECORD_WAIT => {}
                            Ok(()) => return,
                            Err(e) => return lost(&e),
                        }
                    }
                });
            }
            Err(e) => lost(&e),
        }
    }
}

impl Reports {
    /// The collector's host for one request, with `names` as [`Self::saved_key_names`] gave them. Blocks.
    pub(super) fn host(&self, names: Result<Vec<String>, String>) -> Result<Host<'_>, Answer> {
        let workspace = self.current_workspace()?.to_string_lossy().into_owned();
        let settings = self.settings().map_err(|e| {
            log(format_args!("reports: the settings cannot be read: {e}"));
            internal_error()
        })?;
        // `liveProviderNames()`: what Settings > Providers configures, the keys the file holds itself and those of
        // the vault.
        let names = names.map(|mut names| {
            names.extend(provider_config_envs().into_iter().map(str::to_owned));
            if let Some(Value::Object(keys)) = settings.get("keys") {
                names.extend(keys.keys().cloned());
            }
            names
        });
        Ok(Host {
            reports: self,
            settings,
            workspace,
            names,
            runtime: Handle::current(),
        })
    }

    /// The names of the keys the user saved in the vault, which only the engine that owns the settings reads. The outer
    /// error: it was not reached. The inner one: it did not name them, and then no git runs.
    pub(super) async fn saved_key_names(&self) -> Result<Result<Vec<String>, String>, String> {
        let asked = self.ask(Method::GET, "/api/vault/list", Bytes::new());
        let (status, body) = timeout(NAMES_WAIT, asked)
            .await
            .map_err(|_| "the engine did not name the saved keys in time".to_owned())??;
        let answer: Option<Value> = serde_json::from_slice(&body).ok();
        let entries = answer
            .as_ref()
            .filter(|a| status == StatusCode::OK && a["ok"] == true)
            .and_then(|a| a["data"]["entries"].as_array());
        Ok(entries
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|e| e["ref"].as_str()?.strip_prefix("key:"))
                    .map(str::to_owned)
                    .collect()
            })
            .ok_or_else(|| "the saved keys cannot be read".to_owned()))
    }

    /// The repositories of the picker, and whether `gh` is signed in. Blocks.
    fn picker(&self, host: &Host<'_>, error: Option<String>) -> Picker {
        Picker {
            repos: list_report_repos(host),
            gh_auth: self.collector.gh_available(host),
            error,
        }
    }

    /// `/api/report/repos`.
    pub(super) async fn repos(self: &Arc<Self>) -> Result<Answer, String> {
        let names = match self.saved_key_names().await {
            Ok(names) => names,
            Err(down) => return Ok(Answer::Down(down)),
        };
        self.blocking(move |reports| match reports.host(names) {
            Ok(host) => json(&Listed {
                ok: true,
                data: reports.picker(&host, None),
            }),
            Err(answer) => answer,
        })
        .await
    }

    /// `POST /api/report/repos/add`: a local path, or an address to clone. The workspace does not change.
    pub(super) async fn add_repo(self: &Arc<Self>, body: Bytes) -> Result<Answer, String> {
        let Some(body) = posted(&body) else {
            return Ok(internal_error());
        };
        let names = match self.saved_key_names().await {
            Ok(names) => names,
            Err(down) => return Ok(Answer::Down(down)),
        };
        self.blocking(move |reports| {
            let text = |name: &str| {
                body.get(name)
                    .filter(|v| !v.is_null())
                    .map_or_else(String::new, js_string)
            };
            let added = match reports.host(names.clone()) {
                Ok(host) => add_report_repo(&host, &text("path"), &text("url")),
                Err(answer) => return answer,
            };
            // The settings as they are now.
            match reports.host(names) {
                Ok(host) => json(&Listed {
                    ok: added.is_ok(),
                    data: reports.picker(&host, added.err()),
                }),
                Err(answer) => answer,
            }
        })
        .await
    }
}
