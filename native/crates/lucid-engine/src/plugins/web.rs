// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The web kind: a plugin's pages on a loopback origin of their own (the `Bun.serve` of
//! `desktop/plugins/runtime.ts`), with the same headers, content types, policy and path rules. Unlike
//! `resolveWebFile`, a link that leads out of the web root is not served.

use std::convert::Infallible;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use http_body_util::{Either, Full};
use hyper::body::{Bytes, Incoming};
use hyper::header::{
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_SECURITY_POLICY,
    CONTENT_TYPE, HeaderValue, RANGE, REFERRER_POLICY, X_CONTENT_TYPE_OPTIONS,
};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode, Uri};
use hyper_util::rt::TokioIo;
use lucid_skills::plugins::manifest::{Csp, safe_rel_path};
use tokio::net::TcpListener;
use tokio::task::{JoinHandle, JoinSet};
use url::Url;

use crate::file_body::{Pieces, Slice};

/// The web kind's policy: everything from its own origin, no inline script or eval, framed only by the loopback
/// app, widened only by the manifest's https origins for images, media and connections.
pub fn web_csp(csp: &Csp) -> String {
    let extra = |origins: &[String]| {
        let spaced = origins.iter().flat_map(|origin| [" ", origin]);
        spaced.collect::<String>()
    };
    [
        "default-src 'self'".to_owned(),
        "script-src 'self'".to_owned(),
        "style-src 'self' 'unsafe-inline'".to_owned(),
        format!("img-src 'self' data: blob:{}", extra(&csp.img_src)),
        format!("media-src 'self' data: blob:{}", extra(&csp.media_src)),
        "font-src 'self' data:".to_owned(),
        format!("connect-src 'self'{}", extra(&csp.connect_src)),
        "worker-src 'self' blob:".to_owned(),
        "object-src 'none'".to_owned(),
        "base-uri 'self'".to_owned(),
        "form-action 'self'".to_owned(),
        "frame-ancestors http://localhost:* http://127.0.0.1:*".to_owned(),
    ]
    .join("; ")
}

/// Node's `extname` of a safe relative path, with its dot, or "".
fn extension(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    match name.rfind('.') {
        Some(at) if at > 0 => name.get(at..).unwrap_or_default(),
        _ => "",
    }
}

/// The content type of a file, by its extension.
pub fn content_type(path: &str) -> &'static str {
    match extension(path).to_ascii_lowercase().as_str() {
        ".html" | ".htm" => "text/html; charset=utf-8",
        ".js" | ".mjs" | ".cjs" => "text/javascript; charset=utf-8",
        ".css" => "text/css; charset=utf-8",
        ".json" | ".map" => "application/json; charset=utf-8",
        ".txt" => "text/plain; charset=utf-8",
        ".svg" => "image/svg+xml",
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".gif" => "image/gif",
        ".webp" => "image/webp",
        ".ico" => "image/x-icon",
        ".woff" => "font/woff",
        ".woff2" => "font/woff2",
        ".ttf" => "font/ttf",
        ".mp3" => "audio/mpeg",
        ".m4a" => "audio/mp4",
        ".wav" => "audio/wav",
        ".ogg" => "audio/ogg",
        ".mp4" => "video/mp4",
        ".webm" => "video/webm",
        ".wasm" => "application/wasm",
        ".pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// `decodeURIComponent`: `None` where it would throw.
fn decode_component(text: &str) -> Option<String> {
    let hex = |b: Option<u8>| {
        char::from(b?)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    };
    let mut bytes = text.bytes();
    let mut out = Vec::with_capacity(text.len());
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let mut escape = || Some(hex(bytes.next())? * 16 + hex(bytes.next())?);
        let first = escape()?;
        let more = match first {
            0x00..=0x7f => 0,
            0xc2..=0xdf => 1,
            0xe0..=0xef => 2,
            0xf0..=0xf4 => 3,
            _ => return None,
        };
        let mut sequence = vec![first];
        for _ in 0..more {
            // The rest of a character has to be written as escapes too.
            if bytes.next()? != b'%' {
                return None;
            }
            sequence.push(hex(bytes.next())? * 16 + hex(bytes.next())?);
        }
        std::str::from_utf8(&sequence).ok()?;
        out.extend(sequence);
    }
    String::from_utf8(out).ok()
}

/// `file` with its links resolved, when it then lies in the web root and the web root in the package.
fn inside(package: &Path, web_root: &Path, file: &Path) -> Option<PathBuf> {
    let package = std::fs::canonicalize(package).ok()?;
    let root = std::fs::canonicalize(web_root).ok()?;
    let file = std::fs::canonicalize(file).ok()?;
    (root.starts_with(&package) && file.starts_with(&root) && file.is_file()).then_some(file)
}

/// The file below `web_root` that a request path names, or `None`: no such file, a path that is not a safe
/// relative one, or a link out of `web_root` (or a `web_root` that leads out of `package`). An extension-less
/// path that is no file serves `index`. The answer has its links resolved.
pub fn resolve_web_file(
    package: &Path,
    web_root: &Path,
    index: &str,
    pathname: &str,
) -> Option<PathBuf> {
    let mut rel = decode_component(pathname)?
        .trim_start_matches('/')
        .to_owned();
    if rel.is_empty() || rel.ends_with('/') {
        rel.push_str(index);
    }
    if !safe_rel_path(&rel) {
        return None;
    }
    let file = web_root.join(&rel);
    if file.is_file() {
        return inside(package, web_root, &file);
    }
    if extension(&rel).is_empty() {
        return inside(package, web_root, &web_root.join(index));
    }
    None
}

/// What one plugin's server serves.
#[derive(Debug, Clone)]
pub struct Site {
    /// The installed package.
    pub package: PathBuf,
    /// The served folder in it.
    pub root: PathBuf,
    /// The first page, below `root`.
    pub index: String,
    /// The `content-security-policy` of every file.
    pub csp: String,
}

type Reply = Response<Either<Full<Bytes>, Pieces>>;

/// The request's path as `new URL(req.url).pathname` has it: dot segments resolved, also written as `%2e`.
fn pathname(uri: &Uri) -> Option<String> {
    let raw = uri.path_and_query()?.as_str();
    let url = Url::parse(&format!("http://localhost{raw}")).ok()?;
    Some(url.path().to_owned())
}

fn empty() -> Either<Full<Bytes>, Pieces> {
    Either::Left(Full::default())
}

fn words(status: StatusCode, text: &'static str) -> Reply {
    let mut reply = Response::new(Either::Left(Full::new(Bytes::from_static(text.as_bytes()))));
    *reply.status_mut() = status;
    let plain = HeaderValue::from_static("text/plain;charset=utf-8");
    reply.headers_mut().insert(CONTENT_TYPE, plain);
    reply
}

/// The headers every file and every "not found" carries.
fn guard(mut reply: Reply, site: &Site) -> Reply {
    let headers = reply.headers_mut();
    if let Ok(csp) = HeaderValue::from_str(&site.csp) {
        headers.insert(CONTENT_SECURITY_POLICY, csp);
    }
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    reply
}

/// What a `Range` header asks of a file.
#[derive(Debug, Clone, Copy)]
enum Part {
    /// The whole file: no header, or no single byte range.
    Whole,
    /// These bytes, both ends included.
    Span(u64, u64),
    /// Nothing of it can be served.
    Nothing,
}

/// The part of a file of `len` bytes that a `Range` header asks for, as Bun reads it.
fn range(header: &str, len: u64) -> Part {
    let value = header.trim();
    let Some((unit, spec)) = value.split_at_checked(6) else {
        return Part::Whole;
    };
    let Some((from, to)) = spec.trim().split_once('-') else {
        return Part::Whole;
    };
    if !unit.eq_ignore_ascii_case("bytes=") {
        return Part::Whole;
    }
    let number = |n: &str| {
        (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .then(|| n.parse::<u64>().unwrap_or(u64::MAX))
    };
    // From `from` to `to`, as far as the file goes.
    let span = |from: u64, to: u64| match len.checked_sub(1) {
        Some(last) if from <= last => Part::Span(from, to.min(last)),
        _ => Part::Nothing,
    };
    match (number(from), number(to)) {
        // The last `n` bytes.
        (None, Some(0)) if from.is_empty() => Part::Nothing,
        (None, Some(n)) if from.is_empty() => span(len.saturating_sub(n), u64::MAX),
        (Some(from), None) if to.is_empty() => span(from, u64::MAX),
        (Some(from), Some(to)) if from <= to => span(from, to),
        _ => Part::Whole,
    }
}

fn number_header(reply: &mut Reply, name: hyper::header::HeaderName, value: u64) {
    reply.headers_mut().insert(name, HeaderValue::from(value));
}

/// The answer with the file at `path`.
async fn file(site: &Site, request: &Request<Incoming>, path: PathBuf) -> Option<Reply> {
    let len = tokio::fs::metadata(&path).await.ok()?.len();
    let head = request.method() == Method::HEAD;
    let asked = request.headers().get(RANGE).filter(|_| !head);
    let asked = asked.and_then(|v| v.to_str().ok());
    let part = asked.map_or(Part::Whole, |v| range(v, len));
    let kind = content_type(&path.to_string_lossy());
    let (status, from, count) = match part {
        Part::Whole => (StatusCode::OK, 0, len),
        Part::Span(from, to) => (StatusCode::PARTIAL_CONTENT, from, to - from + 1),
        Part::Nothing => (StatusCode::RANGE_NOT_SATISFIABLE, 0, 0),
    };
    let body = if head || count == 0 {
        empty()
    } else {
        let slice = Slice {
            path,
            from,
            len: count,
        };
        Either::Right(Pieces::open(slice).await.ok()?)
    };
    let mut reply = Response::new(body);
    *reply.status_mut() = status;
    number_header(&mut reply, CONTENT_LENGTH, count);
    let span = match part {
        Part::Whole => None,
        Part::Span(from, to) => Some(format!("bytes {from}-{to}/{len}")),
        Part::Nothing => Some(format!("bytes */{len}")),
    };
    if let Some(span) = span {
        if let Ok(span) = HeaderValue::from_str(&span) {
            reply.headers_mut().insert(CONTENT_RANGE, span);
        }
        let bytes = HeaderValue::from_static("bytes");
        reply.headers_mut().insert(ACCEPT_RANGES, bytes);
    }
    let kind = HeaderValue::from_static(kind);
    reply.headers_mut().insert(CONTENT_TYPE, kind);
    Some(guard(reply, site))
}

async fn answer(site: Arc<Site>, request: Request<Incoming>) -> Result<Reply, Infallible> {
    if request.method() != Method::GET && request.method() != Method::HEAD {
        return Ok(words(StatusCode::METHOD_NOT_ALLOWED, "method not allowed"));
    }
    let found = pathname(request.uri())
        .and_then(|path| resolve_web_file(&site.package, &site.root, &site.index, &path));
    if let Some(path) = found
        && let Some(reply) = file(&site, &request, path).await
    {
        return Ok(reply);
    }
    Ok(guard(words(StatusCode::NOT_FOUND, "not found"), &site))
}

/// A plugin's running server. Dropping it ends it and its connections.
#[derive(Debug)]
pub struct WebServer(JoinHandle<()>);

impl Drop for WebServer {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl WebServer {
    /// Serves `site` on `listener` from a task of the runtime.
    ///
    /// # Errors
    ///
    /// The runtime does not take the listener.
    pub fn serve(listener: std::net::TcpListener, site: Site) -> io::Result<Self> {
        listener.set_nonblocking(true)?;
        let listener = TcpListener::from_std(listener)?;
        let site = Arc::new(site);
        Ok(Self(tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => match accepted {
                        Ok((stream, _)) => {
                            let site = Arc::clone(&site);
                            let service = service_fn(move |request| answer(Arc::clone(&site), request));
                            connections.spawn(async move {
                                // A client that goes away mid-reply is no event.
                                let _ = hyper::server::conn::http1::Builder::new()
                                    .serve_connection(TokioIo::new(stream), service)
                                    .await;
                            });
                        }
                        // Out of descriptors, say: try again shortly instead of spinning.
                        Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                    },
                    Some(_) = connections.join_next() => {}
                }
            }
        })))
    }

    /// Ends it and waits until its port is let go.
    pub async fn stop(mut self) {
        self.0.abort();
        // Cancelled is the expected end.
        let _ = (&mut self.0).await;
    }
}
