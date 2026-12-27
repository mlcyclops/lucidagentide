// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `reports` of the owner table, as far as this program answers it: the Reports list, reading one report,
//! and archiving, restoring and deleting a brief, with the answers of `desktop/dev.ts`.
//!
//! `Reports::plan` says for one request what this program does with it. The TypeScript engine answers the rest:
//!
//! - Archiving, restoring and deleting an After-Action Report: those files are in `<workspace>/.omp/loops`, which the
//!   group `center` writes.
//! - `/api/brief`, `/api/brief/audio`, `/api/brief/ckl` and `/api/brief/poam`, `/api/compliance/report`,
//!   `/api/eval/report`, `/api/eval/rollup`, `/api/report/repos` and `/api/report/repos/add`: not ported yet.
//! - A request without the UI token, which the engine refuses or lets in with a token of its own.
//! - When the settings cannot be read, or the default workspace does not exist yet: the engine makes it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hyper::body::Bytes;
use lucid_base::origin_guard::token_valid;
use lucid_jobs::goal_memory::GoalStore;
use lucid_jobs::report_store::{BriefStore, Shelf};
use lucid_session::util::js_num as number;
use lucid_settings::sender::Reader;
use lucid_settings::settings::Settings;
use lucid_settings::vault_names::{Secret, Vault, VaultChange, VaultError};
use serde_json::Value;

use crate::log::log;

/// The variable that names the settings file (`settingsFile` in `desktop/settings_store.ts`).
const SETTINGS_FILE: &str = "LUCID_GUI_SETTINGS_FILE";
/// The largest body of a brief's archive, restore or delete that is read here. A larger one goes on unread.
pub(crate) const CHANGE_MAX: u64 = 64 * 1024;

/// What this program needs to know to answer for the group.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Config {
    /// The home folder: `~/.omp/lucid-briefs` and the default workspace are in it.
    pub home: PathBuf,
    /// The checkout or install folder of the TypeScript engine, the default workspace when it is a git repo.
    pub folder: PathBuf,
    /// The settings file, which names the current workspace.
    pub settings: PathBuf,
    /// The UI token of this start.
    pub ui_token: String,
}

impl Config {
    /// The settings file is `LUCID_GUI_SETTINGS_FILE` from `env`, or `~/.omp/lucid-gui.json`.
    pub fn new(
        home: PathBuf,
        folder: PathBuf,
        env: impl Fn(&str) -> Option<String>,
        ui_token: String,
    ) -> Self {
        let settings = env(SETTINGS_FILE)
            .filter(|f| !f.is_empty())
            .map_or_else(|| home.join(".omp").join("lucid-gui.json"), PathBuf::from);
        Self {
            home,
            folder,
            settings,
            ui_token,
        }
    }
}

/// What happens with one request of the group.
#[derive(Debug, PartialEq)]
pub(crate) enum Plan {
    /// The TypeScript engine answers.
    Pass,
    /// This program answers.
    Answer(Read),
    /// This program reads the body and answers when it names a brief; else the engine gets it.
    Change(Change),
}

/// A read this program answers.
#[derive(Debug, PartialEq)]
pub(crate) enum Read {
    /// `/api/reports`: the workspace's reports and the briefs.
    List { workspace: PathBuf, shelf: Shelf },
    /// `/api/report`: one of them. `workspace` is `None` for a brief.
    One {
        kind: Option<String>,
        rel: String,
        shelf: Shelf,
        workspace: Option<PathBuf>,
    },
}

/// A change of a brief.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Change {
    Archive,
    Restore,
    Delete,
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
pub struct Reports {
    config: Config,
    briefs: BriefStore,
    settings: Mutex<Option<Reader>>,
}

impl Reports {
    /// The group on the files that `config` names. Reads nothing yet.
    pub fn new(config: Config) -> Self {
        Self {
            briefs: BriefStore::under_home(&config.home),
            config,
            settings: Mutex::default(),
        }
    }

    pub(crate) fn plan(&self, asked: Asked<'_>) -> Plan {
        let change = match (asked.method, asked.path) {
            // The engine's server says what a HEAD answer carries.
            ("HEAD", _) => return Plan::Pass,
            (_, "/api/reports" | "/api/report") => None,
            ("POST", "/api/report/archive") => Some(Change::Archive),
            ("POST", "/api/report/restore") => Some(Change::Restore),
            ("POST", "/api/report/delete") => Some(Change::Delete),
            _ => return Plan::Pass,
        };
        if !token_valid(asked.token, &self.config.ui_token) {
            return Plan::Pass;
        }
        if let Some(change) = change {
            return Plan::Change(change);
        }
        // `url.searchParams.get(name)`: the first one.
        let params: Vec<(String, String)> =
            url::form_urlencoded::parse(asked.query.unwrap_or_default().as_bytes())
                .into_owned()
                .collect();
        let get = |name: &str| {
            params
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.clone())
        };
        let wanted = if get("archived").as_deref() == Some("1") {
            Shelf::Archived
        } else {
            Shelf::Active
        };
        if asked.path == "/api/reports" {
            return self.workspace().map_or(Plan::Pass, |workspace| {
                Plan::Answer(Read::List {
                    workspace,
                    shelf: wanted,
                })
            });
        }
        let kind = get("kind");
        let workspace = if kind.as_deref() == Some("brief") {
            None
        } else {
            match self.workspace() {
                Some(w) => Some(w),
                None => return Plan::Pass,
            }
        };
        Plan::Answer(Read::One {
            kind,
            rel: get("rel").unwrap_or_default(),
            shelf: wanted,
            workspace,
        })
    }

    /// `currentWorkspace()`: the workspace in the settings when it exists, else the default one. `None` when the
    /// settings cannot be read or the default workspace still has to be made.
    fn workspace(&self) -> Option<PathBuf> {
        let settings = self.settings()?;
        let named = settings.values.get("workspace").and_then(Value::as_str);
        if let Some(w) = named.filter(|w| !w.is_empty() && Path::new(w).exists()) {
            return Some(PathBuf::from(w));
        }
        // `defaultWorkspace()`.
        if self.config.folder.join(".git").exists() {
            return Some(self.config.folder.clone());
        }
        let default = self
            .config
            .home
            .join(".omp")
            .join("lucid-workspaces")
            .join("default");
        default.exists().then_some(default)
    }

    /// `load()`, or `None` when the settings cannot be read.
    fn settings(&self) -> Option<Settings> {
        let mut reader = self.settings.lock().expect("lock poisoned");
        if reader.is_none() {
            let note = Arc::new(|line: &str| log(format_args!("reports: the settings: {line}")));
            match Reader::open(&self.config.settings, Arc::new(NoSecrets), note) {
                Ok(r) => *reader = Some(r),
                Err(e) => {
                    log(format_args!("reports: the settings cannot be read: {e}"));
                    return None;
                }
            }
        }
        reader.as_ref()?.load().ok()
    }

    /// The answer to a read. Blocks.
    pub(crate) fn answer(&self, read: Read) -> Bytes {
        let loops = |workspace: &Path| GoalStore::new(workspace).with_home(&self.config.home);
        match read {
            Read::List { workspace, shelf } => {
                let mut items: Vec<(f64, String)> = loops(&workspace)
                    .list_reports(50, shelf)
                    .into_iter()
                    .map(|r| {
                        (
                            r.updated_at_ms,
                            format!(
                                r#"{{"kind":"aar","id":{},"title":{},"outcome":{},"role":"","updatedAt":{},"rel":{}}}"#,
                                quote(&r.id),
                                quote(&r.goal),
                                quote(&r.outcome),
                                number(r.updated_at_ms),
                                quote(&r.rel)
                            ),
                        )
                    })
                    .collect();
                items.extend(self.briefs.list(50, shelf).into_iter().map(|b| {
                    (
                        b.updated_at_ms,
                        format!(
                            r#"{{"kind":"brief","id":{},"title":{},"outcome":"","role":{},"updatedAt":{},"rel":{}}}"#,
                            quote(&b.id),
                            quote(&b.title),
                            quote(&b.role),
                            number(b.updated_at_ms),
                            quote(&b.rel)
                        ),
                    )
                }));
                items.sort_by(|a, b| b.0.total_cmp(&a.0));
                let items: Vec<String> = items.into_iter().map(|(_, item)| item).collect();
                format!(r#"{{"ok":true,"data":[{}]}}"#, items.join(",")).into()
            }
            Read::One {
                kind,
                rel,
                shelf,
                workspace,
            } => {
                let markdown = match &workspace {
                    None => self.briefs.read(&rel, shelf),
                    Some(w) => loops(w).read_report(&rel),
                };
                let Ok(markdown) = markdown else {
                    return Bytes::from_static(br#"{"ok":false,"error":"report not found"}"#);
                };
                let kind = kind.as_deref().map_or_else(|| "null".to_owned(), quote);
                format!(
                    r#"{{"ok":true,"data":{{"kind":{kind},"rel":{},"markdown":{}}}}}"#,
                    quote(&rel),
                    quote(&markdown)
                )
                .into()
            }
        }
    }

    /// The answer to a change when its body names a brief, `None` when the engine has to have it. Blocks.
    pub(crate) fn change(&self, change: Change, body: &[u8]) -> Option<Bytes> {
        // What `await req.json()` reads, as far as this program reads it the same way; the engine reads the rest.
        let Ok(Value::Object(b)) = lucid_base::json::from_slice::<Value>(body) else {
            return None;
        };
        if b.get("kind").and_then(Value::as_str) != Some("brief") {
            return None;
        }
        let rel = b.get("rel").map_or_else(String::new, js_string);
        let answer = match change {
            Change::Archive => {
                format!(r#"{{"ok":true,"data":{{"archived":{}}}}}"#, self.briefs.archive(&rel).is_ok())
            }
            Change::Restore => {
                format!(r#"{{"ok":true,"data":{{"restored":{}}}}}"#, self.briefs.restore(&rel).is_ok())
            }
            Change::Delete if self.briefs.delete(&rel).is_ok() => {
                r#"{"ok":true,"data":{"deleted":true}}"#.to_owned()
            }
            Change::Delete => r#"{"ok":false,"data":{"deleted":false},"error":"only archived reports can be permanently deleted"}"#.to_owned(),
        };
        Some(answer.into())
    }
}

/// `JSON.stringify` of a string.
fn quote(s: &str) -> String {
    Value::from(s).to_string()
}

/// `String(v ?? "")` for a parsed JSON value.
fn js_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => number(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => s.clone(),
        // `Array.prototype.join`: null and undefined are empty.
        Value::Array(a) => a
            .iter()
            .map(|v| {
                if v.is_null() {
                    String::new()
                } else {
                    js_string(v)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

/// The workspace is no secret: the settings are read without the vault.
struct NoSecrets;

impl Vault for NoSecrets {
    fn read(&self) -> Result<std::collections::BTreeMap<String, Secret>, VaultError> {
        Ok(std::collections::BTreeMap::new())
    }

    fn write(&self, _: &[(String, Option<Secret>)]) -> Result<(), VaultError> {
        Err(VaultError(
            "this program only reads the settings".to_owned(),
        ))
    }

    fn update(&self, _: &mut VaultChange<'_>) -> Result<(), VaultError> {
        Err(VaultError(
            "this program only reads the settings".to_owned(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_and_other_routes_go_to_the_engine() {
        let reports = Reports::new(Config::new(
            "/nohome".into(),
            "/nofolder".into(),
            |_| None,
            "t".into(),
        ));
        for (method, path) in [
            ("HEAD", "/api/reports"),
            ("GET", "/api/brief"),
            ("GET", "/api/report/archive"),
        ] {
            let asked = Asked {
                method,
                path,
                query: None,
                token: Some("t"),
            };
            assert_eq!(reports.plan(asked), Plan::Pass, "{method} {path}");
        }
        let asked = Asked {
            method: "POST",
            path: "/api/report/delete",
            query: None,
            token: Some("t"),
        };
        assert_eq!(reports.plan(asked), Plan::Change(Change::Delete));
    }

    #[test]
    fn a_rel_is_made_text_as_string_does() {
        let v: Value = serde_json::from_str(
            r#"[null, true, 1.5, 12345678901234567890, "a", [1, [2, null]], {"x": 1}]"#,
        )
        .expect("json");
        assert_eq!(
            js_string(&v),
            ",true,1.5,12345678901234567000,a,1,2,,[object Object]"
        );
        assert_eq!(js_string(&Value::Null), "");
    }
}
