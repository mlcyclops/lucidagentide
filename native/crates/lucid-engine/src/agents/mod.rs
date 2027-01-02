// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `agent-builder`: the file routes of the Agent Builder, with the answers of `desktop/dev.ts`. Saved specs,
//! their trust, revisions and run traces, the template gallery, and export, share and import. A spec from outside is
//! scanned before it is saved, and one the scanner could not look at is saved as quarantined. Running a built agent,
//! its tool catalog and the push to a hosted n8n stay with the TypeScript engine.

mod js;
mod share;
mod spec;
mod store;

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hyper::StatusCode;
use lucid_base::addon_seam;
use lucid_base::common_lock::{FileLock, group_lock_no_link};
use lucid_base::scanner_sidecar::{GatePolicy, Limits, Scanner, scan_and_decide};
use lucid_session::util::js_number;
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use self::js::{get, str_at};
use self::share::{FromN8n, Parsed};
use self::store::{Store, safe_id};
use crate::local::{Asked, Local, Outcome};
use crate::log::log;
use crate::workspace::Workspace;

/// As long as the engine gives its scanner for an imported agent.
const SCAN_WAIT: Duration = Duration::from_secs(8);
/// How long a change waits for the one of another front door.
const LOCK_WAIT: Duration = Duration::from_secs(5);
const LOCK: &str = "agent-builder-write";
const TARGETS: [&str; 3] = ["electron", "web", "cloud"];

const NO_EXPORT: &str = "could not export the agent bundle";
const PUSH_WAIT: Duration = Duration::from_mins(1);
const NO_SHARE: &str = "could not write the agent share";
const NO_N8N: &str = "could not write the n8n workflow";
const NO_IMPORT: &str = "could not import the agent";

/// The Agent Builder's files for one user.
pub struct AgentBuilder {
    workspace: Workspace,
    /// The starter templates shipped with the engine.
    templates: PathBuf,
    /// The enterprise add-on, where an n8n connector would be.
    addon: PathBuf,
    /// Where the write lock lies, shared by every LUCID of the user.
    locks: PathBuf,
    scanner: Scanner,
}

impl fmt::Debug for AgentBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentBuilder").finish_non_exhaustive()
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn new_id() -> String {
    format!("agent_{}", Uuid::new_v4())
}

fn answer(value: &Value) -> Outcome {
    Outcome::Data(js::compact(value).into())
}

/// `{ ok: true, data }`.
fn done(data: Value) -> Value {
    let mut out = Map::new();
    out.insert("ok".to_owned(), true.into());
    out.insert("data".to_owned(), data);
    Value::Object(out)
}

/// `{ ok: false, error, data: { error } }`.
fn refused(error: &str) -> Value {
    json!({ "ok": false, "error": error, "data": { "error": error } })
}

/// `clientError`: the cause is logged, the client gets the plain words.
fn failed(cause: &dyn fmt::Display, words: &str) -> Value {
    log(format_args!("{words}: {cause}"));
    refused(words)
}

/// The errors of the spec a request carries, joined, and none for a valid one.
fn invalid(spec: Option<&Value>) -> Option<String> {
    let errors = spec::validate(spec);
    (!errors.is_empty()).then(|| errors.join("; "))
}

/// The stem of the files a share of `spec` writes: its name, or with a tag of its id when the file of that name
/// (`<name><ext>` in `dir`) is another agent's. `mark` is how that file names its agent.
fn share_stem(dir: &Path, spec: &Value, ext: &str, mark: &str) -> String {
    let base = file_stem(spec);
    match fs::read(dir.join(format!("{base}{ext}"))) {
        Ok(held) if !String::from_utf8_lossy(&held).contains(mark) => {
            let id = str_at(spec, "spec_id").unwrap_or_default();
            let tag = format!("{:x}", Sha256::digest(id.as_bytes()));
            format!("{base}-{}", tag.get(..8).unwrap_or_default())
        }
        _ => base,
    }
}

/// The file name a spec's name gives.
fn file_stem(spec: &Value) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in str_at(spec, "name").unwrap_or_default().chars() {
        if c.is_ascii_alphanumeric() || "._-".contains(c) {
            out.push(c);
            gap = false;
        } else if !gap {
            out.push('_');
            gap = true;
        }
    }
    out.truncate(40);
    if out.is_empty() {
        "agent".to_owned()
    } else {
        out
    }
}

impl AgentBuilder {
    /// `folder` is the checkout or install folder of the TypeScript engine, `settings` its settings file, `env` what
    /// it starts with. Nothing is read and no scanner is started before a request.
    #[must_use]
    pub fn new(
        home: &Path,
        folder: &Path,
        settings: PathBuf,
        env: HashMap<String, String>,
    ) -> Self {
        let addon = env
            .get("LUCID_ADDON_DIR")
            .filter(|d| !d.is_empty())
            .map_or_else(
                || folder.parent().unwrap_or(folder).join("lucidagentIDEaddon"),
                |d| folder.join(d),
            );
        let limits = Limits {
            timeout: SCAN_WAIT,
            ..Limits::default()
        };
        Self {
            workspace: Workspace::new(home.to_path_buf(), folder.to_path_buf(), settings),
            templates: folder.join("templates").join("agents"),
            addon,
            locks: home.join(".omp"),
            scanner: Scanner::new(env, folder.to_string_lossy(), limits),
        }
    }

    /// The write lock of the spec files, held over a change of several of them.
    fn lock(&self) -> Result<FileLock, String> {
        group_lock_no_link(&self.locks, LOCK, LOCK_WAIT)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "another engine is writing there".to_owned())
    }

    /// `listAgentTemplates()`: the portable files that are whole, by name.
    fn templates(&self) -> Vec<Value> {
        let mut files: Vec<String> = fs::read_dir(&self.templates)
            .map(|all| {
                all.filter_map(Result::ok)
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.ends_with(".lucid-agent.json"))
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        files
            .into_iter()
            .filter_map(|file| {
                let spec = self.template(&file)?;
                Some(json!({
                    "file": file,
                    "name": spec["name"],
                    "description": get(&spec, "description").cloned().unwrap_or_else(|| "".into()),
                    "steps": js::list(&spec, "nodes").len(),
                    "tools": spec["tools"],
                }))
            })
            .collect()
    }

    fn template(&self, file: &str) -> Option<Value> {
        let bytes = fs::read(self.templates.join(file)).ok()?;
        match share::parse_portable(&String::from_utf8_lossy(&bytes)) {
            Parsed::Spec(spec) => Some(spec),
            Parsed::Errors(_) | Parsed::Throws => None,
        }
    }

    /// `gatedAgentImport`: the one way a spec from outside is saved. It is scanned, and saved with the label the scan
    /// earns: never a trusted one.
    fn gated_import(&self, store: &Store, spec: &Value, notes: &[String]) -> Value {
        if let Some(errors) = invalid(Some(spec)) {
            return refused(&errors);
        }
        let decision = scan_and_decide(
            &self.scanner,
            &spec::free_text(spec),
            &GatePolicy::default(),
        );
        let findings = decision.findings().len();
        let (label, reason) = if decision.block() {
            ("quarantined", decision.reason())
        } else if findings > 0 {
            ("suspicious", decision.reason())
        } else {
            (
                "untrusted",
                "imported from an external source; review before running",
            )
        };
        let saved = self.lock().and_then(|_writing| {
            store.import(spec, &json!({ "trustLabel": label, "reason": reason }))
        });
        if let Err(e) = saved {
            return failed(&e, NO_IMPORT);
        }
        done(json!({
            "spec": spec,
            "trustLabel": label,
            "canRun": false,
            "reason": reason,
            "findings": findings,
            "setup": share::setup(spec),
            "notes": notes,
        }))
    }

    /// `/api/agent/import`. `None` where the TypeScript throws.
    fn import(&self, store: &Store, raw: &str) -> Option<Value> {
        let errors = match share::parse_portable(raw) {
            Parsed::Spec(spec) => return Some(self.gated_import(store, &spec, &[])),
            Parsed::Errors(errors) => errors,
            Parsed::Throws => return None,
        };
        let workflow = js::parse(raw.as_bytes())
            .ok()
            .filter(share::is_n8n)
            .map(|wf| share::from_n8n(&wf, now(), new_id()));
        match workflow {
            Some(Ok(FromN8n::Embedded(inside))) if !inside.is_empty() => {
                match share::parse_portable(&inside) {
                    Parsed::Spec(spec) => {
                        let notes = [
                            "restored the embedded portable LUCID agent (lossless round-trip)"
                                .to_owned(),
                        ];
                        return Some(self.gated_import(store, &spec, &notes));
                    }
                    Parsed::Errors(inner) => {
                        return Some(refused(&format!(
                            "embedded LUCID agent is invalid: {}",
                            inner.join("; ")
                        )));
                    }
                    // Caught there: as a text that is nothing.
                    Parsed::Throws => {}
                }
            }
            Some(Ok(FromN8n::Mapped(spec, notes))) => {
                return Some(self.gated_import(store, &spec, &notes));
            }
            Some(Ok(FromN8n::Embedded(_)) | Err(_)) | None => {}
        }
        let words = errors.join("; ");
        Some(refused(if words.is_empty() {
            "not a portable LUCID agent or an n8n workflow"
        } else {
            &words
        }))
    }

    fn export(&self, workspace: &Path, spec: &Value, target: &str) -> Value {
        // The id names the folder that is written.
        let Some(id) = str_at(spec, "spec_id").and_then(safe_id) else {
            log(format_args!("{NO_EXPORT}: invalid spec_id"));
            return json!({ "ok": false, "error": NO_EXPORT });
        };
        let dir = workspace
            .join(".omp")
            .join("agent-exports")
            .join(id)
            .join(target);
        let written =
            share::bundle(spec, target)
                .map_err(str::to_owned)
                .and_then(|(files, digest)| {
                    // The digest is about all of them together.
                    let _writing = self.lock()?;
                    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                    for (name, content) in &files {
                        store::write(&dir.join(name), content.as_bytes())
                            .map_err(|e| e.to_string())?;
                    }
                    Ok((files.len(), digest))
                });
        match written {
            Ok((files, digest)) => done(json!({
                "dir": dir.to_string_lossy(),
                "target": target,
                "digest": digest,
                "files": files,
            })),
            Err(e) => {
                log(format_args!("{NO_EXPORT}: {e}"));
                json!({ "ok": false, "error": NO_EXPORT })
            }
        }
    }

    fn shares(workspace: &Path) -> Result<PathBuf, String> {
        let dir = workspace.join(".omp").join("agent-shares");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        Ok(dir)
    }

    fn share(&self, workspace: &Path, spec: &Value) -> Value {
        let written = share::portable(spec, now())
            .map_err(str::to_owned)
            .and_then(|file| {
                // Of two agents of one name only the first finds it free.
                let _writing = self.lock()?;
                let dir = Self::shares(workspace)?;
                let id = str_at(spec, "spec_id").unwrap_or_default();
                let mark = format!("\"spec_id\": {}", Value::from(id));
                let stem = share_stem(&dir, spec, ".lucid-agent.json", &mark);
                let name = format!("{stem}.lucid-agent.json");
                let text = js::file(&file);
                let setup = share::setup(spec);
                store::write(&dir.join(&name), text.as_bytes())
                    .and_then(|()| {
                        store::write(&dir.join(format!("{stem}.SETUP.md")), setup.as_bytes())
                    })
                    .map_err(|e| e.to_string())?;
                Ok(done(json!({
                    "path": dir.join(&name).to_string_lossy(),
                    "fileName": name,
                    "json": text,
                    "setup": setup,
                    "digest": file["spec_digest"],
                })))
            });
        written.unwrap_or_else(|e| failed(&e, NO_SHARE))
    }

    /// Whether the add-on's n8n connector is there, and the words about it (`connectorStatus("n8n")`).
    fn connector(&self) -> (bool, String) {
        let dir = self.addon.join("connectors").join("n8n");
        let installed =
            dir.join("package.json").exists() && dir.join("src").join("cli.ts").exists();
        let note = if installed {
            format!("n8n connector installed ({})", dir.display())
        } else {
            "The n8n connector is part of the LUCID enterprise add-on (lucidagentIDEaddon/connectors/n8n). Install the add-on beside this checkout or set LUCID_ADDON_DIR.".to_owned()
        };
        (installed, note)
    }

    fn n8n_export(&self, workspace: &Path, spec: &Value) -> Value {
        let written = share::portable(spec, now())
            .and_then(|file| share::to_n8n(spec, &js::file(&file)))
            .map_err(str::to_owned)
            .and_then(|workflow| {
                let _writing = self.lock()?;
                let dir = Self::shares(workspace)?;
                let id = str_at(spec, "spec_id").unwrap_or_default();
                let stem = share_stem(&dir, spec, ".n8n.json", &format!("(`{id}`)"));
                let name = format!("{stem}.n8n.json");
                let text = js::file(&workflow);
                store::write(&dir.join(&name), text.as_bytes()).map_err(|e| e.to_string())?;
                let (installed, note) = self.connector();
                Ok(done(json!({
                    "path": dir.join(&name).to_string_lossy(),
                    "fileName": name,
                    "json": text,
                    "pushAvailable": installed,
                    "pushNote": note,
                })))
            });
        written.unwrap_or_else(|e| failed(&e, NO_N8N))
    }

    /// `/api/agent/n8n-push`: the workflow written as an export writes it, and handed to the add-on's connector.
    fn n8n_push(&self, workspace: &Path, spec: &Value) -> Value {
        let export = self.n8n_export(workspace, spec);
        let (Some(path), Some(text)) = (
            export["data"]["path"].as_str(),
            export["data"]["json"].as_str(),
        ) else {
            return export;
        };
        // A file of its own: the next export of this agent may replace the other before the connector reads it.
        let own = Path::new(path).with_file_name(format!(".push-{}.n8n.json", new_id()));
        if let Err(e) = store::write(&own, text.as_bytes()) {
            return failed(&e, NO_N8N);
        }
        let addon = self.addon.to_string_lossy();
        let sent =
            addon_seam::run_connector_in(&addon, "n8n", "push", &own.to_string_lossy(), PUSH_WAIT);
        let _ = fs::remove_file(&own);
        let mut out = json!({
            "ok": sent.ok,
            "data": { "ok": sent.ok, "detail": sent.detail, "url": sent.url.unwrap_or_default() },
        });
        if !sent.ok {
            out["error"] = sent.detail.into();
        }
        out
    }

    /// The POST routes.
    #[expect(clippy::too_many_lines, reason = "one arm per route, as dev.ts")]
    fn post(&self, path: &str, workspace: &Path, body: &Value) -> Outcome {
        let store = Store(workspace.to_path_buf());
        let text = |key| str_at(body, key).unwrap_or_default();
        let spec = get(body, "spec");
        let value = match path {
            "/api/agent" => {
                let errors = spec::validate(spec);
                if let (true, Some(spec)) = (errors.is_empty(), spec) {
                    let saved = Store::savable(spec).and_then(|_| {
                        let _writing = self.lock()?;
                        store.save(spec)
                    });
                    match saved {
                        Ok(()) => done(json!({ "saved": true, "spec_id": spec["spec_id"] })),
                        Err(e) => {
                            log(format_args!("could not save the agent spec: {e}"));
                            json!({ "ok": false, "error": "could not save the agent spec" })
                        }
                    }
                } else {
                    json!({ "ok": false, "error": errors.join("; "), "data": { "errors": errors } })
                }
            }
            "/api/agent/delete" => {
                let deleted = match self.lock() {
                    Ok(_writing) => str_at(body, "id").is_some_and(|id| store.delete(id)),
                    Err(e) => return Outcome::failed(&e),
                };
                done(json!({ "deleted": deleted }))
            }
            "/api/agent/history/restore" => {
                // `Number(b.ts)`, of which nothing and `null` are no revision alike.
                let at = get(body, "ts").map_or(0.0, js_number);
                let Some(mut revision) = store.revision(text("id"), at) else {
                    return answer(&refused("unknown or corrupted revision"));
                };
                revision["updated_at"] = now().into();
                let saved = self.lock().and_then(|_writing| store.save(&revision));
                match saved {
                    Ok(()) => done(json!({ "spec": revision })),
                    Err(e) => return Outcome::failed(&e),
                }
            }
            "/api/agent/trust" => {
                let id = text("id");
                let _writing = match self.lock() {
                    Ok(lock) => lock,
                    Err(e) => return Outcome::failed(&e),
                };
                if store.load(id).is_none() {
                    refused("unknown agent id")
                } else if store.trust(id)["trustLabel"] == "quarantined" {
                    refused(
                        "this agent is quarantined (flagged content). It cannot be approved; fix the source and re-import",
                    )
                } else {
                    let trust = json!({
                        "trustLabel": "trusted",
                        "reason": "approved by the user after review",
                        "reviewed_at": now(),
                    });
                    match store.save_trust(id, &trust) {
                        Ok(()) => done(json!({ "trustLabel": "trusted" })),
                        Err(e) => return Outcome::failed(&e),
                    }
                }
            }
            "/api/agent/export" => match (invalid(spec), spec) {
                (None, Some(spec)) => {
                    let target = str_at(body, "target")
                        .filter(|t| TARGETS.contains(t))
                        .unwrap_or("electron");
                    self.export(workspace, spec, target)
                }
                (errors, _) => {
                    json!({ "ok": false, "error": errors.unwrap_or_default() })
                }
            },
            "/api/agent/share" | "/api/agent/n8n-export" => match (invalid(spec), spec) {
                (None, Some(spec)) => {
                    if path == "/api/agent/share" {
                        self.share(workspace, spec)
                    } else {
                        self.n8n_export(workspace, spec)
                    }
                }
                (errors, _) => refused(&errors.unwrap_or_default()),
            },
            "/api/agent/n8n-push" => match (invalid(spec), spec) {
                (None, Some(spec)) => self.n8n_push(workspace, spec),
                (errors, _) => refused(&errors.unwrap_or_default()),
            },
            "/api/agent/import" => match self.import(&store, text("raw")) {
                Some(value) => value,
                None => return Outcome::failed(&"an imported agent embeds a secret"),
            },
            "/api/agent/template-use" => {
                let file = text("file");
                let listed = self
                    .templates()
                    .iter()
                    .any(|t| t["file"].as_str() == Some(file));
                if let Some(mut spec) = listed.then(|| self.template(file)).flatten() {
                    // A fresh identity per use: two users of a template edit independent agents.
                    spec["spec_id"] = new_id().into();
                    spec["created_at"] = now().into();
                    spec["updated_at"] = now().into();
                    let notes = [format!("created from template {file}")];
                    self.gated_import(&store, &spec, &notes)
                } else {
                    refused("unknown template")
                }
            }
            _ => return Outcome::error(StatusCode::NOT_FOUND, "not found"),
        };
        answer(&value)
    }

    /// The routes that only read, whatever the method.
    fn get(&self, asked: &Asked<'_>, workspace: &Path) -> Value {
        let store = Store(workspace.to_path_buf());
        let param = |name| asked.param(name).unwrap_or_default();
        done(match asked.path {
            "/api/agent/history" => json!({ "revisions": store.history(&param("id")) }),
            "/api/agent/traces" => json!({ "traces": store.traces(&param("spec")) }),
            "/api/agent/trace" => json!({ "trace": store.trace(&param("id")) }),
            "/api/agent/templates" => json!({ "templates": self.templates() }),
            _ => {
                let id = param("id");
                if id.is_empty() {
                    json!({ "specs": store.list() })
                } else {
                    json!({ "spec": store.load(&id) })
                }
            }
        })
    }
}

impl Local for AgentBuilder {
    fn group(&self) -> &'static str {
        "agent-builder"
    }

    fn needs_workspace(&self) -> bool {
        true
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        let workspace = match self.workspace.current() {
            Ok(workspace) => workspace,
            Err(e) => return Outcome::failed(&e),
        };
        // `POST /api/agent` saves; any other method of it, and of the reading routes, reads.
        let reads = matches!(
            asked.path,
            "/api/agent/history"
                | "/api/agent/traces"
                | "/api/agent/trace"
                | "/api/agent/templates"
        ) || (asked.path == "/api/agent" && asked.method != "POST");
        if reads {
            return answer(&self.get(asked, &workspace));
        }
        match js::parse(body) {
            Ok(Value::Null) => Outcome::failed(&"the body is null"),
            Ok(body) => self.post(asked.path, &workspace, &body),
            Err(e) => Outcome::failed(&e),
        }
    }
}
