// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `git-ai`: the commit panel's status and commit, as `desktop/git_ai.ts` answers them. Both run git as the
//! user through [`HostGit`]; a commit runs the repository's own hooks, unless the organization's policy keeps commands
//! isolated or cannot be read, and the audit of the TypeScript engine gets what was decided. An agent's folder is the
//! one `GET /api/fleet/status` names. The draft of a message asks a model: it is lent to the TypeScript engine.
//! The output of a hook that refused a commit is kept by this program, until a commit of that agent works.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hyper::StatusCode;
use lucid_policy::incident_store::engine_data_root;
use lucid_policy::managed_config::{Policy, PolicySources, load_policy, managed_require_isolation};
use lucid_workspace::host_git::{Hooks, HostGit, HostGitOptions, HostGitResult};
use serde_json::{Value, json};

use crate::internal::CommitDecision;
use crate::local::{Asked, Asker, Local, Outcome};
use crate::usage::git_exe;
use crate::workspace::Workspace;

const DRAFT: &str = "/api/git-ai/draft";
const BODY_MAX: u64 = 64 * 1024;
const MESSAGE_MAX: usize = 4000;
const HOOK_TAIL_CHARS: usize = 12_000;
const HOOK_TAIL_LINES: usize = 200;
const FILES_MAX: usize = 200;
const REASON_MAX: usize = 200;
const GIT_WAIT: Duration = Duration::from_secs(20);
/// A pre-commit hook may run a linter or a test suite.
const COMMIT_WAIT: Duration = Duration::from_secs(180);
const COMMIT_HOOKS: [&str; 7] = [
    "pre-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "reference-transaction",
    "post-index-change",
    "pre-auto-gc",
];

const ISOLATION: &str = "Commit is turned off here: your organization's policy requires agent commands to run isolated, and a commit runs this repository's hooks on this computer, outside that isolation. Nothing was committed. Commit from your own git tool, or ask your administrator.";
const UNKNOWN_LANE: &str = "That agent is gone. Refresh the fleet and try again.";
const NOT_A_REPO: &str = "This agent's folder is not a git repository.";

/// Puts a decision about a commit into the audit: whether it may run, and why.
pub type Audit = Box<dyn Fn(CommitDecision, &str) + Send + Sync>;

/// The commit panel.
pub struct GitAi {
    home: PathBuf,
    env: HashMap<String, String>,
    workspace: Workspace,
    policy: PolicySources,
    audit: Audit,
    asker: Asker,
    /// By agent: the hook that refused its last commit, as the panel shows it.
    failures: Mutex<HashMap<String, Value>>,
}

impl fmt::Debug for GitAi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitAi").finish_non_exhaustive()
    }
}

/// `{ ok: false, error }` of a request that was read.
fn refuse(error: &str) -> Outcome {
    Outcome::json(&json!({ "ok": false, "error": error }))
}

fn done(data: &Value) -> Outcome {
    Outcome::json(&json!({ "ok": true, "data": data }))
}

/// `String.prototype.trim`.
fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'))
}

/// What is left of `text` without terminal control: no CR line ends, ANSI sequences or control characters.
fn plain_text(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    // `ESC [ parameters intermediates final`, then `ESC ] ... BEL` or `ESC ] ... ESC \`, as two passes.
    let text = strip(&text, '[', |rest| {
        let rest = rest.trim_start_matches(|c| matches!(c, '0'..='?'));
        let rest = rest.trim_start_matches(|c| matches!(c, ' '..='/'));
        rest.strip_prefix(|c| matches!(c, '@'..='~'))
    });
    let text = strip(&text, ']', |rest| {
        let rest = rest.trim_start_matches(|c| c != '\u{7}' && c != '\u{1b}');
        rest.strip_prefix('\u{7}')
            .or_else(|| rest.strip_prefix("\u{1b}\\"))
    });
    text.chars()
        .filter(|&c| !matches!(c, '\0'..='\u{8}' | '\u{b}'..='\u{1f}' | '\u{7f}'))
        .collect()
}

/// `text` without each `ESC opener` whose rest `after` accepts; `after` gives what follows the sequence.
fn strip(text: &str, opener: char, after: impl Fn(&str) -> Option<&str>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut left = text;
    while let Some(at) = left.find('\u{1b}') {
        out.push_str(&left[..at]);
        let rest = &left[at + 1..];
        left = if let Some(next) = rest.strip_prefix(opener).and_then(&after) {
            next
        } else {
            out.push('\u{1b}');
            rest
        };
    }
    out.push_str(left);
    out
}

/// The longest start of `s` with at most `max` UTF-16 units.
fn head(s: &str, max: usize) -> &str {
    let mut units = 0;
    let end = s.char_indices().find(|(_, c)| {
        units += c.len_utf16();
        units > max
    });
    end.map_or(s, |(at, _)| &s[..at])
}

/// The longest end of `s` with at most `max` UTF-16 units.
fn tail(s: &str, max: usize) -> &str {
    let mut units = 0;
    let start = s.char_indices().rev().find(|(_, c)| {
        units += c.len_utf16();
        units > max
    });
    start.map_or(s, |(at, c)| &s[at + c.len_utf8()..])
}

/// The last lines of a hook's output, how many are left out, and whether anything is.
fn cap_tail(text: &str) -> (String, usize) {
    let text = text.trim_end_matches('\n');
    if text.is_empty() {
        return (String::new(), 0);
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let mut kept = Vec::new();
    let mut size = 0;
    for line in lines.iter().rev().take(HOOK_TAIL_LINES) {
        let add = line.encode_utf16().count() + usize::from(!kept.is_empty());
        if size + add > HOOK_TAIL_CHARS {
            // One huge line: its end is the verdict.
            if kept.is_empty() {
                kept.push(tail(line, HOOK_TAIL_CHARS));
            }
            break;
        }
        kept.push(line);
        size += add;
    }
    let omitted = lines.len() - kept.len();
    kept.reverse();
    (kept.join("\n"), omitted)
}

/// Whether `name` stands in `text` as a word of its own.
fn has_word(text: &str, name: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(name).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(word)
            && !text[at + name.len()..].chars().next().is_some_and(word)
    })
}

/// Why git refused a commit: the hook that did, or one of `identity`, `nothing-staged` and `other`.
fn classify(output: &str, hooks: &[&str]) -> (&'static str, Option<&'static str>) {
    let lower = output.to_ascii_lowercase();
    let says = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    if says(&[
        "please tell me who you are",
        "unable to auto-detect email address",
        "empty ident name",
    ]) {
        return ("identity", None);
    }
    if says(&[
        "nothing to commit",
        "no changes added to commit",
        "nothing added to commit",
    ]) {
        return ("nothing-staged", None);
    }
    let lock = lower.split("unable to create '").skip(1).any(|rest| {
        rest.split('\'')
            .next()
            .is_some_and(|path| path.ends_with("index.lock") && rest.len() > path.len())
    });
    if lock || says(&["gpg failed to sign", "cannot lock ref"]) {
        return ("other", None);
    }
    let pre = hooks.contains(&"pre-commit");
    let message = hooks.contains(&"commit-msg");
    if message && has_word(output, "commit-msg") && !has_word(output, "pre-commit") {
        ("hook", Some("commit-msg"))
    } else if pre {
        ("hook", Some("pre-commit"))
    } else if message {
        ("hook", Some("commit-msg"))
    } else {
        ("other", None)
    }
}

fn failure_text(kind: &str) -> &'static str {
    match kind {
        "nothing-staged" => "Nothing is staged, so there is nothing to commit. Stage files first.",
        "identity" => {
            "git does not know who you are in this repository. Set user.name and user.email, then commit again."
        }
        _ => "git refused the commit.",
    }
}

fn refused_commit(kind: &str, text: &str, failure: &Value) -> Outcome {
    done(&json!({ "refused": kind, "text": text, "failure": failure }))
}

fn hook_runs(path: &Path) -> bool {
    path.metadata().is_ok_and(|m| m.is_file() && executable(&m))
}

#[cfg(unix)]
fn executable(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    m.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn executable(_: &std::fs::Metadata) -> bool {
    true
}

/// git on the repository of one agent.
struct Repo {
    git: HostGit,
    folder: PathBuf,
}

impl Repo {
    fn run(&self, args: &[&str], timeout: Duration, hooks: Hooks) -> HostGitResult {
        let options = HostGitOptions {
            timeout,
            hooks,
            ..HostGitOptions::default()
        };
        self.git.run(&self.folder, args, &options)
    }

    fn read(&self, args: &[&str]) -> HostGitResult {
        self.run(args, GIT_WAIT, Hooks::Off)
    }

    fn staged(&self) -> (Vec<String>, usize) {
        let ran = self.read(&[
            "-c",
            "core.quotepath=false",
            "diff",
            "--cached",
            "--name-only",
            "-z",
        ]);
        let mut files: Vec<String> = if ran.code == 0 {
            ran.out
                .split('\0')
                .map(plain_text)
                .filter(|f| !f.is_empty())
                .collect()
        } else {
            Vec::new()
        };
        let more = files.len().saturating_sub(FILES_MAX);
        files.truncate(FILES_MAX);
        (files, more)
    }

    fn hooks(&self) -> Vec<&'static str> {
        let ran = self.read(&["rev-parse", "--path-format=absolute", "--git-common-dir"]);
        let common = if ran.code == 0 { trim(&ran.out) } else { "" };
        if common.is_empty() {
            return Vec::new();
        }
        let folder = Path::new(common).join("hooks");
        COMMIT_HOOKS
            .into_iter()
            .filter(|hook| hook_runs(&folder.join(hook)))
            .collect()
    }
}

impl GitAi {
    /// `folder` is the TypeScript engine's and `settings` the settings file; `env` is the environment git and its
    /// hooks get, before its cleaning.
    #[must_use]
    pub fn new(
        home: &Path,
        folder: &Path,
        settings: PathBuf,
        env: HashMap<String, String>,
        policy: PolicySources,
        audit: Audit,
    ) -> Self {
        Self {
            home: home.to_path_buf(),
            env,
            workspace: Workspace::new(home.to_path_buf(), folder.to_path_buf(), settings),
            policy,
            audit,
            asker: Asker::default(),
            failures: Mutex::default(),
        }
    }

    /// The folder of the agent `lane`, `None` when there is no such agent.
    fn lane_folder(&self, lane: &str) -> Result<Option<String>, Outcome> {
        let answer: Option<Value> = self
            .asker
            .get("/api/fleet/status")
            .filter(|(status, _)| *status == StatusCode::OK)
            // A queued prompt is cut short there, which may leave half an emoji.
            .and_then(|(_, body)| lucid_base::json::from_slice(&body).ok());
        let Some(lanes) = answer.as_ref().and_then(|a| a["data"]["lanes"].as_array()) else {
            return Err(Outcome::failed(&"the engine did not list its agents"));
        };
        Ok(lanes
            .iter()
            .find(|l| l["id"] == lane)
            .and_then(|l| l["cwd"].as_str())
            .filter(|cwd| !cwd.is_empty())
            .map(str::to_owned))
    }

    fn git(&self) -> HostGit {
        let names = self.asker.saved_key_names().and_then(|saved| {
            self.workspace
                .provider_names(saved)
                .map_err(|e| e.to_string())
        });
        HostGit {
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
        }
    }

    /// The agent's repository, or the answer that says why there is none.
    fn repo(&self, lane: &str) -> Result<Repo, Outcome> {
        let Some(folder) = self.lane_folder(lane)? else {
            return Err(refuse(UNKNOWN_LANE));
        };
        let repo = Repo {
            git: self.git(),
            folder: PathBuf::from(folder),
        };
        let top = repo.read(&["rev-parse", "--show-toplevel"]);
        if let Some(why) = &top.refused {
            return Err(refuse(why));
        }
        if top.code != 0 {
            return Err(refuse(NOT_A_REPO));
        }
        Ok(repo)
    }

    /// Why the organization's policy turns commits off, and what the audit calls it.
    fn policy_blocks(&self) -> Option<(String, &'static str)> {
        let loaded = load_policy(&self.policy);
        if let Policy::Unusable { source, .. } = &loaded.policy {
            let reason = format!(
                "Commit is turned off here: your organization's policy ({}) is damaged or cannot be read, so LUCID cannot tell whether it allows running this repository's hooks on this computer. Nothing was committed. Ask your administrator to repair the policy, or commit from your own git tool.",
                source.display()
            );
            return Some((reason, "managed policy damaged"));
        }
        managed_require_isolation(loaded.policy.config())
            .then(|| (ISOLATION.to_owned(), "required isolation"))
    }

    /// Why a commit of this repository is turned off.
    fn commit_blocked(&self, repo: &Repo) -> Option<String> {
        self.policy_blocks().map(|(reason, _)| reason).or_else(|| {
            repo.run(&["rev-parse", "--git-dir"], GIT_WAIT, Hooks::Repository)
                .refused
        })
    }

    fn record(&self, decision: CommitDecision, reason: &str) {
        (self.audit)(decision, head(reason, REASON_MAX));
    }

    fn status(&self, lane: &str) -> Outcome {
        let repo = match self.repo(lane) {
            Ok(repo) => repo,
            Err(answer) => return answer,
        };
        let branch = repo.read(&["symbolic-ref", "--short", "-q", "HEAD"]);
        let (files, more) = repo.staged();
        let branch = if branch.code == 0 {
            trim(&plain_text(&branch.out)).to_owned()
        } else {
            String::new()
        };
        let failure = self.failures().get(lane).cloned();
        done(
            &json!({ "branch": branch, "files": files, "filesMore": more, "hooks": repo.hooks(),
            "failure": failure, "commitBlocked": self.commit_blocked(&repo) }),
        )
    }

    fn failures(&self) -> std::sync::MutexGuard<'_, HashMap<String, Value>> {
        self.failures.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn commit(&self, lane: &str, message: Option<&str>) -> Outcome {
        if let Some((reason, why)) = self.policy_blocks() {
            self.record(CommitDecision::Block, &format!("{why}: {lane}"));
            return refuse(&reason);
        }
        let message = message.unwrap_or_default().replace("\r\n", "\n");
        let message = message.replace('\r', "\n");
        let message = trim(&message);
        if message.is_empty() {
            return refuse("Write a commit message first, or press Draft with AI.");
        }
        if message.encode_utf16().count() > MESSAGE_MAX {
            return refuse("The commit message is longer than 4000 characters.");
        }
        let repo = match self.repo(lane) {
            Ok(repo) => repo,
            Err(answer) => return answer,
        };
        if repo.staged().0.is_empty() {
            let kind = "nothing-staged";
            return refused_commit(kind, failure_text(kind), &Value::Null);
        }
        if let Some(why) = self.commit_blocked(&repo) {
            self.record(CommitDecision::Block, &format!("repository config: {lane}"));
            return refuse(&why);
        }
        let hooks = repo.hooks();
        let listed = if hooks.is_empty() {
            "none present".to_owned()
        } else {
            hooks.join(", ")
        };
        self.record(
            CommitDecision::Allow,
            &format!("Commit runs the repository's own hooks on the host ({listed}): {lane}"),
        );
        let ran = repo.run(&["commit", "-m", message], COMMIT_WAIT, Hooks::Repository);
        if let Some(why) = &ran.refused {
            self.record(CommitDecision::Block, &format!("repository config: {lane}"));
            return refuse(why);
        }
        if ran.code == 0 {
            self.failures().remove(lane);
            return committed(&repo);
        }
        let output: Vec<&str> = [ran.err.as_str(), ran.out.as_str()]
            .into_iter()
            .filter(|s| !trim(s).is_empty())
            .collect();
        let output = plain_text(&output.join("\n"));
        let (kind, hook) = classify(&output, &hooks);
        let Some(hook) = hook else {
            return refused_commit(kind, failure_text(kind), &Value::Null);
        };
        let said = trim(&output);
        let said = if said.is_empty() {
            "(the hook printed nothing)"
        } else {
            said
        };
        let (said, omitted) = cap_tail(said);
        let at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        let failure = json!({ "hook": hook, "output": said, "omittedLines": omitted,
            "message": plain_text(message), "at": at });
        self.failures().insert(lane.to_owned(), failure.clone());
        let text = format!("The {hook} hook rejected the commit. Nothing was committed.");
        refused_commit(kind, &text, &failure)
    }
}

/// The answer to a commit that was made, with its short id.
fn committed(repo: &Repo) -> Outcome {
    let ran = repo.read(&["rev-parse", "--short", "HEAD"]);
    let sha = if ran.code == 0 && ran.refused.is_none() {
        trim(&ran.out)
    } else {
        ""
    };
    if !sha.is_empty() {
        return done(&json!({ "head": sha }));
    }
    let why = ran.refused.as_deref().unwrap_or_else(|| {
        let said = trim(&ran.err);
        if said.is_empty() {
            "git did not answer"
        } else {
            said
        }
    });
    let note = format!("The commit was made, but LUCID could not read its id: {why}");
    done(&json!({ "head": "", "note": note }))
}

impl Local for GitAi {
    fn group(&self) -> &'static str {
        "git-ai"
    }

    fn takes(&self, asked: &Asked<'_>) -> bool {
        (asked.method, asked.path) != ("POST", DRAFT)
    }

    fn asker(&self) -> Option<&Asker> {
        Some(&self.asker)
    }

    fn body_max(&self, asked: &Asked<'_>) -> Option<(u64, Outcome)> {
        let over = Outcome::error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "That request is over the 64 KB limit.",
        );
        (asked.method == "POST" && asked.path != DRAFT).then_some((BODY_MAX, over))
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        if asked.method != "POST" {
            return Outcome::error(StatusCode::METHOD_NOT_ALLOWED, "POST only");
        }
        let text = String::from_utf8_lossy(body);
        let Ok(Value::Object(body)) = serde_json::from_str::<Value>(&text) else {
            return Outcome::error(StatusCode::BAD_REQUEST, "a JSON body is required");
        };
        let lane = body
            .get("laneId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if lane.is_empty() {
            return Outcome::Status(
                StatusCode::OK,
                json!({ "ok": false, "error": "Which agent? (laneId is missing)" }).to_string(),
            );
        }
        match asked.path {
            "/api/git-ai/status" => self.status(lane),
            "/api/git-ai/commit" => self.commit(lane, body.get("message").and_then(Value::as_str)),
            _ => Outcome::error(StatusCode::NOT_FOUND, "unknown route"),
        }
    }
}
