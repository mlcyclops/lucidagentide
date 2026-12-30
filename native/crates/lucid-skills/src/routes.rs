// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The routes of the `skills` group of `docs/parity/engine-owners.json` and Skill Studio's draft, one function
//! each: the request's body in, the answer out, as `desktop/dev.ts` answers. Whoever serves them checks the
//! caller first.
//!
//! Each call blocks (files, the gate, omp's discovery): run it off an async runtime's worker threads.

use std::path::PathBuf;
use std::sync::Arc;

use lucid_policy::json::Value;
use lucid_session::util::{js_trim, slice_utf16};
use serde::Serialize;
use serde_json::json;

use crate::builtin_skills::{normalize_overrides, overrides, set_overrides};
use crate::commands::{create_user_command, delete_user_command, list_user_commands};
use crate::directory::Directory;
use crate::host::SkillsHost;
use crate::import::{Import, import_skill};
use crate::lock::Locks;
use crate::registry_install::{TrustedKey, install_registry_skill};
use crate::scan_log::ScanLog;
use crate::skill_publish::{
    PublishDispatcher, PublishPolicy, RemotePublishers, SkillRegistryConfig, build_skill_artifact,
    publishers_for,
};
use crate::studio::Candidate;
use crate::values::text;

/// An answer: the status and the JSON body.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "status and body")]
pub struct Answer {
    /// HTTP status.
    pub status: u16,
    /// `application/json`, not to be cached.
    pub body: String,
}

/// What the routes work on. A server that answers several requests at once gives each a copy of its own, with that
/// request's workspace and host; the rest is shared.
#[derive(Clone)]
#[expect(clippy::exhaustive_structs, reason = "the host fills it")]
pub struct SkillsRoutes {
    /// The workspace of the session asked about.
    pub workspace: PathBuf,
    /// The user's home folder.
    pub home: PathBuf,
    /// LUCID's `skills/builtin`.
    pub builtin_dir: PathBuf,
    /// The folder of the settings file.
    pub state_dir: PathBuf,
    /// The scan ledger.
    pub verdicts: Arc<ScanLog>,
    /// The organization's skill registry settings.
    pub registry: Arc<dyn Fn() -> Option<SkillRegistryConfig> + Send + Sync>,
    /// Registered remote publishers.
    pub remotes: Arc<RemotePublishers>,
    /// The organization's publish policy ([`crate::skill_publish::publish_refusal`]).
    pub policy: PublishPolicy,
    /// The trusted registry keys ([`crate::registry_install::trusted_keys`]).
    pub trusted_keys: Arc<dyn Fn() -> Vec<TrustedKey> + Send + Sync>,
    /// The engine around them.
    pub host: Arc<dyn SkillsHost>,
}

impl std::fmt::Debug for SkillsRoutes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SkillsRoutes")
            .field("home", &self.home)
            .finish_non_exhaustive()
    }
}

fn answer(status: u16, body: &impl Serialize) -> Answer {
    match serde_json::to_string(body) {
        Ok(body) => Answer { status, body },
        Err(_) => unreadable(),
    }
}

/// `json({ ok: true, data })`.
fn ok(data: impl Serialize) -> Answer {
    #[derive(Serialize)]
    struct Envelope<T> {
        ok: bool,
        data: T,
    }
    answer(200, &Envelope { ok: true, data })
}

/// A request the original's handler would have thrown on.
fn unreadable() -> Answer {
    Answer {
        status: 500,
        body: r#"{"ok":false,"error":"the request could not be handled"}"#.into(),
    }
}

/// The body's JSON, without a byte order mark in front as Bun reads it; `null` has no fields to read.
fn read(body: &[u8]) -> Option<Value> {
    let text = String::from_utf8_lossy(body);
    Value::parse(text.strip_prefix('\u{feff}').unwrap_or(&text))
        .ok()
        .filter(|v| *v != Value::Null)
}

/// Runs `with` on the body, or answers that it cannot be read.
fn with_body(body: &[u8], with: impl FnOnce(&Value) -> Answer) -> Answer {
    read(body).map_or_else(unreadable, |v| with(&v))
}

impl SkillsRoutes {
    fn locks(&self) -> Locks {
        Locks::of_home(&self.home)
    }

    fn in_workspace<T>(&self, with: impl FnOnce(&Directory<'_>) -> T) -> T {
        with(&Directory {
            workspace: &self.workspace,
            home: &self.home,
            builtin_dir: &self.builtin_dir,
            verdicts: &self.verdicts,
        })
    }

    fn named(&self, body: &[u8], with: impl FnOnce(&Directory<'_>, &str) -> Answer) -> Answer {
        with_body(body, |b| {
            self.in_workspace(|d| with(d, &text(b.get("name"))))
        })
    }
}

/// `POST /api/skill/activated`: records an activation (names only).
#[must_use]
pub fn skill_activated(routes: &SkillsRoutes, body: &[u8]) -> Answer {
    with_body(body, |b| {
        let source = b
            .get("source")
            .and_then(Value::as_str)
            .filter(|s| matches!(*s, "project" | "task"))
            .unwrap_or("bundled");
        let (command, name) = (text(b.get("command")), text(b.get("name")));
        routes.host.emit(
            "skill_activated",
            &[
                ("command", slice_utf16(&command, 80)),
                ("name", slice_utf16(&name, 80)),
                ("source", source),
            ],
        );
        ok(json!({ "recorded": true }))
    })
}

/// `GET /api/skills` (and any method but `POST`): the directory.
#[must_use]
pub fn skills_list(routes: &SkillsRoutes, _body: &[u8]) -> Answer {
    ok(routes.in_workspace(|d| d.list(routes.host.as_ref())))
}

/// Whether this engine serves a Rust app that shows the old window beside its own (`LUCID_COMPANION=1`,
/// ADR-R010).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "yes or no")]
pub enum Companion {
    /// It does.
    Yes,
    /// It does not.
    No,
}

/// `GET /api/skills/overrides` (and any method): the built-ins turned off, as `{"builtin:<name>": false}`.
/// `None` is "no such route": only a companion engine has it.
#[must_use]
pub fn skills_overrides(routes: &SkillsRoutes, companion: Companion) -> Option<Answer> {
    match companion {
        Companion::No => None,
        Companion::Yes => Some(overrides(&routes.state_dir).map_or_else(
            |_| unreadable(),
            |off| {
                let off: serde_json::Map<_, _> =
                    off.into_iter().map(|key| (key, false.into())).collect();
                ok(off)
            },
        )),
    }
}

/// `POST /api/skills`: turns built-in skills on or off.
#[must_use]
pub fn skills_set(routes: &SkillsRoutes, body: &[u8]) -> Answer {
    with_body(body, |b| {
        let Ok(wanted) = normalize_overrides(b.get("overrides")) else {
            return unreadable();
        };
        let Ok(stored) = overrides(&routes.state_dir) else {
            return unreadable();
        };
        if wanted == stored {
            return ok(json!({ "changed": false }));
        }
        if routes.host.turn_running() {
            return answer(
                409,
                &json!({ "ok": false, "error": "Stop the active turn before changing native skills." }),
            );
        }
        match set_overrides(&routes.locks(), &routes.state_dir, &wanted) {
            Ok(changed) => {
                if changed {
                    routes.host.restart_backend();
                }
                ok(json!({ "changed": changed }))
            }
            Err(_) => unreadable(),
        }
    })
}

/// `POST /api/skills/import`: up to 20 dropped files, each scanned before it is written.
#[must_use]
pub fn skills_import(routes: &SkillsRoutes, body: &[u8]) -> Answer {
    with_body(body, |b| {
        let files = b.get("files").and_then(Value::as_array);
        let results: Vec<Import> = files
            .into_iter()
            .flatten()
            .take(20)
            .map(|f| {
                let content = text(f.get("content"));
                let given = f.get("name").filter(|n| **n != Value::Null);
                if js_trim(&content).is_empty() {
                    return Import {
                        name: given.map_or_else(|| "skill".into(), |n| text(Some(n))),
                        reason: Some("empty file".into()),
                        ..Import::default()
                    };
                }
                let name = given.map_or_else(|| "skill.md".into(), |n| text(Some(n)));
                import_skill(
                    &name,
                    &content,
                    &routes.workspace,
                    &routes.locks(),
                    routes.host.as_ref(),
                )
            })
            .collect();
        ok(json!({ "results": results }))
    })
}

/// `POST /api/skill-studio/draft`: one reviewed candidate, saved through the gated import as a new skill of
/// the workspace.
#[must_use]
pub fn skill_studio_draft(routes: &SkillsRoutes, body: &[u8]) -> Answer {
    with_body(body, |b| {
        let field = |key| {
            b.get("candidate")
                .and_then(|c| c.get(key))
                .and_then(Value::as_str)
        };
        let candidate = match (field("name"), field("description"), field("body")) {
            (Some(name), Some(description), Some(body)) => Candidate::new(name, description, body),
            _ => None,
        };
        let Some(candidate) = candidate else {
            return ok(json!({ "ok": false, "name": "", "reason": "invalid candidate" }));
        };
        ok(candidate.codify(&routes.workspace, &routes.locks(), routes.host.as_ref()))
    })
}

/// `POST /api/skills/inspect`.
#[must_use]
pub fn skills_inspect(routes: &SkillsRoutes, body: &[u8]) -> Answer {
    routes.named(body, |d, name| ok(d.inspect(name, routes.host.as_ref())))
}

/// `POST /api/skills/rescan`.
#[must_use]
pub fn skills_rescan(routes: &SkillsRoutes, body: &[u8]) -> Answer {
    routes.named(body, |d, name| ok(d.rescan(name, routes.host.as_ref())))
}

/// `POST /api/skills/remove`.
#[must_use]
pub fn skills_remove(routes: &SkillsRoutes, body: &[u8]) -> Answer {
    routes.named(body, |d, name| ok(d.remove(name, routes.host.as_ref())))
}

/// `POST /api/skills/registry/install`: a signed artifact, verified, scanned and installed.
#[must_use]
pub fn skills_registry_install(routes: &SkillsRoutes, body: &[u8]) -> Answer {
    with_body(body, |b| {
        let artifact = b.get("artifact").filter(|a| match a {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => *n != 0.0,
            Value::String(s) => !s.is_empty(),
            Value::Array(_) | Value::Object(_) => true,
        });
        let Some(artifact) = artifact else {
            return ok(
                json!({ "ok": false, "name": "", "installed": false, "stage": "validate", "reason": "missing artifact" }),
            );
        };
        ok(install_registry_skill(
            artifact,
            &routes.workspace,
            &routes.locks(),
            &(routes.trusted_keys)(),
            routes.host.as_ref(),
        ))
    })
}

/// `POST /api/skills/publish`: the whole `SKILL.md` of a discovered skill, to the configured targets.
#[must_use]
pub fn skills_publish(routes: &SkillsRoutes, body: &[u8]) -> Answer {
    routes.named(body, |d, name| {
        let (name, content) = match d.file_for_publish(name, routes.host.as_ref()) {
            Ok(skill) => skill,
            Err(reason) => {
                return ok(json!({ "ok": false, "receipts": [], "reason": reason }));
            }
        };
        let b = read(body);
        let version = b
            .as_ref()
            .and_then(|b| b.get("version"))
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
            .unwrap_or("1.0.0");
        let targets: Option<Vec<&str>> = b
            .as_ref()
            .and_then(|b| b.get("targets"))
            .and_then(Value::as_array)
            .map(|t| t.iter().filter_map(Value::as_str).collect());
        let config = (routes.registry)();
        let publishers = publishers_for(
            config.as_ref(),
            &routes.remotes,
            &routes.policy,
            &routes.locks(),
        );
        let dispatcher = PublishDispatcher::new(publishers).with_policy(Arc::clone(&routes.policy));
        let artifact = build_skill_artifact(&name, version, &content, Vec::new(), None);
        let receipts = dispatcher.publish(&artifact, targets.as_deref());
        let published = receipts.iter().any(|r| r.ok);
        ok(json!({ "ok": published, "receipts": receipts }))
    })
}

/// `GET /api/usercommand`: the user's commands and the shipped ones.
#[must_use]
pub fn usercommand_list(routes: &SkillsRoutes, _body: &[u8]) -> Answer {
    ok(list_user_commands(&routes.workspace))
}

/// `POST /api/usercommand`: validated, checked for secrets, scanned, saved.
#[must_use]
pub fn usercommand_create(routes: &SkillsRoutes, body: &[u8]) -> Answer {
    with_body(body, |b| {
        ok(create_user_command(
            b.get("command"),
            &routes.workspace,
            &routes.locks(),
            routes.host.as_ref(),
        ))
    })
}

/// `POST /api/usercommand/delete`.
#[must_use]
pub fn usercommand_delete(routes: &SkillsRoutes, body: &[u8]) -> Answer {
    with_body(body, |b| {
        let deleted = delete_user_command(&text(b.get("name")), &routes.workspace, &routes.locks());
        ok(json!({ "deleted": deleted }))
    })
}
