// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `workspace`: the folder the agent works in and the repositories it can work on, the routes of
//! `desktop/dev.ts` over `desktop/workspace.ts`, `workspace_setup.ts` and the local part of `repo_probe.ts`. It has
//! no state files: the settings are written through [`SettingsLink`], the rest is the user's own folders.
//!
//! `GET /api/repo/github` is lent to the TypeScript engine, and so is a clone that a server answered with a redirect:
//! that engine has the HTTPS client and the security record of the listing.

mod clone;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use lucid_attach::fs_browse::locale_cmp;
use lucid_features::vault_env::stored_token_env;
use lucid_settings::change::Object;
use lucid_vault::env_name_policy::may_hold_global_env;
use lucid_vault::vault_store::VaultStore;
use lucid_workspace::clone_token::{Pat, clone_plan};
use lucid_workspace::repo_fs::{find_repo_root, global_config_paths, key_of, read_repo_view};
use lucid_workspace::repo_identity::push_slug;
use lucid_workspace::workspace_setup::{
    ScaffoldOpts, WorkspacePurpose, profile_workspace, scaffold_agents_framework,
};
use serde_json::{Map, Value, json};
use tokio::runtime::Handle;

use crate::internal::InternalCalls;
use crate::local::{Asked, Asker, Local, Outcome, js_string};
use crate::log::log;
use crate::settings_link::SettingsLink;
use crate::workspace::Workspace;

/// `GET /api/repo/github` and the redirected clone, which the TypeScript engine answers.
const GITHUB: &str = "/api/repo/github";
/// `MAX_NEARBY`: the most folders looked at inside one folder.
const MAX_NEARBY: usize = 60;
/// `workspaceSetupAsked` keeps this many folders.
const MAX_ASKED: usize = 50;
/// `sessionModes` keeps this many sessions.
const MAX_MODES: usize = 200;
/// `RepoChoiceSource`, in the order the list is sorted by.
const SOURCES: [&str; 6] = ["workspace", "lane", "recent", "report", "nearby", "clone"];

/// The current workspace, its setup and the repositories to pick from.
pub struct Workspaces {
    home: PathBuf,
    workspace: Workspace,
    settings: SettingsLink,
    calls: InternalCalls,
    asker: Asker,
    vault: Arc<VaultStore>,
    /// What this program was started with, the credentials of the app's start line included.
    env: HashMap<String, String>,
}

/// Its environment holds credentials.
impl fmt::Debug for Workspaces {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Workspaces").finish_non_exhaustive()
    }
}

impl Workspaces {
    /// `folder` is the TypeScript engine's and `file` its settings file, `vault` the one of the group `settings`.
    #[must_use]
    pub fn new(
        home: PathBuf,
        folder: PathBuf,
        file: PathBuf,
        settings: SettingsLink,
        calls: InternalCalls,
        vault: Arc<VaultStore>,
        env: HashMap<String, String>,
    ) -> Self {
        Self {
            workspace: Workspace::new(home.clone(), folder, file),
            home,
            settings,
            calls,
            asker: Asker::default(),
            vault,
            env,
        }
    }

    fn values(&self) -> Result<Object, Outcome> {
        self.settings.values().map_err(|e| broke(&e))
    }

    /// `currentWorkspace()`, as text.
    fn current(&self) -> Result<String, Outcome> {
        let current = self.workspace.current().map_err(|e| broke(&e))?;
        Ok(current.to_string_lossy().into_owned())
    }

    /// `workspaceInfo()`.
    fn info(&self) -> Result<Value, Outcome> {
        let current = self.current()?;
        let recent: Vec<Value> = strings(&self.values()?, "recentWorkspaces")
            .filter(|p| *p != current && exists(p))
            .map(|p| json!({ "path": p, "name": ws_name(p), "isGit": is_git(p) }))
            .collect();
        Ok(json!({
            "current": current,
            "name": ws_name(&current),
            "isGit": is_git(&current),
            "recent": recent,
        }))
    }

    /// Makes one change of the settings and waits until it is saved. The answer for one that is not, as
    /// `SettingsNotSaved`.
    fn change(&self, edit: impl FnOnce(&mut Object) + Send + 'static) -> Result<(), Outcome> {
        Handle::current()
            .block_on(self.settings.change(edit))
            .map_err(|e| Outcome::json(&json!({ "ok": false, "error": e.to_string() })))
    }

    /// `setWorkspace()`.
    fn set_workspace(&self, path: String) -> Result<(), Outcome> {
        if !Path::new(&path).is_dir() {
            return Ok(());
        }
        self.change(move |settings| {
            let old = match settings.get("recentWorkspaces") {
                Some(Value::Array(old)) => old.clone(),
                _ => Vec::new(),
            };
            let mut recent = vec![Value::from(path.clone())];
            recent.extend(
                old.into_iter()
                    .filter(|p| p.as_str() != Some(path.as_str())),
            );
            recent.truncate(10);
            settings.insert("workspace".to_owned(), path.into());
            settings.insert("recentWorkspaces".to_owned(), recent.into());
        })
    }

    /// The TypeScript engine restarts its agent in the new folder and tells the guests of a shared session.
    fn workspace_changed(&self) {
        if let Err(e) = Handle::current().block_on(self.calls.workspace_changed()) {
            log(format_args!(
                "the agent was not told of the new workspace: {e}"
            ));
        }
    }

    fn open(&self, asked: &Asked<'_>, body: &[u8]) -> Result<Outcome, Outcome> {
        if asked.method == "POST" {
            let body = object(body)?;
            self.set_workspace(js_string(body.get("path")))?;
            self.workspace_changed();
        }
        Ok(Outcome::data(&self.info()?))
    }

    fn remove_recent(&self, body: &[u8]) -> Result<Outcome, Outcome> {
        let body = object(body)?;
        let path = body.get("path").and_then(Value::as_str).unwrap_or_default();
        if strings(&self.values()?, "recentWorkspaces").any(|p| p == path) {
            let path = path.to_owned();
            self.change(move |settings| {
                if let Some(Value::Array(recent)) = settings.get_mut("recentWorkspaces") {
                    recent.retain(|p| p.as_str() != Some(path.as_str()));
                }
            })?;
        }
        Ok(Outcome::data(&self.info()?))
    }

    /// The variables `host_token_for_url` reads: what this program was started with, the stored keys that may go into
    /// an environment, and the tokens of the vault (`applyEnv` and `applyVaultEnv` of the engine).
    fn token_env(&self, values: &Object) -> BTreeMap<String, String> {
        let mut env: BTreeMap<String, String> = self
            .env
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let vault = self.vault.vault().read();
        if let Some(problem) = &vault.problem {
            log(format_args!("no stored token is used: {problem}"));
        }
        let mut keys: BTreeMap<&str, &str> = vault
            .entries
            .iter()
            .filter_map(|(r, e)| Some((r.strip_prefix("key:")?, e.value.expose())))
            .collect();
        // A key the file itself still holds wins over the vault.
        if let Some(Value::Object(plain)) = values.get("keys") {
            for (name, value) in plain {
                if let Some(value) = value.as_str().filter(|v| !v.is_empty()) {
                    keys.insert(name, value);
                }
            }
        }
        for (name, value) in keys {
            if !value.is_empty() && may_hold_global_env(name) {
                env.insert(name.to_owned(), value.to_owned());
            }
        }
        env.extend(stored_token_env(&vault.entries));
        env
    }

    /// Clones `url` into a folder below `parent`, or where LUCID keeps its clones, or finds it there: the folder, or
    /// what to tell the user (`cloneRepo`, and `cloneWithToken` with the sign-in of the GitHub CLI).
    ///
    /// # Errors
    /// What the window is told.
    pub(crate) fn clone_below(
        &self,
        url: &str,
        typed: Option<&str>,
        typed_host: Option<&str>,
        parent: Option<&Path>,
    ) -> Result<String, String> {
        let values = self
            .values()
            .map_err(|_| "the settings cannot be read".to_owned())?;
        let env = self.token_env(&values);
        let mut plan = clone_plan(url, Pat::Typed(typed, typed_host), &env)?;
        // A private repository the picker listed through the GitHub CLI clones with that sign-in.
        let github = plan.url.to_lowercase().starts_with("https://github.com/");
        if typed.is_none()
            && github
            && plan.token.login.is_none()
            && let Some(token) = gh_token(&self.env)
        {
            plan = clone_plan(url, Pat::Typed(Some(&token), Some("github.com")), &env)?;
        }
        match clone::run(&self.home, &self.env, &plan, parent)? {
            clone::Cloned::Folder(folder) => Ok(folder),
            clone::Cloned::Failed(why) => Err(why),
            clone::Cloned::Redirected => {
                Err("This repository moved to another address. Paste the new address.".to_owned())
            }
        }
    }

    fn clone_repo(&self, body: &[u8]) -> Result<Outcome, Outcome> {
        let body = object(body)?;
        let url = js_string(body.get("url"));
        let text = |name| body.get(name).and_then(Value::as_str);
        let pat = if body.get("patSaved") == Some(&Value::Bool(true)) {
            Pat::Saved(text("pat"))
        } else {
            Pat::Typed(text("pat"), text("patHost"))
        };
        let env = self.token_env(&self.values()?);
        let cloned = match clone_plan(&url, pat, &env) {
            Ok(plan) => clone::run(&self.home, &self.env, &plan, None).map_err(|e| broke(&e))?,
            Err(refused) => clone::Cloned::Failed(refused),
        };
        let (ok, error) = match cloned {
            // Only the TypeScript engine has the HTTPS client that asks where the repository went.
            clone::Cloned::Redirected => return Ok(Outcome::Pass),
            clone::Cloned::Folder(folder) => {
                self.set_workspace(folder)?;
                self.workspace_changed();
                (true, None)
            }
            clone::Cloned::Failed(why) => (false, Some(why)),
        };
        let mut data = self.info()?;
        data["cloned"] = ok.into();
        if let Some(error) = error {
            data["error"] = error.into();
        }
        Ok(Outcome::json(&json!({ "ok": ok, "data": data })))
    }

    fn setup_profile(&self) -> Result<Outcome, Outcome> {
        let current = self.current()?;
        let mut profile = profile_workspace(Path::new(&current));
        profile.path.clone_from(&current);
        let mut profile = serde_json::to_value(profile).map_err(|e| broke(&e))?;
        let asked = self
            .values()?
            .get("workspaceSetupAsked")
            .and_then(|m| m.get(&current))
            .is_some_and(truthy);
        profile["asked"] = asked.into();
        Ok(Outcome::data(&profile))
    }

    /// `markWorkspaceSetupAsked()`.
    fn mark_asked(&self, folder: String) -> Result<(), Outcome> {
        let now = jiff::Timestamp::now().as_millisecond();
        self.change(move |settings| {
            let mut asked = match settings.get("workspaceSetupAsked") {
                Some(Value::Object(m)) => m.clone(),
                _ => Map::new(),
            };
            asked.insert(folder, now.into());
            let mut newest: Vec<(String, Value)> = asked.into_iter().collect();
            newest.sort_by(|a, b| {
                let at = |v: &Value| v.as_f64().unwrap_or_default();
                at(&b.1).total_cmp(&at(&a.1))
            });
            newest.truncate(MAX_ASKED);
            let newest: Map<String, Value> = newest.into_iter().collect();
            settings.insert("workspaceSetupAsked".to_owned(), newest.into());
        })
    }

    fn agents_init(&self, body: &[u8]) -> Result<Outcome, Outcome> {
        let body = object(body)?;
        let purpose = match body.get("purpose").and_then(Value::as_str) {
            Some("app") => WorkspacePurpose::App,
            Some("docs") => WorkspacePurpose::Docs,
            Some("analysis") => WorkspacePurpose::Analysis,
            Some("other") => WorkspacePurpose::Other,
            _ => {
                return Ok(Outcome::json(
                    &json!({ "ok": false, "error": "invalid purpose" }),
                ));
            }
        };
        let scan = body.get("scan").is_some_and(truthy);
        let current = self.current()?;
        let today = jiff::Timestamp::now()
            .to_zoned(jiff::tz::TimeZone::UTC)
            .date()
            .to_string();
        let made =
            scaffold_agents_framework(Path::new(&current), ScaffoldOpts { purpose, scan }, &today);
        self.mark_asked(current)?;
        let mut answer = json!({ "ok": made.ok, "data": made });
        if let Some(error) = &made.error {
            answer["error"] = error.as_str().into();
        }
        Ok(Outcome::json(&answer))
    }

    fn setup_dismiss(&self) -> Result<Outcome, Outcome> {
        self.mark_asked(self.current()?)?;
        Ok(Outcome::data(&json!({ "asked": true })))
    }

    /// The id of the session Main is on, "" without one.
    fn current_session(&self) -> Result<String, Outcome> {
        let data = self.ask("/api/session/busy")?;
        Ok(data["sessionId"].as_str().unwrap_or_default().to_owned())
    }

    /// The `data` of the engine's answer to `GET path`.
    fn ask(&self, path: &'static str) -> Result<Value, Outcome> {
        let unasked = || {
            Outcome::error(
                hyper::StatusCode::SERVICE_UNAVAILABLE,
                "the engine did not answer",
            )
        };
        let (status, body) = self.asker.get(path).ok_or_else(unasked)?;
        let mut answer: Value = lucid_base::json::from_slice(&body)
            .ok()
            .filter(|_| status.is_success())
            .ok_or_else(unasked)?;
        Ok(answer["data"].take())
    }

    fn session_mode(&self, asked: &Asked<'_>, body: &[u8]) -> Result<Outcome, Outcome> {
        let posted = asked.method == "POST";
        let body = if posted { object(body)? } else { Map::new() };
        let named = if posted {
            body.get("id").and_then(Value::as_str).map(str::to_owned)
        } else {
            asked.param("id")
        };
        let id = match named.filter(|id| !id.is_empty()) {
            Some(id) => id,
            None => self.current_session()?,
        };
        // `__proto__` names no entry of a JavaScript map, and no setting.
        let kept = !id.is_empty() && id != "__proto__";
        let mode = if posted && kept {
            let mode = match body.get("mode").and_then(Value::as_str) {
                Some("search") => "search",
                _ => "cui",
            };
            let session = id.clone();
            self.change(move |settings| set_mode(settings, session, mode))?;
            mode
        } else if kept
            && self
                .values()?
                .get("sessionModes")
                .and_then(|m| m.get(&id))
                .and_then(Value::as_str)
                == Some("search")
        {
            "search"
        } else {
            "cui"
        };
        Ok(Outcome::data(&json!({ "id": id, "mode": mode })))
    }

    /// `/api/repo/choices`: `localRepoChoices` over the workspace, the lanes, the recent folders and the repositories of
    /// the reports, then the checkouts inside the workspace and the folder for clones.
    fn choices(&self) -> Result<Outcome, Outcome> {
        let settings = self.values()?;
        let current = self.current()?;
        let status = self.ask("/api/fleet/status")?;
        let lanes = status["lanes"].as_array().into_iter().flatten();
        let mut seeds = vec![(current.clone(), 0)];
        seeds.extend(lanes.filter_map(|l| Some((l["cwd"].as_str()?.to_owned(), 1))));
        seeds.extend(strings(&settings, "recentWorkspaces").map(|p| (p.to_owned(), 2)));
        seeds.extend(strings(&settings, "reportRepos").map(|p| (p.to_owned(), 3)));
        seeds.extend(child_repos(Path::new(&current)).map(|p| (p, 4)));
        let clones = self.home.join(".omp").join("lucid-workspaces");
        seeds.extend(child_repos(&clones).map(|p| (p, 5)));

        let globals = global_config_paths(|name| self.env.get(name).map(OsString::from));
        let mut seen = HashSet::new();
        let mut rows = Vec::new();
        for (path, source) in seeds {
            if path.is_empty() || !seen.insert(key_of(path.trim_end_matches(['/', '\\']))) {
                continue;
            }
            // Gone, a file, or not written as the system would write it.
            if !is_resolved(&path) || !Path::new(&path).is_dir() {
                continue;
            }
            let view =
                find_repo_root(Path::new(&path)).and_then(|root| read_repo_view(&root, &globals));
            // Folders that are not repositories are kept only when the user chose them before.
            if view.is_none() && source >= 3 {
                continue;
            }
            let push = view
                .as_ref()
                .and_then(|v| v.push.as_ref())
                .filter(|p| !p.host.is_empty());
            let provider = match push {
                Some(push) => serde_json::to_value(push).map_err(|e| broke(&e))?["provider"].take(),
                None => "".into(),
            };
            let name = match ws_base(&path) {
                "" => path.clone(),
                name => name.to_owned(),
            };
            let row = json!({
                "path": path,
                "name": name,
                "source": SOURCES[source],
                "isGit": view.is_some(),
                "branch": view.as_ref().map_or("", |v| v.branch.as_str()),
                "slug": push.map(push_slug).unwrap_or_default(),
                "provider": provider,
                "worktree": view.as_ref().is_some_and(|v| v.worktree),
            });
            rows.push((source, name, row));
        }
        rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| locale_cmp(&a.1, &b.1)));
        let rows: Vec<Value> = rows.into_iter().map(|(_, _, row)| row).collect();
        Ok(Outcome::data(&rows))
    }
}

impl Local for Workspaces {
    fn group(&self) -> &'static str {
        "workspace"
    }

    fn takes(&self, asked: &Asked<'_>) -> bool {
        asked.path != GITHUB
    }

    fn needs_workspace(&self) -> bool {
        true
    }

    fn asker(&self) -> Option<&Asker> {
        Some(&self.asker)
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        let answer = match asked.path {
            "/api/workspace" => self.open(asked, body),
            "/api/workspace/recent-remove" => self.remove_recent(body),
            "/api/workspace/clone" => self.clone_repo(body),
            "/api/workspace/setup-profile" => self.setup_profile(),
            "/api/workspace/agents-init" => self.agents_init(body),
            "/api/workspace/setup-dismiss" => self.setup_dismiss(),
            "/api/session-mode" => self.session_mode(asked, body),
            "/api/repo/choices" => self.choices(),
            path => Err(broke(&format_args!("no route {path} in this group"))),
        };
        answer.unwrap_or_else(|refused| refused)
    }
}

/// What the engine answers when its handler throws.
fn broke(cause: &dyn fmt::Display) -> Outcome {
    log(format_args!("workspace: a request failed: {cause}"));
    Outcome::json(&json!({ "ok": false, "error": "internal error" }))
}

/// The fields of a body. One that is no JSON, or `null`, is an error to the engine; another value has none.
fn object(body: &[u8]) -> Result<Map<String, Value>, Outcome> {
    match serde_json::from_slice(body).map_err(|e| broke(&e))? {
        Value::Object(fields) => Ok(fields),
        Value::Null => Err(broke(&"the body is null")),
        _ => Ok(Map::new()),
    }
}

/// `!!value`.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// The texts of a list of the settings.
fn strings<'a>(settings: &'a Object, name: &str) -> impl Iterator<Item = &'a str> {
    let list = settings.get(name).and_then(Value::as_array);
    list.into_iter().flatten().filter_map(Value::as_str)
}

/// `setSessionMode()`: the entry goes to the end, where the newest are.
fn set_mode(settings: &mut Object, id: String, mode: &str) {
    let mut modes = match settings.get("sessionModes") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    modes.shift_remove(&id);
    modes.insert(id, mode.into());
    let extra = modes.len().saturating_sub(MAX_MODES);
    let oldest: Vec<String> = modes.keys().take(extra).cloned().collect();
    for old in oldest {
        modes.shift_remove(&old);
    }
    settings.insert("sessionModes".to_owned(), modes.into());
}

/// `existsSync`.
fn exists(path: &str) -> bool {
    !path.is_empty() && Path::new(path).exists()
}

fn is_git(path: &str) -> bool {
    Path::new(path).join(".git").exists()
}

/// The last part of a path without its trailing separators, "" when it has none.
fn ws_base(path: &str) -> &str {
    let path = path.trim_end_matches(['/', '\\']);
    let separators: &[char] = if cfg!(windows) {
        &['/', '\\', ':']
    } else {
        &['/']
    };
    path.rsplit(separators).next().unwrap_or_default()
}

/// `wsName()`.
fn ws_name(path: &str) -> &str {
    match ws_base(path) {
        "" => path,
        name => name,
    }
}

/// Whether `path.resolve(path)` gives `path` back: full, with no `.`, `..`, doubled or trailing separator.
fn is_resolved(path: &str) -> bool {
    let parts = Path::new(path).components();
    Path::new(path).is_absolute()
        && !parts.clone().any(|c| c == Component::ParentDir)
        && parts.collect::<PathBuf>().as_os_str() == path
}

/// `childRepos()`: the checkouts directly inside `folder`.
fn child_repos(folder: &Path) -> impl Iterator<Item = String> {
    let mut names: Vec<OsString> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name())
        .filter(|n| !n.to_string_lossy().starts_with('.'))
        .collect();
    names.sort();
    names.truncate(MAX_NEARBY);
    let folder = folder.to_path_buf();
    names.into_iter().filter_map(move |name| {
        let repo = folder.join(name);
        let path = repo.to_str()?.to_owned();
        repo.join(".git").metadata().is_ok().then_some(path)
    })
}

/// The token the GitHub CLI is signed in with.
fn gh_token(env: &HashMap<String, String>) -> Option<String> {
    let mut gh = std::process::Command::new("gh");
    gh.args(["auth", "token", "--hostname", "github.com"])
        .envs(env)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let out = gh.output().ok().filter(|out| out.status.success())?;
    let token = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (!token.is_empty()).then_some(token)
}
