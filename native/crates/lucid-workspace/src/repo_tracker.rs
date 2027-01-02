// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the tracking half of `desktop/repo_probe.ts` (P-REPO.1, ADR-0406): which repository each
//! session works on, from the tool calls it made, and the [`RepoContext`] a view shows for it. Files
//! are read, nothing is run.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::repo_fs::{find_repo_root, key_of, read_repo_view};
use crate::repo_identity::{RepoContext, RepoSource, RepoView, tool_call_touches};

/// How long a computed context is shown before it is read again.
const VIEW_TTL: Duration = Duration::from_secs(5);
const MAX_TRACKED_SESSIONS: usize = 200;
const MAX_OTHERS: usize = 4;

#[derive(Default)]
struct Track {
    /// Bumped on every change, so a computed context is known to be old.
    version: u64,
    /// The repository a call last changed something in, else only read in.
    strong: Option<PathBuf>,
    weak: Option<PathBuf>,
    /// Every repository a call changed something in: key, root, and when.
    changed: Vec<(String, PathBuf, u64)>,
}

struct Peeked {
    at: Instant,
    version: u64,
    context: RepoContext,
}

#[derive(Default)]
struct State {
    /// Least recently used first.
    tracks: VecDeque<(String, Track)>,
    peeked: HashMap<(String, String), Peeked>,
    calls: u64,
}

impl State {
    fn track(&mut self, session: &str) -> &mut Track {
        let kept = self.tracks.iter().position(|(id, _)| id == session);
        let entry = kept
            .and_then(|at| self.tracks.remove(at))
            .unwrap_or_else(|| (session.to_owned(), Track::default()));
        self.tracks.push_back(entry);
        while self.tracks.len() > MAX_TRACKED_SESSIONS {
            self.tracks.pop_front();
        }
        // Just pushed, so there is a last one.
        let last = self.tracks.len() - 1;
        &mut self.tracks[last].1
    }
}

/// The repositories the sessions of one engine work on.
pub struct RepoTracker {
    /// Read before a repository's own config, as git does.
    global_configs: Vec<PathBuf>,
    state: Mutex<State>,
}

impl std::fmt::Debug for RepoTracker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RepoTracker").finish_non_exhaustive()
    }
}

/// The top-level folder of the repository that holds `path`, which need not exist yet.
fn root_of(path: &Path) -> Option<PathBuf> {
    let there = path.ancestors().find(|p| p.exists())?;
    let folder = if there.is_dir() {
        there
    } else {
        there.parent()?
    };
    find_repo_root(folder)
}

fn root_key(root: &Path) -> String {
    key_of(&root.to_string_lossy())
}

impl RepoTracker {
    /// Nothing tracked yet.
    pub fn new(global_configs: Vec<PathBuf>) -> Self {
        Self {
            global_configs,
            state: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // Every change leaves the state whole.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Feed one ACP `tool_call` update of `session`, which works in `cwd`.
    pub fn observe(&self, session: Option<&str>, update: &Value, cwd: &str) {
        let Some(session) = session.filter(|s| !s.is_empty()) else {
            return;
        };
        for touch in tool_call_touches(update) {
            let base = if cwd.is_empty() {
                std::env::temp_dir()
            } else {
                PathBuf::from(cwd)
            };
            // `join` keeps an absolute path as it is.
            let Some(root) = root_of(&base.join(&touch.path)) else {
                continue;
            };
            let mut state = self.lock();
            state.calls += 1;
            let when = state.calls;
            let track = state.track(session);
            if touch.strong {
                let key = root_key(&root);
                track.changed.retain(|(k, _, _)| *k != key);
                track.changed.push((key, root.clone(), when));
                track.strong = Some(root);
                track.version += 1;
            } else if track.strong.is_none() {
                // Reads steer only until the session first changes something.
                track.weak = Some(root);
                track.version += 1;
            }
        }
    }

    /// The context of this session and folder: the one computed last, computed anew when it is old or
    /// the session has changed something since.
    pub fn peek(&self, session: Option<&str>, cwd: &str) -> RepoContext {
        let session = session.filter(|s| !s.is_empty());
        let key = (session.unwrap_or_default().to_owned(), key_of(cwd));
        let mut state = self.lock();
        let version = (state.tracks.iter())
            .find(|(id, _)| Some(id.as_str()) == session)
            .map_or(0, |(_, track)| track.version);
        if let Some(kept) = state.peeked.get(&key)
            && kept.version == version
            && kept.at.elapsed() < VIEW_TTL
        {
            return kept.context.clone();
        }
        let context = self.context(&state, session, cwd);
        if state.peeked.len() >= MAX_TRACKED_SESSIONS * 2 {
            state.peeked.clear();
        }
        let peeked = Peeked {
            at: Instant::now(),
            version,
            context: context.clone(),
        };
        state.peeked.insert(key, peeked);
        context
    }

    fn view(&self, root: &Path) -> Option<RepoView> {
        read_repo_view(root, &self.global_configs)
    }

    fn context(&self, state: &State, session: Option<&str>, cwd: &str) -> RepoContext {
        let track = (state.tracks.iter())
            .find(|(id, _)| Some(id.as_str()) == session)
            .map(|(_, track)| track);
        let active = track.and_then(|t| t.strong.as_ref().or(t.weak.as_ref()));
        let mut repo = active.and_then(|root| self.view(root));
        let mut source = repo.as_ref().map(|_| RepoSource::Activity);
        if repo.is_none() && !cwd.is_empty() {
            repo = root_of(Path::new(cwd)).and_then(|root| self.view(&root));
            source = repo.as_ref().map(|_| RepoSource::Folder);
        }
        let shown = repo.as_ref().map(|r| key_of(&r.root)).unwrap_or_default();
        let mut others = track.map(|t| t.changed.clone()).unwrap_or_default();
        others.retain(|(key, _, _)| *key != shown);
        others.sort_by_key(|(_, _, when)| std::cmp::Reverse(*when));
        let others = (others.iter().take(MAX_OTHERS))
            .filter_map(|(_, root, _)| self.view(root))
            .collect();
        RepoContext {
            cwd: cwd.to_owned(),
            repo,
            source,
            others,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;

    use super::*;

    fn repository(root: &Path) {
        fs::create_dir_all(root.join(".git")).expect("git folder");
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").expect("HEAD");
    }

    #[test]
    fn the_repository_a_session_changed_last_is_the_one_shown() {
        let base = std::env::temp_dir().join(format!("lucid-tracker-{}", std::process::id()));
        let (own, other) = (base.join("own"), base.join("other"));
        repository(&own);
        repository(&other);
        let tracker = RepoTracker::new(Vec::new());
        let cwd = own.to_string_lossy().into_owned();
        let folder = tracker.peek(Some("s"), &cwd);
        assert_eq!(folder.source, Some(RepoSource::Folder));
        assert_eq!(folder.repo.as_ref().map(|r| r.name.as_str()), Some("own"));

        let write = |path: &Path| json!({ "kind": "edit", "rawInput": { "path": path } });
        tracker.observe(Some("s"), &write(&own.join("a.txt")), &cwd);
        tracker.observe(Some("s"), &write(&other.join("new/b.txt")), &cwd);
        let shown = tracker.peek(Some("s"), &cwd);
        assert_eq!(shown.source, Some(RepoSource::Activity));
        assert_eq!(shown.repo.map(|r| r.name).as_deref(), Some("other"));
        let names: Vec<&str> = shown.others.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["own"]);
        let _ = fs::remove_dir_all(base);
    }
}
