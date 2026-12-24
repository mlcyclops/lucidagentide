// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The remote agents LUCID reaches through its agent firewall (port of `harness/mcp/registry.ts`, P-AGENTFW.1,
//! ADR-0147). One entry says how to start the agent's ACP server; it is no place for a secret (a
//! `--token-file` keeps the token in the agent's own file). The file is the user's alone (0600, its folder
//! 0700). What another build wrote stays: a field of an entry that is not saved again, an entry that is none
//! here, and a file that is not understood, which a write refuses.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use lucid_base::atomic_file::write_atomic;
use serde_json::{Map, Value, json};

use crate::state_file::{make_private_dir, read_capped};

/// The file's name under `~/.omp`.
pub const AGENTS_FILE: &str = "lucid-agents.json";
/// Names another file.
pub const AGENTS_FILE_ENV: &str = "LUCID_AGENTS_FILE";
const MAX_BYTES: usize = 4 * 1024 * 1024;

/// What to add or change.
#[derive(Debug, Clone, Default)]
#[expect(clippy::exhaustive_structs, reason = "the caller builds it")]
pub struct AgentInput {
    /// The entry to replace; `None` or blank makes a new one.
    pub id: Option<String>,
    /// Shown to the user.
    pub name: String,
    /// `hermes`, `openclaw` or `acp`, for grouping only.
    pub kind: Option<String>,
    /// The program that speaks ACP.
    pub command: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Its working folder.
    pub cwd: Option<String>,
    /// Environment on top. Never a secret.
    pub env: Map<String, Value>,
    /// The address the agent reaches, for display.
    pub remote_url: Option<String>,
    /// Answers the agent's permission questions with yes. No is the default.
    pub allow: bool,
    /// How long one turn may take, ms.
    pub job_timeout_ms: Option<f64>,
    /// How many jobs may wait.
    pub max_queue: Option<f64>,
    /// `None` is on.
    pub enabled: Option<bool>,
}

/// The registry file.
#[derive(Debug)]
pub struct RemoteAgents {
    file: PathBuf,
    /// The environment named the file, so the firewall has to be told too.
    relocated: bool,
    /// Held from reading to writing.
    writing: Mutex<()>,
}

fn is_entry(v: &Value) -> bool {
    v["id"].is_string() && v["command"].is_string() && v["args"].is_array()
}

fn number(n: f64) -> Value {
    crate::js::number(&n, serde_json::value::Serializer).unwrap_or(Value::Null)
}

impl RemoteAgents {
    /// The registry of the user whose home is `home`, or the file `relocated` ([`AGENTS_FILE_ENV`]).
    pub fn new(relocated: Option<&str>, home: &Path) -> RemoteAgents {
        let relocated = relocated.filter(|p| !p.is_empty());
        RemoteAgents {
            file: relocated.map_or_else(|| home.join(".omp").join(AGENTS_FILE), PathBuf::from),
            relocated: relocated.is_some(),
            writing: Mutex::default(),
        }
    }

    fn one(&self) -> MutexGuard<'_, ()> {
        self.writing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The whole file, with a list under `agents`.
    fn read(&self) -> io::Result<Map<String, Value>> {
        let text = match read_capped(&self.file, MAX_BYTES) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(Map::from_iter([("agents".to_owned(), json!([]))]));
            }
            Err(e) => return Err(e),
        };
        match lucid_base::json::parse(&text) {
            Ok(Value::Object(file)) if file.get("agents").is_some_and(Value::is_array) => Ok(file),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{} is not understood; it was left as it is",
                    self.file.display()
                ),
            )),
        }
    }

    /// Changes the list under `agents` and writes the file, unless `change` says that nothing changed.
    fn change(&self, change: impl FnOnce(&mut Vec<Value>) -> bool) -> io::Result<()> {
        let _one = self.one();
        let mut file = self.read()?;
        let agents = file.get_mut("agents").and_then(Value::as_array_mut);
        if agents.is_some_and(change) {
            self.write(&Value::Object(file))?;
        }
        Ok(())
    }

    /// Every entry. A file that is missing, cannot be read or is not understood has none.
    pub fn list(&self) -> Vec<Value> {
        let agents = self.read().ok().and_then(|mut f| f.remove("agents"));
        let Some(Value::Array(all)) = agents else {
            return Vec::new();
        };
        all.into_iter().filter(is_entry).collect()
    }

    /// The entry with this id.
    pub fn get(&self, id: &str) -> Option<Value> {
        self.list().into_iter().find(|a| a["id"] == id)
    }

    /// Adds an entry, or replaces the one with the same id. Returns it as stored.
    ///
    /// # Errors
    /// The file cannot be read, understood or written; it is as it was.
    pub fn upsert(&self, input: &AgentInput) -> io::Result<Value> {
        let given = |t: &Option<String>| {
            let t = t.as_deref().map(str::trim).filter(|t| !t.is_empty());
            t.map(Value::from)
        };
        let id = given(&input.id).unwrap_or_else(|| {
            let random = uuid::Uuid::new_v4().simple().to_string();
            format!("agent-{}", random.get(..8).unwrap_or(&random)).into()
        });
        let name = Some(input.name.trim()).filter(|n| !n.is_empty());
        let positive = |n: Option<f64>| n.filter(|n| *n > 0.0 && n.is_finite());
        let mut entry = Map::new();
        let mut put = |k: &str, v: Option<Value>| {
            if let Some(v) = v {
                entry.insert(k.to_owned(), v);
            }
        };
        put("id", Some(id.clone()));
        put("name", Some(name.unwrap_or("Remote agent").into()));
        put("kind", Some(input.kind.as_deref().unwrap_or("acp").into()));
        put("command", Some(input.command.trim().into()));
        put("args", Some(json!(input.args)));
        put("cwd", given(&input.cwd));
        let env = Some(&input.env).filter(|e| !e.is_empty());
        put("env", env.map(|e| Value::Object(e.clone())));
        put("remoteUrl", given(&input.remote_url));
        put("permissionPolicy", input.allow.then(|| "allow".into()));
        put("jobTimeoutMs", positive(input.job_timeout_ms).map(number));
        put(
            "maxQueue",
            positive(input.max_queue).map(|n| number(n.floor())),
        );
        put("enabled", Some(input.enabled.unwrap_or(true).into()));
        let entry = Value::Object(entry);

        self.change(|all| {
            match all.iter_mut().find(|a| a["id"] == id) {
                Some(old) => *old = entry.clone(),
                None => all.push(entry.clone()),
            }
            true
        })?;
        Ok(entry)
    }

    /// Removes an entry.
    ///
    /// # Errors
    /// The file cannot be read, understood or written; it is as it was.
    pub fn remove(&self, id: &str) -> io::Result<()> {
        self.change(|all| {
            all.retain(|a| a["id"] != id);
            true
        })
    }

    /// Turns an entry on or off; one that is not there changes nothing.
    ///
    /// # Errors
    /// The file cannot be read, understood or written; it is as it was.
    #[expect(clippy::fn_params_excessive_bools, reason = "the switch in Settings")]
    pub fn set_enabled(&self, id: &str, enabled: bool) -> io::Result<()> {
        self.change(|all| {
            let entry = all.iter_mut().find(|a| a["id"] == id);
            entry.is_some_and(|entry| {
                entry["enabled"] = enabled.into();
                true
            })
        })
    }

    /// The ACP `mcpServers` entries of every entry that is on: each starts the firewall, the program
    /// `lucid_bin`, for that one agent.
    pub fn mcp_servers(&self, lucid_bin: &str) -> Vec<Value> {
        let env = if self.relocated {
            json!([{ "name": AGENTS_FILE_ENV, "value": self.file.to_string_lossy() }])
        } else {
            json!([])
        };
        self.list()
            .iter()
            .filter(|a| a["enabled"] == true && a["command"] != "")
            .map(|a| {
                let id = a["id"].as_str().unwrap_or_default();
                json!({
                    "name": format!("agentfw-{id}"),
                    "command": lucid_bin,
                    "args": ["agent-firewall", "--conn", id],
                    "env": env,
                })
            })
            .collect()
    }

    fn write(&self, file: &Value) -> io::Result<()> {
        if let Some(dir) = self.file.parent() {
            make_private_dir(dir)?;
        }
        let text = format!("{file:#}");
        write_atomic(&self.file, text.as_bytes()).map(|_| ())
    }
}
