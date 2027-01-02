// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `chat-files`: a file link of the chat and the player's bytes of a media file, as
//! `desktop/chat_link.ts` and its handlers in `desktop/dev.ts` do. The engine chooses the folder a link is read in
//! (the workspace, or the agent's), never the link. A file outside that folder is only proposed, and only as media.

use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};

use hyper::StatusCode;
use lucid_session::util::js_trim;
use lucid_workspace::agent_folder::real_path;
use lucid_workspace::decode_uri_component;
use serde_json::{Value, json};
use url::Url;

use crate::file_body::Slice;
use crate::local::{Asked, Asker, Local, Outcome, body_json, js_string};
use crate::preview_files::{kind_cap, kind_of};
use crate::workspace::Workspace;

const NO_WORKSPACE: &str = "This chat has no active workspace.";
const INVALID: &str = "Choose a file inside this chat's workspace.";
const NOT_A_FILE: &str = "That path is not a file.";
const TOO_LARGE: &str = "That file is too large to preview.";
const NOT_FOUND: &str = "File not found or unreadable in this workspace.";

/// What a link of the chat names.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the three answers of `ChatLink`")]
pub enum Link {
    /// A file in the folder.
    File {
        /// Its real path.
        path: String,
        /// Whether the panel can show it.
        preview: bool,
    },
    /// A media file, in the folder or outside it.
    Media {
        /// Its path.
        path: String,
        /// Its media type.
        media: &'static str,
        /// Whether it lies outside the folder.
        outside: bool,
    },
    /// Why there is none.
    Refused(&'static str),
}

impl Link {
    fn value(&self) -> Value {
        match self {
            Self::File { path, preview } => json!({ "path": path, "preview": preview }),
            Self::Media {
                path,
                media,
                outside,
            } => json!({ "path": path, "media": media, "outside": outside }),
            Self::Refused(why) => json!({ "error": why }),
        }
    }
}

/// The type of a media file by its extension.
fn media_type(path: &Path) -> Option<&'static str> {
    let extension = path.extension().and_then(OsStr::to_str)?;
    Some(match extension.to_ascii_lowercase().as_str() {
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        _ => return None,
    })
}

/// `path.resolve` of an absolute `path`: `.` and `..` taken by their text.
fn normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Whether `path` lies under `root`, and is not `root` itself. Windows compares names without their case.
fn inside(root: &Path, path: &Path) -> bool {
    let mut parts = path.components();
    let under = root.components().all(|a| {
        parts.next().is_some_and(|b| {
            if cfg!(windows) {
                a.as_os_str().to_string_lossy().to_lowercase()
                    == b.as_os_str().to_string_lossy().to_lowercase()
            } else {
                a == b
            }
        })
    });
    under && parts.next().is_some()
}

/// The name a link gives, decoded, or `None` for one that is not followed.
fn named(href: &str) -> Option<String> {
    // Split before decoding, so that an encoded `#` in a file name stays part of the name.
    let raw = js_trim(href).split(['?', '#']).next().unwrap_or_default();
    // `file%3a` and `c%3a` are `file:` and `c:`.
    let colon = raw.to_ascii_lowercase().find("%3a").filter(|&at| {
        let head = &raw[..at];
        head.eq_ignore_ascii_case("file")
            || (head.len() == 1 && head.bytes().all(|b| b.is_ascii_alphabetic()))
    });
    let raw = colon.map_or_else(
        || raw.to_owned(),
        |at| format!("{}:{}", &raw[..at], &raw[at + 3..]),
    );
    let is_address = raw
        .get(..7)
        .is_some_and(|h| h.eq_ignore_ascii_case("file://"));
    let name = if is_address {
        file_url_path(&raw)?
    } else {
        decode_uri_component(&raw)?
    };
    let name = name.replace('\\', "/");
    let hidden = |c: char| {
        c < '\u{20}'
            || ('\u{202a}'..='\u{202e}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c)
    };
    let after_drive = match name.as_bytes() {
        [d, b':', b'/', ..] if d.is_ascii_alphabetic() => &name[3..],
        _ => &name,
    };
    if name.is_empty() || name.starts_with("//") || name.chars().any(hidden) {
        return None;
    }
    (!after_drive.contains(':')).then_some(name)
}

/// `fileURLToPath`.
fn file_url_path(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    let path = url.path();
    let lower = path.to_ascii_lowercase();
    if lower.contains("%2f") || (cfg!(windows) && lower.contains("%5c")) {
        return None;
    }
    let decoded = decode_uri_component(path)?;
    let host = url
        .host_str()
        .filter(|h| !h.is_empty() && *h != "localhost");
    if cfg!(windows) {
        if let Some(host) = host {
            return Some(format!("//{host}{decoded}"));
        }
        // A drive is required.
        match decoded.as_bytes() {
            [b'/', d, b':', ..] if d.is_ascii_alphabetic() => Some(decoded[1..].to_owned()),
            _ => None,
        }
    } else {
        host.is_none().then_some(decoded)
    }
}

/// `resolveChatLink(root, href)`.
#[must_use]
pub fn resolve(root: Option<&str>, href: &str) -> Link {
    let Some(root) = root.map(Path::new).filter(|r| r.is_absolute()) else {
        return Link::Refused(NO_WORKSPACE);
    };
    let Some(name) = named(href) else {
        return Link::Refused(INVALID);
    };
    let root = normalized(root);
    let path = normalized(&root.join(&name));
    if !inside(&root, &path) {
        // Only an explicit local media file can be proposed. Nothing of it is looked at here.
        let absolute = if cfg!(windows) {
            matches!(name.as_bytes(), [d, b':', b'/', ..] if d.is_ascii_alphabetic())
        } else {
            name.starts_with('/')
        };
        return match (media_type(&path), path.to_str()) {
            (Some(media), Some(text)) if absolute && !name.split('/').any(|p| p == "..") => {
                Link::Media {
                    path: text.to_owned(),
                    media,
                    outside: true,
                }
            }
            _ => Link::Refused(INVALID),
        };
    }
    let (Some(base), Some(file)) = (
        root.to_str().and_then(|r| real_path(r).ok()),
        path.to_str().and_then(|p| real_path(p).ok()),
    ) else {
        return Link::Refused(NOT_FOUND);
    };
    if !inside(Path::new(&base), Path::new(&file)) {
        return Link::Refused(INVALID);
    }
    let Ok(info) = fs::metadata(&file) else {
        return Link::Refused(NOT_FOUND);
    };
    if !info.is_file() {
        return Link::Refused(NOT_A_FILE);
    }
    if let Some(media) = media_type(Path::new(&file)) {
        return Link::Media {
            path: file,
            media,
            outside: false,
        };
    }
    let cap = kind_of(&file).map(kind_cap);
    if cap.is_some_and(|cap| info.len() > cap) {
        return Link::Refused(TOO_LARGE);
    }
    Link::File {
        preview: cap.is_some(),
        path: file,
    }
}

/// `bytes=a-b` as the handler reads it: the first and last byte, or `None` for a range that cannot be served.
fn range_of(range: &str, size: u64) -> Option<(u64, u64)> {
    let (start, end) = range.strip_prefix("bytes=")?.split_once('-')?;
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !digits(start) || !digits(end) {
        return None;
    }
    let number = |s: &str| {
        s.parse::<u64>()
            .unwrap_or(if s.is_empty() { 0 } else { u64::MAX })
    };
    let last = size.checked_sub(1)?;
    let from = if start.is_empty() {
        size.saturating_sub(number(end))
    } else {
        number(start)
    };
    let to = if !start.is_empty() && !end.is_empty() {
        last.min(number(end))
    } else {
        last
    };
    (from <= to).then_some((from, to))
}

fn empty(status: StatusCode, headers: Vec<(&'static str, String)>) -> Outcome {
    Outcome::Raw {
        status,
        headers,
        body: None,
    }
}

/// `chatMediaResponse(root, url, range)`: the link is checked again at each request, and an outside file must be the
/// very path the user was shown, not one a link leads to.
fn media(root: Option<&str>, asked: &Asked<'_>) -> Outcome {
    let href = asked.param("href").unwrap_or_default();
    let Link::Media {
        path,
        media,
        outside,
    } = resolve(root, &href)
    else {
        return empty(StatusCode::FORBIDDEN, Vec::new());
    };
    if asked.param("path").as_deref() != Some(&path)
        || (outside && asked.param("outside").as_deref() != Some("yes"))
    {
        return empty(StatusCode::FORBIDDEN, Vec::new());
    }
    if outside {
        // `realpath` throws for a file that is not there; `real_path` does not.
        let Ok(real) = fs::metadata(&path).and_then(|_| real_path(&path)) else {
            return empty(StatusCode::NOT_FOUND, Vec::new());
        };
        if !same_path(&real, &path) || !Path::new(&path).is_file() {
            return empty(StatusCode::FORBIDDEN, Vec::new());
        }
    }
    let Ok(size) = fs::metadata(&path).map(|m| m.len()) else {
        return empty(StatusCode::NOT_FOUND, Vec::new());
    };
    let mut headers = vec![
        ("content-type", media.to_owned()),
        ("accept-ranges", "bytes".to_owned()),
        ("cache-control", "no-store".to_owned()),
        ("x-content-type-options", "nosniff".to_owned()),
        ("content-security-policy", "sandbox".to_owned()),
    ];
    let (status, from, len) = match asked.range {
        None => (StatusCode::OK, 0, size),
        Some(range) => {
            let Some((from, to)) = range_of(range, size) else {
                return empty(
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    vec![("content-range", format!("bytes */{size}"))],
                );
            };
            headers.push(("content-range", format!("bytes {from}-{to}/{size}")));
            (StatusCode::PARTIAL_CONTENT, from, to - from + 1)
        }
    };
    Outcome::Raw {
        status,
        headers,
        body: Some(Slice {
            path: PathBuf::from(path),
            from,
            len,
        }),
    }
}

/// `relative(a, b) === ""`.
fn same_path(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.to_lowercase() == b.to_lowercase()
    } else {
        a == b
    }
}

/// The chat's file links for one user.
#[derive(Debug)]
pub struct ChatFiles {
    workspace: Workspace,
    asker: Asker,
}

impl ChatFiles {
    /// `folder` is the TypeScript engine's and `settings` the settings file.
    #[must_use]
    pub fn new(home: &Path, folder: &Path, settings: PathBuf) -> Self {
        Self {
            workspace: Workspace::new(home.to_path_buf(), folder.to_path_buf(), settings),
            asker: Asker::default(),
        }
    }

    /// The folder a link is read in: the workspace, or that of the agent `lane`. A closed agent never falls back to
    /// the workspace's copy of the file.
    fn root(&self, lane: Option<&Value>) -> Result<Option<String>, Outcome> {
        let Some(lane) = lane else {
            let current = self.workspace.current().map_err(|e| Outcome::failed(&e))?;
            return Ok(current.to_str().map(str::to_owned));
        };
        let answer: Option<Value> = self
            .asker
            .get("/api/fleet/status")
            .filter(|(status, _)| *status == StatusCode::OK)
            .and_then(|(_, body)| lucid_base::json::from_slice(&body).ok());
        let Some(lanes) = answer.as_ref().and_then(|a| a["data"]["lanes"].as_array()) else {
            return Err(Outcome::failed(&"the engine did not list its agents"));
        };
        // As the TypeScript's `sessionsView`: a stopped agent has no folder to read in.
        Ok(lanes
            .iter()
            .find(|l| &l["id"] == lane && l["status"] != "stopped")
            .and_then(|l| l["cwd"].as_str())
            .map(str::to_owned))
    }
}

impl Local for ChatFiles {
    fn group(&self) -> &'static str {
        "chat-files"
    }

    fn needs_workspace(&self) -> bool {
        true
    }

    fn asker(&self) -> Option<&Asker> {
        Some(&self.asker)
    }

    /// A player's `src` cannot set a header.
    fn query_token(&self, asked: &Asked<'_>) -> bool {
        asked.path == "/api/chat/media"
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        match (asked.method, asked.path) {
            ("GET", "/api/chat/media") => {
                let lane = asked.param("laneId").map(Value::String);
                match self.root(lane.as_ref()) {
                    Ok(root) => media(root.as_deref(), asked),
                    Err(outcome) => outcome,
                }
            }
            ("POST", "/api/chat/file-link") => {
                let answered = body_json(body).and_then(|body| {
                    let root = self.root(body.get("laneId"))?;
                    let link = resolve(root.as_deref(), &js_string(body.get("href")));
                    Ok(Outcome::data(&link.value()))
                });
                answered.unwrap_or_else(|outcome| outcome)
            }
            _ => empty(StatusCode::NOT_FOUND, Vec::new()),
        }
    }
}

#[cfg(test)]
mod differential;

#[cfg(test)]
mod tests {
    use hyper::body::Bytes;

    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_stopped_agent_has_no_folder() {
        let at = std::env::temp_dir();
        let files = ChatFiles::new(&at, &at, at.join("none.json"));
        files.asker.fill(Box::new(|_, _, _| {
            Box::pin(async {
                let lanes = br#"{"data":{"lanes":[{"id":"a","cwd":"/a","status":"idle"},{"id":"b","cwd":"/b","status":"stopped"}]}}"#;
                Ok((StatusCode::OK, Bytes::from_static(lanes)))
            })
        }));
        let asked = tokio::task::spawn_blocking(move || {
            ["a", "b"].map(|id| files.root(Some(&id.into())).ok().flatten())
        });
        assert_eq!(asked.await.expect("asked"), [Some("/a".to_owned()), None]);
    }
}
