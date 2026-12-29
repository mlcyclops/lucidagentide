// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The memory and context view (`memorySnapshot` in `tools/memory_data.ts`).
//!
//! The harness memory lies in a `DuckDB` file that the security gate writes, and beside it the gate keeps a summary of
//! it. This program reads the summary only. When the summary cannot stand for the database (there is none, or the
//! database is newer), [`Memory::harness`] says so and the request goes to the TypeScript engine, which can read the
//! database.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use lucid_base::child::run_bounded;
use lucid_base::exe_path::{is_executable, program_path};
use lucid_base::json;
use lucid_cli::start_folder::lucid_start;
use lucid_session::ailoc_read::{AiLocSummary, aggregate_ailoc, read_ailoc_samples};
use lucid_session::util::{js_number, js_string, js_trim};
use serde_json::{Map, Value, json};

use super::js;
use super::session::Sessions;
use crate::log::log;

const OMP_WAIT: Duration = Duration::from_secs(30);
/// What `omp config list` may print.
const OMP_OUTPUT: u64 = 4 * 1024 * 1024;
/// A failed read of omp's settings is tried again after this long.
const OMP_RETRY: Duration = Duration::from_mins(10);
/// How long the AI-written lines stand.
const AILOC_KEPT: Duration = Duration::from_secs(20);

/// The settings of `omp config list` that the view shows.
const COMPACTION: [(&str, &str); 8] = [
    ("enabled", "compaction.enabled"),
    ("strategy", "compaction.strategy"),
    ("thresholdTokens", "compaction.thresholdTokens"),
    ("thresholdPercent", "compaction.thresholdPercent"),
    ("keepRecentTokens", "compaction.keepRecentTokens"),
    ("reserveTokens", "compaction.reserveTokens"),
    ("idleEnabled", "compaction.idleEnabled"),
    ("contextPromotion", "contextPromotion.enabled"),
];

struct Compaction {
    /// omp's settings file as it was, `mtime|size`.
    key: String,
    failed: Option<Instant>,
    value: Value,
}

/// What the view is read from.
pub(crate) struct Memory {
    home: PathBuf,
    /// The process folder of the TypeScript engine.
    folder: PathBuf,
    env: Arc<HashMap<String, String>>,
    /// The database of the gate, where it can be told.
    database: Option<PathBuf>,
    pub(crate) sessions: Mutex<Sessions>,
    compaction: Mutex<Option<Compaction>>,
    ailoc: Mutex<Option<(Instant, Value)>>,
}

impl std::fmt::Debug for Memory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Memory").finish_non_exhaustive()
    }
}

/// `obsDbPath`: in the data root when packaged, else in the folder of the checkout the engine runs in.
fn database(home: &Path, folder: &Path, env: &HashMap<String, String>) -> Option<PathBuf> {
    const FILE: &str = "agent_obs.duckdb";
    if env.get("LUCID_RESOURCES").is_some_and(|r| !r.is_empty()) {
        let root = env
            .get("LUCID_DATA_ROOT")
            .map(PathBuf::from)
            .filter(|r| r.is_absolute());
        return Some(root.unwrap_or_else(|| home.join(".omp")).join(FILE));
    }
    // The checkout is where the gate's migrations are; anywhere else it cannot be told from here.
    folder
        .join("harness/memory/migrations")
        .is_dir()
        .then(|| folder.join(FILE))
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

impl Memory {
    pub(crate) fn new(home: PathBuf, folder: PathBuf, env: Arc<HashMap<String, String>>) -> Self {
        Self {
            database: database(&home, &folder, &env),
            home,
            folder,
            env,
            sessions: Mutex::default(),
            compaction: Mutex::default(),
            ailoc: Mutex::default(),
        }
    }

    /// The folder the engine runs in, which `newestSessionFor` compares with a session's.
    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    /// The harness memory from the summary beside the database; `None` when only the database can say.
    pub(crate) fn harness(&self) -> Option<Value> {
        let database = self.database.as_ref()?;
        let summary = beside(database, ".mirror.json");
        let value = std::fs::read(&summary)
            .ok()
            .and_then(|bytes| json::from_slice::<Value>(&bytes).ok())
            .and_then(|file| mirrored(&file));
        let Some(written) = modified(database) else {
            return Some(value.unwrap_or(Value::Null));
        };
        let at = modified(&summary)?;
        let newer = written > at || modified(&beside(database, ".wal")).is_some_and(|wal| wal > at);
        value.filter(|_| !newer)
    }

    /// The compaction settings omp has, or `null` when it cannot be asked. Starts omp when its settings file changed.
    pub(crate) fn compaction(&self) -> Value {
        let key = std::fs::metadata(self.home.join(".omp/agent/config.yml")).map_or_else(
            |_| "none".to_owned(),
            |m| format!("{}|{}", js::mtime_ms(&m), m.len()),
        );
        // Held over the run of omp, so that two requests start it once.
        let mut kept = self.compaction.lock().expect("lock poisoned");
        if let Some(known) = kept.as_ref()
            && known.key == key
            && known.failed.is_none_or(|at| at.elapsed() <= OMP_RETRY)
        {
            return known.value.clone();
        }
        let value = self.ask_omp().unwrap_or(Value::Null);
        *kept = Some(Compaction {
            key,
            failed: value.is_null().then(Instant::now),
            value: value.clone(),
        });
        value
    }

    /// The omp that `ompBin` names, started as the engine starts it: in LUCID's start folder, with `startEnv`.
    fn ask_omp(&self) -> Option<Value> {
        let platform = if cfg!(windows) {
            "win32"
        } else if cfg!(target_os = "macos") {
            "darwin"
        } else {
            "linux"
        };
        // The packaged app: its own omp and no other.
        let only = self
            .env
            .get("LUCID_OMP_ONLY")
            .map(|omp| js_trim(omp))
            .filter(|omp| !omp.is_empty());
        let own = || {
            ["omp.exe", "omp"]
                .iter()
                .map(|name| self.home.join(".bun/bin").join(name))
                .find(|p| p.exists())
        };
        let omp = only.map(PathBuf::from).or_else(own).or_else(|| {
            program_path("omp", &self.env, platform, is_executable).map(PathBuf::from)
        })?;
        let start = lucid_start(&self.env, None)
            .map_err(|e| log(format_args!("usage: {e}")))
            .ok()?;
        let mut command = Command::new(omp);
        command
            .args(["config", "list", "--json"])
            .current_dir(start.cwd)
            .env_clear()
            .envs(start.env);
        let done = run_bounded(command, OMP_WAIT, OMP_OUTPUT)
            .ok()
            .filter(|d| d.code == Some(0))?;
        let all = json::from_slice::<Value>(&done.stdout).ok()?;
        let picked: Map<String, Value> = COMPACTION
            .iter()
            .map(|(name, setting)| {
                let value = all.get(setting).and_then(|s| s.get("value"));
                let text = value.map_or_else(|| "\u{2014}".to_owned(), js_string);
                ((*name).to_owned(), Value::from(text))
            })
            .collect();
        Some(Value::Object(picked))
    }

    /// The AI-written lines per model, repository and author, or `null` when none are recorded.
    pub(crate) fn ailoc(&self) -> Value {
        let mut kept = self.ailoc.lock().expect("lock poisoned");
        if let Some((at, value)) = kept.as_ref()
            && at.elapsed() < AILOC_KEPT
        {
            return value.clone();
        }
        let samples = read_ailoc_samples(Some(&self.home.join(".omp/lucid-ailoc.jsonl")));
        let value = aggregate_ailoc(&samples, &js::iso(js::now_ms()))
            .map_or(Value::Null, |s| ailoc_json(&s));
        *kept = Some((Instant::now(), value.clone()));
        value
    }
}

/// `readHarnessMirror`: the summary in its shape, or nothing.
fn mirrored(file: &Value) -> Option<Value> {
    let memory = file.get("memory")?.as_object()?;
    let counts = memory.get("counts")?.as_object()?;
    let gate = memory.get("gate")?.as_object()?;
    let number = |of: &Map<String, Value>, name: &str| {
        of.get(name).filter(|v| !v.is_null()).map_or(0.0, js_number)
    };
    let texts = |list: &Value, names: [&str; 3]| -> Option<Vec<Value>> {
        let rows = list.as_array()?.iter().map(|row| {
            let row: Map<String, Value> = names
                .iter()
                .map(|name| {
                    let text = row
                        .get(name)
                        .filter(|v| !v.is_null())
                        .map_or_else(String::new, js_string);
                    ((*name).to_owned(), Value::from(text))
                })
                .collect();
            Value::Object(row)
        });
        Some(rows.collect())
    };
    Some(json!({
        "counts": {
            "working": number(counts, "working"),
            "archive": number(counts, "archive"),
            "entities": number(counts, "entities"),
            "facts": number(counts, "facts"),
        },
        "layers": texts(memory.get("layers")?, ["layer", "rows", "detail"])?,
        "facts": texts(memory.get("facts")?, ["entity", "statement", "trust_label"])?,
        "gate": { "promoted": number(gate, "promoted"), "blocked": number(gate, "blocked") },
    }))
}

fn ailoc_json(s: &AiLocSummary) -> Value {
    let t = &s.totals;
    json!({
        "totals": { "added": t.added, "removed": t.removed, "edits": js::count(t.edits), "models": js::count(t.models), "repos": js::count(t.repos) },
        "byModel": s.by_model.iter().map(|m| json!({ "model": m.model, "added": m.added, "removed": m.removed, "edits": js::count(m.edits) })).collect::<Vec<_>>(),
        "rows": s.rows.iter().map(|r| json!({
            "model": r.model, "repo": r.repo, "identity": r.identity, "identitySource": r.identity_source,
            "edits": js::count(r.edits), "added": r.added, "removed": r.removed,
        })).collect::<Vec<_>>(),
        "identities": s.identities,
        "generatedAt": s.generated_at,
    })
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};

    use super::*;
    use crate::usage::testing::Folder;

    const MIRROR: &str = r#"{"generated_at":"x","memory":{"counts":{"working":1,"archive":"2","entities":null},
        "layers":[{"layer":"working","rows":1}],"facts":[{"entity":"e","statement":"s","trust_label":"trusted"}],
        "gate":{"promoted":3,"blocked":4}}}"#;

    fn memory(dir: &Folder, env: &[(&str, &str)]) -> Memory {
        let env = env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Memory::new(dir.0.clone(), dir.0.join("engine"), Arc::new(env))
    }

    fn checkout(dir: &Folder) -> PathBuf {
        fs::create_dir_all(dir.0.join("engine/harness/memory/migrations")).expect("made");
        dir.0.join("engine/agent_obs.duckdb")
    }

    fn age(path: &Path, seconds: u64) {
        let file = File::options().write(true).open(path).expect("open");
        file.set_modified(SystemTime::now() - Duration::from_secs(seconds))
            .expect("dated");
    }

    #[test]
    fn the_summary_stands_for_a_database_that_is_not_newer() {
        let dir = Folder::new();
        let database = checkout(&dir);
        let memory = memory(&dir, &[]);
        assert_eq!(memory.harness(), Some(Value::Null), "nothing recorded");
        let mirror = beside(&database, ".mirror.json");
        fs::write(&mirror, MIRROR).expect("written");
        let got = memory.harness().expect("no database");
        assert_eq!(
            got["counts"],
            json!({ "working": 1.0, "archive": 2.0, "entities": 0.0, "facts": 0.0 })
        );
        assert_eq!(
            got["layers"],
            json!([{ "layer": "working", "rows": "1", "detail": "" }])
        );
        assert_eq!(got["gate"], json!({ "promoted": 3.0, "blocked": 4.0 }));

        fs::write(&database, "db").expect("written");
        age(&database, 60);
        assert_eq!(memory.harness(), Some(got));
        age(&mirror, 120);
        assert_eq!(memory.harness(), None, "the database is newer");
        age(&mirror, 30);
        let wal = beside(&database, ".wal");
        fs::write(&wal, "wal").expect("written");
        assert_eq!(memory.harness(), None, "its log is newer");
        fs::remove_file(wal).expect("removed");
        fs::write(&mirror, "{\"memory\":{}}").expect("written");
        assert_eq!(memory.harness(), None, "no summary of a database");
    }

    #[test]
    fn where_the_database_cannot_be_told_only_typescript_can_say() {
        let dir = Folder::new();
        assert_eq!(memory(&dir, &[]).harness(), None);
        let packaged = dir.0.join("data");
        let env = [
            ("LUCID_RESOURCES", "/r"),
            ("LUCID_DATA_ROOT", packaged.to_str().expect("UTF-8")),
        ];
        assert_eq!(
            memory(&dir, &env).database,
            Some(packaged.join("agent_obs.duckdb"))
        );
        let relative = [("LUCID_RESOURCES", "/r"), ("LUCID_DATA_ROOT", "data")];
        assert_eq!(
            memory(&dir, &relative).database,
            Some(dir.0.join(".omp/agent_obs.duckdb"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn omp_is_asked_again_only_when_its_settings_changed() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Folder::new();
        checkout(&dir);
        let bin = dir.0.join(".bun/bin");
        fs::create_dir_all(&bin).expect("made");
        let count = dir.0.join("count");
        let script = format!(
            "#!/bin/sh\necho x >> '{}'\nprintf '{{\"compaction.enabled\":{{\"value\":true}},\"compaction.strategy\":{{\"value\":null}},\"compaction.thresholdPercent\":{{\"value\":80}}}}'\n",
            count.display()
        );
        fs::write(bin.join("omp"), script).expect("written");
        fs::set_permissions(bin.join("omp"), PermissionsExt::from_mode(0o755)).expect("executable");
        let data = dir.0.join("data").to_string_lossy().into_owned();
        let home = dir.0.to_string_lossy().into_owned();
        let env = [
            ("PATH", "/bin:/usr/bin"),
            ("HOME", &home),
            ("LUCID_DATA_ROOT", &data),
        ];
        let memory = memory(&dir, &env);
        let got = memory.compaction();
        assert_eq!(got["enabled"], "true");
        assert_eq!(got["strategy"], "null");
        assert_eq!(got["thresholdPercent"], "80");
        assert_eq!(got["idleEnabled"], "\u{2014}");
        assert_eq!(memory.compaction(), got);
        assert_eq!(fs::read_to_string(&count).expect("ran"), "x\n");
        fs::create_dir_all(dir.0.join(".omp/agent")).expect("made");
        fs::write(dir.0.join(".omp/agent/config.yml"), "a: 1\n").expect("written");
        memory.compaction();
        assert_eq!(fs::read_to_string(&count).expect("ran"), "x\nx\n");
    }
}
