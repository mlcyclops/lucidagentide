// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `fleet` route family of `bridge.ts`. See `PORTING.md` for the methods it covers.
//!
//! Read shapes the engine owns (fleet status, goals, boards, incidents, recovery) are returned as
//! [`serde_json::Value`] until their typed contracts are ported. Queue and review acks are typed.

use std::fmt::Write as _;
use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::{ApiError, ChatEvent, Client, StreamOptions};

/// Per-attempt timeouts of a queued stage (`STAGE_ATTEMPT_MS` in `queue_model.ts`).
pub const STAGE_ATTEMPT_MS: [u64; 3] = [10_000, 20_000, 30_000];

/// The ack of `/api/fleet/queue` (`fleetQueueAdd`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct QueueAck {
    /// Whether the engine accepted the item.
    pub ok: bool,
    /// Queue depth after the add.
    pub queued: Option<u64>,
    /// Refusal reason when `ok` is false.
    pub reason: Option<String>,
    /// True when the stage id was already queued.
    pub duplicate: Option<bool>,
}

/// The ack of `/api/fleet/review/send` (`fleetReviewSend`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ReviewAck {
    /// Whether the engine accepted the notes.
    pub ok: bool,
    /// Queue depth after the send.
    pub queued: Option<u64>,
    /// Refusal reason when `ok` is false.
    pub reason: Option<String>,
    /// True when the stage id was already sent.
    pub duplicate: Option<bool>,
    /// Number of notes sent.
    pub notes: Option<u64>,
}

/// The optional extras of a lane prompt.
#[derive(Debug, Clone, Copy, Default)]
pub struct Payload<'a> {
    /// Image payloads, sent only when non-empty.
    pub images: &'a [Value],
    /// Attachment payloads, sent only when non-empty.
    pub attachments: &'a [Value],
    /// Stage id for dedupe, sent only when given.
    pub stage_id: Option<&'a str>,
}

/// A yes/no argument. Spelled out so the signatures carry no bare `bool`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Flag {
    /// Set the flag.
    Yes,
    /// Clear it.
    No,
}

impl Flag {
    fn is_yes(self) -> bool {
        self == Self::Yes
    }
}

/// The result of `interject` (`/api/interject`). Never an error: every failure is a refusal value.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Interject {
    /// The note was queued; `pending` notes are waiting.
    Accepted {
        /// Notes waiting for the target.
        pending: u64,
    },
    /// The engine refused, or could not be reached.
    Refused {
        /// Engine refusal code, or `unreachable`.
        code: String,
        /// Human-readable reason.
        reason: String,
    },
}

impl Client {
    /// `fleetStatus`: `GET /api/fleet/status`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn fleet_status(&self) -> Result<Option<Value>, ApiError> {
        self.get_data("/api/fleet/status").await
    }

    /// `fleetGoal`: `GET /api/fleet/goal`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn fleet_goal(&self) -> Result<Option<Value>, ApiError> {
        self.get_data("/api/fleet/goal").await
    }

    /// `fleetGoalSet`: `POST /api/fleet/goal` with the goal input.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_goal_set(&self, input: &Value) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/goal", input).await
    }

    /// `fleetGoalCriterion`: mark one criterion met or unmet.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_goal_criterion(
        &self,
        id: &str,
        met: Flag,
    ) -> Result<Option<Value>, ApiError> {
        self.post_data(
            "/api/fleet/goal/criterion",
            &json!({ "id": id, "met": met.is_yes() }),
        )
        .await
    }

    /// `fleetGoalControl`: `POST /api/fleet/goal/control` with `{ action }`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_goal_control(&self, action: &str) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/goal/control", &json!({ "action": action }))
            .await
    }

    /// `fleetTaskAdd`: `POST /api/fleet/goal/task` with the task input.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_task_add(&self, input: &Value) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/goal/task", input).await
    }

    /// `fleetTaskCheck`: record a check result on a task.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_task_check(
        &self,
        task_id: &str,
        check_id: &str,
        passed: Flag,
    ) -> Result<Option<Value>, ApiError> {
        self.post_data(
            "/api/fleet/goal/task/check",
            &json!({ "taskId": task_id, "checkId": check_id, "passed": passed.is_yes() }),
        )
        .await
    }

    /// `fleetTaskCancel`: cancel one task.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_task_cancel(&self, task_id: &str) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/goal/task/cancel", &json!({ "taskId": task_id }))
            .await
    }

    /// `fleetBoards`: `GET /api/fleet/boards`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn fleet_boards(&self) -> Result<Option<Value>, ApiError> {
        self.get_data("/api/fleet/boards").await
    }

    /// `fleetBoardCreate`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_board_create(&self, name: &str) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/boards/create", &json!({ "name": name }))
            .await
    }

    /// `fleetBoardRename`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_board_rename(
        &self,
        id: &str,
        name: &str,
    ) -> Result<Option<Value>, ApiError> {
        self.post_data(
            "/api/fleet/boards/rename",
            &json!({ "id": id, "name": name }),
        )
        .await
    }

    /// `fleetBoardRemove`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_board_remove(&self, id: &str) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/boards/remove", &json!({ "id": id }))
            .await
    }

    /// `fleetBoardMove`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_board_move(&self, id: &str, to: u64) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/boards/move", &json!({ "id": id, "to": to }))
            .await
    }

    /// `fleetBoardAgents`: `change` is merged into `{ id }` as the bridge does.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_board_agents(
        &self,
        id: &str,
        change: &Value,
    ) -> Result<Option<Value>, ApiError> {
        let mut body = json!({ "id": id });
        if let (Some(dst), Some(src)) = (body.as_object_mut(), change.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        self.post_data("/api/fleet/boards/agents", &body).await
    }

    /// `fleetBoardLayout`; `focus` is sent only when given.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_board_layout(
        &self,
        id: &str,
        layout: &Value,
        focus: Option<&Value>,
    ) -> Result<Option<Value>, ApiError> {
        let mut body = json!({ "id": id, "layout": layout });
        if let (Some(f), Some(dst)) = (focus, body.as_object_mut()) {
            dst.insert("focus".to_owned(), f.clone());
        }
        self.post_data("/api/fleet/boards/layout", &body).await
    }

    /// `fleetBoardsPrune`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_boards_prune(&self, live: &Value) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/boards/prune", &json!({ "live": live }))
            .await
    }

    /// `fleetSpawn`: `POST /api/fleet/spawn` with the spawn options as sent.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_spawn(&self, opts: &Value) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/spawn", opts).await
    }

    /// `timelineList`: `GET /api/timeline` with `limit`, `offset`, optional `selfTest=1` and `kind`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn timeline_list(
        &self,
        limit: u64,
        offset: u64,
        include_self_test: Flag,
        kind: Option<&str>,
    ) -> Result<Option<Value>, ApiError> {
        let mut path = format!("/api/timeline?limit={limit}&offset={offset}");
        if include_self_test.is_yes() {
            path.push_str("&selfTest=1");
        }
        if let Some(k) = kind.filter(|k| !k.is_empty()) {
            path.push_str("&kind=");
            path.push_str(k);
        }
        self.get_data(&path).await
    }

    /// `timelineSession`: `POST /api/timeline/session` with `{ id, limit }`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn timeline_session(&self, id: &str, limit: u64) -> Result<Option<Value>, ApiError> {
        self.post_data(
            "/api/timeline/session",
            &json!({ "id": id, "limit": limit }),
        )
        .await
    }

    /// `fleetPrompt`: stream a lane turn. `images` and `attachments` are sent only when non-empty.
    ///
    /// # Errors
    ///
    /// As [`Client::stream_ndjson`].
    pub async fn fleet_prompt(
        &self,
        lane_id: &str,
        text: &str,
        payload: Payload<'_>,
        on_event: impl FnMut(ChatEvent) + Send,
        stop: &CancellationToken,
    ) -> Result<(), ApiError> {
        let body = lane_body(
            lane_id,
            text,
            payload.images,
            payload.attachments,
            payload.stage_id,
        );
        self.stream_ndjson(
            "/api/fleet/prompt",
            &body,
            on_event,
            stop,
            &StreamOptions::new(),
        )
        .await
    }

    /// `fleetQueueAdd`: queue a stage, retrying each [`STAGE_ATTEMPT_MS`] attempt.
    /// A failed or timed-out attempt is retried with the same `stage_id`, so the engine can dedupe.
    /// `Ok(None)` when every attempt failed (the bridge's `null`).
    ///
    /// # Errors
    ///
    /// Never; every attempt error is swallowed as in the bridge. Kept as `Result` for symmetry.
    pub async fn fleet_queue_add(
        &self,
        lane_id: &str,
        text: &str,
        images: &[Value],
        attachments: &[Value],
        stage_id: Option<&str>,
    ) -> Result<Option<QueueAck>, ApiError> {
        let id = stage_id.map_or_else(new_stage_id, str::to_owned);
        let body = lane_body(lane_id, text, images, attachments, Some(&id));
        Ok(self.timed_attempts("/api/fleet/queue", &body).await)
    }

    /// `fleetReview`: `GET /api/fleet/review?laneId=`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn fleet_review(&self, lane_id: &str) -> Result<Option<Value>, ApiError> {
        self.get_data(&format!("/api/fleet/review?laneId={}", encode(lane_id)))
            .await
    }

    /// `fleetReviewSend`: send review notes, retried like [`Client::fleet_queue_add`].
    ///
    /// # Errors
    ///
    /// Never; see [`Client::fleet_queue_add`].
    pub async fn fleet_review_send(
        &self,
        lane_id: &str,
        notes: &Value,
        stage_id: Option<&str>,
    ) -> Result<Option<ReviewAck>, ApiError> {
        let id = stage_id.map_or_else(new_stage_id, str::to_owned);
        let body = json!({ "laneId": lane_id, "notes": notes, "stageId": id });
        Ok(self.timed_attempts("/api/fleet/review/send", &body).await)
    }

    /// `fleetQueueRemove`; `expect` is sent only when given.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_queue_remove(
        &self,
        lane_id: &str,
        index: u64,
        expect: Option<&Value>,
    ) -> Result<Option<Value>, ApiError> {
        let mut body = json!({ "laneId": lane_id, "index": index });
        if let (Some(e), Some(dst)) = (expect, body.as_object_mut()) {
            dst.insert("expect".to_owned(), e.clone());
        }
        self.post_data("/api/fleet/queue/remove", &body).await
    }

    /// `fleetQueuePeek`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_queue_peek(
        &self,
        lane_id: &str,
        index: u64,
    ) -> Result<Option<Value>, ApiError> {
        self.post_data(
            "/api/fleet/queue/peek",
            &json!({ "laneId": lane_id, "index": index }),
        )
        .await
    }

    /// `fleetQueueTake`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_queue_take(
        &self,
        lane_id: &str,
        index: u64,
    ) -> Result<Option<Value>, ApiError> {
        self.post_data(
            "/api/fleet/queue/take",
            &json!({ "laneId": lane_id, "index": index }),
        )
        .await
    }

    /// `fleetQueueMove`; `dir` is the engine's direction word, passed through.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_queue_move(
        &self,
        lane_id: &str,
        index: u64,
        dir: &str,
    ) -> Result<Option<Value>, ApiError> {
        self.post_data(
            "/api/fleet/queue/move",
            &json!({ "laneId": lane_id, "index": index, "dir": dir }),
        )
        .await
    }

    /// `fleetDrain`: stream a drain of the lane queue.
    ///
    /// # Errors
    ///
    /// As [`Client::stream_ndjson`].
    pub async fn fleet_drain(
        &self,
        lane_id: &str,
        on_event: impl FnMut(ChatEvent) + Send,
        stop: &CancellationToken,
    ) -> Result<(), ApiError> {
        self.stream_ndjson(
            "/api/fleet/drain",
            &json!({ "laneId": lane_id }),
            on_event,
            stop,
            &StreamOptions::new(),
        )
        .await
    }

    /// `fleetRetry`: stream a retry of the lane's failed turn.
    ///
    /// # Errors
    ///
    /// As [`Client::stream_ndjson`].
    pub async fn fleet_retry(
        &self,
        lane_id: &str,
        on_event: impl FnMut(ChatEvent) + Send,
        stop: &CancellationToken,
    ) -> Result<(), ApiError> {
        self.stream_ndjson(
            "/api/fleet/retry",
            &json!({ "laneId": lane_id }),
            on_event,
            stop,
            &StreamOptions::new(),
        )
        .await
    }

    /// `fleetRespawn`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_respawn(&self, lane_id: &str) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/respawn", &json!({ "laneId": lane_id }))
            .await
    }

    /// `fleetAnswer`: `scope` (`once` or `session`) is sent only when given.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_answer(
        &self,
        lane_id: &str,
        allow: Flag,
        scope: Option<&str>,
    ) -> Result<Option<Value>, ApiError> {
        let mut body = json!({ "laneId": lane_id, "allow": allow.is_yes() });
        if let (Some(s), Some(dst)) = (scope, body.as_object_mut()) {
            dst.insert("scope".to_owned(), json!(s));
        }
        self.post_data("/api/fleet/answer", &body).await
    }

    /// `fleetAuto`: the auto-approve options are sent as given.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_auto(&self, opts: &Value) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/auto", opts).await
    }

    /// `fleetCancel`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_cancel(&self, lane_id: &str) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/cancel", &json!({ "laneId": lane_id }))
            .await
    }

    /// `fleetStop`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_stop(&self, lane_id: &str) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/stop", &json!({ "laneId": lane_id }))
            .await
    }

    /// `fleetRemove`; `force: true` is sent only when `force` is set.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_remove(
        &self,
        lane_id: &str,
        force: Flag,
    ) -> Result<Option<Value>, ApiError> {
        let mut body = json!({ "laneId": lane_id });
        if force.is_yes() {
            body["force"] = json!(true);
        }
        self.post_data("/api/fleet/remove", &body).await
    }

    /// `fleetSetModel`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_set_model(
        &self,
        lane_id: &str,
        model: &str,
    ) -> Result<Option<Value>, ApiError> {
        self.post_data(
            "/api/fleet/model",
            &json!({ "laneId": lane_id, "model": model }),
        )
        .await
    }

    /// `fleetPromote`: a pure attach, safe mid-turn.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_promote(&self, lane_id: &str) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/fleet/promote", &json!({ "laneId": lane_id }))
            .await
    }

    /// `fleetDemote`: `laneId` is sent only when given (`{}` demotes the main session).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn fleet_demote(&self, lane_id: Option<&str>) -> Result<Option<Value>, ApiError> {
        let body = lane_id.map_or_else(|| json!({}), |l| json!({ "laneId": l }));
        self.post_data("/api/fleet/demote", &body).await
    }

    /// `fleetPromoted`: `GET /api/fleet/promoted`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn fleet_promoted(&self) -> Result<Option<Value>, ApiError> {
        self.get_data("/api/fleet/promoted").await
    }

    /// `fleetWatch`: a live tail of a lane. The server closes it on release with no terminal `done`,
    /// so the tail option is set. Stop it with `stop`; a watcher never aborts a running turn.
    ///
    /// # Errors
    ///
    /// As [`Client::stream_ndjson`].
    pub async fn fleet_watch(
        &self,
        lane_id: &str,
        on_event: impl FnMut(ChatEvent) + Send,
        stop: &CancellationToken,
    ) -> Result<(), ApiError> {
        self.stream_ndjson(
            "/api/fleet/watch",
            &json!({ "laneId": lane_id }),
            on_event,
            stop,
            &StreamOptions::new().tail(),
        )
        .await
    }

    /// `fleetTranscript`: `GET /api/fleet/transcript?laneId=`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn fleet_transcript(&self, lane_id: &str) -> Result<Option<Value>, ApiError> {
        self.get_data(&format!("/api/fleet/transcript?laneId={}", encode(lane_id)))
            .await
    }

    /// `subagents`: `GET /api/subagents`, scoped to a lane when `lane_id` is given.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn subagents(&self, lane_id: Option<&str>) -> Result<Option<Value>, ApiError> {
        match lane_id {
            Some(l) => {
                self.get_data(&format!("/api/subagents?laneId={}", encode(l)))
                    .await
            }
            None => self.get_data("/api/subagents").await,
        }
    }

    /// `interject`: `POST /api/interject`. Never fails; refusals come back as [`Interject::Refused`].
    pub async fn interject(&self, target: &str, text: &str, live: Flag) -> Interject {
        let mut body = json!({ "target": target, "text": text });
        if live.is_yes() {
            body["live"] = json!(true);
        }
        let Ok(res) = self.post("/api/interject", &body) else {
            return refused("unreachable", "LUCID could not reach its engine");
        };
        let Ok(res) = res.send().await else {
            return refused("unreachable", "LUCID could not reach its engine");
        };
        let Ok(bytes) = res.bytes().await else {
            return refused("unreachable", "LUCID could not reach its engine");
        };
        let Ok(j) = serde_json::from_slice::<Value>(&bytes) else {
            return refused("unreachable", "LUCID could not reach its engine");
        };
        if j.get("ok") == Some(&json!(true)) {
            let pending = j
                .pointer("/data/pending")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            return Interject::Accepted { pending };
        }
        let reason = j
            .get("error")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("the engine refused the note");
        let code = j
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("unreachable");
        refused(code, reason)
    }

    /// `incidents`: `GET /api/incidents`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn incidents(&self) -> Result<Option<Value>, ApiError> {
        self.get_data("/api/incidents").await
    }

    /// `incidentReport`: the incident's markdown, or `None` when absent.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn incident_report(&self, id: &str) -> Result<Option<String>, ApiError> {
        let d: Option<Value> = self
            .get_data(&format!("/api/incidents/report?id={}", encode(id)))
            .await?;
        Ok(d.and_then(|v| v.get("markdown").and_then(Value::as_str).map(str::to_owned)))
    }

    /// `incidentSeen`: `true` when the engine acknowledged.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn incident_seen(&self, id: &str) -> Result<bool, ApiError> {
        let d: Option<Value> = self
            .post_data("/api/incidents/seen", &json!({ "id": id }))
            .await?;
        Ok(d.and_then(|v| v.get("ok").and_then(Value::as_bool)) == Some(true))
    }

    /// `incidentUpdate`: `note` is cut to 300 characters as the bridge does.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn incident_update(
        &self,
        id: &str,
        outcome: &str,
        note: Option<&str>,
    ) -> Result<Option<Value>, ApiError> {
        let mut body = json!({ "id": id, "outcome": outcome });
        if let Some(n) = note.filter(|n| !n.is_empty()) {
            let cut: String = n.chars().take(300).collect();
            body["note"] = json!(cut);
        }
        self.post_data("/api/incidents/update", &body).await
    }

    /// `recoveryState`: `GET /api/recovery/state`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_checked`].
    pub async fn recovery_state(&self) -> Result<Option<Value>, ApiError> {
        self.get_checked("/api/recovery/state", Duration::from_secs(10))
            .await
    }

    /// `recoveryResume`: 60 s bound.
    ///
    /// # Errors
    ///
    /// As [`Client::post_checked`].
    pub async fn recovery_resume(&self, session_id: &str) -> Result<Option<Value>, ApiError> {
        self.post_checked(
            "/api/recovery/resume",
            &json!({ "sessionId": session_id }),
            Duration::from_secs(60),
        )
        .await
    }

    /// `recoveryRecover`: 90 s bound.
    ///
    /// # Errors
    ///
    /// As [`Client::post_checked`].
    pub async fn recovery_recover(&self) -> Result<Option<Value>, ApiError> {
        self.post_checked("/api/recovery/recover", &json!({}), Duration::from_secs(90))
            .await
    }

    /// Posts a lane stage with the bridge's retry ladder. Any attempt failure moves to the next rung.
    async fn timed_attempts<T: DeserializeOwned>(&self, path: &str, body: &Value) -> Option<T> {
        for ms in STAGE_ATTEMPT_MS {
            if let Ok(Some(r)) = self
                .post_checked(path, body, Duration::from_millis(ms))
                .await
            {
                return Some(r);
            }
        }
        None
    }
}

fn lane_body(
    lane_id: &str,
    text: &str,
    images: &[Value],
    attachments: &[Value],
    stage_id: Option<&str>,
) -> Value {
    let mut body = json!({ "laneId": lane_id, "text": text });
    if !images.is_empty() {
        body["images"] = json!(images);
    }
    if !attachments.is_empty() {
        body["attachments"] = json!(attachments);
    }
    if let Some(s) = stage_id {
        body["stageId"] = json!(s);
    }
    body
}

fn refused(code: &str, reason: &str) -> Interject {
    Interject::Refused {
        code: code.to_owned(),
        reason: reason.to_owned(),
    }
}

/// A 32-hex-digit stage id (`newStageId`).
fn new_stage_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Percent-encodes everything outside the RFC 3986 unreserved set (`encodeURIComponent`).
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}
