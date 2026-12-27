// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Engine liveness (`/api/health`) and the session self-heal ladder (`/api/session-health`).

use serde::Deserialize;
use serde_json::json;

use crate::{ApiError, Client, PendingCall};

/// `GET /api/health`: the one route that needs no token. `nonce` is the per-launch identity the app handed the
/// engine (`LUCID_ENGINE_NONCE`); trust an answer only when it carries that value (P-PORTGUARD.1).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct EngineHealth {
    /// Always true from a live engine.
    pub ok: bool,
    /// The engine's launch nonce, `None` when it was started without one.
    pub nonce: Option<String>,
}

/// The last ladder step the harness took.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct HealthLast {
    /// The step.
    pub action: String,
    /// Why.
    pub reason: String,
    /// When, epoch milliseconds.
    pub at: f64,
}

/// The main session's health.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MasterHealth {
    /// The ladder step due now.
    pub action: String,
    /// How long the provider has been silent.
    pub silent_ms: f64,
    /// Why.
    pub reason: String,
    /// Open calls.
    pub pending: Vec<PendingCall>,
    /// The last step taken.
    pub last: Option<HealthLast>,
}

/// One fleet lane's health.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LaneHealth {
    /// The lane.
    pub lane_id: String,
    /// The ladder step due now.
    pub action: String,
    /// How long the lane has been silent.
    pub silent_ms: f64,
    /// Why.
    pub reason: String,
    /// Open calls.
    pub open_calls: Vec<PendingCall>,
}

/// `GET /api/session-health`'s `data`. The engine also sends `progress`, which this type does not read yet.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct SessionHealth {
    /// The main session.
    pub master: MasterHealth,
    /// Each live lane.
    pub lanes: Vec<LaneHealth>,
}

/// What one forced ladder step did to the main session.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct MasterTick {
    /// The step.
    pub action: String,
    /// Why.
    pub reason: String,
}

/// What one forced ladder step did to a lane.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LaneTick {
    /// The lane.
    pub lane_id: String,
    /// The step.
    pub action: String,
    /// Why.
    pub reason: String,
}

/// `POST /api/session-health/tick`'s `data`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct HealthTick {
    /// The main session's step, if one ran.
    pub master: Option<MasterTick>,
    /// Each lane's step.
    pub lanes: Vec<LaneTick>,
}

impl Client {
    /// Is an engine answering on this port, and with which nonce.
    ///
    /// # Errors
    ///
    /// [`ApiError::Transport`] when nothing answers, [`ApiError::Status`] on a non-2xx answer,
    /// [`ApiError::Decode`] when the body is not the health shape (a stranger on the port).
    pub async fn engine_health(&self) -> Result<EngineHealth, ApiError> {
        self.get_raw("/api/health").await
    }

    /// The self-heal ladder's view of the main session and lanes (`health`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn session_health(&self) -> Result<Option<SessionHealth>, ApiError> {
        self.get_data("/api/session-health").await
    }

    /// Force one ladder step now (`healthTick`).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn health_tick(&self) -> Result<Option<HealthTick>, ApiError> {
        self.post_data("/api/session-health/tick", &json!({})).await
    }
}
