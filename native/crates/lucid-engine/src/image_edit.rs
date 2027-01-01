// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `image-edit`: Ask Lucid's image edits (P-ASKLUCID.9, ADR-0600), the routes `/api/image/models`,
//! `/api/image/edit` and `/api/image/edited` of `desktop/dev.ts` over [`lucid_features::image_edit`]. The front door
//! takes the UI token alone, so the agent can neither send an image to a cloud model nor read one back.
//!
//! The change is scanned before it leaves, and every address is checked against the network rules, the organization's
//! ceiling and the CUI lockdown. Blocks go to the audit of the TypeScript engine. The provider is asked over HTTPS with
//! this program's client ([`crate::netstat::system_web`]); no redirect is followed. The group has no state files.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use http_body_util::{BodyExt as _, Full, LengthLimitError, Limited};
use hyper::body::Bytes;
use hyper::header::{
    ACCEPT, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE, HeaderValue,
    USER_AGENT, X_CONTENT_TYPE_OPTIONS,
};
use hyper::{Request, StatusCode, Uri};
use lucid_base::scanner_sidecar::{GatePolicy, Limits, Scanner, scan_and_decide};
use lucid_features::image_edit::{
    BodyFail, HttpAnswer, HttpRequest, IMAGE_EDIT_LIMITS, ImageEditDeps, ImageEditRequest,
    SendFail, Verdict, ask_lucid_data_root, ask_lucid_images_dir, available_image_models,
    download_content_type, download_disposition, edit_image, image_egress_verdict,
    image_model_options, save_as_source, save_edited_image,
};
use lucid_policy::egress_policy::{decide_egress, load_egress};
use lucid_policy::env_names::may_hold_global_env;
use lucid_policy::lockdown_route::{
    EnclaveProviderRef, enclave_host_set, http_host, lockdown_egress_exempt,
};
use lucid_policy::managed_config::{
    ManagedConfig, Policy, PolicySources, load_policy, managed_asksage_only, managed_policy_now,
    model_allowed,
};
use lucid_policy::network_whitelist::{WhitelistContext, load_whitelist};
use lucid_session::util::{js_trim, slice_utf16};
use lucid_updater::Web;
use lucid_workspace::fsread::read_bytes;
use serde_json::{Map, Value, json};
use tokio::runtime::Handle;
use tokio::time::timeout_at;

use crate::SCAN_WAIT;
use crate::internal::{GateDecision, GateKind, InternalCalls};
use crate::local::{Asked, Local, Outcome, truthy};
use crate::log::log;
use crate::netstat::system_web;
use crate::proof::random_hex;
use crate::settings::SettingsGroup;
use crate::usage::js::now_ms;
use crate::workspace::Workspace;

const MODELS: &str = "/api/image/models";
const EDIT: &str = "/api/image/edit";
const EDITED: &str = "/api/image/edited";
/// The `tool` of what goes to the audit.
const TOOL: &str = "ask-lucid-image-edit";
/// Base64 is 4 characters per 3 bytes; the JSON around it is small.
const BODY_MAX: usize = IMAGE_EDIT_LIMITS.input_bytes.div_ceil(3) * 4 + 64 * 1024;

/// Something to put into the audit.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum Audit<'a> {
    /// The scan refused the change.
    Scan {
        /// Why, at most 200 UTF-16 units.
        reason: &'a str,
    },
    /// The network rules refused an address.
    Egress {
        /// The host and why, at most 200 UTF-16 units.
        reason: &'a str,
    },
}

/// Puts a block into the audit.
pub type Record = Box<dyn Fn(Audit<'_>) + Send + Sync>;

/// Sends one request and gives the answer: `fetch` in `desktop/image_edit.ts`.
pub type Transport =
    Box<dyn Fn(HttpRequest, usize, Instant) -> Result<HttpAnswer, SendFail> + Send + Sync>;

type Values = Box<dyn Fn() -> Result<Map<String, Value>, String> + Send + Sync>;

/// Sends `request` through `web` and reads at most `max` bytes of the answer's body, giving up at `deadline`. No
/// redirect is followed. Call it from a blocking thread of a tokio runtime.
///
/// # Errors
/// [`SendFail`] when no answer came, or not a whole one by the deadline.
pub fn send(
    web: &Web,
    request: HttpRequest,
    max: usize,
    deadline: Instant,
) -> Result<HttpAnswer, SendFail> {
    let url: Uri = request.url.parse().map_err(|_| SendFail::Unreachable)?;
    let mut built = Request::builder()
        .method(request.method)
        .uri(url.clone())
        .header(USER_AGENT, "LUCID")
        .header(ACCEPT, "*/*");
    for (name, value) in &request.headers {
        let mut value = HeaderValue::try_from(value).map_err(|_| SendFail::Unreachable)?;
        value.set_sensitive(true);
        built = built.header(*name, value);
    }
    let built = built
        .body(Full::new(Bytes::from(request.body)))
        .map_err(|_| SendFail::Unreachable)?;
    let channel = web.channel(&url);
    let answer = async {
        let answer = channel
            .send(built)
            .await
            .map_err(|_| SendFail::Unreachable)?;
        let status = answer.status().as_u16();
        let declared = answer.headers().get(CONTENT_LENGTH);
        let declared = declared.and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
        let body = if declared.is_some_and(|n| usize::try_from(n).map_or(true, |n| n > max)) {
            Err(BodyFail::TooLarge)
        } else {
            match Limited::new(answer.into_body(), max).collect().await {
                Ok(body) => Ok(Vec::from(body.to_bytes())),
                Err(e) if e.is::<LengthLimitError>() => Err(BodyFail::TooLarge),
                Err(_) => Err(BodyFail::Unreadable),
            }
        };
        Ok(HttpAnswer { status, body })
    };
    Handle::current()
        .block_on(async { timeout_at(deadline.into(), answer).await })
        .map_err(|_| SendFail::TimedOut)?
}

/// The records of the TypeScript engine's audit.
fn audit_of(calls: InternalCalls) -> Record {
    Box::new(move |audit| {
        let engine = Handle::current();
        let session = engine.block_on(calls.current_session()).ok().flatten();
        let sent = match audit {
            Audit::Scan { reason } => engine.block_on(calls.record_scan_refusal(TOOL, reason)),
            Audit::Egress { reason } => engine.block_on(calls.record_decision(&GateDecision {
                kind: GateKind::Egress,
                decision: "block",
                severity: "high",
                tool: TOOL.to_owned(),
                tier: None,
                reason: reason.to_owned(),
                session_id: session,
                why: None,
            })),
        };
        if let Err(e) = sent {
            log(format_args!(
                "a blocked image edit is not in the audit: {e}"
            ));
        }
    })
}

/// Ask Lucid's image edits.
pub struct ImageEdit {
    home: PathBuf,
    /// The environment the TypeScript engine gets, which holds the keys the settings do not.
    env: HashMap<String, String>,
    /// The settings with their secrets.
    values: Values,
    workspace: Workspace,
    /// `None` is this machine's policy.
    sources: Option<PolicySources>,
    /// Read at the first request and kept, as the TypeScript engine keeps its policy.
    policy: OnceLock<Policy>,
    scanner: Scanner,
    audit: Record,
    transport: Transport,
}

impl fmt::Debug for ImageEdit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageEdit").finish_non_exhaustive()
    }
}

/// `{ ok: false, error, data: { ok: false, error } }`.
fn refuse(error: &str) -> Outcome {
    Outcome::json(&json!({ "ok": false, "error": error, "data": { "ok": false, "error": error } }))
}

/// A file that is not served.
fn not_served(why: &'static str) -> Outcome {
    Outcome::File {
        status: StatusCode::NOT_FOUND,
        headers: vec![
            (CONTENT_TYPE, "text/plain; charset=utf-8".to_owned()),
            (CACHE_CONTROL, "no-store".to_owned()),
        ],
        body: Bytes::from_static(why.as_bytes()),
    }
}

fn base36(mut n: u64) -> String {
    let mut digits = Vec::new();
    loop {
        let d = u32::try_from(n % 36).unwrap_or_default();
        digits.extend(char::from_digit(d, 36));
        n /= 36;
        if n == 0 {
            return digits.iter().rev().collect();
        }
    }
}

fn random<const N: usize>() -> Result<String, Outcome> {
    random_hex::<N>().map_err(|e| Outcome::failed(&e))
}

impl ImageEdit {
    /// The images lie under `home`. `folder`, the TypeScript engine's, and `env`, that engine's environment with the
    /// credentials of its start line, start the scanner and hold keys. `settings_file` names the current workspace and
    /// `settings` gives the stored keys and the lockdown. `sources` is other policy sources than this machine's, for a
    /// test.
    #[must_use]
    pub fn new(
        home: &Path,
        folder: &Path,
        env: HashMap<String, String>,
        settings_file: PathBuf,
        settings: Arc<SettingsGroup>,
        sources: Option<PolicySources>,
        calls: InternalCalls,
    ) -> Self {
        Self {
            home: home.to_path_buf(),
            scanner: Scanner::new(
                env.clone(),
                folder.to_string_lossy(),
                Limits {
                    timeout: SCAN_WAIT,
                    ..Limits::default()
                },
            ),
            env,
            values: Box::new(move || settings.stored().map_err(|e| e.to_string())),
            workspace: Workspace::new(home.to_path_buf(), folder.to_path_buf(), settings_file),
            sources,
            policy: OnceLock::new(),
            audit: audit_of(calls),
            transport: Box::new(|request, max, deadline| {
                send(
                    system_web().ok_or(SendFail::Unreachable)?,
                    request,
                    max,
                    deadline,
                )
            }),
        }
    }

    /// The same with `transport` in place of the network.
    #[must_use]
    pub fn with_transport(mut self, transport: Transport) -> Self {
        self.transport = transport;
        self
    }

    /// The same with `audit` in place of the TypeScript engine's.
    #[must_use]
    pub fn with_audit(mut self, audit: Record) -> Self {
        self.audit = audit;
        self
    }

    /// `managedConfig().config`, read once.
    fn policy(&self) -> &Policy {
        self.policy.get_or_init(|| {
            self.sources
                .as_ref()
                .map_or_else(|| load_policy(&PolicySources::from_process()), load_policy)
                .policy
        })
    }

    fn values(&self) -> Result<Map<String, Value>, Outcome> {
        (self.values)().map_err(|e| Outcome::failed(&e))
    }

    /// `process.env[name]` of the TypeScript engine: a stored key counts before the variable it was started with.
    fn variable(&self, values: &Map<String, Value>, name: &str) -> Option<String> {
        values
            .get("keys")
            .and_then(|keys| keys.get(name))
            .and_then(Value::as_str)
            .filter(|key| !key.is_empty() && may_hold_global_env(name))
            .map(str::to_owned)
            .or_else(|| self.env.get(name).cloned())
    }

    /// The CUI lockdown: the user's or the organization's.
    fn locked(&self, values: &Map<String, Value>) -> bool {
        truthy(values.get("asksageOnly")) || managed_asksage_only(self.policy().config())
    }

    /// Whether one request may leave; a block is audited. A workspace that cannot be read blocks.
    fn egress(&self, url: &str) -> Verdict {
        let host = http_host(Some(url));
        // The settings are read for every request, so a lockdown turned on meanwhile stops the next one.
        let read = (self.values)().and_then(|values| {
            let project = self.workspace.current().map_err(|e| e.to_string())?;
            Ok((values, project))
        });
        let verdict = match read {
            Ok((values, project)) => {
                let enclaves: Vec<_> = values
                    .get("localProviders")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|p| EnclaveProviderRef {
                        omp_provider: String::new(),
                        enabled: p.get("enabled") == Some(&Value::Bool(true)),
                        enclave: p.get("enclave").and_then(Value::as_bool),
                        base_url: p.get("baseUrl").and_then(Value::as_str).map(str::to_owned),
                    })
                    .collect();
                // The ceiling is read at every question, Group Policy too.
                let loaded = self
                    .sources
                    .as_ref()
                    .map_or_else(managed_policy_now, load_policy);
                let managed = loaded
                    .policy
                    .config()
                    .and_then(ManagedConfig::egress_policy);
                let context = WhitelistContext {
                    project: Some(project.to_string_lossy().into_owned()),
                    r#loop: None,
                };
                let omp = self.home.join(".omp");
                let decided = decide_egress(
                    url,
                    &context,
                    managed.as_ref(),
                    &load_whitelist(&omp.join("lucid-whitelist.json")),
                    &load_egress(&omp.join("lucid-egress.json")),
                );
                let locked = self.locked(&values);
                let exempt = locked && {
                    let managed_lock = managed_asksage_only(self.policy().config());
                    let hosts = enclave_host_set(Some(&enclaves), managed_lock);
                    lockdown_egress_exempt(Some(url), &hosts)
                };
                image_egress_verdict(
                    host.as_deref(),
                    decided.verdict.as_str(),
                    locked,
                    exempt,
                    managed.as_ref(),
                )
            }
            Err(e) => {
                log(format_args!("the network policy could not be read: {e}"));
                Verdict::block("The network policy could not be read.")
            }
        };
        if !verdict.allow {
            let reason = format!(
                "{}: {}",
                host.as_deref().unwrap_or("(invalid URL)"),
                verdict.reason.as_deref().unwrap_or("blocked")
            );
            (self.audit)(Audit::Egress {
                reason: slice_utf16(&reason, 200),
            });
        }
        verdict
    }

    /// `GET /api/image/models`.
    fn models(&self) -> Result<Outcome, Outcome> {
        let values = self.values()?;
        // Under CUI lockdown no cloud image model may be reached: the card says why instead of listing them.
        if self.locked(&values) {
            return Ok(Outcome::data(&json!({
                "options": [],
                "blocked": "CUI lockdown is on, so images cannot be sent to a cloud image model.",
            })));
        }
        let available = available_image_models(&|name| self.variable(&values, name), &|model| {
            model_allowed(model, self.policy().config())
        });
        Ok(Outcome::data(
            &json!({ "options": image_model_options(&available) }),
        ))
    }

    /// `POST /api/image/edit`.
    fn edit(&self, body: &[u8]) -> Result<Outcome, Outcome> {
        let text = String::from_utf8_lossy(body);
        let body: Value = lucid_base::json::from_slice(text.as_bytes())
            .map_err(|_| refuse("That request was not JSON."))?;
        let field = |name: &str| body.get(name).and_then(Value::as_str).unwrap_or_default();
        let image = |name: &str| {
            let image = body.get("image").and_then(|i| i.get(name));
            image.and_then(Value::as_str).unwrap_or_default()
        };
        let (model_id, prompt) = (field("modelId"), js_trim(field("prompt")));
        let (data, mime_type) = (image("data"), image("mimeType"));
        if model_id.is_empty() || prompt.is_empty() || data.is_empty() || mime_type.is_empty() {
            return Err(refuse(
                "Send { modelId, prompt, image: { data, mimeType } }.",
            ));
        }
        // The change leaves the machine: scanned like every other text that does (fail-closed).
        let scan = scan_and_decide(&self.scanner, prompt, &GatePolicy::default());
        if scan.block() {
            let reason = match scan.reason() {
                "" => "blocked",
                reason => reason,
            };
            (self.audit)(Audit::Scan {
                reason: slice_utf16(reason, 200),
            });
            let error = format!("The change was blocked by the security scan: {reason}");
            return Err(refuse(slice_utf16(&error, 400)));
        }
        let values = self.values()?;
        let boundary = format!("----WebKitFormBoundary{}", random::<16>()?);
        let edited = edit_image(
            &ImageEditRequest {
                model_id,
                prompt,
                data,
                mime_type,
                quality: None,
            },
            &ImageEditDeps {
                env: &|name| self.variable(&values, name),
                fetch: &*self.transport,
                egress: &|url| self.egress(url),
                // The organization's model policy covers image models too.
                allowed: &|model| model_allowed(model, self.policy().config()),
                timeout: IMAGE_EDIT_LIMITS.timeout,
                boundary: &boundary,
            },
        )
        .map_err(|e| refuse(&e.error))?;
        let now = now_ms();
        let id = format!(
            "{}-{}",
            base36(u64::try_from(now).unwrap_or_default()),
            random::<6>()?
        );
        let saved = save_edited_image(&edited, prompt, &ask_lucid_data_root(&self.home), now, &id)
            .map_err(refuse)?;
        Ok(Outcome::data(&json!({
            "ok": true,
            "path": saved.path.to_string_lossy(),
            "mimeType": edited.mime_type,
            "model": edited.model,
            "provider": edited.provider,
        })))
    }

    /// `GET /api/image/edited`: one edited image, for the browser build's download.
    fn download(&self, asked: &Asked<'_>) -> Outcome {
        let requested = asked.param("path");
        let images = ask_lucid_images_dir(&self.home);
        let source = match save_as_source(&images, requested.as_deref()) {
            Ok(source) => source,
            Err(why) => return not_served(why),
        };
        // No edited image is larger than the limit; the agent can write there.
        let limit = u64::try_from(IMAGE_EDIT_LIMITS.output_bytes).unwrap_or(u64::MAX);
        match read_bytes(&source.path, limit) {
            Ok(bytes) => Outcome::File {
                status: StatusCode::OK,
                headers: vec![
                    (CONTENT_TYPE, download_content_type(&source.name).to_owned()),
                    (CACHE_CONTROL, "no-store".to_owned()),
                    (X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
                    (CONTENT_DISPOSITION, download_disposition(&source.name)),
                ],
                body: bytes.into(),
            },
            Err(e) if e.kind() == io::ErrorKind::FileTooLarge => {
                not_served("That image is over the size limit.")
            }
            Err(e) => Outcome::failed(&e),
        }
    }
}

impl Local for ImageEdit {
    fn group(&self) -> &'static str {
        "image-edit"
    }

    /// Checked before anything is decoded, as `readJsonCapped` does.
    fn body_max(&self, asked: &Asked<'_>) -> Option<(u64, Outcome)> {
        (asked.method == "POST" && asked.path == EDIT).then(|| {
            const MB: usize = 1024 * 1024;
            let error = format!(
                "That request is over the {} MB limit.",
                (BODY_MAX + MB / 2) / MB
            );
            (u64::try_from(BODY_MAX).unwrap_or(u64::MAX), refuse(&error))
        })
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        let answer = match (asked.method, asked.path) {
            ("GET", MODELS) => self.models(),
            ("POST", EDIT) => self.edit(body),
            ("GET", EDITED) => Ok(self.download(asked)),
            _ => Ok(Outcome::error(StatusCode::NOT_FOUND, "not found")),
        };
        answer.unwrap_or_else(|refused| refused)
    }
}
