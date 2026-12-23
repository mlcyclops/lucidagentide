// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a request can fail with.

use std::fmt;
use std::time::Duration;

use serde_json::Value;

use crate::js;

/// In UTF-16 units.
const MESSAGE_MAX: usize = 500;

/// A JSON-RPC error object from the agent, as an error whose message says what went wrong.
/// `Debug` shows the code only: the message and `data` carry the provider's response.
#[derive(Clone, PartialEq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the three fields of the TS Error"
)]
pub struct RpcError {
    /// The readable message, `data` folded in, at most 500 characters.
    pub message: String,
    /// The error's `code` as sent.
    pub code: Option<Value>,
    /// The error's `data` as sent.
    pub data: Option<Value>,
}

impl fmt::Debug for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RpcError")
            .field("code", &self.code)
            .field("message", &"<redacted>")
            .field("data", &"<redacted>")
            .finish()
    }
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RpcError {}

/// JS `String(value)` for a JSON value.
fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), |f| f.to_string()),
        Value::Array(a) => a
            .iter()
            .map(|x| {
                if x.is_null() {
                    String::new()
                } else {
                    js_string(x)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

/// Turn the `error` of a reply into words. Without this the provider's failure reached the chat as
/// `[object Object]`.
pub fn rpc_error(error: &Value) -> RpcError {
    let (code, data, base) = if error.is_object() || error.is_array() {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty())
            .unwrap_or("agent returned an error");
        (
            error.get("code").cloned(),
            error.get("data").cloned(),
            message.to_owned(),
        )
    } else {
        let message = js_string(error);
        let message = if message.is_empty() {
            "agent returned an error".to_owned()
        } else {
            message
        };
        (None, None, message)
    };
    let detail = match &data {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    };
    let mut message = if !detail.is_empty() && !base.contains(&detail) {
        format!("{base}: {detail}")
    } else {
        base
    };
    if let Some(code) = &code {
        message = format!("{message} (code {})", js_string(code));
    }
    RpcError {
        message: js::head16(&message, MESSAGE_MAX),
        code,
        data,
    }
}

/// Why a request got no result. `Display` is the text the TS client rejects with.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum AcpError {
    /// Nothing was started to send to.
    NotStarted,
    /// The connection is gone, for this reason.
    Dead(String),
    /// The caller aborted.
    Canceled {
        /// The method asked for.
        method: String,
    },
    /// No reply in time.
    TimedOut {
        /// The method asked for.
        method: String,
        /// The bound that passed.
        after: Duration,
    },
    /// The agent replied with an error.
    Agent(Box<RpcError>),
}

impl fmt::Display for AcpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotStarted => f.write_str("acp: agent process not started"),
            Self::Dead(reason) => f.write_str(reason),
            Self::Canceled { method } => write!(f, "acp: {method} canceled"),
            Self::TimedOut { method, after } => {
                write!(f, "acp: {method} timed out after {}ms", after.as_millis())
            }
            Self::Agent(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for AcpError {}
