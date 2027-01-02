// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/image_edit.ts` (P-ASKLUCID.9, ADR-0600): an image the user attached is edited by a cloud image model, and
//! the result is saved under `~/.omp/ask-lucid/images`. Also the rules of `desktop/ask_lucid_images.ts` around it: the
//! egress verdict, the card's model list and which file may be downloaded.
//!
//! Every failure says why and writes nothing. No error text and no `Debug` output carries the key. The network, the
//! egress check and the model policy are the caller's.
//!
//! Stricter than the TypeScript: the folders `ask-lucid` and `images` (and the day folder) must be folders, not links.

use std::borrow::Cow;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Component, Path, PathBuf, is_separator};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::alphabet::STANDARD;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use lucid_base::node_path;
use lucid_policy::managed_config::ManagedEgressPolicy;
use lucid_policy::network_whitelist::{ManagedHostProblem, managed_host_problem};
use lucid_session::util::{is_js_ws, js_trim, len_utf16, slice_utf16};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use url::Url;

/// A company whose image model can edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ImageProvider {
    /// `OpenAI`.
    Openai,
    /// Google.
    Google,
    /// `xAI`.
    Xai,
}

impl ImageProvider {
    /// The provider segment of a `provider/model` id.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::Google => "google",
            Self::Xai => "xai",
        }
    }

    /// The name in messages.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Openai => "OpenAI",
            Self::Google => "Google",
            Self::Xai => "xAI",
        }
    }

    /// Where its edit requests go.
    pub const fn endpoint(self) -> &'static str {
        match self {
            Self::Openai => "https://api.openai.com/v1/images/edits",
            Self::Google => "https://generativelanguage.googleapis.com/v1beta/interactions",
            Self::Xai => "https://api.x.ai/v1/images/edits",
        }
    }
}

/// The three image types that are taken and given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub enum ImageMime {
    /// PNG.
    #[serde(rename = "image/png")]
    Png,
    /// JPEG.
    #[serde(rename = "image/jpeg")]
    Jpeg,
    /// WebP.
    #[serde(rename = "image/webp")]
    Webp,
}

impl ImageMime {
    /// The MIME type.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
        }
    }

    /// The file extension, without its dot.
    pub const fn ext(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }
}

/// One image model.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageEditModel {
    /// The provider's id of the model.
    pub id: &'static str,
    /// Who serves it.
    pub provider: ImageProvider,
    /// The name on the card.
    pub label: &'static str,
    /// The variable that holds the provider's key.
    pub env_var: &'static str,
    /// Artificial Analysis AA-Image-Editing v2.1 rank.
    pub rank: u32,
    /// Its Elo there, when published.
    pub elo: Option<u32>,
    /// Why to pick it.
    pub why: &'static str,
}

/// Best first. A provider is usable for edits only through its API key.
pub const IMAGE_EDIT_MODELS: [ImageEditModel; 4] = [
    ImageEditModel {
        id: "gpt-image-2.6-sunburst",
        provider: ImageProvider::Openai,
        label: "GPT Image 2.6 Sunburst (OpenAI)",
        env_var: "OPENAI_API_KEY",
        rank: 1,
        elo: Some(1210),
        why: "Best precision for edits",
    },
    ImageEditModel {
        id: "gpt-image-2.6-flare",
        provider: ImageProvider::Openai,
        label: "GPT Image 2.6 Flare (OpenAI)",
        env_var: "OPENAI_API_KEY",
        rank: 2,
        elo: None,
        why: "Nearly as precise, and faster",
    },
    ImageEditModel {
        id: "gemini-nano-banana-2.1",
        provider: ImageProvider::Google,
        label: "Nano Banana 2.1 (Google)",
        env_var: "GEMINI_API_KEY",
        rank: 9,
        elo: Some(1152),
        why: "Close to the top for about a sixth of the price",
    },
    ImageEditModel {
        id: "grok-imagine-image-2.0",
        provider: ImageProvider::Xai,
        label: "Grok Imagine 2.0 (xAI)",
        env_var: "XAI_API_KEY",
        rank: 23,
        elo: Some(1118),
        why: "Good edits with an xAI key",
    },
];

/// `Api-Revision` of the Gemini request.
pub const GEMINI_API_REVISION: &str = "2026-05-20";

/// The qualities `OpenAI` takes.
pub const IMAGE_EDIT_QUALITIES: [&str; 6] = ["low", "medium", "high", "xhigh", "max", "auto"];

const MB: usize = 1024 * 1024;

/// The size and time limits of an edit.
#[derive(Debug, Clone, Copy)]
pub struct ImageEditLimits {
    /// The user's image, decoded.
    pub input_bytes: usize,
    /// The edited image, decoded.
    pub output_bytes: usize,
    /// The change as sent to the model, in UTF-16 units.
    pub prompt: usize,
    /// A provider's reply body.
    pub response_bytes: usize,
    /// For the whole edit.
    pub timeout: Duration,
}

/// The limits in force.
pub const IMAGE_EDIT_LIMITS: ImageEditLimits = ImageEditLimits {
    input_bytes: 20 * MB,
    output_bytes: 30 * MB,
    prompt: 4000,
    response_bytes: (30 * MB).div_ceil(3) * 4 + 2 * MB,
    timeout: Duration::from_mins(3),
};

/// The `provider/model` id the organization's model policy judges.
pub fn image_model_ref(m: &ImageEditModel) -> String {
    format!("{}/{}", m.provider.as_str(), m.id)
}

fn key_for(env: &dyn Fn(&str) -> Option<String>, m: &ImageEditModel) -> String {
    env(m.env_var).map_or_else(String::new, |v| js_trim(&v).to_owned())
}

/// The models the user can edit with: a key is connected and the organization's policy allows the model.
pub fn available_image_models(
    env: &dyn Fn(&str) -> Option<String>,
    allowed: &dyn Fn(&str) -> bool,
) -> Vec<&'static ImageEditModel> {
    IMAGE_EDIT_MODELS
        .iter()
        .filter(|m| !key_for(env, m).is_empty() && allowed(&image_model_ref(m)))
        .collect()
}

/// Which model Confirm uses.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageModelPick {
    /// This one.
    Choice(&'static ImageEditModel),
    /// The card asks, the best first.
    Ask(Vec<&'static ImageEditModel>),
    /// No model is usable.
    None,
}

/// The saved choice wins while it is usable; one usable model needs no question.
pub fn pick_image_model(
    available: &[&'static ImageEditModel],
    saved: Option<&str>,
) -> ImageModelPick {
    let Some(first) = available.first() else {
        return ImageModelPick::None;
    };
    if let Some(kept) = available.iter().find(|m| Some(m.id) == saved) {
        return ImageModelPick::Choice(kept);
    }
    if available.len() == 1 {
        return ImageModelPick::Choice(first);
    }
    ImageModelPick::Ask(available.to_vec())
}

/// What the card lists for one model.
#[derive(Debug, Serialize)]
pub struct ImageModelOption {
    /// The model's id.
    pub id: &'static str,
    /// Its name.
    pub label: &'static str,
    /// Who serves it.
    pub provider: ImageProvider,
    /// Why to pick it.
    pub why: &'static str,
    /// The first one.
    pub recommended: bool,
}

/// The card's options in the order given; the first is recommended.
pub fn image_model_options(models: &[&'static ImageEditModel]) -> Vec<ImageModelOption> {
    models
        .iter()
        .enumerate()
        .map(|(i, m)| ImageModelOption {
            id: m.id,
            label: m.label,
            provider: m.provider,
            why: m.why,
            recommended: i == 0,
        })
        .collect()
}

/// Whether a request may leave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// It may.
    pub allow: bool,
    /// Why not.
    pub reason: Option<String>,
}

impl Verdict {
    /// A refusal for `reason`.
    pub fn block(reason: impl Into<String>) -> Self {
        Self {
            allow: false,
            reason: Some(reason.into()),
        }
    }
}

/// `imageEgressVerdict`: the lockdown and the organization's ceiling block. Otherwise `allow` passes, and so does
/// `prompt`: the user's Confirm on the card is the approval.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "signature mirrors TS imageEgressVerdict"
)]
pub fn image_egress_verdict(
    host: Option<&str>,
    verdict: &str,
    locked: bool,
    exempt: bool,
    managed: Option<&ManagedEgressPolicy>,
) -> Verdict {
    let host = js_trim(host.unwrap_or_default()).to_lowercase();
    if host.is_empty() {
        return Verdict::block("The image service address is not valid.");
    }
    if locked && !exempt {
        return Verdict::block(format!(
            "CUI lockdown is on, so images cannot be sent to {host}."
        ));
    }
    match managed_host_problem(managed, &host) {
        Some(ManagedHostProblem::Unreadable) => {
            Verdict::block("Your organization's network policy could not be read.")
        }
        Some(ManagedHostProblem::Denied) => {
            Verdict::block(format!("Your organization blocks {host}."))
        }
        Some(_) => Verdict::block(format!(
            "Your organization's network allow-list does not include {host}."
        )),
        None if matches!(verdict, "allow" | "prompt") => Verdict {
            allow: true,
            reason: None,
        },
        None => Verdict::block(format!("Network policy does not allow {host}.")),
    }
}

/// JavaScript's `\s`.
const JS_SPACE: &str = r"\t\n\x0B\x0C\r \x{A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}";

static KEYISH: LazyLock<[Regex; 4]> = LazyLock::new(|| {
    [
        "sk-[A-Za-z0-9_-]{8,}".to_owned(),
        "AIza[0-9A-Za-z_-]{20,}".to_owned(),
        "xai-[A-Za-z0-9_-]{8,}".to_owned(),
        format!("(?i-u:Bearer)[{JS_SPACE}]+[^{JS_SPACE}]+"),
    ]
    .map(|re| Regex::new(&re).expect("a fixed pattern"))
});

/// A provider's message as one short line with the key and anything key-shaped removed.
pub fn sanitize_provider_message(raw: &str, key: &str) -> String {
    let mut s = Cow::Borrowed(raw);
    if len_utf16(key) >= 4 {
        s = s.replace(key, "[redacted]").into();
    }
    for re in KEYISH.iter() {
        if let Cow::Owned(out) = re.replace_all(&s, "[redacted]") {
            s = out.into();
        }
    }
    let line = s
        .split(|c: char| is_js_ws(c) || c <= '\u{1f}' || c == '\u{7f}')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if len_utf16(&line) > 200 {
        format!("{}...", slice_utf16(&line, 197))
    } else {
        line
    }
}

fn provider_message(body: &Value) -> Option<&str> {
    let body = body.as_object()?;
    match body.get("error") {
        Some(Value::String(e)) => Some(e),
        e => e
            .and_then(|e| e.get("message"))
            .filter(|m| !m.is_null())
            .or_else(|| body.get("message"))
            .and_then(Value::as_str),
    }
}

/// Google's interaction output: every image block in document order, the last one wins.
pub fn last_gemini_image(body: &Value) -> Option<&str> {
    fn walk<'a>(v: &'a Value, depth: u32, budget: &mut u32, found: &mut Option<&'a str>) {
        if depth > 16 || *budget == 0 {
            return;
        }
        *budget -= 1;
        match v {
            Value::Array(all) => {
                for x in all {
                    walk(x, depth + 1, budget, found);
                }
            }
            Value::Object(r) => {
                if r.get("type").and_then(Value::as_str) == Some("image")
                    && let Some(data) = r.get("data").and_then(Value::as_str)
                {
                    *found = Some(data);
                }
                let inline = r
                    .get("inline_data")
                    .filter(|v| v.is_object())
                    .or_else(|| r.get("inlineData"));
                if let Some(data) = inline.and_then(|i| i.get("data")).and_then(Value::as_str) {
                    *found = Some(data);
                }
                for (k, x) in r {
                    if k != "data" {
                        walk(x, depth + 1, budget, found);
                    }
                }
            }
            _ => {}
        }
    }
    let mut found = None;
    walk(body, 0, &mut 20_000, &mut found);
    found
}

/// The real type of these bytes by their magic numbers, never by a label.
pub fn real_mime(bytes: &[u8]) -> Option<ImageMime> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(ImageMime::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageMime::Jpeg)
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some(ImageMime::Webp)
    } else {
        None
    }
}

#[derive(Debug, PartialEq, Eq)]
enum B64Error {
    TooLarge,
    Invalid,
}

/// Strict base64. The encoded length is checked before decoding.
fn decode_b64(s: &str, max: usize) -> Result<Vec<u8>, B64Error> {
    /// As `Buffer.from`: bits past the last byte are ignored.
    const LENIENT: GeneralPurpose = GeneralPurpose::new(
        &STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_allow_trailing_bits(true)
            .with_decode_padding_mode(DecodePaddingMode::RequireNone),
    );
    if len_utf16(s) > max.div_ceil(3) * 4 + 4 {
        return Err(B64Error::TooLarge);
    }
    let core = s.trim_end_matches('=');
    if s.is_empty() || !s.len().is_multiple_of(4) || s.len() - core.len() > 2 {
        return Err(B64Error::Invalid);
    }
    let bytes = LENIENT.decode(core).map_err(|_| B64Error::Invalid)?;
    if bytes.len() > max {
        Err(B64Error::TooLarge)
    } else {
        Ok(bytes)
    }
}

/// A request to a provider, or for the image it linked to.
pub struct HttpRequest {
    /// `POST` or `GET`.
    pub method: &'static str,
    /// The whole address.
    pub url: String,
    /// Headers, one of which holds the key.
    pub headers: Vec<(&'static str, String)>,
    /// The body.
    pub body: Vec<u8>,
}

/// Without the headers, which hold the key, and the body, which holds the user's image.
impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .finish_non_exhaustive()
    }
}

/// Why a body was not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BodyFail {
    /// Declared or found longer than asked for.
    TooLarge,
    /// It broke off.
    Unreadable,
}

/// An answer, whatever its status. No redirect is followed.
#[derive(Debug)]
pub struct HttpAnswer {
    /// The status.
    pub status: u16,
    /// The body, of at most the bytes asked for.
    pub body: Result<Vec<u8>, BodyFail>,
}

/// Why there is no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SendFail {
    /// Nothing answered.
    Unreachable,
    /// The deadline passed.
    TimedOut,
}

/// Sends a request: at most so many bytes of the answer's body, and nothing after the instant.
pub type Fetch<'a> = dyn Fn(HttpRequest, usize, Instant) -> Result<HttpAnswer, SendFail> + 'a;

/// The user's image as it is sent.
#[derive(Clone, Copy)]
pub struct Picture<'a> {
    /// Its base64.
    pub b64: &'a str,
    /// The same, decoded.
    pub bytes: &'a [u8],
    /// What the bytes are.
    pub mime: ImageMime,
}

impl fmt::Debug for Picture<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Picture")
            .field("mime", &self.mime)
            .field("bytes", &self.bytes.len())
            .finish_non_exhaustive()
    }
}

#[derive(Serialize)]
struct GeminiText<'a> {
    r#type: &'static str,
    text: &'a str,
}

#[derive(Serialize)]
struct GeminiImage<'a> {
    r#type: &'static str,
    data: &'a str,
    mime_type: ImageMime,
}

#[derive(Serialize)]
struct GeminiBody<'a> {
    model: &'a str,
    input: (GeminiText<'a>, GeminiImage<'a>),
}

#[derive(Serialize)]
struct XaiImage {
    url: String,
    r#type: &'static str,
}

#[derive(Serialize)]
struct XaiBody<'a> {
    model: &'a str,
    prompt: &'a str,
    image: XaiImage,
}

/// The multipart body bun's `fetch` makes of the form.
fn multipart(
    model: &str,
    prompt: &str,
    image: Picture<'_>,
    quality: Option<&str>,
    boundary: &str,
) -> Vec<u8> {
    let mut body = Vec::with_capacity(image.bytes.len() + prompt.len() + 1024);
    let head = |body: &mut Vec<u8>, name: &str, file: &str| {
        let text = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"{file}\r\n\r\n"
        );
        body.extend_from_slice(text.as_bytes());
    };
    let field = |body: &mut Vec<u8>, name: &str, value: &str| {
        head(body, name, "");
        // Every line end of a text field is sent as CRLF.
        let lines = value.replace("\r\n", "\n").replace('\r', "\n");
        body.extend_from_slice(lines.replace('\n', "\r\n").as_bytes());
        body.extend_from_slice(b"\r\n");
    };
    field(&mut body, "model", model);
    field(&mut body, "prompt", prompt);
    let file = format!(
        "; filename=\"image.{}\"\r\nContent-Type: {}",
        image.mime.ext(),
        image.mime.as_str()
    );
    head(&mut body, "image", &file);
    body.extend_from_slice(image.bytes);
    body.extend_from_slice(b"\r\n");
    if let Some(quality) = quality {
        field(&mut body, "quality", quality);
    }
    field(&mut body, "output_format", "png");
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

/// The request for one provider. `boundary` parts the fields of the `OpenAI` form; `quality` is for `OpenAI` alone.
///
/// # Panics
/// Never: a body of strings always serializes.
pub fn build_image_edit_request(
    model: &ImageEditModel,
    key: &str,
    prompt: &str,
    image: Picture<'_>,
    quality: Option<&str>,
    boundary: &str,
) -> HttpRequest {
    let bearer = || ("Authorization", format!("Bearer {key}"));
    let json = || ("Content-Type", "application/json".to_owned());
    let (headers, body) = match model.provider {
        ImageProvider::Openai => (
            vec![
                bearer(),
                (
                    "Content-Type",
                    format!("multipart/form-data; boundary={boundary}"),
                ),
            ],
            Ok(multipart(model.id, prompt, image, quality, boundary)),
        ),
        ImageProvider::Google => (
            vec![
                ("x-goog-api-key", key.to_owned()),
                json(),
                ("Api-Revision", GEMINI_API_REVISION.to_owned()),
            ],
            serde_json::to_vec(&GeminiBody {
                model: model.id,
                input: (
                    GeminiText {
                        r#type: "text",
                        text: prompt,
                    },
                    GeminiImage {
                        r#type: "image",
                        data: image.b64,
                        mime_type: image.mime,
                    },
                ),
            }),
        ),
        // JSON with the image as a data URL, not multipart.
        ImageProvider::Xai => (
            vec![bearer(), json()],
            serde_json::to_vec(&XaiBody {
                model: model.id,
                prompt,
                image: XaiImage {
                    url: format!("data:{};base64,{}", image.mime.as_str(), image.b64),
                    r#type: "image_url",
                },
            }),
        ),
    };
    HttpRequest {
        method: "POST",
        url: model.provider.endpoint().to_owned(),
        headers,
        body: body.expect("strings serialize"),
    }
}

/// What the user confirmed.
#[derive(Clone, Copy)]
pub struct ImageEditRequest<'a> {
    /// The model.
    pub model_id: &'a str,
    /// The change.
    pub prompt: &'a str,
    /// The image's base64, without a `data:` prefix.
    pub data: &'a str,
    /// Its declared type.
    pub mime_type: &'a str,
    /// `OpenAI` only.
    pub quality: Option<&'a str>,
}

impl fmt::Debug for ImageEditRequest<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageEditRequest")
            .field("model_id", &self.model_id)
            .finish_non_exhaustive()
    }
}

/// What an edit asks of its caller.
pub struct ImageEditDeps<'a> {
    /// A variable of the engine, which holds the keys.
    pub env: &'a dyn Fn(&str) -> Option<String>,
    /// The network.
    pub fetch: &'a Fetch<'a>,
    /// The egress verdict for one address.
    pub egress: &'a dyn Fn(&str) -> Verdict,
    /// The organization's model policy for a `provider/model` id.
    pub allowed: &'a dyn Fn(&str) -> bool,
    /// For the whole edit.
    pub timeout: Duration,
    /// For the multipart body: random, and not to be found in the image.
    pub boundary: &'a str,
}

impl fmt::Debug for ImageEditDeps<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageEditDeps").finish_non_exhaustive()
    }
}

/// An edited image.
pub struct ImageEditOk {
    /// What its bytes are.
    pub mime_type: ImageMime,
    /// The bytes.
    pub data: Vec<u8>,
    /// The model's id.
    pub model: &'static str,
    /// Who serves it.
    pub provider: ImageProvider,
    /// sha256 of the user's decoded image.
    pub source_sha256: String,
}

impl fmt::Debug for ImageEditOk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageEditOk")
            .field("mime_type", &self.mime_type)
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

/// Why there is no edited image.
#[derive(Debug, PartialEq, Eq)]
pub struct ImageEditFail {
    /// For the user.
    pub error: String,
    /// The provider's status, when that is why.
    pub status: Option<u16>,
}

fn fail(error: impl Into<String>) -> ImageEditFail {
    ImageEditFail {
        error: error.into(),
        status: None,
    }
}

fn sha256(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

/// How a step of the sent edit ended.
enum Stop {
    TimedOut,
    Failed(ImageEditFail),
}

impl From<ImageEditFail> for Stop {
    fn from(f: ImageEditFail) -> Self {
        Self::Failed(f)
    }
}

/// An edit on its way.
struct Run<'a> {
    deps: &'a ImageEditDeps<'a>,
    name: &'static str,
    until: Instant,
}

impl Run<'_> {
    /// Refuses an address the egress check does not allow.
    fn gate(&self, url: &Url) -> Result<(), Stop> {
        let verdict = (self.deps.egress)(url.as_str());
        if !verdict.allow {
            let host = url.host_str().unwrap_or_default();
            let port = url.port().map_or_else(String::new, |p| format!(":{p}"));
            let why = sanitize_provider_message(verdict.reason.as_deref().unwrap_or_default(), "");
            let why = why.trim_end_matches(|c| c == '.' || is_js_ws(c));
            let colon = if why.is_empty() { "" } else { ": " };
            return Err(fail(format!(
                "The network policy does not allow {host}{port}{colon}{why}."
            ))
            .into());
        }
        if Instant::now() >= self.until {
            return Err(Stop::TimedOut);
        }
        Ok(())
    }

    fn send(
        &self,
        request: HttpRequest,
        max: usize,
        unreached: impl FnOnce() -> String,
    ) -> Result<HttpAnswer, Stop> {
        (self.deps.fetch)(request, max, self.until).map_err(|e| match e {
            SendFail::TimedOut => Stop::TimedOut,
            SendFail::Unreachable => fail(unreached()).into(),
        })
    }

    fn body(&self, body: Result<Vec<u8>, BodyFail>) -> Result<Vec<u8>, Stop> {
        body.map_err(|e| {
            match e {
                BodyFail::TooLarge => fail("The reply was larger than the size limit."),
                BodyFail::Unreadable => {
                    fail(format!("{} sent a reply LUCID could not read.", self.name))
                }
            }
            .into()
        })
    }

    /// An image's bytes, checked: size, then the real type.
    fn checked(&self, bytes: Vec<u8>) -> Result<(Vec<u8>, ImageMime), Stop> {
        if bytes.len() > IMAGE_EDIT_LIMITS.output_bytes {
            return Err(self.too_large().into());
        }
        let Some(mime) = real_mime(&bytes) else {
            return Err(fail(format!(
                "{} sent something that is not a PNG, JPEG or WebP image.",
                self.name
            ))
            .into());
        };
        Ok((bytes, mime))
    }

    fn too_large(&self) -> ImageEditFail {
        fail(format!(
            "{} sent an image over the {} MB limit.",
            self.name,
            IMAGE_EDIT_LIMITS.output_bytes / MB
        ))
    }

    /// A base64 image of a reply.
    fn decoded(&self, b64: &str) -> Result<(Vec<u8>, ImageMime), Stop> {
        let b64: Cow<'_, str> = if b64.contains(is_js_ws) {
            b64.chars().filter(|c| !is_js_ws(*c)).collect()
        } else {
            b64.into()
        };
        match decode_b64(&b64, IMAGE_EDIT_LIMITS.output_bytes) {
            Ok(bytes) => self.checked(bytes),
            Err(B64Error::TooLarge) => Err(self.too_large().into()),
            Err(B64Error::Invalid) => Err(fail(format!(
                "{} sent an image that was not valid base64.",
                self.name
            ))
            .into()),
        }
    }

    fn edit(
        &self,
        model: &ImageEditModel,
        key: &str,
        request: HttpRequest,
    ) -> Result<(Vec<u8>, ImageMime), Stop> {
        let name = self.name;
        let url = Url::parse(&request.url).map_err(|_| fail(format!("Could not reach {name}.")))?;
        self.gate(&url)?;
        let answer = self.send(request, IMAGE_EDIT_LIMITS.response_bytes, || {
            format!("Could not reach {name}.")
        })?;
        let raw = self.body(answer.body)?;
        let text = String::from_utf8_lossy(&raw);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let body: Option<Value> = lucid_base::json::from_slice(text.as_bytes()).ok();
        let status = answer.status;
        if !(200..300).contains(&status) {
            let msg = body.as_ref().and_then(provider_message);
            let msg = sanitize_provider_message(msg.unwrap_or_default(), key);
            let head = match status {
                401 | 403 => format!("{name} refused the key (HTTP {status})"),
                429 => format!("{name} is rate limiting or out of quota (HTTP {status})"),
                _ => format!("{name} could not edit the image (HTTP {status})"),
            };
            let error = if msg.is_empty() {
                format!("{head}.")
            } else {
                format!("{head}: {msg}")
            };
            return Err(Stop::Failed(ImageEditFail {
                error,
                status: Some(status),
            }));
        }
        let Some(body) = body else {
            return Err(fail(format!("{name} sent a reply that was not JSON.")).into());
        };
        let none = || Stop::Failed(fail(format!("{name} returned no image.")));
        if model.provider == ImageProvider::Google {
            let data = last_gemini_image(&body).filter(|d| !d.is_empty());
            return self.decoded(data.ok_or_else(none)?);
        }
        let first = body.get("data").and_then(|list| list.get(0));
        let text = |field: &str| first.and_then(|f| f.get(field)).and_then(Value::as_str);
        if let Some(encoded) = text("b64_json").filter(|e| !e.is_empty()) {
            return self.decoded(encoded);
        }
        match text("url") {
            Some(link) if model.provider == ImageProvider::Xai => self.fetch_result(link),
            _ => Err(none()),
        }
    }

    /// `xAI` may answer with only a link. Fetched once: https only, through egress, no key, no redirect.
    fn fetch_result(&self, raw: &str) -> Result<(Vec<u8>, ImageMime), Stop> {
        let name = self.name;
        let url = Url::parse(raw)
            .map_err(|_| fail(format!("{name} returned an image link that is not valid.")))?;
        if url.scheme() != "https" {
            return Err(fail(format!("{name} returned an image link that is not https.")).into());
        }
        self.gate(&url)?;
        let request = HttpRequest {
            method: "GET",
            url: url.into(),
            headers: Vec::new(),
            body: Vec::new(),
        };
        let failed = || format!("Could not download the edited image from {name}.");
        let answer = self.send(request, IMAGE_EDIT_LIMITS.output_bytes, failed)?;
        let status = answer.status;
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            return Err(fail(failed()).into());
        }
        if !(200..300).contains(&status) {
            return Err(Stop::Failed(ImageEditFail {
                error: format!("Could not download the edited image from {name} (HTTP {status})."),
                status: Some(status),
            }));
        }
        self.checked(self.body(answer.body)?)
    }
}

/// Edits one image.
///
/// # Errors
/// [`ImageEditFail`] says why there is no image; it never holds the key.
pub fn edit_image(
    req: &ImageEditRequest<'_>,
    deps: &ImageEditDeps<'_>,
) -> Result<ImageEditOk, ImageEditFail> {
    let model = IMAGE_EDIT_MODELS
        .iter()
        .find(|m| m.id == req.model_id)
        .ok_or_else(|| fail("That image model is not one LUCID knows."))?;
    let name = model.provider.name();
    if !(deps.allowed)(&image_model_ref(model)) {
        return Err(fail(format!(
            "Your organization's model policy does not allow {}.",
            model.label
        )));
    }
    let key = key_for(deps.env, model);
    if key.is_empty() {
        return Err(fail(format!(
            "No {name} API key is connected, so {} cannot be used. Add the key in Settings.",
            model.label
        )));
    }
    let prompt = js_trim(req.prompt);
    if prompt.is_empty() {
        return Err(fail("Say what to change in the image."));
    }
    if len_utf16(prompt) > IMAGE_EDIT_LIMITS.prompt {
        return Err(fail(format!(
            "The change is over {} characters.",
            IMAGE_EDIT_LIMITS.prompt
        )));
    }
    if req
        .quality
        .is_some_and(|q| !IMAGE_EDIT_QUALITIES.contains(&q))
    {
        return Err(fail("That quality setting is not one the model takes."));
    }
    if !matches!(req.mime_type, "image/png" | "image/jpeg" | "image/webp") {
        return Err(fail("Only PNG, JPEG and WebP images can be edited."));
    }
    let bytes = decode_b64(req.data, IMAGE_EDIT_LIMITS.input_bytes).map_err(|e| match e {
        B64Error::TooLarge => fail(format!(
            "The image is over the {} MB limit for edits.",
            IMAGE_EDIT_LIMITS.input_bytes / MB
        )),
        B64Error::Invalid => fail("The image could not be read."),
    })?;
    let mime = real_mime(&bytes).ok_or_else(|| {
        fail("Only PNG, JPEG and WebP images can be edited, and this file is none of them.")
    })?;
    let source_sha256 = sha256(&bytes);
    let picture = Picture {
        b64: req.data,
        bytes: &bytes,
        mime,
    };
    let quality = req
        .quality
        .filter(|_| model.provider == ImageProvider::Openai);
    let request = build_image_edit_request(model, &key, prompt, picture, quality, deps.boundary);
    let run = Run {
        deps,
        name,
        until: Instant::now() + deps.timeout,
    };
    let stop = match run.edit(model, &key, request) {
        Ok((data, mime_type)) => {
            return Ok(ImageEditOk {
                mime_type,
                data,
                model: model.id,
                provider: model.provider,
                source_sha256,
            });
        }
        Err(stop) => stop,
    };
    match stop {
        Stop::Failed(f) if Instant::now() < run.until => Err(f),
        _ => {
            let ms = deps.timeout.as_millis();
            let s = ((ms + 500) / 1000).max(1);
            let s_ = if s == 1 { "" } else { "s" };
            Err(fail(format!(
                "{name} did not finish the edit within {s} second{s_}."
            )))
        }
    }
}

/// The root [`save_edited_image`] writes under.
pub fn ask_lucid_data_root(home: &Path) -> PathBuf {
    home.join(".omp")
}

/// The folder every edited image lands in.
pub fn ask_lucid_images_dir(home: &Path) -> PathBuf {
    ask_lucid_data_root(home).join("ask-lucid").join("images")
}

/// The record beside a saved image: hashes, never the prompt or a key.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageSaveMeta {
    /// The file name without its extension.
    pub id: String,
    /// When, in ISO form.
    pub created_at: String,
    /// Who made it.
    pub provider: ImageProvider,
    /// With which model.
    pub model: &'static str,
    /// sha256 of the change.
    pub prompt_sha256: String,
    /// sha256 of the user's image.
    pub source_sha256: String,
    /// The size of the edited image.
    pub bytes: usize,
    /// Its type.
    pub mime_type: ImageMime,
}

/// A saved image.
#[derive(Debug)]
pub struct ImageSaved {
    /// The image.
    pub path: PathBuf,
    /// Its record.
    pub meta_path: PathBuf,
    /// What the record holds.
    pub meta: ImageSaveMeta,
}

const NOT_SAVED: &str = "The edited image could not be saved.";

/// Makes `dir` if it is not there. A link is not a folder here: writing would follow it.
fn own_folder(dir: &Path) -> io::Result<()> {
    match fs::create_dir(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    if fs::symlink_metadata(dir)?.is_dir() {
        Ok(())
    } else {
        Err(io::ErrorKind::NotADirectory.into())
    }
}

/// Writes a file that is not there yet. A partial write is removed.
fn write_new(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let written = file.write_all(data);
    if written.is_err() {
        drop(file);
        let _ = fs::remove_file(path);
    }
    written
}

/// Writes `<root>/ask-lucid/images/<YYYY-MM-DD>/<id>.<ext>` and `<id>.json` beside it, at `now_ms`. A failure removes
/// what was written.
///
/// # Errors
/// Why nothing was saved, for the user.
pub fn save_edited_image(
    out: &ImageEditOk,
    prompt: &str,
    root: &Path,
    now_ms: i64,
    id: &str,
) -> Result<ImageSaved, &'static str> {
    if !root.is_absolute() {
        return Err("The image folder is not set.");
    }
    if !(1..=64).contains(&id.len())
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err("The edited image could not be named.");
    }
    let mime = real_mime(&out.data)
        .filter(|m| *m == out.mime_type && out.data.len() <= IMAGE_EDIT_LIMITS.output_bytes)
        .ok_or("The edited image is not a PNG, JPEG or WebP within the size limit.")?;
    let at = jiff::Timestamp::from_millisecond(now_ms).map_err(|_| NOT_SAVED)?;
    let day = at
        .to_zoned(jiff::tz::TimeZone::system())
        .strftime("%Y-%m-%d")
        .to_string();
    let parent = root.join("ask-lucid");
    let base = parent.join("images");
    let dir = base.join(day);
    fs::create_dir_all(root)
        .and_then(|()| own_folder(&parent))
        .and_then(|()| own_folder(&base))
        .and_then(|()| own_folder(&dir))
        .map_err(|_| NOT_SAVED)?;
    let path = dir.join(format!("{id}.{}", mime.ext()));
    let meta_path = dir.join(format!("{id}.json"));
    let meta = ImageSaveMeta {
        id: id.to_owned(),
        created_at: at.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
        provider: out.provider,
        model: out.model,
        prompt_sha256: sha256(prompt.as_bytes()),
        source_sha256: out.source_sha256.clone(),
        bytes: out.data.len(),
        mime_type: mime,
    };
    let mut record = serde_json::to_vec_pretty(&meta).map_err(|_| NOT_SAVED)?;
    record.push(b'\n');
    // An existing file is refused, and is not ours to remove.
    write_new(&path, &out.data).map_err(|_| NOT_SAVED)?;
    if write_new(&meta_path, &record).is_err() {
        let _ = fs::remove_file(&path);
        return Err(NOT_SAVED);
    }
    Ok(ImageSaved {
        path,
        meta_path,
        meta,
    })
}

/// A file that may be downloaded.
#[derive(Debug, PartialEq, Eq)]
pub struct SaveAsSource {
    /// Where it really is.
    pub path: PathBuf,
    /// Its name.
    pub name: String,
}

/// `path.resolve` without the working folder: `.` and `..` taken out by name.
fn resolved(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => _ = out.pop(),
            part => out.push(part),
        }
    }
    out
}

/// Whether `p` is strictly inside `root`.
pub fn inside_dir(root: &Path, p: &Path) -> bool {
    resolved(p).strip_prefix(resolved(root)).is_ok_and(|rest| {
        rest.components()
            .next()
            .is_some_and(|c| !c.as_os_str().to_string_lossy().starts_with(".."))
    })
}

/// Whether `extname(path)` is one of the image extensions.
fn image_name(path: &str) -> bool {
    let name = path
        .trim_end_matches(is_separator)
        .rsplit(is_separator)
        .next()
        .unwrap_or_default();
    name.rfind('.').is_some_and(|at| {
        at > 0
            && matches!(
                &*name[at..].to_lowercase(),
                ".png" | ".jpg" | ".jpeg" | ".webp"
            )
    })
}

/// `saveAsSource`: the file that may be downloaded, or why not. Only a PNG, JPEG or WebP by name inside `images_dir`,
/// before and after links are resolved. `images_dir` is `<data>/ask-lucid/images`, and neither of its last two folders
/// may be a link: one would move the whole containment elsewhere.
///
/// # Errors
/// Why the file may not be downloaded, for the user.
pub fn save_as_source(
    images_dir: &Path,
    requested: Option<&str>,
) -> Result<SaveAsSource, &'static str> {
    const OUTSIDE: &str = "Only images Ask Lucid edited can be saved this way.";
    const KIND: &str = "Only PNG, JPEG and WebP images can be saved this way.";
    const GONE: &str = "That image is no longer there.";
    let raw = js_trim(requested.unwrap_or_default());
    let named = Path::new(raw);
    // As Node says it: on Windows a path from the root of the drive counts too.
    let absolute = node_path::is_absolute(if cfg!(windows) { "win32" } else { "linux" }, raw);
    if !absolute || !images_dir.is_absolute() {
        return Err("No edited image was named.");
    }
    if !inside_dir(images_dir, named) {
        return Err(OUTSIDE);
    }
    if !image_name(raw) {
        return Err(KIND);
    }
    // No file opens by a name that ends like a folder's. macOS alone would resolve it.
    if raw.ends_with(is_separator) {
        return Err(GONE);
    }
    let real = fs::canonicalize(named).map_err(|_| GONE)?;
    let real_root = fs::canonicalize(images_dir).map_err(|_| GONE)?;
    let data = images_dir.ancestors().nth(2).ok_or(OUTSIDE)?;
    let below = images_dir.strip_prefix(data).map_err(|_| OUTSIDE)?;
    if fs::canonicalize(data).map_err(|_| GONE)?.join(below) != real_root
        || !inside_dir(&real_root, &real)
    {
        return Err(OUTSIDE);
    }
    if !real.to_str().is_some_and(image_name) {
        return Err(KIND);
    }
    if !real.is_file() {
        return Err(GONE);
    }
    let name = real
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(GONE)?
        .to_owned();
    Ok(SaveAsSource { path: real, name })
}

/// The `content-type` a downloaded image is sent with.
pub fn download_content_type(name: &str) -> &'static str {
    match name.rsplit('.').next().map(str::to_lowercase).as_deref() {
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        _ => "image/jpeg",
    }
}

/// The `content-disposition` of a download: only safe characters of the name, one `_` for each other UTF-16 unit.
pub fn download_disposition(name: &str) -> String {
    let mut safe = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            safe.push(c);
        } else {
            safe.extend(std::iter::repeat_n('_', c.len_utf16()));
        }
    }
    format!("attachment; filename=\"{safe}\"")
}
