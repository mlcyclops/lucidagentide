// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the three DGX service clients share: one request with a deadline and a size limit, and the refusal
//! a call returns. In TS each client carries its own copy.

use std::fmt;
use std::io;

use serde_json::Value;

use crate::creator_image::{
    ComfyBody, ComfyMethod, ComfyRequest, ComfyResponse, ComfyTransport, may_contact,
};
use crate::jsutil::{parse_json, slice_utf16};

/// The longest remote error text kept, in UTF-16 units.
pub(crate) const MAX_REMOTE_TEXT: usize = 300;

/// Why a call to a service failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientError {
    /// One line; remote text in it is bounded and untrusted.
    pub error: String,
    /// The HTTP status, when the service answered.
    pub status: Option<u16>,
}

impl ClientError {
    pub(crate) fn new(error: impl Into<String>) -> Self {
        Self {
            error: error.into(),
            status: None,
        }
    }
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.error)
    }
}

impl std::error::Error for ClientError {}

/// C0 controls and DEL.
pub(crate) fn has_control(text: &str) -> bool {
    text.bytes().any(|b| b < 0x20 || b == 0x7f)
}

/// A remote string, bounded. Anything that is not a string is empty.
pub(crate) fn bounded(value: &Value, max: usize) -> String {
    value
        .as_str()
        .map_or_else(String::new, |s| slice_utf16(s, max))
}

/// A finite number.
pub(crate) fn finite(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite())
}

/// One request as a service client states it.
#[derive(Clone, Copy)]
pub(crate) struct Call<'a> {
    pub(crate) method: ComfyMethod,
    pub(crate) url: &'a str,
    pub(crate) content_type: Option<&'a str>,
    pub(crate) body: ComfyBody<'a>,
    pub(crate) timeout_ms: u64,
    pub(crate) max_bytes: usize,
}

/// Why a call brought no reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unanswered {
    /// Nothing came back, or the address may not be contacted.
    Nothing,
    /// The reply was over the limit.
    TooBig,
}

/// Send one call.
pub(crate) fn send(
    transport: &mut impl ComfyTransport,
    call: &Call<'_>,
) -> Result<ComfyResponse, Unanswered> {
    if !may_contact(call.url) {
        return Err(Unanswered::Nothing);
    }
    let request = ComfyRequest {
        method: call.method,
        url: call.url,
        headers: call
            .content_type
            .map(|t| ("content-type".to_string(), t.to_string()))
            .into_iter()
            .collect(),
        body: call.body,
        timeout_ms: call.timeout_ms,
        max_bytes: call.max_bytes,
    };
    let reply = transport.send(&request).map_err(|e| {
        if e.kind() == io::ErrorKind::FileTooLarge {
            Unanswered::TooBig
        } else {
            Unanswered::Nothing
        }
    })?;
    if reply.body.len() > call.max_bytes {
        return Err(Unanswered::TooBig);
    }
    Ok(reply)
}

/// Send one call and read a JSON reply. `service` names it in the error, `base` is the declared address.
/// A 2xx reply that is not JSON gives null, which every shape check refuses.
pub(crate) fn json(
    transport: &mut impl ComfyTransport,
    call: &Call<'_>,
    service: &str,
    base: &str,
) -> Result<Value, ClientError> {
    let reply = send(transport, call)
        .map_err(|_| ClientError::new(format!("{} did not answer.", shown(base))))?;
    let body = parse_json(&reply.body).unwrap_or(Value::Null);
    let status = reply.status;
    if (200..300).contains(&status) {
        return Ok(body);
    }
    let remote = bounded(&body["error"], MAX_REMOTE_TEXT);
    let error = if remote.is_empty() {
        format!("the {service} service answered {status}.")
    } else {
        format!("the {service} service answered {status}: {remote}")
    };
    Err(ClientError {
        error,
        status: Some(status),
    })
}

/// The declared address as it may appear in a message: without credentials.
pub(crate) fn shown(base: &str) -> &str {
    if base.contains('@') {
        "the declared address"
    } else {
        base
    }
}

/// A declared base URL without trailing slashes.
pub(crate) fn base_url(url: &str) -> String {
    url.trim_end_matches('/').to_string()
}
