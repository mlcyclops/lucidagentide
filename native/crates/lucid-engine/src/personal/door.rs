// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The way in for the TypeScript engine, which has no key of the stores: `POST /internal/personal/<op>`, each request
//! signed with the key of this start and each answer proven with it. The cases are those of
//! `docs/parity/personal-door-cases.json`.

use std::sync::atomic::AtomicBool;

use hyper::StatusCode;
use lucid_features::lanes::channel::{ChannelHeaders, ChannelTarget};
use lucid_vault::personal::agent_kg::{agent_recall, agent_retain, not_stored};
use lucid_vault::personal::distiller::{self, Extractor, Turn};
use lucid_vault::personal::ops::{self, Scope, UserKind};
use lucid_vault::personal::recall::recall_preamble;
use lucid_vault::personal::{Error, Graph, Object, Text, Value, Which, json};
use lucid_vault::vault_hint::{VaultLockState, VaultScope};
use tokio::runtime::Handle;

use super::{Personal, count, text, view_of};
use crate::internal::CallError;
use crate::log::log;
use crate::usage::js::now_ms;

/// Where the door is; the operation follows.
pub const DOOR_PATH: &str = "/internal/personal/";
/// The largest request it reads.
pub const DOOR_REQUEST_MAX: usize = 8 << 20;

/// What the door answers, and the proof that it is this program that answers.
#[derive(Debug)]
#[expect(clippy::exhaustive_structs, reason = "the parts of one answer")]
pub struct DoorReply {
    /// The status.
    pub status: StatusCode,
    /// The JSON body.
    pub body: String,
    /// The value of the proof header over the status and this body.
    pub proof: String,
}

/// Why an operation was not done: a status and words that name no content.
type Refused = (StatusCode, &'static str);

const INVALID: Refused = (StatusCode::BAD_REQUEST, "invalid request");

fn unreadable(e: impl std::fmt::Display) -> Refused {
    log(format_args!("personal: a store could not be used: {e}"));
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "the personal store could not be read",
    )
}

impl Personal {
    /// The answer to a request of the door, `None` for one that is not proven: not signed for `path` with this
    /// start's key, too old, or seen before. Blocks.
    #[must_use]
    pub fn door(&self, headers: ChannelHeaders<'_>, path: &str, body: &[u8]) -> Option<DoorReply> {
        let op = path.strip_prefix(DOOR_PATH)?;
        let target = ChannelTarget::parse(path)?;
        let request = self
            .channel
            .authenticate(headers, "POST", &target, body, now_ms())?;
        let (status, answer) = match self.operation(op, body) {
            Ok(data) => (
                StatusCode::OK,
                Object::new().with("ok", true).with("data", data),
            ),
            Err((status, why)) => (status, Object::new().with("ok", false).with("error", why)),
        };
        let mut body = String::new();
        answer.write(&mut body);
        let proof = request.proof(status.as_u16(), body.as_bytes());
        Some(DoorReply {
            status,
            body,
            proof,
        })
    }

    fn operation(&self, op: &str, body: &[u8]) -> Result<Value, Refused> {
        let known = [
            "recall-preamble",
            "learn",
            "agent-recall",
            "agent-retain",
            "groom-ready",
            "groom-write",
            "graph-texts",
            "lock",
            "import-status",
            "import-cancel",
        ];
        if !known.contains(&op) {
            return Err((StatusCode::NOT_FOUND, "no such operation"));
        }
        let Some(Value::Object(body)) = json::parse(body) else {
            return Err(INVALID);
        };
        let job = || {
            body.get("jobId")
                .filter(|v| **v != Value::Null)
                .map(|v| text(Some(v)).into_string())
        };
        Ok(match op {
            "recall-preamble" => Object::new().with("block", self.preamble()).into(),
            "learn" => match (body.get("userText"), body.get("assistantText")) {
                (Some(Value::String(said)), Some(Value::String(_))) => self.learn(said)?,
                _ => return Err(INVALID),
            },
            "agent-recall" => self.recall(body),
            "agent-retain" => self.retain(body.get("input").unwrap_or(&Value::Null)),
            "groom-ready" => Object::new()
                .with(
                    "reason",
                    self.groom_ready()?.map_or(Value::Null, Value::from),
                )
                .into(),
            "groom-write" => self.groom_write(&body)?,
            "graph-texts" => self.graph_texts()?,
            "lock" => {
                match body.get("which") {
                    Some(Value::String(s)) if s == "main" => self.lock_main(),
                    Some(Value::String(s)) if s == "cui" => self.lock_cui(),
                    _ => return Err(INVALID),
                }
                Object::new().into()
            }
            "import-status" => self.import_status(job().as_deref()),
            _ => self.cancel_import(job().as_deref()).into(),
        })
    }

    /// The block for a system prompt, empty while off or when a store cannot be read.
    fn preamble(&self) -> Text {
        let Ok(prefs) = self.prefs() else {
            return Text::default();
        };
        let Some(view) = view_of(&prefs.scope).filter(|_| prefs.enabled) else {
            return Text::default();
        };
        let mut keys = self.keys();
        let which = ops::store_of(view);
        let graph = match self.read_held(&mut keys, which) {
            Ok(graph) => graph,
            Err(e) => {
                log(format_args!("personal: nothing is recalled: {e}"));
                return Text::default();
            }
        };
        let (main, cui) = match which {
            Which::Main => (graph, None),
            // Only that the main store is open counts for this view, so it is not read.
            Which::Cui => (keys.main.as_ref().map(|_| Graph::new(Which::Main)), graph),
        };
        let last = if view == VaultScope::Cui {
            keys.last_cui
        } else {
            keys.last_main
        };
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "a count of facts is far below 2^53"
        )]
        let locks = VaultLockState {
            scope: view,
            personal_configured: self.store.configured(Which::Main),
            personal_unlocked: keys.main.is_some(),
            cui_configured: self.store.configured(Which::Cui),
            cui_unlocked: keys.cui.is_some(),
            count: last.map(|n| n as f64),
        };
        recall_preamble(main.as_ref(), cui.as_ref(), &locks)
    }

    /// Learns from one turn of the chat: the facts of what the user said.
    fn learn(&self, said: &Text) -> Result<Value, Refused> {
        let answer = |learned, blocked| -> Value {
            Object::new()
                .with("learned", count(learned))
                .with("blocked", blocked)
                .into()
        };
        let Ok(prefs) = self.prefs() else {
            return Ok(answer(0, false));
        };
        let scope = ops::write_scope(prefs.view());
        let key = self.keys().of(scope.store()).cloned();
        let empty = said.to_string_lossy().trim().is_empty();
        let Some(key) = key.filter(|_| prefs.enabled && !empty) else {
            return Ok(answer(0, false));
        };
        // The scan and the model take long, so the keys are not held meanwhile.
        let runtime = Handle::current();
        let ask = |system: &str, user: &str| self.ask_model(&runtime, system, user, None, None);
        let extractor = if prefs.ai_extract && self.complete.is_some() {
            Extractor::Model(&ask)
        } else {
            Extractor::Heuristic
        };
        let found = match distiller::candidates(&self.scanner, said, &extractor, None, None) {
            Err(nothing) => return Ok(answer(nothing.learned, nothing.blocked)),
            Ok(found) if found.is_empty() => return Ok(answer(0, false)),
            Ok(found) => found,
        };
        let keys = self.keys();
        if keys.of(scope.store()) != Some(&key) {
            return Ok(answer(0, false));
        }
        let turn = Turn {
            user_text: said,
            scope,
            session_id: None,
            run_id: None,
        };
        let learned = self
            .store
            .update(scope.store(), &key, |graph| {
                // Refused only for a graph of the other store, and this one is the scope's.
                Ok::<_, Error>(distiller::remember(graph, &found, &turn).unwrap_or_default())
            })
            .map_err(unreadable)?;
        Ok(answer(learned, false))
    }

    fn recall(&self, query: Object) -> Value {
        let prefs = self.prefs().ok();
        let view = prefs.as_ref().and_then(|p| view_of(&p.scope));
        let keys = self.keys();
        let graph = view
            .filter(|_| prefs.as_ref().is_some_and(|p| p.enabled))
            .and_then(|view| {
                let which = ops::store_of(view);
                let read = self.store.read(which, keys.of(which)?);
                read.inspect_err(|e| log(format_args!("personal: nothing is recalled: {e}")))
                    .ok()
            });
        let view = view.unwrap_or(VaultScope::Personal);
        agent_recall(graph.as_ref(), view, &Value::Object(query)).into()
    }

    fn retain(&self, input: &Value) -> Value {
        let prefs = self.prefs().ok();
        let view = prefs
            .as_ref()
            .map_or(VaultScope::Personal, super::Prefs::view);
        let which = ops::store_of(view);
        let keys = self.keys();
        let key = keys
            .of(which)
            .filter(|_| prefs.as_ref().is_some_and(|p| p.enabled));
        let Some(key) = key else {
            return agent_retain(None, view, input).into();
        };
        self.store
            .update(which, key, |graph| {
                Ok::<_, Error>(agent_retain(Some(graph), view, input))
            })
            .unwrap_or_else(|e| not_stored(&e))
            .into()
    }

    /// Why groomed facts cannot be added now, or `None`.
    fn groom_ready(&self) -> Result<Option<&'static str>, Refused> {
        let prefs = self.prefs().map_err(unreadable)?;
        Ok(if !prefs.enabled {
            Some(
                "Facts about you go into your personal graph, and personalization is off. Turn it on in Settings, or \
                 untick the facts.",
            )
        } else if self.keys().main.is_none() {
            Some("Your personal graph is locked. Unlock it in Settings, or untick the facts.")
        } else if prefs.scope == "cui" {
            Some(
                "Groomed facts are not added to the CUI compartment. Switch to Work or Personal, or untick the facts.",
            )
        } else {
            None
        })
    }

    /// Adds what a groom job found in documents, all in one write.
    fn groom_write(&self, body: &Object) -> Result<Value, Refused> {
        let Some(Value::Array(facts)) = body.get("facts") else {
            return Err(INVALID);
        };
        let facts = facts
            .iter()
            .map(|fact| {
                let Value::Object(fact) = fact else {
                    return Err(INVALID);
                };
                let string = |name| match fact.get(name) {
                    Some(Value::String(s)) => Ok(s),
                    _ => Err(INVALID),
                };
                let kind = UserKind::parse(string("kind")?).ok_or(INVALID)?;
                let run = string("runId")?.as_str().ok_or(INVALID)?;
                Ok((
                    string("entity")?,
                    kind,
                    string("statement")?,
                    run,
                    string("provenance")?,
                ))
            })
            .collect::<Result<Vec<_>, Refused>>()?;
        let scope = match self.prefs().map_err(unreadable)?.scope.as_str() {
            "work" => Scope::Work,
            _ => Scope::Personal,
        };
        let keys = self.keys();
        let key = keys
            .main
            .as_ref()
            .ok_or((StatusCode::CONFLICT, "the personal graph is locked"))?;
        self.store
            .update(Which::Main, key, |graph| {
                for (entity, kind, statement, run, provenance) in &facts {
                    // Refused only for a graph of the other store, and this is the main one.
                    let _ =
                        ops::add_groomed(graph, entity, *kind, statement, scope, run, provenance);
                }
                Ok::<_, Error>(())
            })
            .map_err(unreadable)?;
        Ok(Object::new().with("written", count(facts.len())).into())
    }

    /// The statements, then the names of the nodes, of the view that is selected.
    fn graph_texts(&self) -> Result<Value, Refused> {
        let graph = self
            .graph(None)
            .map_err(|_| unreadable("the view of the graph failed"))?;
        let mut texts = Vec::new();
        if let Value::Object(graph) = graph {
            for (list, member) in [("facts", "statement"), ("nodes", "name")] {
                if let Some(Value::Array(items)) = graph.get(list) {
                    texts.extend(items.iter().filter_map(|item| match item {
                        Value::Object(item) => item.get(member).cloned(),
                        _ => None,
                    }));
                }
            }
        }
        Ok(Object::new().with("texts", Value::Array(texts)).into())
    }

    /// The model's answer to a prompt, `None` when there is none or `cancel` was set meanwhile. `lost` is set when the
    /// engine did not answer at all, which is not the same as a model that says nothing. Blocks.
    pub(super) fn ask_model(
        &self,
        runtime: &Handle,
        system: &str,
        user: &str,
        cancel: Option<&AtomicBool>,
        lost: Option<&AtomicBool>,
    ) -> Option<String> {
        let calls = self.complete.as_ref()?;
        runtime.block_on(async {
            let stopped = async {
                let Some(cancel) = cancel else {
                    return std::future::pending().await;
                };
                while !cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            };
            // Dropping the call closes its connection, and with that the engine stops the model.
            tokio::select! {
                answer = calls.complete(system, user) => answer
                    .inspect_err(|e| {
                        log(format_args!("personal: the model gave no answer: {e}"));
                        if let Some(lost) = lost.filter(|_| !matches!(e, CallError::Refused(_))) {
                            lost.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    })
                    .ok(),
                () = stopped => None,
            }
        })
    }
}
