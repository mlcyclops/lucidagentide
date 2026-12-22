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

/// The `{ ok, data, error }` envelope most routes answer with. Unknown fields are ignored.
#[derive(serde::Deserialize)]
struct Envelope<T> {
    data: Option<T>,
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

    pub(crate) fn get(&self, path: &str) -> reqwest::RequestBuilder {
        self.authed(self.http.get(format!("{}{path}", self.base)))
    }

    pub(crate) fn post(
        &self,
        path: &str,
        body: &impl Serialize,
    ) -> Result<reqwest::RequestBuilder, ApiError> {
        let bytes = serde_json::to_vec(body).map_err(ApiError::Decode)?;
        Ok(self
            .authed(self.http.post(format!("{}{path}", self.base)))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::ORIGIN, &self.base)
            .body(bytes))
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
        Self::data(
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
        Self::data(
            self.post(path, body)?
                .send()
                .await
                .map_err(ApiError::from_reqwest)?,
        )
        .await
    }

    /// `GET path` bounded by `timeout`, failing on a non-2xx status (`chatStatus`, the recovery probes).
    pub(crate) async fn get_checked<T: DeserializeOwned>(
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
        Self::data(Self::checked(res).await?).await
    }

    /// `POST path` bounded by `timeout`, failing on a non-2xx status (`cancelChat`).
    pub(crate) async fn post_checked<T: DeserializeOwned>(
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
        Self::data(Self::checked(res).await?).await
    }

    /// `GET path` and the whole body as `T`, for the routes that answer without the envelope (`/api/health`).
    pub(crate) async fn get_raw<T: DeserializeOwned>(&self, path: &str) -> Result<T, ApiError> {
        let res = Self::checked(
            self.get(path)
                .send()
                .await
                .map_err(ApiError::from_reqwest)?,
        )
        .await?;
        serde_json::from_slice(&res.bytes().await.map_err(ApiError::from_reqwest)?)
            .map_err(ApiError::Decode)
    }

    async fn checked(res: reqwest::Response) -> Result<reqwest::Response, ApiError> {
        if res.status().is_success() {
            return Ok(res);
        }
        let status = res.status().as_u16();
        let error = res
            .bytes()
            .await
            .ok()
            .and_then(|b| serde_json::from_slice::<ErrorBody>(&b).ok())
            .and_then(|b| b.error);
        Err(ApiError::Status { status, error })
    }

    async fn data<T: DeserializeOwned>(res: reqwest::Response) -> Result<Option<T>, ApiError> {
        let bytes = res.bytes().await.map_err(ApiError::from_reqwest)?;
        Ok(serde_json::from_slice::<Envelope<T>>(&bytes)
            .map_err(ApiError::Decode)?
            .data)
    }
}
