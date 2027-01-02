// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The transport: base URL, token header, the Host and Origin the engine's guard accepts, the JSON envelope.

use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::ApiError;

/// The header that carries the per-launch capability token (ADR-0024, `desktop/origin_guard.ts`).
pub const TOKEN_HEADER: &str = "x-lucid-token";

/// A client of one engine on `127.0.0.1:<port>`. Cheap to clone; clones share one connection pool.
///
/// Every request targets `127.0.0.1:<port>`, so the `Host` header is one of the loopback authorities
/// `isAllowedRequest` accepts. A POST carries `content-type: application/json` and the engine's own origin, as the
/// renderer's same-origin `fetch` does. The token goes in [`TOKEN_HEADER`] on every call when it is not empty; an
/// empty token sends none, and the engine refuses the call (fail-closed, as `authHeaders` in `bridge.ts`).
#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl std::fmt::Debug for Client {
    /// Never prints the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("base", &self.base)
            .field(
                "token",
                &if self.token.is_empty() {
                    "<none>"
                } else {
                    "<redacted>"
                },
            )
            .finish_non_exhaustive()
    }
}

/// How an `Unknown` enum value looks in a serialized body. The quotes keep typed text out: a backslash typed by the
/// user is written as two, so it never follows the opening quote alone.
const UNKNOWN_ON_WIRE: &[u8] = br#""\u0000unknown""#;

/// The `{ ok, data, error }` envelope most routes answer with. Unknown fields are ignored.
#[derive(serde::Deserialize)]
struct Envelope<T> {
    data: Option<T>,
}

/// The `postReply` reading: `ok`, `data`, `error`, all optional.
#[derive(serde::Deserialize)]
struct Reply {
    ok: Option<bool>,
    data: Option<serde_json::Value>,
    error: Option<String>,
}

/// An error body: `{ error }`, read only to word an [`ApiError::Status`].
#[derive(serde::Deserialize)]
struct ErrorBody {
    error: Option<String>,
}

impl Client {
    /// A client of the engine on loopback `port`, sending `token` (the per-launch token the app minted and handed to
    /// the engine as `LUCID_MAIN_TOKEN`, `desktop/main.ts`).
    ///
    /// # Errors
    ///
    /// [`ApiError::Client`] when the HTTP client cannot be built.
    pub fn new(port: u16, token: impl Into<String>) -> Result<Self, ApiError> {
        // Loopback only: a system proxy must never see the token, and a redirect must never carry it elsewhere.
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(ApiError::Client)?;
        Ok(Self {
            http,
            base: format!("http://127.0.0.1:{port}"),
            token: token.into(),
        })
    }

    /// The engine's origin, `http://127.0.0.1:<port>`.
    pub fn origin(&self) -> &str {
        &self.base
    }

    /// The address of `path_and_query` (which has a query) for a `src`, which cannot set a header: the token
    /// travels as `t`, on the routes the engine reads it there (`chatMediaUrl`, bridge.ts). It is a secret.
    pub fn src_url(&self, path_and_query: &str) -> String {
        format!(
            "{}{path_and_query}&t={}",
            self.base,
            crate::knowledge::encode_uri_component(&self.token)
        )
    }

    /// A `GET path` with the token, for routes the typed helpers do not fit (custom headers, streams).
    pub fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.authed(self.http.get(format!("{}{path}", self.base)))
    }

    /// A `POST path` with the token, JSON content type, the engine's Origin and `body` as JSON.
    ///
    /// # Errors
    ///
    /// [`ApiError::Decode`] when `body` cannot be serialized.
    pub fn post(
        &self,
        path: &str,
        body: &impl Serialize,
    ) -> Result<reqwest::RequestBuilder, ApiError> {
        let bytes = serde_json::to_vec(body).map_err(ApiError::Decode)?;
        // Every `Unknown` enum variant serializes as `\0unknown`. The engine would not refuse it (it picks a
        // default, e.g. Agent mode for an unknown composer mode), so the client must.
        if bytes
            .windows(UNKNOWN_ON_WIRE.len())
            .any(|w| w == UNKNOWN_ON_WIRE)
        {
            return Err(ApiError::unknown_value());
        }
        Ok(self.post_bytes(path, bytes))
    }

    /// A `POST path` of raw bytes, still typed `application/json` because the origin guard admits only that on a POST
    /// (the `/api/worlds/import` convention, `postBytesReply` in `bridge.ts`).
    pub fn post_bytes(&self, path: &str, bytes: Vec<u8>) -> reqwest::RequestBuilder {
        self.authed(self.http.post(format!("{}{path}", self.base)))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::ORIGIN, &self.base)
            .body(bytes)
    }

    /// `POST path` and the envelope read as `postReply` does: `data` on `{ ok: true, data }`, else
    /// [`ApiError::Refused`] with the engine's `error`.
    ///
    /// # Errors
    ///
    /// [`ApiError::Refused`] on a refusal or an `ok` reply without data; transport and decode errors as
    /// [`Client::get_data`].
    pub async fn post_reply<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl Serialize,
    ) -> Result<T, ApiError> {
        Self::read_reply(
            self.post(path, body)?
                .send()
                .await
                .map_err(ApiError::from_reqwest)?,
        )
        .await
    }

    /// The `postReply` reading of a response already sent (see [`Client::post_reply`]).
    ///
    /// # Errors
    ///
    /// As [`Client::post_reply`].
    pub async fn read_reply<T: DeserializeOwned>(res: reqwest::Response) -> Result<T, ApiError> {
        const NO_ANSWER: &str = "The engine did not answer. Try again in a moment.";
        let bytes = res.bytes().await.map_err(ApiError::from_reqwest)?;
        let r: Reply = lucid_base::json::from_slice(&bytes).map_err(ApiError::from)?;
        match r {
            Reply {
                ok: Some(true),
                data: Some(d),
                ..
            } if !d.is_null() => serde_json::from_value(d).map_err(ApiError::Decode),
            Reply { error: Some(e), .. } if !e.is_empty() => Err(ApiError::Refused(e)),
            _ => Err(ApiError::Refused(NO_ANSWER.to_owned())),
        }
    }

    fn authed(&self, rb: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if self.token.is_empty() {
            rb
        } else {
            rb.header(TOKEN_HEADER, &self.token)
        }
    }

    /// `GET path`, then the envelope's `data` (`getData` in `bridge.ts`). `None` when `data` is null or absent.
    ///
    /// Like `getData`, the HTTP status is not checked: the body decides.
    ///
    /// # Errors
    ///
    /// [`ApiError::Transport`] when the engine cannot be reached; [`ApiError::Decode`] when the body is not the
    /// envelope or `data` is not a `T`.
    pub async fn get_data<T: DeserializeOwned>(&self, path: &str) -> Result<Option<T>, ApiError> {
        Self::read_data(
            self.get(path)
                .send()
                .await
                .map_err(ApiError::from_reqwest)?,
        )
        .await
    }

    /// `POST path` with a JSON body, then the envelope's `data` (`post` in `bridge.ts`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn post_data<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl Serialize,
    ) -> Result<Option<T>, ApiError> {
        Self::read_data(
            self.post(path, body)?
                .send()
                .await
                .map_err(ApiError::from_reqwest)?,
        )
        .await
    }

    /// `GET path` bounded by `timeout`, failing on a non-2xx status (`chatStatus`, the recovery probes).
    ///
    /// # Errors
    ///
    /// [`ApiError::Status`] on a non-2xx answer, [`ApiError::Timeout`], else as [`Client::get_data`].
    pub async fn get_checked<T: DeserializeOwned>(
        &self,
        path: &str,
        timeout: Duration,
    ) -> Result<Option<T>, ApiError> {
        let res = self
            .get(path)
            .timeout(timeout)
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        Self::read_data(Self::check_status(res).await?).await
    }

    /// `POST path` bounded by `timeout`, failing on a non-2xx status (`cancelChat`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_checked`].
    pub async fn post_checked<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl Serialize,
        timeout: Duration,
    ) -> Result<Option<T>, ApiError> {
        let res = self
            .post(path, body)?
            .timeout(timeout)
            .send()
            .await
            .map_err(ApiError::from_reqwest)?;
        Self::read_data(Self::check_status(res).await?).await
    }

    /// `GET path` and the whole body as `T`, for the routes that answer without the envelope (`/api/health`).
    ///
    /// # Errors
    ///
    /// [`ApiError::Status`] on a non-2xx answer, else as [`Client::get_data`].
    pub async fn get_raw<T: DeserializeOwned>(&self, path: &str) -> Result<T, ApiError> {
        let res = Self::check_status(
            self.get(path)
                .send()
                .await
                .map_err(ApiError::from_reqwest)?,
        )
        .await?;
        lucid_base::json::from_slice(&res.bytes().await.map_err(ApiError::from_reqwest)?)
            .map_err(ApiError::from)
    }

    /// Pass a 2xx response through; anything else becomes [`ApiError::Status`] with the body's `error`.
    ///
    /// # Errors
    ///
    /// [`ApiError::Status`] on a non-2xx status.
    pub async fn check_status(res: reqwest::Response) -> Result<reqwest::Response, ApiError> {
        if res.status().is_success() {
            return Ok(res);
        }
        let status = res.status().as_u16();
        let error = res
            .bytes()
            .await
            .ok()
            .and_then(|b| lucid_base::json::from_slice::<ErrorBody>(&b).ok())
            .and_then(|b| b.error);
        Err(ApiError::Status { status, error })
    }

    /// The envelope's `data` of a response already sent, without a status check (`getData`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn read_data<T: DeserializeOwned>(
        res: reqwest::Response,
    ) -> Result<Option<T>, ApiError> {
        let bytes = res.bytes().await.map_err(ApiError::from_reqwest)?;
        Ok(lucid_base::json::from_slice::<Envelope<T>>(&bytes)
            .map_err(ApiError::from)?
            .data)
    }
}
