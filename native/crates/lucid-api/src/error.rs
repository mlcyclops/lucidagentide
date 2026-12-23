// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The one error type of the client.

/// Why a call to the engine failed.
///
/// `bridge.ts` folds most of these into `null`; the Rust client keeps them apart so the UI can say which one
/// happened, and a caller that wants the old behavior writes `.ok().flatten()`.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ApiError {
    /// The HTTP client could not be built (bad TLS backend config, which a loopback client never has).
    #[error("could not build the HTTP client")]
    Client(#[source] reqwest::Error),
    /// The engine could not be reached, or the connection broke before a full answer.
    #[error("the LUCID engine could not be reached")]
    Transport(#[source] reqwest::Error),
    /// The engine answered with a status the route treats as failure.
    #[error("the engine answered HTTP {status}{}", error.as_deref().map(|e| format!(": {e}")).unwrap_or_default())]
    Status {
        /// The HTTP status code.
        status: u16,
        /// The engine's own `error` text when the body carried one.
        error: Option<String>,
    },
    /// The body was not the JSON the route promises.
    #[error("the engine sent a body that is not the expected JSON")]
    Decode(#[source] serde_json::Error),
    /// A bounded call (status, cancel) got no answer in time.
    #[error("the engine did not answer in time")]
    Timeout,
    /// The engine refused the call and said why (`{ ok: false, error }`), or answered without data.
    #[error("{0}")]
    Refused(String),
    /// A turn stream failed with recovery events on; the message is the user-facing line.
    #[error("{0}")]
    Stream(String),
    /// `attach` was asked to adopt a turn with neither a turn id nor the request id of a prompt this client sent.
    #[error("The original request identity is unavailable")]
    NoTurnIdentity,
}

impl From<lucid_base::json::Error> for ApiError {
    fn from(error: lucid_base::json::Error) -> Self {
        Self::Decode(error.into())
    }
}

impl ApiError {
    /// A request named a value this client only knows as `Unknown`; nothing was sent.
    pub(crate) fn unknown_value() -> Self {
        Self::Decode(serde::ser::Error::custom(
            "an unknown value cannot be sent to the engine",
        ))
    }

    pub(crate) fn from_reqwest(e: reqwest::Error) -> Self {
        if e.is_timeout() {
            Self::Timeout
        } else {
            Self::Transport(e)
        }
    }
}
