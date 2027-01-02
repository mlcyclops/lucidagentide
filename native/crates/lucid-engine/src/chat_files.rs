// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `chat-files`: a file link of the chat and the player's bytes of a media file, as
//! `desktop/chat_link.ts` and its handlers in `desktop/dev.ts` do. The engine chooses the folder a link is read in
//! (the workspace, or the agent's), never the link. A file outside that folder is only proposed, as media or as a
//! document for the system's viewer.

use std::borrow::Cow;
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};

use hyper::StatusCode;
use lucid_base::exact_file::exact_file;
use lucid_policy::managed_config::{
    Policy, PolicySources, load_policy, managed_asksage_only, managed_workspace_roots,
};
use lucid_session::util::js_trim;
use lucid_workspace::agent_folder::real_path;
use lucid_workspace::decode_uri_component;
use serde_json::{Value, json};
use url::Url;

use crate::file_body::Slice;
use crate::local::{Asked, Asker, Local, Outcome, body_json, js_string, truthy};
use crate::preview_files::{kind_cap, kind_of};
use crate::workspace::Workspace;

const NO_WORKSPACE: &str = "This chat has no active workspace.";
const INVALID: &str = "Choose a file inside this chat's workspace.";
const NOT_A_FILE: &str = "That path is not a file.";
const TOO_LARGE: &str = "That file is too large to preview.";
const NOT_FOUND: &str = "File not found or unreadable in this workspace.";
const BLOCKED: &str = "Opening documents in another app is disabled by policy.";
const CHANGED: &str = "The requested file is missing, redirected or has changed.";

/// The documents the system's viewer may get.
const DOCUMENTS: [&str; 21] = [
    "pdf", "docx", "xlsx", "pptx", "odt", "ods", "odp", "rtf", "txt", "md", "csv", "tsv", "json",
    "html", "htm", "zip", "png", "jpg", "jpeg", "gif", "webp",
];

/// What a link of the chat names.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the answers of `ChatLink`")]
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
    /// A document for the system's viewer.
    Document {
        /// Its path, as the user reads it.
        path: String,
        /// Whether it lies outside the folder.
        outside: bool,
        /// Whether the user allowed this path, and it is the very file.
        confirmed: bool,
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
            Self::Document {
                path,
                outside,
                confirmed,
            } => {
                json!({ "path": path, "document": true, "outside": outside, "confirmed": confirmed })
            }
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

/// `validWindowsName`: whether Windows takes each part of `name` as it is written. It reads `aux.pdf` as a device and
/// `a.pdf:b` as a stream, and drops a dot or a space at the end.
fn valid_windows_name(name: &str) -> bool {
    let rest = match name.as_bytes() {
        [d, b':', b'/', ..] if d.is_ascii_alphabetic() => &name[3..],
        _ => name,
    };
    rest.split('/').all(|part| {
        let stem = part.split('.').next().unwrap_or_default();
        let stem = stem.to_ascii_lowercase();
        let port = stem.strip_prefix("com").or(stem.strip_prefix("lpt"));
        let device = matches!(&*stem, "con" | "prn" | "aux" | "nul")
            || port.is_some_and(|n| {
                matches!(n, "¹" | "²" | "³") || matches!(n.as_bytes(), [b'1'..=b'9'])
            });
        let changed =
            part.contains(['<', '>', ':', '"', '|', '?', '*']) || part.ends_with([' ', '.']);
        matches!(part, "." | "..") || !(device || changed)
    })
}

/// The `//host/share` a path lies in, in small letters.
fn share_of(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    let mut parts = path.strip_prefix("//")?.splitn(3, '/');
    let (host, share, _) = (parts.next()?, parts.next()?, parts.next()?);
    let named = !host.is_empty() && !host.starts_with(['?', '#', '.']) && !share.is_empty();
    (named && !host.contains(':') && !share.contains(':'))
        .then(|| format!("{host}/{share}").to_lowercase())
}

/// `sameChatShare`: a workspace on a NAS can link to its own share. No other one is contacted.
fn same_share(root: &str, name: &str) -> bool {
    let share = share_of(name);
    share.is_some() && share == share_of(root)
}

/// The name a link gives, decoded, or `None` for one that is not followed.
fn named(root: &str, href: &str) -> Option<String> {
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
    let decoded = decode_uri_component(&raw)?.replace('\\', "/");
    // Looked at here, since the address loses its `..` below.
    if is_address && decoded.split('/').any(|p| p == "..") {
        return None;
    }
    let hidden = |c: char| {
        c < '\u{20}'
            || c == '\u{7f}'
            || ('\u{202a}'..='\u{202e}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c)
    };
    if decoded.chars().any(hidden) {
        return None;
    }
    let name = if is_address {
        file_url_path(&raw)?.replace('\\', "/")
    } else {
        decoded
    };
    let share = name.starts_with("//");
    let written = if cfg!(windows) {
        valid_windows_name(&name) && (!share || same_share(root, &name))
    } else {
        !name.contains(':') && !share
    };
    (!name.is_empty() && written).then_some(name)
}

/// What the user allowed, and whether the system's viewer may be used at all.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Viewer<'a> {
    /// The path the user read and allowed.
    confirmed: Option<&'a str>,
    /// Whether the organization or this chat forbids it.
    blocked: bool,
}

/// The document at `path`, which lies in the folder `inside` or outside the chat's. An outside one is not looked at
/// before the user allowed it.
fn document(inside: Option<&Path>, path: &Path, viewer: Viewer<'_>) -> Link {
    if viewer.blocked {
        return Link::Refused(BLOCKED);
    }
    // The workspace itself may have a short Windows name (`RUNNER~1`) or be a link. Only that much is resolved before
    // the path is shown, never a link further on.
    let shown = if let Some(root) = inside {
        let rest: PathBuf = path.components().skip(root.components().count()).collect();
        let real = root.to_str().filter(|_| root.exists());
        let real = real.and_then(|r| real_path(r).ok());
        real.and_then(|r| Path::new(&r).join(rest).to_str().map(str::to_owned))
    } else {
        path.to_str().map(str::to_owned)
    };
    let Some(path) = shown else {
        return Link::Refused(INVALID);
    };
    let confirmed = match viewer.confirmed {
        None => false,
        Some(allowed) if allowed != path => return Link::Refused(CHANGED),
        Some(_) => match exact_file(Path::new(&path)) {
            Some(true) => true,
            Some(false) => return Link::Refused(CHANGED),
            None => return Link::Refused(INVALID),
        },
    };
    Link::Document {
        path,
        outside: inside.is_none(),
        confirmed,
    }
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

/// `resolveChatLink(root, href, options)`. `viewer` is asked only about a document for the system's viewer.
#[must_use]
pub(crate) fn resolve<'a>(
    root: Option<&str>,
    href: &str,
    viewer: impl FnOnce() -> Viewer<'a>,
) -> Link {
    let Some(root) = root.filter(|r| Path::new(r).is_absolute()) else {
        return Link::Refused(NO_WORKSPACE);
    };
    let Some(name) = named(root, href) else {
        return Link::Refused(INVALID);
    };
    let root = normalized(Path::new(root));
    // The user reads this path, so it is written as the system writes it.
    let native = if cfg!(windows) {
        Cow::Owned(name.replace('/', "\\"))
    } else {
        Cow::Borrowed(&*name)
    };
    let path = normalized(&root.join(&*native));
    let extension = path.extension().and_then(OsStr::to_str).unwrap_or_default();
    let is_document = DOCUMENTS.iter().any(|d| d.eq_ignore_ascii_case(extension));
    if !inside(&root, &path) {
        // Only an explicit file can be proposed. Nothing of it is looked at here.
        let share = name.starts_with("//");
        let absolute = if cfg!(windows) {
            share || matches!(name.as_bytes(), [d, b':', b'/', ..] if d.is_ascii_alphabetic())
        } else {
            name.starts_with('/')
        };
        if !absolute || name.split('/').any(|p| p == "..") {
            return Link::Refused(INVALID);
        }
        return match (media_type(&path).filter(|_| !share), path.to_str()) {
            (Some(media), Some(text)) => Link::Media {
                path: text.to_owned(),
                media,
                outside: true,
            },
            _ if is_document => document(None, &path, viewer()),
            _ => Link::Refused(INVALID),
        };
    }
    // An office file or an archive needs a viewer too, not the text editor.
    if is_document && path.to_str().and_then(kind_of).is_none() {
        return document(Some(&root), &path, viewer());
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
    } = resolve(root, &href, || Viewer {
        confirmed: None,
        blocked: true,
    })
    else {
        return empty(StatusCode::FORBIDDEN, Vec::new());
    };
    if asked.param("path").as_deref() != Some(&path)
        || (outside && asked.param("outside").as_deref() != Some("yes"))
    {
        return empty(StatusCode::FORBIDDEN, Vec::new());
    }
    if outside {
        match exact_file(Path::new(&path)) {
            Some(true) => {}
            Some(false) => return empty(StatusCode::FORBIDDEN, Vec::new()),
            None => return empty(StatusCode::NOT_FOUND, Vec::new()),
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

/// The chat's file links for one user.
#[derive(Debug)]
pub struct ChatFiles {
    workspace: Workspace,
    policy: PolicySources,
    asker: Asker,
}

impl ChatFiles {
    /// `folder` is the TypeScript engine's and `settings` the settings file.
    #[must_use]
    pub fn new(home: &Path, folder: &Path, settings: PathBuf, policy: PolicySources) -> Self {
        Self {
            policy,
            workspace: Workspace::new(home.to_path_buf(), folder.to_path_buf(), settings),
            asker: Asker::default(),
        }
    }

    /// Whether no document may go to the system's viewer: the organization limits the folders, locks the app down or has
    /// a policy that cannot be read, or this chat holds CUI. In doubt it is so.
    fn viewer_blocked(&self) -> bool {
        let policy = load_policy(&self.policy).policy;
        if matches!(policy, Policy::Unusable { .. })
            || managed_workspace_roots(policy.config()).is_some()
            || managed_asksage_only(policy.config())
        {
            return true;
        }
        let Ok(settings) = self.workspace.settings() else {
            return true;
        };
        if truthy(settings.get("asksageOnly")) || truthy(settings.get("govconCui")) {
            return true;
        }
        // `chatSessionBlocksDocuments`: this chat is marked as one for CUI. Without a mark of any chat nobody is asked.
        let modes = settings.get("sessionModes").and_then(Value::as_object);
        let Some(modes) = modes.filter(|m| m.values().any(|mode| mode != "search")) else {
            return false;
        };
        let busy: Option<Value> = self
            .asker
            .get("/api/session/busy")
            .filter(|(status, _)| *status == StatusCode::OK)
            .and_then(|(_, body)| serde_json::from_slice(&body).ok());
        busy.is_none_or(|busy| {
            let session = busy["data"]["sessionId"].as_str().unwrap_or_default();
            modes.get(session).is_some_and(|mode| mode != "search")
        })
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
            .and_then(|(_, body)| serde_json::from_slice(&body).ok());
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
                    let link = resolve(root.as_deref(), &js_string(body.get("href")), || Viewer {
                        confirmed: body.get("confirmedPath").and_then(Value::as_str),
                        blocked: self.viewer_blocked(),
                    });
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
    use lucid_policy::managed_config::GroupPolicy;

    use super::*;

    fn files(at: &Path) -> ChatFiles {
        ChatFiles::new(at, at, at.join("none.json"), policy(at))
    }

    /// Only the policy file in `at`, if there is one.
    fn policy(at: &Path) -> PolicySources {
        PolicySources {
            variable: Some(at.join("policy.json")).filter(|p| p.exists()),
            machine: at.join("no-machine.json"),
            registry: GroupPolicy::Absent,
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_document_opens_in_no_other_app_under_a_policy_or_in_a_cui_chat() {
        let none = None;
        let managed = r#"{"models":{"asksageOnly":true}}"#;
        for (name, settings, policy_file, session, blocked) in [
            ("plain", "{}", none, Some("a"), false),
            ("lockdown", r#"{"asksageOnly":true}"#, none, Some("a"), true),
            ("profile", r#"{"govconCui":true}"#, none, Some("a"), true),
            (
                "marked",
                r#"{"sessionModes":{"a":"cui"}}"#,
                none,
                Some("a"),
                true,
            ),
            (
                "search",
                r#"{"sessionModes":{"a":"search","b":"cui"}}"#,
                none,
                Some("a"),
                false,
            ),
            (
                "other",
                r#"{"sessionModes":{"b":"cui"}}"#,
                none,
                Some("a"),
                false,
            ),
            (
                "unknown",
                r#"{"sessionModes":{"b":"cui"}}"#,
                none,
                None,
                true,
            ),
            (
                "roots",
                "{}",
                Some(r#"{"workspaceRoots":["/a"]}"#),
                Some("a"),
                true,
            ),
            ("managed", "{}", Some(managed), Some("a"), true),
            ("damaged", "{}", Some("{"), Some("a"), true),
        ] {
            let at =
                std::env::temp_dir().join(format!("lucid-viewer-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&at);
            fs::create_dir_all(&at).expect("made");
            fs::write(at.join("none.json"), settings).expect("written");
            if let Some(text) = policy_file {
                fs::write(at.join("policy.json"), text).expect("written");
            }
            let files = files(&at);
            files.asker.fill(Box::new(move |_, path, _| {
                assert_eq!(path, "/api/session/busy");
                Box::pin(async move {
                    let status = if session.is_some() {
                        StatusCode::OK
                    } else {
                        StatusCode::BAD_GATEWAY
                    };
                    let body = json!({ "ok": true, "data": { "sessionId": session } });
                    Ok((status, Bytes::from(body.to_string())))
                })
            }));
            let asked = tokio::task::spawn_blocking(move || files.viewer_blocked());
            assert_eq!(asked.await.expect("asked"), blocked, "{name}");
            let _ = fs::remove_dir_all(&at);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_stopped_agent_has_no_folder() {
        let at = std::env::temp_dir();
        let files = files(&at);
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
