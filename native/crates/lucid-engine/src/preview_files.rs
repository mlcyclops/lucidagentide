// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `preview-files`: what the preview panel asks about a local file, as `desktop/preview_file.ts`,
//! `desktop/preview_electron.ts` and the handlers of `desktop/dev.ts` do. It reads a previewable file, says whether one
//! would resolve, wraps a chat image into a page in the workspace, detects and starts an Electron app the user built,
//! and serves the document of the preview frame (`frame`). The panel of the running page is the group `preview-relay`.
//!
//! `/api/preview/serve` is lent for two requests the TypeScript engine answers: a markdown file, which it renders with
//! `marked`, and a request with a frame ticket (`k`) in place of the token, whose tickets it keeps.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http_body_util::{BodyExt as _, Empty};
use hyper::body::Bytes;
use hyper::{HeaderMap, Request, header};
use hyper_util::rt::TokioIo;
use lucid_base::exe_path::{is_executable, program_path};
use lucid_base::image_data_url::parse_image_data_url;
use lucid_features::image_edit::ask_lucid_images_dir;
use lucid_policy::egress_policy::is_local_file_target;
use lucid_session::util::js_trim;
use lucid_workspace::decode_uri_component;
use lucid_workspace::fsread::read_bytes;
use regex::Regex;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::runtime::Handle;
use tokio::time::timeout;
use url::{Host, Url};

use crate::internal::InternalCalls;
use crate::local::{Asked, Local, Outcome, body_json, js_string, truthy};
use crate::log::log;
use crate::workspace::Workspace;

/// Text kinds: a bigger text file is a mistake, not a document.
const MAX_TEXT: u64 = 5 * 1024 * 1024;
/// Images and PDFs.
const MAX_BINARY: u64 = 25 * 1024 * 1024;
/// A `package.json` or the script it names, read to look for `electron`.
const MAX_MANIFEST: u64 = 25 * 1024 * 1024;
const PROBE_WAIT: Duration = Duration::from_secs(3);

mod frame;

const SERVE: &str = "/api/preview/serve";

const NOT_LOCAL: &str = "not a local file path";
const NOT_PREVIEWABLE: &str = "not a previewable file (html, svg, image, markdown, text, or pdf)";
const UNREADABLE: &str = "file not found or unreadable";

/// The preview panel's files for one user.
pub struct PreviewFiles {
    workspace: Workspace,
    /// Where Ask Lucid's edited images are: the frame of one asks for its own menu.
    ask_images: PathBuf,
    /// What a started app gets as its environment, and where `electron` is looked up.
    env: HashMap<String, String>,
    calls: InternalCalls,
}

impl fmt::Debug for PreviewFiles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreviewFiles").finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Html,
    Svg,
    Image,
    Markdown,
    Text,
    Pdf,
}

impl Kind {
    const fn name(self) -> &'static str {
        match self {
            Self::Html => "html",
            Self::Svg => "svg",
            Self::Image => "image",
            Self::Markdown => "markdown",
            Self::Text => "text",
            Self::Pdf => "pdf",
        }
    }

    const fn binary(self) -> bool {
        matches!(self, Self::Image | Self::Pdf)
    }

    const fn cap(self) -> u64 {
        if self.binary() { MAX_BINARY } else { MAX_TEXT }
    }

    fn too_large(self) -> String {
        format!(
            "file too large to preview (over {} MB)",
            self.cap() / (1024 * 1024)
        )
    }
}

/// The extension a path renders by, in lower case. A trailing query or hash still counts.
fn extension(path: &str) -> Option<String> {
    static PREVIEWABLE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\.((?i-u:html|htm|svg|png|jpg|jpeg|gif|webp|avif|bmp|ico|md|markdown|txt|json|csv|tsv|log|yml|yaml|xml|toml|ini|pdf))(?:[?#](?s:.)*)?$",
        )
        .expect("constant pattern")
    });
    let found = PREVIEWABLE.captures(js_trim(path))?;
    Some(found.get(1)?.as_str().to_ascii_lowercase())
}

pub(crate) fn kind_of(path: &str) -> Option<Kind> {
    Some(match extension(path)?.as_str() {
        "html" | "htm" => Kind::Html,
        "svg" => Kind::Svg,
        "md" | "markdown" => Kind::Markdown,
        "pdf" => Kind::Pdf,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "bmp" | "ico" => Kind::Image,
        _ => Kind::Text,
    })
}

fn mime_of(path: &str) -> &'static str {
    match extension(path).as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("svg") => "image/svg+xml; charset=utf-8",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("bmp") => "image/bmp",
        Some("ico") => "image/x-icon",
        Some("md" | "markdown") => "text/markdown; charset=utf-8",
        Some("txt" | "log" | "yml" | "yaml" | "toml" | "ini") => "text/plain; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("csv") => "text/csv; charset=utf-8",
        Some("tsv") => "text/tab-separated-values; charset=utf-8",
        Some("xml") => "text/xml; charset=utf-8",
        Some("pdf") => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// A `file://` address as the path it names (`toFsPath`).
/// `previewMaxBytes`.
pub(crate) const fn kind_cap(kind: Kind) -> u64 {
    kind.cap()
}

fn fs_path(target: &str) -> String {
    let t = js_trim(target);
    let Some(rest) = t
        .get(..7)
        .filter(|h| h.eq_ignore_ascii_case("file://"))
        .and_then(|_| t.get(7..))
    else {
        return t.to_owned();
    };
    let rest = match rest.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => &rest[1..],
        _ => rest,
    };
    decode_uri_component(rest).unwrap_or_else(|| rest.to_owned())
}

/// A previewable target: its kind and its path, when that path is absolute.
fn previewable(target: &str) -> Result<(Kind, PathBuf), &'static str> {
    if !is_local_file_target(target) {
        return Err(NOT_LOCAL);
    }
    let kind = kind_of(target).ok_or(NOT_PREVIEWABLE)?;
    let path = PathBuf::from(fs_path(target));
    if !path.is_absolute() {
        return Err(UNREADABLE);
    }
    Ok((kind, path))
}

fn read(target: &str) -> Value {
    let (kind, path) = match previewable(target) {
        Ok(found) => found,
        Err(why) => return json!({ "ok": false, "error": why }),
    };
    let bytes = match read_bytes(&path, kind.cap()) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::FileTooLarge => {
            return json!({ "ok": false, "error": kind.too_large() });
        }
        Err(_) => return json!({ "ok": false, "error": UNREADABLE }),
    };
    let shown = path.to_string_lossy();
    let label = shown
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(&shown);
    let mut data = json!({
        "html": if kind.binary() { "".into() } else { String::from_utf8_lossy(&bytes) },
        "label": label,
        "kind": kind.name(),
        "mime": mime_of(&shown),
    });
    if kind.binary() {
        data["bytes"] = STANDARD.encode(&bytes).into();
    }
    json!({ "ok": true, "data": data })
}

fn probe_file(target: &str) -> Value {
    let refused = |why: &str| json!({ "resolves": false, "error": why });
    let (kind, path) = match previewable(target) {
        Ok(found) => found,
        Err(why) => return refused(why),
    };
    match std::fs::metadata(path) {
        Ok(meta) if meta.len() > kind.cap() => refused(&kind.too_large()),
        Ok(meta) => json!({ "resolves": true, "kind": kind.name(), "bytes": meta.len() }),
        Err(_) => refused(UNREADABLE),
    }
}

/// Where a loopback address listens, or `None` for any other host.
pub(crate) fn loopback(url: &Url) -> Option<Vec<SocketAddr>> {
    let port = url.port_or_known_default()?;
    let addresses: &[IpAddr] = match url.host()? {
        Host::Domain("localhost") => &[
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(Ipv6Addr::LOCALHOST),
        ],
        Host::Ipv4(Ipv4Addr::LOCALHOST) => &[IpAddr::V4(Ipv4Addr::LOCALHOST)],
        Host::Ipv6(Ipv6Addr::LOCALHOST) => &[IpAddr::V6(Ipv6Addr::LOCALHOST)],
        _ => return None,
    };
    Some(
        addresses
            .iter()
            .map(|a| SocketAddr::new(*a, port))
            .collect(),
    )
}

/// The status of `GET url` on this machine and, for a success, the length of what it sent. Redirects are not followed.
async fn get(url: &Url, addresses: &[SocketAddr]) -> Option<(u16, Option<u64>)> {
    let stream = TcpStream::connect(addresses).await.ok()?;
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .ok()?;
    let connection = tokio::spawn(connection);
    let mut path = url.path().to_owned();
    if let Some(query) = url.query() {
        path.push('?');
        path.push_str(query);
    }
    let request = Request::get(path)
        .header(header::HOST, url.authority())
        .header(header::ACCEPT, "*/*")
        .body(Empty::<Bytes>::new())
        .ok()?;
    let response = sender.send_request(request).await.ok()?;
    let status = response.status();
    let mut length = None;
    if status.is_success() {
        let mut body = response.into_body();
        let mut total = 0_u64;
        while let Some(frame) = body.frame().await {
            if let Some(data) = frame.ok()?.data_ref() {
                total += u64::try_from(data.len()).ok()?;
            }
        }
        length = Some(total);
    }
    connection.abort();
    Some((status.as_u16(), length))
}

/// `?remote=1`: whether a dev server on this machine answers. `None` for what only the TypeScript engine's client
/// speaks (`https`, an address with a user name).
fn probe_server(target: &str) -> Option<Value> {
    let not_loopback = json!({ "resolves": false, "error": "not a loopback URL" });
    let Ok(url) = Url::parse(target) else {
        return Some(not_loopback);
    };
    let Some(addresses) = loopback(&url) else {
        return Some(not_loopback);
    };
    if url.scheme() != "http" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let answered = Handle::current()
        .block_on(async { timeout(PROBE_WAIT, get(&url, &addresses)).await })
        .ok()
        .flatten();
    Some(match answered {
        None => json!({ "resolves": false, "error": "connection refused or timed out" }),
        Some((status, _)) if status >= 400 => {
            json!({ "resolves": false, "status": status, "error": format!("HTTP {status}") })
        }
        Some((status, None)) => json!({ "resolves": true, "kind": "remote", "status": status }),
        Some((status, Some(bytes))) => {
            json!({ "resolves": true, "kind": "remote", "status": status, "bytes": bytes })
        }
    })
}

/// `node:path.join` for a name below `dir`: a leading slash does not start over, and `..` is taken by name.
fn node_join(dir: &Path, name: &str) -> PathBuf {
    let mut joined = dir.to_path_buf();
    for part in Path::new(name).components() {
        match part {
            Component::Normal(part) => joined.push(part),
            Component::ParentDir => {
                joined.pop();
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    joined
}

fn manifest_text(path: &Path) -> Option<String> {
    read_bytes(path, MAX_MANIFEST)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// What makes a previewed file part of an Electron app.
struct Detected {
    app: PathBuf,
    reasons: Vec<String>,
    /// The app's own installed binary.
    local: Option<PathBuf>,
}

/// Names that are the engine's own, or that a credential usually has (`launchEnv` of the engine).
fn not_for_apps(name: &str) -> bool {
    static NAMES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^(LUCID|OMP|PI)_|(^|_)(API_?KEY|KEY|KEY_ID|TOKEN|SECRET|PASSWORD|PASSWD|PASS|PASSPHRASE|PAT|ACCESSTOKEN|KEY_BASE|CREDENTIALS|_AUTH)$|^GIT_CONFIG_VALUE_\d+$|^ELECTRON_RUN_AS_NODE$")
            .expect("constant pattern")
    });
    NAMES.is_match(name)
}

/// Looks for `electron` in the `package.json` beside the file or one level up. Only an absolute target is looked at.
fn detect(target: &str) -> Detected {
    static START: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(^|\s|/)electron(\s|$|\.)").expect("constant pattern"));
    static IMPORTS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"require\(["']electron["']\)|from ["']electron["']"#)
            .expect("constant pattern")
    });
    let file = PathBuf::from(fs_path(target));
    let dir = file.parent().unwrap_or(&file).to_path_buf();
    let mut found = Detected {
        app: dir.clone(),
        reasons: Vec::new(),
        local: None,
    };
    if !file.is_absolute() {
        return found;
    }
    let above = dir.parent().unwrap_or(&dir).to_path_buf();
    for dir in [dir, above] {
        let Some(manifest) = manifest_text(&dir.join("package.json"))
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        else {
            continue;
        };
        for list in ["devDependencies", "dependencies"] {
            if truthy(manifest.get(list).and_then(|d| d.get("electron"))) {
                found.reasons.push(format!("package.json {list}.electron"));
            }
        }
        let start = js_string(manifest.get("scripts").and_then(|s| s.get("start")));
        if START.is_match(&start) {
            let head: String = start.chars().take(60).collect();
            found
                .reasons
                .push(format!("start script runs electron (\"{head}\")"));
        }
        if let Some(main) = manifest.get("main").and_then(Value::as_str)
            && !main.is_empty()
            && manifest_text(&node_join(&dir, main)).is_some_and(|text| IMPORTS.is_match(&text))
        {
            found.reasons.push(format!("{main} imports electron"));
        }
        if !found.reasons.is_empty() {
            found.app = dir;
            break;
        }
    }
    if !found.reasons.is_empty() {
        let dist = found.app.join("node_modules").join("electron").join("dist");
        let binary = if cfg!(windows) {
            dist.join("electron.exe")
        } else if cfg!(target_os = "macos") {
            dist.join("Electron.app/Contents/MacOS/Electron")
        } else {
            dist.join("electron")
        };
        found.local = binary.exists().then_some(binary);
    }
    found
}

impl PreviewFiles {
    /// `env` is what an app started from the panel gets; `calls` puts its start into the audit.
    #[must_use]
    pub fn new(
        home: &Path,
        folder: &Path,
        settings: PathBuf,
        env: HashMap<String, String>,
        calls: InternalCalls,
    ) -> Self {
        Self {
            workspace: Workspace::new(home.to_path_buf(), folder.to_path_buf(), settings),
            ask_images: ask_lucid_images_dir(home),
            env,
            calls,
        }
    }

    /// The program that would run the app, and how it was found.
    fn plan(&self, found: &Detected) -> Option<(OsString, &'static str)> {
        if found.reasons.is_empty() {
            return None;
        }
        if let Some(binary) = &found.local {
            return Some((binary.clone().into_os_string(), "app-local"));
        }
        let platform = if cfg!(windows) { "win32" } else { "linux" };
        program_path("electron", &self.env, platform, is_executable).map(|p| (p.into(), "path"))
    }

    fn electron_detect(&self, target: &str) -> Value {
        let found = detect(target);
        let plan = self.plan(&found);
        json!({
            "electron": !found.reasons.is_empty(),
            "reasons": found.reasons,
            "appDir": found.app.to_string_lossy(),
            "launchable": plan.is_some(),
            "via": plan.map(|(_, via)| via),
        })
    }

    /// Runs the app as a process of its own, at the user's click, and puts that into the audit.
    fn electron_launch(&self, target: &str) -> Value {
        let found = detect(target);
        if found.reasons.is_empty() {
            return json!({ "launched": false, "reason": "not an Electron app (no electron dependency or start script found)" });
        }
        let app = found.app.to_string_lossy().into_owned();
        let Some((program, via)) = self.plan(&found) else {
            return json!({ "launched": false, "reason": "no Electron runtime found - run `npx electron .` in the app folder", "appDir": app });
        };
        let mut command = Command::new(program);
        command
            .arg(".")
            .current_dir(&found.app)
            .env_clear()
            // The app is code in the workspace: it gets neither this program's settings nor stored keys.
            .envs(self.env.iter().filter(|(name, _)| !not_for_apps(name)))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        // DETACHED_PROCESS and CREATE_NEW_PROCESS_GROUP.
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x8 | 0x200);
        match lucid_base::open_files::give_back(&mut command).spawn() {
            Ok(mut child) => {
                // Only so that its end is collected.
                std::thread::spawn(move || child.wait());
                let reason =
                    format!("preview: user launched Electron app at {app} ({via} runtime)");
                let recorded = Handle::current().block_on(self.calls.record_launch(&reason));
                if let Err(e) = recorded {
                    log(format_args!("an app launch is not in the audit: {e}"));
                }
                json!({ "launched": true, "via": via, "appDir": app })
            }
            Err(e) => json!({ "launched": false, "reason": format!("launch failed: {e}") }),
        }
    }

    /// Writes a chat image into a page of its own in the workspace, for the panel to show.
    fn image(&self, body: &Value) -> Outcome {
        let data_url = body
            .get("dataUrl")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(image) = parse_image_data_url(data_url) else {
            return Outcome::json(
                &json!({ "ok": false, "error": "not a valid PNG, JPEG, WebP or GIF image" }),
            );
        };
        let html = format!(
            r#"<!doctype html><html><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
  html,body{{margin:0;height:100%;background:#111 repeating-conic-gradient(#1b1b1b 0% 25%, #141414 0% 50%) 0/24px 24px}}
  .wrap{{position:fixed;inset:0;display:flex;align-items:center;justify-content:center;padding:12px;box-sizing:border-box}}
  img{{max-width:100%;max-height:100%;object-fit:contain;image-rendering:auto;box-shadow:0 2px 24px rgba(0,0,0,.5);border-radius:6px}}
</style></head>
<body><div class="wrap"><img src="data:{};base64,{}" alt="generated image"></div></body></html>"#,
            image.mime_type, image.base64
        );
        // Six random bytes, as twelve hex digits.
        let mut wide = [0_u8; 8];
        if let Err(e) = getrandom::fill(&mut wide[2..]) {
            return Outcome::failed(&e);
        }
        let name = format!("{:012x}", u64::from_be_bytes(wide));
        let dir = match self.workspace.current() {
            Ok(current) => current.join(".omp").join("images"),
            Err(e) => return Outcome::failed(&e),
        };
        let path = dir.join(format!("img_{name}.html"));
        match std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, html)) {
            Ok(()) => Outcome::data(&json!({ "path": path.to_string_lossy() })),
            Err(e) => Outcome::failed(&e),
        }
    }
}

impl Local for PreviewFiles {
    fn group(&self) -> &'static str {
        "preview-files"
    }

    /// The two writes answer only `POST`; anything else is the TypeScript engine's to refuse.
    fn takes(&self, asked: &Asked<'_>) -> bool {
        asked.method == "POST"
            || !matches!(
                asked.path,
                "/api/preview/image" | "/api/preview/electron-launch"
            )
    }

    fn needs_workspace(&self) -> bool {
        true
    }

    /// An `<iframe src>` cannot set a header.
    fn query_token(&self, asked: &Asked<'_>) -> bool {
        asked.path == SERVE
    }

    /// A request with a frame ticket has no token: the TypeScript engine checks the ticket.
    fn agent_route(&self, asked: &Asked<'_>) -> bool {
        asked.path == SERVE && asked.param("k").is_some()
    }

    fn answer_agent(&self, _asked: &Asked<'_>, _sent: &HeaderMap, _body: &[u8]) -> Outcome {
        Outcome::Pass
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        let path = asked.param("path").unwrap_or_default();
        let target = js_trim(&path);
        match asked.path {
            SERVE => frame::serve(target, &self.ask_images),
            "/api/preview/file" => Outcome::json(&read(target)),
            "/api/preview/probe" => {
                let server = target.get(..8).unwrap_or(target).to_ascii_lowercase();
                if asked.param("remote").as_deref() == Some("1")
                    && (server.starts_with("http://") || server.starts_with("https://"))
                {
                    probe_server(target).map_or(Outcome::Pass, |data| Outcome::data(&data))
                } else {
                    Outcome::data(&probe_file(target))
                }
            }
            "/api/preview/electron-detect" => Outcome::data(&self.electron_detect(target)),
            "/api/preview/electron-launch" => match body_json(body) {
                Ok(Value::Null) => Outcome::failed(&"the body is null"),
                Ok(body) => {
                    let path = js_string(body.get("path"));
                    Outcome::data(&self.electron_launch(js_trim(&path)))
                }
                Err(refused) => refused,
            },
            "/api/preview/image" => match body_json(body) {
                Ok(Value::Null) => Outcome::failed(&"the body is null"),
                Ok(body) => self.image(&body),
                Err(refused) => refused,
            },
            _ => Outcome::error(hyper::StatusCode::NOT_FOUND, "not found"),
        }
    }
}
