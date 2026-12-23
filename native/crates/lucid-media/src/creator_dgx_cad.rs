// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_dgx_cad.ts`: the HTTP client for the platform's CAD service.
//!
//! A model run executes the user's Python on the box, so the run body can only be built from an
//! [`ExecApproved`]. Every upload is bounded and named by a bare file name with a known extension, and both
//! are checked before a byte leaves this machine. Remote text is bounded untrusted data.

use std::fmt;
use std::sync::LazyLock;

use lucid_policy::creator_registry::CreatorCapabilityId;
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::creator_image::{
    ComfyBody, ComfyMethod, ComfyTransport, MAX_JSON_BYTES, MAX_MEDIA_BYTES, encode_uri_component,
};
use crate::dgx_client::{
    Call, ClientError, MAX_REMOTE_TEXT, base_url, bounded, finite, has_control, json, send, shown,
};
use crate::jsutil::{js_num_string, js_trim, ser_num, slice_utf16, utf16_len};

/// A file a model run can write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum CadOutput {
    /// STEP.
    Step,
    /// STL.
    Stl,
    /// SVG.
    Svg,
    /// DXF.
    Dxf,
}

impl CadOutput {
    /// Every output.
    pub const ALL: [Self; 4] = [Self::Step, Self::Stl, Self::Svg, Self::Dxf];

    /// The wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Step => "step",
            Self::Stl => "stl",
            Self::Svg => "svg",
            Self::Dxf => "dxf",
        }
    }
}

const OUTPUT_LIST: &str = "step, stl, svg, dxf";
/// The kinds of file the service inspects.
pub const CAD_INSPECT_EXTENSIONS: [&str; 5] = [".dxf", ".dwg", ".ifc", ".step", ".stp"];
/// The service's upload limit.
pub const CAD_MAX_UPLOAD_BYTES: usize = 200 * 1024 * 1024;
/// The longest script, in UTF-16 units.
pub const CAD_MAX_SCRIPT_CHARS: usize = 200_000;
/// The longest run.
pub const CAD_MAX_TIMEOUT_SEC: u32 = 120;

/// What the box can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the service reports four independent flags"
)]
pub struct CadCapabilities {
    /// Run a model script.
    pub model: bool,
    /// Read DXF.
    pub dxf: bool,
    /// Read IFC.
    pub ifc: bool,
    /// Convert DWG.
    pub dwg: bool,
}

/// The service's reason for each capability.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CadDetail {
    /// Model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// DXF.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dxf: Option<String>,
    /// IFC.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ifc: Option<String>,
    /// DWG.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dwg: Option<String>,
}

/// A checked `/health` reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CadHealth {
    /// Always `true`.
    pub ok: bool,
    /// Always `dgx-cad`.
    pub service: &'static str,
    /// Its version.
    pub version: String,
    /// What it can do.
    pub capabilities: CadCapabilities,
    /// Why.
    pub detail: CadDetail,
}

/// Shape-check a `/health` reply. Anything that is not the CAD service is `None`.
pub fn parse_cad_health(raw: &Value) -> Option<CadHealth> {
    if raw["ok"] != true || raw["service"] != "dgx-cad" {
        return None;
    }
    let can = |key: &str| raw["capabilities"][key] == true;
    let why = |key: &str| {
        let text = bounded(&raw["detail"][key], MAX_REMOTE_TEXT);
        (!text.is_empty()).then_some(text)
    };
    Some(CadHealth {
        ok: true,
        service: "dgx-cad",
        version: bounded(&raw["version"], 40),
        capabilities: CadCapabilities {
            model: can("model"),
            dxf: can("dxf"),
            ifc: can("ifc"),
            dwg: can("dwg"),
        },
        detail: CadDetail {
            model: why("model"),
            dxf: why("dxf"),
            ifc: why("ifc"),
            dwg: why("dwg"),
        },
    })
}

/// What a health reply proves.
pub fn cad_health_capabilities(health: &CadHealth) -> Vec<CreatorCapabilityId> {
    let c = health.capabilities;
    [
        (c.model, CreatorCapabilityId::CadModel),
        (c.dxf, CreatorCapabilityId::CadDrawing),
        (c.dwg, CreatorCapabilityId::CadConvert),
        (c.ifc, CreatorCapabilityId::BimInspect),
    ]
    .into_iter()
    .filter_map(|(can, id)| can.then_some(id))
    .collect()
}

/// A bare upload file name with a known extension.
///
/// # Errors
///
/// Why it is refused.
pub fn check_inspect_name(name: &str) -> Result<&str, String> {
    let n = js_trim(name);
    if n.is_empty() {
        return Err("Name the file being inspected (name=drawing.dxf).".to_string());
    }
    if utf16_len(n) > 200 || has_control(n) || n.contains(['\\', '/']) || matches!(n, "." | "..") {
        return Err("The file name must be a bare name, not a path.".to_string());
    }
    let extension = n
        .rfind('.')
        .map_or_else(String::new, |dot| n[dot..].to_lowercase());
    if !CAD_INSPECT_EXTENSIONS.contains(&extension.as_str()) {
        let list = CAD_INSPECT_EXTENSIONS.join(", ");
        return Err(format!("Only {list} files can be inspected."));
    }
    Ok(n)
}

/// A checked model run. `Debug` shows the script's size.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CadModelRequest {
    /// The `CadQuery` or `build123d` script.
    pub script: String,
    /// What to write.
    pub outputs: Vec<CadOutput>,
    /// Kill the run after this long.
    pub timeout_sec: u32,
}

impl fmt::Debug for CadModelRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CadModelRequest")
            .field("script_bytes", &self.script.len())
            .field("outputs", &self.outputs)
            .field("timeout_sec", &self.timeout_sec)
            .finish()
    }
}

/// `JSON.stringify` of one wrong output, for the message.
fn shown_output(value: &Value) -> String {
    match value.as_f64() {
        Some(n) => js_num_string(n),
        None => slice_utf16(&value.to_string(), 40),
    }
}

/// Check a model run request. No script, an unknown output or a bad timeout refuses it.
///
/// # Errors
///
/// What is wrong.
pub fn build_cad_model_request(input: &Value) -> Result<CadModelRequest, String> {
    let script = input["script"]
        .as_str()
        .filter(|s| !js_trim(s).is_empty())
        .ok_or("Send the CadQuery or build123d script; it must assign `result`.")?;
    if utf16_len(script) > CAD_MAX_SCRIPT_CHARS {
        return Err(format!(
            "That script is over {CAD_MAX_SCRIPT_CHARS} characters."
        ));
    }
    if script.contains('\0') {
        return Err("That script carries a NUL byte.".to_string());
    }
    let asked = input["outputs"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| format!("Pick at least one output: {OUTPUT_LIST}."))?;
    let mut outputs = Vec::new();
    for value in asked {
        let output = CadOutput::ALL
            .into_iter()
            .find(|o| value == o.as_str())
            .ok_or_else(|| {
                let shown = shown_output(value);
                format!("Unknown output {shown}; pick from {OUTPUT_LIST}.")
            })?;
        if !outputs.contains(&output) {
            outputs.push(output);
        }
    }
    let timeout_sec = match input.get("timeoutSec") {
        None => 60,
        Some(v) => {
            let max = f64::from(CAD_MAX_TIMEOUT_SEC);
            let seconds = finite(v)
                .filter(|t| (1.0..=max).contains(t))
                .ok_or_else(|| {
                    format!("timeoutSec must be between 1 and {CAD_MAX_TIMEOUT_SEC}.")
                })?;
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "between 1 and 120, truncated as Math.trunc"
            )]
            let whole = seconds as u32;
            whole
        }
    };
    Ok(CadModelRequest {
        script: script.to_string(),
        outputs,
        timeout_sec,
    })
}

/// The user's exec approval of one run. Make it only where that decision is taken.
#[derive(Debug, Clone, Copy)]
pub struct ExecApproved;

/// A `/v1/model/run` body. Only [`model_run_body`] makes one, so an unapproved body cannot be expressed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CadModelRunBody {
    #[serde(flatten)]
    request: CadModelRequest,
    approved: bool,
}

/// The body of an approved run.
pub fn model_run_body(request: &CadModelRequest, _approval: ExecApproved) -> CadModelRunBody {
    CadModelRunBody {
        request: request.clone(),
        approved: true,
    }
}

/// A file a run left on the box.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CadArtifactRef {
    /// 32 hex digits.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its kind.
    pub kind: String,
    /// Its size.
    #[serde(serialize_with = "ser_num")]
    pub bytes: f64,
}

/// A checked run result. `Debug` shows sizes only.
#[derive(Clone, PartialEq, Serialize)]
pub struct CadModelResult {
    /// The script ran.
    pub ok: bool,
    /// What it wrote.
    pub artifacts: Vec<CadArtifactRef>,
    /// A preview.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub svg: Option<String>,
    /// The run's log.
    pub log: String,
    /// Why not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl fmt::Debug for CadModelResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CadModelResult")
            .field("ok", &self.ok)
            .field("artifacts", &self.artifacts.len())
            .field("log_bytes", &self.log.len())
            .finish_non_exhaustive()
    }
}

static ARTIFACT_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[0-9a-f]{32}$").expect("a constant pattern compiles"));
static FILENAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i-u:filename)="?([^";\r\n]+)"?"#).expect("a constant pattern compiles")
});

/// Shape-check a run result. An artifact whose id is not the service's form is dropped, never fetched.
pub fn parse_cad_model_result(raw: &Value) -> Option<CadModelResult> {
    let ok = raw["ok"].as_bool()?;
    let artifacts = raw["artifacts"]
        .as_array()
        .into_iter()
        .flatten()
        .take(16)
        .filter_map(|a| {
            let id = a["id"].as_str().filter(|id| ARTIFACT_ID.is_match(id))?;
            Some(CadArtifactRef {
                id: id.to_string(),
                name: bounded(&a["name"], 120),
                kind: bounded(&a["kind"], 20),
                bytes: finite(&a["bytes"]).unwrap_or(0.0),
            })
        })
        .collect();
    let svg = bounded(&raw["svg"], 5_000_000);
    let error = bounded(&raw["error"], 2000);
    Some(CadModelResult {
        ok,
        artifacts,
        svg: (!svg.is_empty()).then_some(svg),
        log: bounded(&raw["log"], 20_000),
        error: (!error.is_empty()).then_some(error),
    })
}

/// An inspect result must say which kind it is; the rest is passed through for the pane to show.
pub fn parse_cad_inspect(raw: Value) -> Option<Map<String, Value>> {
    let Value::Object(map) = raw else {
        return None;
    };
    matches!(map.get("kind")?.as_str()?, "dxf" | "ifc" | "step").then_some(map)
}

/// Per call budgets in ms.
#[derive(Debug, Clone, Copy)]
pub struct CadTimeouts {
    /// `/health`.
    pub health: u64,
    /// An inspect.
    pub inspect: u64,
    /// A model run.
    pub model: u64,
    /// An artifact download.
    pub artifact: u64,
}

impl Default for CadTimeouts {
    fn default() -> Self {
        Self {
            health: 8_000,
            inspect: 300_000,
            model: 180_000,
            artifact: 120_000,
        }
    }
}

/// A downloaded artifact. `Debug` shows the size only.
#[derive(Clone, PartialEq, Eq)]
pub struct CadFile {
    /// The file.
    pub bytes: Vec<u8>,
    /// The service's type for it.
    pub mime: String,
    /// A bare file name.
    pub filename: String,
}

impl fmt::Debug for CadFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CadFile")
            .field("bytes", &self.bytes.len())
            .field("mime", &self.mime)
            .finish_non_exhaustive()
    }
}

/// The client. `Debug` hides the address.
pub struct DgxCadClient {
    base: String,
    timeouts: CadTimeouts,
}

impl fmt::Debug for DgxCadClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DgxCadClient")
            .field("timeouts", &self.timeouts)
            .finish_non_exhaustive()
    }
}

impl DgxCadClient {
    /// A client for the declared `url`.
    pub fn new(url: &str, timeouts: CadTimeouts) -> Self {
        Self {
            base: base_url(url),
            timeouts,
        }
    }

    fn call(
        &self,
        transport: &mut impl ComfyTransport,
        method: ComfyMethod,
        path: &str,
        content_type: Option<&str>,
        body: ComfyBody<'_>,
        timeout_ms: u64,
    ) -> Result<Value, ClientError> {
        let url = format!("{}{path}", self.base);
        let call = Call {
            method,
            url: &url,
            content_type,
            body,
            timeout_ms,
            max_bytes: MAX_JSON_BYTES,
        };
        json(transport, &call, "CAD", &self.base)
    }

    /// `GET /health`.
    ///
    /// # Errors
    ///
    /// No answer, a failure status, or an answer that is not the CAD service's.
    pub fn health(&self, transport: &mut impl ComfyTransport) -> Result<CadHealth, ClientError> {
        let body = self.call(
            transport,
            ComfyMethod::Get,
            "/health",
            None,
            ComfyBody::None,
            self.timeouts.health,
        )?;
        parse_cad_health(&body).ok_or_else(|| {
            ClientError::new(format!(
                "{} answered, but not as the dgx-cad service.",
                shown(&self.base)
            ))
        })
    }

    /// Send a file's bytes to `/v1/inspect`.
    ///
    /// # Errors
    ///
    /// A refused name or size (nothing is sent), no answer, a failure status or an unknown kind.
    pub fn inspect(
        &self,
        transport: &mut impl ComfyTransport,
        name: &str,
        bytes: &[u8],
    ) -> Result<Map<String, Value>, ClientError> {
        let name = check_inspect_name(name).map_err(ClientError::new)?;
        if bytes.is_empty() {
            return Err(ClientError::new("That file is empty."));
        }
        if bytes.len() > CAD_MAX_UPLOAD_BYTES {
            return Err(ClientError::new(
                "That file is over the 200 MB inspect limit.",
            ));
        }
        let body = self.call(
            transport,
            ComfyMethod::Post,
            &format!("/v1/inspect?name={}", encode_uri_component(name)),
            Some("application/octet-stream"),
            ComfyBody::Bytes(bytes),
            self.timeouts.inspect,
        )?;
        parse_cad_inspect(body)
            .ok_or_else(|| ClientError::new("the inspect result did not name a known kind."))
    }

    /// Run an approved script.
    ///
    /// # Errors
    ///
    /// No answer, a failure status or an odd shape.
    ///
    /// # Panics
    ///
    /// Not in practice: a body always serializes.
    pub fn model_run(
        &self,
        transport: &mut impl ComfyTransport,
        run: &CadModelRunBody,
    ) -> Result<CadModelResult, ClientError> {
        let run = serde_json::to_string(run).expect("a run body serializes");
        let body = self.call(
            transport,
            ComfyMethod::Post,
            "/v1/model/run",
            Some("application/json"),
            ComfyBody::Json(&run),
            self.timeouts.model,
        )?;
        parse_cad_model_result(&body)
            .ok_or_else(|| ClientError::new("the model run result was not in the expected shape."))
    }

    /// Download one artifact.
    ///
    /// # Errors
    ///
    /// Not an artifact id (nothing is sent), no answer or a failure status.
    pub fn artifact(
        &self,
        transport: &mut impl ComfyTransport,
        id: &str,
    ) -> Result<CadFile, ClientError> {
        if !ARTIFACT_ID.is_match(id) {
            return Err(ClientError::new("That is not a CAD artifact id."));
        }
        let url = format!("{}/v1/artifacts/{id}", self.base);
        let call = Call {
            method: ComfyMethod::Get,
            url: &url,
            content_type: None,
            body: ComfyBody::None,
            timeout_ms: self.timeouts.artifact,
            max_bytes: MAX_MEDIA_BYTES,
        };
        let reply = send(transport, &call).ok_or_else(|| {
            ClientError::new(format!(
                "{} did not answer the artifact download.",
                shown(&self.base)
            ))
        })?;
        if !(200..300).contains(&reply.status) {
            return Err(ClientError {
                error: format!(
                    "the CAD service answered {} for that artifact.",
                    reply.status
                ),
                status: Some(reply.status),
            });
        }
        let mime = reply.content_type.as_deref().unwrap_or("");
        let mime = slice_utf16(js_trim(mime.split(';').next().unwrap_or("")), 100);
        let disposition = reply.content_disposition.as_deref().unwrap_or("");
        let filename = FILENAME
            .captures(disposition)
            .map(|m| slice_utf16(&m[1], 120))
            // Stricter than the original: also no `.`, `..` or control characters.
            .filter(|n| {
                !n.contains(['\\', '/']) && !has_control(n) && !matches!(n.as_str(), "." | "..")
            })
            .unwrap_or_else(|| format!("{id}.bin"));
        Ok(CadFile {
            bytes: reply.body,
            mime: if mime.is_empty() {
                "application/octet-stream".to_string()
            } else {
                mime
            },
            filename,
        })
    }
}
