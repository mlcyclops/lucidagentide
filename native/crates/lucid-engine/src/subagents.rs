// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `subagents`: `GET /api/subagents`, what the delegation card reads of the subtasks of Main's session or of
//! an agent's, as `desktop/dev.ts` answers it over [`lucid_session::subagent_activity`]. It writes nothing. Whichever
//! engine has the chat and the lanes names the session; the transcripts are read from omp's folder. A session that
//! nobody names has no runs, and that is no error.

use std::path::Path;
use std::sync::{Mutex, PoisonError};

use hyper::StatusCode;
use lucid_session::subagent_activity::{RealIo, SubagentRun, list_subagent_runs};
use serde_json::{Value, json};

use crate::local::{Asked, Asker, Local, Outcome, number};
use crate::usage::{session, sessions};

/// The subtasks of a session.
#[derive(Debug)]
pub struct Subagents {
    sessions: Mutex<sessions::Index>,
    asker: Asker,
}

/// A run as the TypeScript engine writes it.
fn wire(run: &SubagentRun) -> Value {
    let steps: Vec<Value> = run
        .steps
        .iter()
        .map(|step| {
            let mut row = json!({ "kind": step.kind.as_str() });
            if let Some(tool) = &step.tool {
                row["tool"] = tool.as_str().into();
            }
            row["label"] = step.label.as_str().into();
            row
        })
        .collect();
    json!({
        "name": run.name,
        "done": run.done,
        "lastAt": number(run.last_at),
        "startedAt": number(run.started_at),
        "endedAt": number(run.ended_at),
        "assignment": run.assignment,
        "model": run.model,
        "tools": run.tools,
        "steps": steps,
    })
}

impl Subagents {
    /// `home` is the user's, which holds omp's folder. Reads nothing yet.
    #[must_use]
    pub fn new(home: &Path) -> Self {
        Self {
            sessions: Mutex::new(sessions::Index::new(
                home.join(".omp").join("agent").join("sessions"),
            )),
            asker: Asker::default(),
        }
    }

    /// The `data` of the answer to `GET path`, if there is one.
    fn data(&self, path: &'static str) -> Option<Value> {
        let (status, body) = self.asker.get(path)?;
        if status != StatusCode::OK {
            return None;
        }
        let mut answer: Value = serde_json::from_slice(&body).ok()?;
        answer.get_mut("data").map(Value::take)
    }

    /// The session of the agent `lane`, or of Main.
    fn session(&self, lane: Option<&str>) -> Option<String> {
        let data = match lane {
            Some(_) => self.data("/api/fleet/status")?,
            None => self.data("/api/session/busy")?,
        };
        let named = match lane {
            Some(lane) => data["lanes"].as_array()?.iter().find(|l| l["id"] == lane)?,
            None => &data,
        };
        let id = named["sessionId"].as_str()?;
        (!id.is_empty()).then(|| id.to_owned())
    }

    fn runs(&self, lane: Option<&str>) -> Vec<SubagentRun> {
        let Some(id) = self.session(lane) else {
            return Vec::new();
        };
        let files = self
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .list();
        list_subagent_runs(session::path_by_id(&files, &id), &RealIo)
    }
}

impl Local for Subagents {
    fn group(&self) -> &'static str {
        "subagents"
    }

    fn asker(&self) -> Option<&Asker> {
        Some(&self.asker)
    }

    fn answer(&self, asked: &Asked<'_>, _body: &[u8]) -> Outcome {
        let lane = asked.param("laneId").filter(|lane| !lane.is_empty());
        let runs: Vec<Value> = self.runs(lane.as_deref()).iter().map(wire).collect();
        Outcome::data(&json!({ "runs": runs }))
    }
}

#[cfg(test)]
mod tests {
    use hyper::Method;
    use hyper::body::Bytes;

    use super::*;

    const ENGINE: [(&str, &str); 2] = [
        ("/api/session/busy", r#"{"data":{"sessionId":"main1"}}"#),
        (
            "/api/fleet/status",
            r#"{"data":{"lanes":[{"id":"a","sessionId":"lane1"},{"id":"b","sessionId":null}]}}"#,
        ),
    ];

    fn transcripts(home: &Path, id: &str, task: &str) {
        let root = home.join(".omp/agent/sessions/ws");
        std::fs::create_dir_all(root.join(format!("2026_{id}"))).expect("made");
        std::fs::write(root.join(format!("2026_{id}.jsonl")), "{}\n").expect("written");
        let line = json!({ "type": "message", "message": { "role": "user", "content": task } });
        std::fs::write(
            root.join(format!("2026_{id}/{task}.jsonl")),
            format!("{line}\n"),
        )
        .expect("written");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_session_of_main_or_of_the_agent_named_is_read() {
        let home = std::env::temp_dir().join(format!("lucid-subagents-{}", std::process::id()));
        transcripts(&home, "main1", "OfMain");
        transcripts(&home, "lane1", "OfLane");
        let group = Subagents::new(&home);
        group.asker.fill(Box::new(|method: Method, path, _| {
            assert_eq!(method, Method::GET);
            let found = ENGINE.iter().find(|(known, _)| *known == path);
            let body = found.expect("a path this group asks").1;
            Box::pin(async move { Ok((StatusCode::OK, Bytes::from_static(body.as_bytes()))) })
        }));
        let names = tokio::task::spawn_blocking(move || {
            [None, Some("a"), Some("b"), Some("gone")].map(|lane| {
                group
                    .runs(lane)
                    .into_iter()
                    .map(|r| r.name)
                    .collect::<Vec<_>>()
            })
        })
        .await
        .expect("asked");
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(
            names,
            [
                vec!["OfMain".to_owned()],
                vec!["OfLane".to_owned()],
                Vec::new(),
                Vec::new(),
            ]
        );
    }
}
