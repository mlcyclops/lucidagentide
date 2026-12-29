// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Lines changed this month per workspace (`codeActivity` and `cachedCodeActivity` in `tools/memory_data.ts`), with
//! each count remembered in `lucid-code-activity.json`, which the TypeScript engine reads as well and writes when it
//! owns the group.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::Zoned;
use lucid_base::json;
use lucid_base::path_guard::path_within;
use lucid_session::util::{js_string, js_trim, truthy};
use lucid_workspace::fsread::read_bytes;
use lucid_workspace::host_git::{HostGit, HostGitOptions};
use serde_json::{Map, Value, json};

use super::sessions::{Transcript, head};
use super::{git_exe, js, store};
use crate::log::log;

/// Transcripts whose folder is looked at, newest first.
const MOST_SESSIONS: usize = 500;
/// What is read of a transcript to find its folder.
const HEAD: u64 = 64 * 1024;
/// How long one repository may take to count.
const COUNT_WAIT: Duration = Duration::from_secs(60);
/// The largest file of a repository that is read (`MAX_REPO_FILE` in `desktop/repo_fs.ts`).
const MAX_REPO_FILE: u64 = 64 * 1024 * 1024;
/// How long a repository without a reflog, or one whose count failed, is left alone.
const RETRY_MS: i64 = 10 * 60_000;

/// What git is given of this program's environment: what it needs to run and to find the user's settings.
const GIT_ENV: [&str; 4] = ["PATH", "HOME", "XDG_CONFIG_HOME", "LD_LIBRARY_PATH"];
/// What it needs beside them on macOS: where Apple's `git` finds its developer tools.
const GIT_ENV_MACOS: &str = "DEVELOPER_DIR";
/// What it needs beside them on Windows.
const GIT_ENV_WINDOWS: [&str; 11] = [
    "SystemRoot",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "TEMP",
    "TMP",
    "PATHEXT",
    "ComSpec",
];

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// This month, on the clock of this machine.
struct Month {
    /// Its first moment, `toISOString()`.
    start: String,
    name: String,
    days: i8,
}

fn month_of(now: &Zoned) -> Month {
    let start = now
        .date()
        .first_of_month()
        .to_zoned(now.time_zone().clone())
        .unwrap_or_else(|_| now.clone());
    let month = usize::try_from(now.month() - 1).unwrap_or(0);
    Month {
        start: js::iso(start.timestamp().as_millisecond()),
        name: format!("{} {}", MONTHS[month % 12], now.year()),
        days: now.date().days_in_month(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Stat {
    added: f64,
    deleted: f64,
    files: f64,
}

#[derive(Debug, Clone)]
struct Counted {
    key: String,
    stat: Option<Stat>,
    retry_at: Option<i64>,
}

#[derive(Debug, Default)]
struct Memo {
    /// In the order a `Map` of JavaScript keeps them: the file both engines share is written in it.
    repos: Vec<(String, Counted)>,
    counted_at: Option<String>,
    loaded: bool,
}

impl Memo {
    fn get(&self, path: &str) -> Option<&Counted> {
        self.repos.iter().find(|(p, _)| p == path).map(|(_, c)| c)
    }

    fn set(&mut self, path: &str, counted: Counted) {
        match self.repos.iter_mut().find(|(p, _)| p == path) {
            Some(known) => known.1 = counted,
            None => self.repos.push((path.to_owned(), counted)),
        }
    }
}

/// The counts and where they are remembered.
#[derive(Debug)]
pub(crate) struct Activity {
    home: PathBuf,
    store: PathBuf,
    /// What git is started with: this program's environment without what only it may know.
    env: Arc<HashMap<String, String>>,
    memo: Mutex<Memo>,
}

impl Activity {
    pub(crate) fn new(home: PathBuf, store: PathBuf, env: Arc<HashMap<String, String>>) -> Self {
        Self {
            home,
            store,
            env,
            memo: Mutex::default(),
        }
    }

    fn memo(&self) -> std::sync::MutexGuard<'_, Memo> {
        let mut memo = self.memo.lock().expect("lock poisoned");
        if !std::mem::replace(&mut memo.loaded, true) {
            load(&self.store, &mut memo);
        }
        memo
    }

    /// The numbers as last counted this month. Starts nothing.
    pub(crate) fn cached(&self) -> Value {
        let month = month_of(&Zoned::now());
        let memo = self.memo();
        let rows = memo
            .repos
            .iter()
            .filter(|(_, c)| c.key.contains(&month.start))
            .filter_map(|(path, c)| Some((path.clone(), c.stat?)))
            .collect();
        summary(rows, &month, memo.counted_at.as_deref())
    }

    /// Counts every workspace the sessions of `files` ran in. A repository whose HEAD has not moved keeps its count.
    /// Blocks while git runs.
    pub(crate) fn count(&self, files: &[Transcript]) -> Value {
        let now = Zoned::now();
        let now_ms = now.timestamp().as_millisecond();
        let month = month_of(&now);
        drop(self.memo());
        let mut git = None;
        let mut rows = Vec::new();
        let mut seen = HashSet::new();
        for workspace in workspaces(files) {
            let Some(safe) = path_within(&self.home.to_string_lossy(), &workspace) else {
                continue;
            };
            if !Path::new(&safe).join(".git").exists() {
                continue;
            }
            seen.insert(safe.clone());
            let key = activity_key(Path::new(&safe), &month.start).unwrap_or_else(|| {
                format!("nokey|{}|{}", month.start, now_ms.div_euclid(RETRY_MS))
            });
            if let Some(known) = self.memo().get(&safe)
                && known.key == key
                && known.retry_at.is_none_or(|at| now_ms < at)
            {
                rows.extend(known.stat.map(|stat| (safe, stat)));
                continue;
            }
            let git = git.get_or_insert_with(|| self.host_git());
            let Some(output) = numstat(git, &safe, &month.start) else {
                let retry_at = Some(now_ms + RETRY_MS);
                self.memo().set(
                    &safe,
                    Counted {
                        key,
                        stat: None,
                        retry_at,
                    },
                );
                continue;
            };
            let stat = parse_numstat(&output);
            let stat = (stat.files > 0.0).then_some(stat);
            self.memo().set(
                &safe,
                Counted {
                    key,
                    stat,
                    retry_at: None,
                },
            );
            rows.extend(stat.map(|stat| (safe, stat)));
        }
        let mut memo = self.memo();
        // What the sessions no longer name leaves the store.
        memo.repos.retain(|(path, _)| seen.contains(path));
        memo.counted_at = Some(js::iso(now_ms));
        let data = summary(rows, &month, memo.counted_at.as_deref());
        store::remember(&self.store, &js::stringify(&stored(&memo)));
        data
    }

    /// `hostGit`: it looks at a repository's settings before it runs git there. Git is given only [`GIT_ENV`], so no
    /// key in this program's environment reaches it.
    fn host_git(&self) -> HostGit {
        HostGit {
            // Without a git every repository fails, as there.
            git: git_exe::find(&self.env)
                .map(PathBuf::from)
                .unwrap_or_default(),
            env: git_env(&self.env),
            // There is no key left to take out by its name.
            provider_names: Ok(Vec::new()),
            data_root: self
                .env
                .get("LUCID_DATA_ROOT")
                .map(PathBuf::from)
                .filter(|root| root.is_absolute()),
        }
    }
}

fn git_env(env: &HashMap<String, String>) -> BTreeMap<String, String> {
    env.iter()
        .filter(|(name, _)| {
            if cfg!(windows) {
                // Windows takes a name in any case.
                let mut needed = GIT_ENV.iter().chain(&GIT_ENV_WINDOWS);
                needed.any(|n| n.eq_ignore_ascii_case(name))
            } else {
                GIT_ENV.contains(&name.as_str())
                    || cfg!(target_os = "macos") && name.as_str() == GIT_ENV_MACOS
            }
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// What `git log --numstat` prints; `None` when it fails, takes too long or git is not run on this repository.
/// Generated and vendored files are left out.
fn numstat(git: &HostGit, repo: &str, since: &str) -> Option<String> {
    let since = format!("--since={since}");
    let args = [
        "log",
        &since,
        "--numstat",
        "--no-show-signature",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--format=",
        "--",
        ".",
        ":(exclude)node_modules",
        ":(exclude)vendor",
        ":(exclude)dist",
        ":(exclude)*.lock",
        ":(exclude)*.min.*",
    ];
    let options = HostGitOptions {
        timeout: COUNT_WAIT,
        top: true,
        ..HostGitOptions::default()
    };
    let done = git.run(Path::new(repo), &args, &options);
    let counted = done.ok && !done.capped;
    if !counted {
        // Not what git says: that names folders.
        let why = done.refused_key.map_or_else(
            || format!("code {}", done.code),
            |key| format!("it does not read the setting {key}"),
        );
        log(format_args!("usage: git did not count a repository: {why}"));
    }
    counted.then_some(done.out)
}

/// `discoverWorkspaces`: the git folders the newest sessions ran in, newest first.
fn workspaces(files: &[Transcript]) -> Vec<String> {
    let mut seen = HashSet::new();
    files
        .iter()
        .take(MOST_SESSIONS)
        .filter_map(|file| session_cwd(&file.path))
        .filter(|cwd| seen.insert(cwd.clone()) && Path::new(cwd).join(".git").exists())
        .collect()
}

fn session_cwd(path: &str) -> Option<String> {
    let text = head(path.as_ref(), HEAD)?;
    text.split('\n')
        .filter(|line| line.contains("\"type\":\"session\""))
        .find_map(|line| {
            let cwd = json::parse(line).ok()?;
            cwd.get("cwd").filter(|c| truthy(c)).map(js_string)
        })
}

/// `activityKey`: the month, and when and how long HEAD's reflog last was.
fn activity_key(workspace: &Path, month_start: &str) -> Option<String> {
    let mut git_dir = workspace.join(".git");
    // A folder cannot be read as a file; a linked worktree has a file that names its git folder.
    // `readRepoFile`: a regular file only, and no waiting for a pipe or a device.
    if let Ok(text) = read_bytes(&git_dir, MAX_REPO_FILE) {
        let text = String::from_utf8_lossy(&text);
        let named = text.split(['\n', '\r']).find_map(|line| {
            line.strip_prefix("gitdir:")
                .map(js_trim)
                .filter(|d| !d.is_empty())
        })?;
        git_dir = if absolute(named) {
            PathBuf::from(named)
        } else {
            workspace.join(named)
        };
    }
    let meta = std::fs::metadata(git_dir.join("logs").join("HEAD")).ok()?;
    let mtime = lucid_session::util::js_num(js::mtime_ms(&meta));
    Some(format!("{month_start}|{mtime}|{}", meta.len()))
}

/// `^([A-Za-z]:[\\/]|[\\/])`.
fn absolute(path: &str) -> bool {
    let b = path.as_bytes();
    let slash = |c: &u8| matches!(c, b'/' | b'\\');
    b.first().is_some_and(slash)
        || (b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && slash(&b[2]))
}

/// `renamedPath`: where a renamed file of `--numstat` ended up.
fn renamed(path: &str) -> String {
    let braces = path.rmatch_indices('{').find_map(|(open, _)| {
        let arrow = open + 1 + path[open + 1..].find(" => ")?;
        let close = arrow + 4 + path[arrow + 4..].find('}')?;
        Some(format!(
            "{}{}{}",
            &path[..open],
            &path[arrow + 4..close],
            &path[close + 1..]
        ))
    });
    match braces {
        Some(mut joined) => {
            while joined.contains("//") {
                joined = joined.replace("//", "/");
            }
            joined
        }
        None => path
            .split_once(" => ")
            .map_or(path, |(_, new)| new)
            .to_owned(),
    }
}

/// `Number.parseInt(text, 10) || 0` of a count git wrote.
fn lines(text: &str) -> f64 {
    let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    text[..digits].parse().unwrap_or(0.0)
}

/// `parseNumstat`.
fn parse_numstat(output: &str) -> Stat {
    let (mut added, mut deleted) = (0.0, 0.0);
    let mut files = HashSet::new();
    for line in output.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let mut cells = line.splitn(3, '\t');
        let (Some(a), Some(d), Some(rest)) = (cells.next(), cells.next(), cells.next()) else {
            continue;
        };
        let file = renamed(js_trim(rest));
        if file.is_empty() {
            continue;
        }
        files.insert(file);
        // `-` stands for a binary file: it counts as touched only.
        added += lines(a);
        deleted += lines(d);
    }
    #[expect(
        clippy::cast_precision_loss,
        clippy::as_conversions,
        reason = "a count of files"
    )]
    let files = files.len() as f64;
    Stat {
        added,
        deleted,
        files,
    }
}

fn summary(mut rows: Vec<(String, Stat)>, month: &Month, counted_at: Option<&str>) -> Value {
    rows.sort_by(|a, b| (b.1.added + b.1.deleted).total_cmp(&(a.1.added + a.1.deleted)));
    let total = |of: fn(&Stat) -> f64| rows.iter().fold(0.0, |sum, (_, s)| sum + of(s));
    let (added, deleted, files) = (total(|s| s.added), total(|s| s.deleted), total(|s| s.files));
    let workspaces: Vec<Value> = rows
        .iter()
        .map(|(path, s)| {
            let name = Path::new(path).file_name().unwrap_or_default().to_string_lossy();
            json!({ "name": name, "path": path, "added": s.added, "deleted": s.deleted, "files": s.files, "spend": 0 })
        })
        .collect();
    json!({
        "workspaces": workspaces,
        "totals": { "added": added, "deleted": deleted, "files": files },
        "month": month.name,
        "daysInMonth": month.days,
        "countedAt": counted_at,
    })
}

fn stored(memo: &Memo) -> Value {
    let repos: Map<String, Value> = memo
        .repos
        .iter()
        .map(|(path, c)| {
            let stat = c
                .stat
                .map(|s| json!({ "added": s.added, "deleted": s.deleted, "files": s.files }));
            (path.clone(), json!({ "key": c.key, "stat": stat }))
        })
        .collect();
    json!({ "countedAt": memo.counted_at, "repos": repos })
}

/// No store yet, or one that cannot be read: start empty.
fn load(store: &Path, memo: &mut Memo) {
    let Ok(bytes) = std::fs::read(store) else {
        return;
    };
    let Ok(mut stored) = json::from_slice::<Value>(&bytes) else {
        return;
    };
    if let Some(at) = stored.get("countedAt").and_then(Value::as_str) {
        memo.counted_at = Some(at.to_owned());
    }
    let Some(Value::Object(repos)) = stored.get_mut("repos").map(Value::take) else {
        return;
    };
    for (path, entry) in repos {
        let Some(key) = entry.get("key").and_then(Value::as_str) else {
            continue;
        };
        let stat = entry.get("stat").and_then(|s| {
            let of = |name| s.get(name).and_then(Value::as_f64);
            Some(Stat {
                added: of("added")?,
                deleted: of("deleted")?,
                files: of("files")?,
            })
        });
        memo.set(
            &path,
            Counted {
                key: key.to_owned(),
                stat,
                retry_at: None,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::usage::testing::{Folder, git};

    fn activity(home: &Folder) -> Activity {
        let env = std::env::vars().collect();
        Activity::new(home.0.clone(), home.0.join("activity.json"), Arc::new(env))
    }

    fn repo(home: &Folder, name: &str, lines: usize) -> PathBuf {
        let path = home.0.join(name);
        fs::create_dir_all(&path).expect("made");
        git(&path, &["init", "-q"]);
        fs::write(path.join("a.txt"), "x\n".repeat(lines)).expect("written");
        fs::write(path.join("x.lock"), "left out\n").expect("written");
        git(&path, &["add", "."]);
        git(&path, &["commit", "-qm", "one"]);
        path
    }

    fn session(home: &Folder, name: &str, cwd: &Path) -> Transcript {
        let path = home.0.join(format!("{name}.jsonl"));
        let line = json!({ "type": "session", "cwd": cwd.to_string_lossy() });
        fs::write(&path, format!("{line}\n")).expect("written");
        Transcript {
            path: path.to_string_lossy().into_owned(),
            name: name.to_owned(),
            mtime_ms: 0.0,
        }
    }

    #[test]
    fn renames_name_the_new_file() {
        assert_eq!(renamed("a => b"), "b");
        assert_eq!(renamed("d/{old => new}/f"), "d/new/f");
        assert_eq!(renamed("d/{ => sub}/f"), "d/sub/f");
        assert_eq!(renamed("d/{sub => }/f"), "d/f");
        assert_eq!(renamed("{x}/{a => b}"), "{x}/b");
        assert_eq!(renamed("plain"), "plain");
    }

    #[test]
    fn numstat_rows_are_summed_and_each_file_counts_once() {
        let got = parse_numstat("3\t1\ta\n-\t-\tbin\r\n\n2\t0\t{a => a}\ncommit line\n");
        assert_eq!(
            got,
            Stat {
                added: 5.0,
                deleted: 1.0,
                files: 2.0
            }
        );
    }

    #[test]
    fn a_count_is_remembered_until_head_moves() {
        let home = Folder::new();
        let repo = repo(&home, "r", 3);
        let files = [session(&home, "s", &repo)];
        let first = activity(&home);
        let got = first.count(&files);
        assert_eq!(
            got["totals"],
            json!({ "added": 3.0, "deleted": 0.0, "files": 1.0 })
        );
        assert_eq!(got["workspaces"][0]["name"], "r");
        assert_eq!(first.cached()["totals"], got["totals"]);

        // The next program reads the store, and asks git nothing while HEAD is where it was.
        let stored = fs::read_to_string(home.0.join("activity.json")).expect("stored");
        let changed = stored.replace("\"added\":3", "\"added\":99");
        fs::write(home.0.join("activity.json"), changed).expect("written");
        let second = activity(&home);
        assert_eq!(second.cached()["totals"]["added"], json!(99.0));
        assert_eq!(second.count(&files)["totals"]["added"], json!(99.0));
        git(&repo, &["commit", "-qm", "two", "--allow-empty"]);
        assert_eq!(second.count(&files)["totals"]["added"], json!(3.0));
    }

    #[test]
    fn a_folder_outside_home_is_not_counted() {
        let home = Folder::new();
        let outside = Folder::new();
        let repo = repo(&outside, "r", 1);
        let got = activity(&home).count(&[session(&home, "s", &repo)]);
        assert_eq!(got["workspaces"], json!([]));
    }

    #[test]
    fn a_repository_the_sessions_no_longer_name_leaves_the_store() {
        let home = Folder::new();
        let (a, b) = (repo(&home, "a", 1), repo(&home, "b", 2));
        let activity = activity(&home);
        let got = activity.count(&[session(&home, "s", &a), session(&home, "t", &b)]);
        assert_eq!(got["workspaces"][0]["name"], "b", "most changed first");
        activity.count(&[session(&home, "s", &a)]);
        let stored = fs::read_to_string(home.0.join("activity.json")).expect("stored");
        assert!(!stored.contains(&*b.to_string_lossy()), "{stored}");
    }

    #[test]
    fn a_count_that_fails_is_left_alone_for_a_while() {
        let home = Folder::new();
        let broken = home.0.join("broken");
        fs::create_dir_all(broken.join(".git")).expect("made");
        let activity = activity(&home);
        activity.count(&[session(&home, "s", &broken)]);
        let memo = activity.memo();
        let counted = memo.get(&broken.to_string_lossy()).expect("remembered");
        assert!(counted.stat.is_none() && counted.retry_at.is_some());
    }

    #[test]
    fn a_repository_with_a_setting_host_git_refuses_is_left_out() {
        let home = Folder::new();
        let repo = repo(&home, "r", 3);
        git(&repo, &["config", "alias.st", "status"]);
        let got = activity(&home).count(&[session(&home, "s", &repo)]);
        assert_eq!(got["workspaces"], json!([]));
    }

    #[test]
    fn git_is_given_only_what_it_needs() {
        let env = [
            "PATH",
            "HOME",
            "LD_LIBRARY_PATH",
            "MY_OWN",
            "ANTHROPIC_API_KEY",
            "GIT_DIR",
        ]
        .map(|name| (name.to_owned(), "x".to_owned()));
        let home = Folder::new();
        let activity = Activity::new(
            home.0.clone(),
            home.0.join("activity.json"),
            Arc::new(env.into()),
        );
        let given: Vec<String> = activity.host_git().env.into_keys().collect();
        assert_eq!(given, ["HOME", "LD_LIBRARY_PATH", "PATH"]);
    }

    #[test]
    fn a_folder_that_is_not_the_top_of_its_repository_is_not_counted() {
        let home = Folder::new();
        let below = repo(&home, "r", 3).join("below");
        // It passes for a repository by its `.git`, and git finds the one above.
        fs::create_dir_all(below.join(".git")).expect("made");
        fs::write(below.join("b.txt"), "x\n").expect("written");
        git(&below, &["add", "b.txt"]);
        git(&below, &["commit", "-qm", "below"]);
        let got = activity(&home).count(&[session(&home, "s", &below)]);
        assert_eq!(got["workspaces"], json!([]));
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_in_place_of_a_git_file_is_not_waited_for() {
        let home = Folder::new();
        let pipe = home.0.join(".git");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.expect("mkfifo runs").success());
        let (done, waited) = std::sync::mpsc::channel();
        let folder = home.0.clone();
        std::thread::spawn(move || done.send(activity_key(&folder, "month")));
        let key = waited.recv_timeout(Duration::from_secs(10));
        assert_eq!(key.expect("it came back"), None);
    }

    #[test]
    fn a_month_has_its_name_and_first_moment() {
        let now: Zoned = "2026-02-14T12:00:00+05:00[+05:00]".parse().expect("a time");
        let month = month_of(&now);
        assert_eq!((month.name.as_str(), month.days), ("February 2026", 28));
        assert_eq!(month.start, "2026-01-31T19:00:00.000Z");
    }
}
