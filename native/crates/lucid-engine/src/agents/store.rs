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

/// A file's bytes, or `None` when there is none.
fn read_there(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Whether two versions of a spec differ in nothing but their time.
fn same(a: &Value, b: &Value) -> bool {
    // Through the text a file would hold, where 3.0 and 3 are one number.
    let timeless = |v: &Value| {
        let mut v = js::parse(js::pretty(v).as_bytes()).unwrap_or_default();
        if let Some(map) = v.as_object_mut() {
            map.remove("updated_at");
        }
        v
    };
    timeless(a) == timeless(b)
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

/// What replaces a spec file.
#[derive(Clone, Copy, PartialEq)]
enum By {
    Save,
    Import,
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
        let spec = self.agents().join(format!("{id}.json"));
        // Read back, so that it compares with what a file holds.
        let incoming = js::parse(text.as_bytes()).map_err(|e| e.to_string())?;
        let replace = || -> io::Result<()> {
            fs::create_dir_all(self.agents())?;
            // A hand edit is not lost.
            if let Some(held) = read_there(&spec)? {
                self.keep_earlier(id, &held, &incoming, By::Save, write)?;
            }
            write(&spec, text.as_bytes())
        };
        replace().map_err(|e| e.to_string())?;
        self.snapshot(id, value, &text);
        Ok(())
    }

    /// The revision of a saved spec, and the pruning. Provenance only: it never fails.
    fn snapshot(&self, id: &str, value: &Value, text: &str) {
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
    }

    /// A spec from outside with its label. A failure leaves the spec and the label as they were, and the new spec
    /// is never in place without its label. The order: the versions about to be replaced go into the history, then
    /// the label, then the spec. A spec that cannot be written puts the old label back; should that fail too, the
    /// old spec stays under the import's label, which is never a trusted one.
    pub(super) fn import(&self, value: &Value, trust: &Value) -> Result<(), String> {
        self.import_by(value, trust, write)
    }

    /// `import` with the writer of its files.
    fn import_by(
        &self,
        value: &Value,
        trust: &Value,
        put: impl Fn(&Path, &[u8]) -> io::Result<()>,
    ) -> Result<(), String> {
        let id = Self::savable(value)?;
        let text = js::pretty(value);
        // Read back, so that it compares with what a file holds.
        let incoming = js::parse(text.as_bytes()).map_err(|e| e.to_string())?;
        let spec = self.agents().join(format!("{id}.json"));
        let label = self.agents().join(format!("{id}.trust.json"));
        let stamp = js_num(number_at(value, "updated_at"));
        let replaced = self.history_of(id).join(format!("{stamp}.json"));
        let replace = || -> io::Result<()> {
            fs::create_dir_all(self.agents())?;
            for held in [&spec, &replaced] {
                if let Some(held) = read_there(held)? {
                    self.keep_earlier(id, &held, &incoming, By::Import, &put)?;
                }
            }
            let before = read_there(&label)?;
            put(&label, js::pretty(trust).as_bytes())?;
            put(&spec, text.as_bytes()).inspect_err(|_| {
                // Should this fail too, the old spec stays under the import's label.
                let _ = match &before {
                    Some(before) => put(&label, before),
                    None => fs::remove_file(&label),
                };
            })
        };
        replace().map_err(|e| e.to_string())?;
        self.snapshot(id, value, &text);
        Ok(())
    }

    /// Puts the version in `held`, which `incoming` is about to replace, into the history under a time of its own,
    /// unless `incoming` or a revision that stays holds the same. The revision at the time of `incoming` does not
    /// stay, save for one case: a save under the time the held version has, whose own revision that is.
    fn keep_earlier(
        &self,
        id: &str,
        held: &[u8],
        incoming: &Value,
        by: By,
        put: impl Fn(&Path, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let history = self.history_of(id);
        fs::create_dir_all(&history)?;
        let taken = format!("{}.json", js_num(number_at(incoming, "updated_at")));
        let version = js::parse(held).ok().filter(Value::is_object);
        if let Some(version) = &version {
            if same(version, incoming) {
                return Ok(());
            }
            let own = by == By::Save && get(version, "updated_at") == get(incoming, "updated_at");
            let mut staying: Vec<(f64, String)> = names(&history)
                .into_iter()
                .filter(|n| own || *n != taken)
                .filter_map(|n| revision(&n).map(|at| (at, n)))
                .collect();
            staying.sort_by(|a, b| b.0.total_cmp(&a.0));
            if staying
                .iter()
                .take(HISTORY_KEEP - 1)
                .any(|(_, n)| read(&history.join(n)).is_some_and(|kept| same(&kept, version)))
            {
                return Ok(());
            }
        }
        let mut at = super::now();
        let mut name = format!("{at}.json");
        while name == taken || history.join(&name).exists() {
            at += 1;
            name = format!("{at}.json");
        }
        match version {
            Some(mut version) => {
                version["updated_at"] = at.into();
                put(&history.join(name), js::pretty(&version).as_bytes())
            }
            // No JSON object: kept as its bytes. No revision to restore, and nothing of it lost.
            None => put(&history.join(name), held),
        }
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
        // The trust note stays: the history can bring the spec back, and it comes back as it was judged.
        fs::remove_file(self.agents().join(format!("{id}.json"))).is_ok()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(name: &str) -> Value {
        json!({
            "spec_id": "one", "spec_version": 2, "name": name, "mode": "built-agent", "selfEdit": "off",
            "tools": ["read"], "egress": [], "created_at": 5, "updated_at": 5,
            "nodes": [{ "id": "a", "kind": "prompt", "label": "say", "prompt": "" }], "edges": [],
        })
    }

    #[test]
    fn an_import_whose_spec_cannot_be_written_never_trusts_it() {
        let folder = std::env::temp_dir().join(format!("lucid-agents-{}", uuid::Uuid::new_v4()));
        let store = Store(folder.clone());
        store.save(&spec("mine")).expect("saved");
        let own = store.agents().join("one.json");
        let label = store.agents().join("one.trust.json");
        let bytes = fs::read(&own).expect("held");
        let trusted = br#"{"trustLabel":"trusted","reason":"approved"}"#;
        let imported = json!({ "trustLabel": "untrusted", "reason": "imported" });
        let full = |path: &Path, data: &[u8]| {
            if path == own {
                return Err(io::Error::other("disk full"));
            }
            write(path, data)
        };
        // No label before: none after.
        let failed = store.import_by(&spec("theirs"), &imported, full);
        assert_eq!(failed, Err("disk full".to_owned()));
        assert!(!label.exists());
        fs::write(&label, trusted).expect("written");
        assert!(store.import_by(&spec("theirs"), &imported, full).is_err());
        assert_eq!(fs::read(&label).expect("held"), trusted);
        assert_eq!(fs::read(&own).expect("held"), bytes);
        // The old label cannot be put back either.
        let dead = std::cell::Cell::new(false);
        let dying = |path: &Path, data: &[u8]| {
            dead.set(dead.get() || path == own);
            if dead.get() {
                return Err(io::Error::other("disk gone"));
            }
            write(path, data)
        };
        assert!(store.import_by(&spec("theirs"), &imported, dying).is_err());
        assert_eq!(fs::read(&own).expect("held"), bytes);
        assert_eq!(store.trust("one")["trustLabel"], "untrusted");
        fs::remove_dir_all(folder).expect("removed");
    }

    #[test]
    fn a_hand_edit_and_the_revision_of_the_imported_time_are_kept() {
        let folder = std::env::temp_dir().join(format!("lucid-agents-{}", uuid::Uuid::new_v4()));
        let store = Store(folder.clone());
        store.save(&spec("first")).expect("saved");
        let mut second = spec("second");
        second["updated_at"] = 6.into();
        store.save(&second).expect("saved");
        second["name"] = "by hand".into();
        fs::write(store.agents().join("one.json"), second.to_string()).expect("written");
        let imported = json!({ "trustLabel": "untrusted", "reason": "imported" });
        store.import(&spec("theirs"), &imported).expect("imported");
        let mut names: Vec<String> = store
            .history("one")
            .iter()
            .filter_map(|r| store.revision("one", number_at(r, "updated_at")))
            .filter_map(|v| str_at(&v, "name").map(str::to_owned))
            .collect();
        names.sort();
        assert_eq!(names, ["by hand", "first", "second", "theirs"]);
        fs::remove_dir_all(folder).expect("removed");
    }
}
