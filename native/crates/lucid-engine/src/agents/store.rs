// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The specs, their trust sidecars and revisions in `<workspace>/.omp/agents` (`harness/agent/file_store.ts`) and
//! the run traces in `.omp/agent-runs/traces`, which the TypeScript engine writes (`trace.ts`). Each file is written
//! beside its place and renamed, so a reader sees it whole, also while several front doors write.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use lucid_session::util::js_num;
use serde_json::{Map, Value, json};

use super::js::{self, get, str_at};
use super::spec;

/// Revisions kept per spec.
const HISTORY_KEEP: usize = 20;
/// Trace summaries in one list.
const TRACES: usize = 50;
const LABELS: [&str; 4] = ["trusted", "untrusted", "suspicious", "quarantined"];

/// An id that can be a file name: never a separator.
pub(super) fn safe_id(id: &str) -> Option<&str> {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    (!id.is_empty() && id.bytes().all(plain)).then_some(id)
}

/// Writes `data` beside `path` and moves it there.
pub(super) fn write(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let temp = PathBuf::from(temp);
    let written = fs::write(&temp, data).and_then(|()| fs::rename(&temp, path));
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

fn read(path: &Path) -> Option<Value> {
    js::parse(&fs::read(path).ok()?).ok()
}

/// The names in `folder`, as the system lists them.
fn names(folder: &Path) -> Vec<String> {
    fs::read_dir(folder)
        .map(|all| {
            all.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// `/^\d+\.json$/`, as its number.
fn revision(name: &str) -> Option<f64> {
    let stem = name.strip_suffix(".json")?;
    let digits = !stem.is_empty() && stem.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| stem.parse().ok()).flatten()
}

fn number_at(value: &Value, key: &str) -> f64 {
    get(value, key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Newest first by `key`, keeping the order of the folder between equal ones.
fn newest_first(all: &mut [Value], key: &str) {
    all.sort_by(|a, b| number_at(b, key).total_cmp(&number_at(a, key)));
}

/// The specs of one workspace.
pub(super) struct Store(pub(super) PathBuf);

impl Store {
    fn agents(&self) -> PathBuf {
        self.0.join(".omp").join("agents")
    }

    fn history_of(&self, id: &str) -> PathBuf {
        self.agents().join("history").join(id)
    }

    fn traces_folder(&self) -> PathBuf {
        self.0.join(".omp").join("agent-runs").join("traces")
    }

    /// Why `value` may not be saved, else its id: `saveSpecFile` refuses an invalid spec, one with a secret in it and
    /// one whose id is no file name.
    pub(super) fn savable(value: &Value) -> Result<&str, String> {
        let errors = spec::validate(Some(value));
        if !errors.is_empty() {
            return Err(format!(
                "refusing to save invalid agent spec: {}",
                errors.join("; ")
            ));
        }
        if spec::holds_secret(value) {
            return Err("refusing: this agent appears to embed a secret".into());
        }
        str_at(value, "spec_id")
            .and_then(safe_id)
            .ok_or_else(|| "invalid spec_id".into())
    }

    /// `saveSpecFile`, with the revision snapshot, which never fails the save.
    pub(super) fn save(&self, value: &Value) -> Result<(), String> {
        let id = Self::savable(value)?;
        let text = js::pretty(value);
        fs::create_dir_all(self.agents())
            .and_then(|()| write(&self.agents().join(format!("{id}.json")), text.as_bytes()))
            .map_err(|e| e.to_string())?;
        let history = self.history_of(id);
        let stamp = js_num(number_at(value, "updated_at"));
        let kept = fs::create_dir_all(&history)
            .and_then(|()| write(&history.join(format!("{stamp}.json")), text.as_bytes()));
        if kept.is_ok() {
            let mut all: Vec<(f64, String)> = names(&history)
                .into_iter()
                .filter_map(|n| revision(&n).map(|at| (at, n)))
                .collect();
            all.sort_by(|a, b| b.0.total_cmp(&a.0));
            for (_, stale) in all.iter().skip(HISTORY_KEEP) {
                let _ = fs::remove_file(history.join(stale));
            }
        }
        Ok(())
    }

    /// `loadSpecFile`: the spec when it is there and valid.
    pub(super) fn load(&self, id: &str) -> Option<Value> {
        let value = read(&self.agents().join(format!("{}.json", safe_id(id)?)))?;
        spec::validate(Some(&value)).is_empty().then_some(value)
    }

    /// `listSpecFiles`.
    #[expect(
        clippy::case_sensitive_file_extension_comparisons,
        reason = "as the TypeScript compares"
    )]
    pub(super) fn list(&self) -> Vec<Value> {
        let folder = self.agents();
        let mut out: Vec<Value> = names(&folder)
            .into_iter()
            .filter(|n| n.ends_with(".json") && !n.ends_with(".trust.json"))
            .filter_map(|n| read(&folder.join(n)))
            .filter(|v| spec::validate(Some(v)).is_empty())
            .map(|v| {
                let trust = self.trust(str_at(&v, "spec_id").unwrap_or_default());
                json!({
                    "spec_id": v["spec_id"],
                    "name": v["name"],
                    "mode": v["mode"],
                    "self_edit": v["selfEdit"],
                    "updated_at": v["updated_at"],
                    "trust_label": trust["trustLabel"],
                    "trust_reason": trust["reason"],
                })
            })
            .collect();
        newest_first(&mut out, "updated_at");
        out
    }

    /// `loadSpecTrust`: no sidecar is a spec written here, and a sidecar that cannot be read or understood blocks.
    pub(super) fn trust(&self, id: &str) -> Value {
        let blocked = |reason: &str| json!({ "trustLabel": "quarantined", "reason": reason });
        let Some(id) = safe_id(id) else {
            return blocked("invalid spec id");
        };
        let stored = match fs::read(self.agents().join(format!("{id}.trust.json"))) {
            Ok(bytes) => js::parse(&bytes).ok(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return json!({ "trustLabel": "trusted", "reason": "locally authored or legacy spec" });
            }
            Err(_) => None,
        };
        let Some((stored, label)) = stored.as_ref().and_then(|s| {
            str_at(s, "trustLabel")
                .filter(|l| LABELS.contains(l))
                .map(|l| (s, l))
        }) else {
            return blocked("invalid trust sidecar");
        };
        let mut out = Map::new();
        out.insert("trustLabel".into(), label.into());
        out.insert(
            "reason".into(),
            str_at(stored, "reason")
                .unwrap_or("stored trust metadata")
                .into(),
        );
        if let Some(at) = get(stored, "reviewed_at").filter(|v| v.is_number()) {
            out.insert("reviewed_at".into(), at.clone());
        }
        Value::Object(out)
    }

    /// `saveSpecTrust` of a safe id.
    pub(super) fn save_trust(&self, id: &str, trust: &Value) -> io::Result<()> {
        let id = safe_id(id).ok_or_else(|| io::Error::other("invalid spec_id"))?;
        fs::create_dir_all(self.agents())?;
        write(
            &self.agents().join(format!("{id}.trust.json")),
            js::pretty(trust).as_bytes(),
        )
    }

    /// `deleteSpecFile`: whether the spec file was removed.
    pub(super) fn delete(&self, id: &str) -> bool {
        let Some(id) = safe_id(id) else {
            return false;
        };
        let removed = fs::remove_file(self.agents().join(format!("{id}.json"))).is_ok();
        if removed {
            let _ = fs::remove_file(self.agents().join(format!("{id}.trust.json")));
        }
        removed
    }

    /// `listSpecHistory`.
    pub(super) fn history(&self, id: &str) -> Vec<Value> {
        let Some(id) = safe_id(id) else {
            return Vec::new();
        };
        let folder = self.history_of(id);
        let mut out: Vec<Value> = names(&folder)
            .into_iter()
            .filter(|n| revision(n).is_some())
            .filter_map(|n| read(&folder.join(n)))
            .filter_map(|v| {
                let (name, at) = (str_at(&v, "name")?, get(&v, "updated_at")?);
                let nodes = get(&v, "nodes")?.as_array()?.len();
                let edges = get(&v, "edges")?.as_array()?.len();
                at.is_number().then(
                    || json!({ "updated_at": at, "name": name, "nodes": nodes, "edges": edges }),
                )
            })
            .collect();
        newest_first(&mut out, "updated_at");
        out
    }

    /// `loadSpecRevision`: one whole revision, validated again.
    pub(super) fn revision(&self, id: &str, at: f64) -> Option<Value> {
        let id = safe_id(id)?;
        if at.fract() != 0.0 || at <= 0.0 {
            return None;
        }
        let value = read(&self.history_of(id).join(format!("{}.json", js_num(at))))?;
        spec::validate(Some(&value)).is_empty().then_some(value)
    }

    /// `readTraceFile`: a trace with the fields the list reads.
    fn trace_file(path: &Path) -> Option<Value> {
        let t = read(path)?;
        let text = |k| str_at(&t, k).is_some();
        (text("run_id")
            && text("spec_id")
            && text("status")
            && text("name")
            && get(&t, "steps").is_some_and(Value::is_array)
            && get(&t, "started_at").is_some_and(Value::is_number))
        .then_some(t)
    }

    /// `listTraces`, of one spec when `spec_id` is not empty.
    #[expect(
        clippy::case_sensitive_file_extension_comparisons,
        reason = "as the TypeScript compares"
    )]
    pub(super) fn traces(&self, spec_id: &str) -> Vec<Value> {
        let folder = self.traces_folder();
        let mut out: Vec<Value> = names(&folder)
            .into_iter()
            .filter(|n| n.ends_with(".json"))
            .filter_map(|n| Self::trace_file(&folder.join(n)))
            .filter(|t| spec_id.is_empty() || str_at(t, "spec_id") == Some(spec_id))
            .map(|t| {
                let mut s = Map::new();
                for key in [
                    "run_id",
                    "spec_id",
                    "name",
                    "status",
                    "started_at",
                    "finished_at",
                ] {
                    if let Some(v) = get(&t, key) {
                        s.insert(key.into(), v.clone());
                    }
                }
                let steps = get(&t, "steps").and_then(Value::as_array);
                s.insert("steps".into(), steps.map_or(0, Vec::len).into());
                Value::Object(s)
            })
            .collect();
        newest_first(&mut out, "started_at");
        out.truncate(TRACES);
        out
    }

    /// `loadTrace`.
    pub(super) fn trace(&self, id: &str) -> Option<Value> {
        Self::trace_file(&self.traces_folder().join(format!("{}.json", safe_id(id)?)))
    }
}
