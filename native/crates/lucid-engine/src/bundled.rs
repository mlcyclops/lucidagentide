// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `bundled`: files that ship with the app, answered by this program. The routes of `desktop/dev.ts` it
//! answers like that engine does: `/api/guides`, `/api/arcade/games`, `/vendor/monaco-worker.js` and
//! `/vendor/monaco/**`.
//!
//! What it does not do as the TypeScript engine does: no `Date` header, no `Range` answers (only media players ask for
//! a part of a file), and a request of the app for one of the two lists does not count as a sign that a window is open
//! (`desktop/job_wake.ts`; every other `/api/` request of the window still does).

use std::path::{MAIN_SEPARATOR, PathBuf};

use http_body_util::Full;
use hyper::body::Bytes;
use hyper::header::{self, HeaderValue};
use hyper::{Response, StatusCode};
use lucid_base::origin_guard::token_valid;
use lucid_base::path_guard::path_within;
use lucid_skills::guides_manifest::GUIDE_FILES;

/// The bundled games by id (`desktop/arcade_games.ts`), in its order.
const GAMES: [(&str, &str); 11] = [
    ("signal-garden", "signal-garden.html"),
    ("nebula-fusion", "nebula-fusion.html"),
    ("brick-brigade", "brick-brigade.html"),
    ("deck-guard", "deck-guard.html"),
    ("deck-guard-holiday", "deck-guard-holiday.html"),
    ("chimney-rush", "chimney-rush.html"),
    ("gobble-getaway", "gobble-getaway.html"),
    ("chroma-cadence", "chroma-cadence.html"),
    ("gravity-gambit", "gravity-gambit.html"),
    ("silent-fathom", "silent-fathom.html"),
    ("skyhook", "skyhook.html"),
];

/// The answers of the group `bundled`.
#[derive(Debug)]
pub struct Bundled {
    /// `desktop/` of the installed engine (`DESKTOP_DIR`).
    desktop: PathBuf,
    /// The UI token of this start.
    ui_token: String,
}

/// What of a request the group reads.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Asked<'a> {
    /// What [`crate::owners::engine_path`] gives.
    pub path: &'a str,
    pub query: Option<&'a str>,
    /// `x-lucid-token`, several values joined as `Headers.get` does.
    pub token: Option<&'a str>,
}

impl Bundled {
    /// `desktop` is the `desktop/` folder next to the engine, `ui_token` the UI token of this start.
    pub fn new(desktop: PathBuf, ui_token: String) -> Self {
        Self { desktop, ui_token }
    }

    /// The answer, or `None` for a path that is not of this group.
    pub(crate) async fn answer(&self, asked: Asked<'_>) -> Option<Response<Full<Bytes>>> {
        let list: Option<(&str, &[(&str, &str)])> = match asked.path {
            "/api/guides" => Some(("guides", GUIDE_FILES)),
            "/api/arcade/games" => Some(("games", &GAMES)),
            _ => None,
        };
        if let Some((folder, files)) = list {
            // Not one of the routes that take another token or a token in the query.
            if !token_valid(asked.token, &self.ui_token) {
                return Some(text(StatusCode::FORBIDDEN, "forbidden"));
            }
            return Some(self.list(folder, files).await);
        }
        if asked.path == "/vendor/monaco-worker.js" {
            return Some(self.worker(label(asked.query)).await);
        }
        let rest = asked.path.strip_prefix("/vendor/monaco/")?;
        Some(self.monaco_file(rest).await)
    }

    /// `{ ok: true, data: { id: absolute path } }` for each file of `files` that is in `renderer/<folder>`, in the
    /// manifest's order.
    async fn list(
        &self,
        folder: &str,
        files: &'static [(&'static str, &'static str)],
    ) -> Response<Full<Bytes>> {
        let folder = self.desktop.join("renderer").join(folder);
        let found = tokio::task::spawn_blocking(move || {
            files
                .iter()
                .map(|(id, file)| (*id, folder.join(file)))
                // `existsSync`: a folder of that name counts.
                .filter(|(_, path)| path.exists())
                .map(|(id, path)| (id, path.to_string_lossy().into_owned()))
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        let data: Vec<String> = found
            .iter()
            .map(|(id, path)| format!("{}:{}", quoted(id), quoted(path)))
            .collect();
        let body = format!(r#"{{"ok":true,"data":{{{}}}}}"#, data.join(","));
        respond(
            StatusCode::OK,
            "application/json; charset=utf-8",
            "no-store",
            body,
        )
    }

    /// A same-origin worker that loads Monaco's language worker for `label`.
    async fn worker(&self, label: String) -> Response<Full<Bytes>> {
        let key = match label.as_str() {
            "typescript" | "javascript" => "ts",
            "json" => "json",
            "css" | "scss" | "less" => "css",
            "html" | "handlebars" | "razor" => "html",
            _ => "editor",
        };
        let assets = self.monaco_base().join("assets");
        let asset = tokio::task::spawn_blocking(move || first_worker(&assets, key))
            .await
            .ok()
            .flatten();
        let body = match asset {
            Some(file) => format!(
                r#"self.MonacoEnvironment={{baseUrl:self.location.origin+"/vendor/monaco/"}};importScripts(self.location.origin+"/vendor/monaco/assets/{file}");"#
            ),
            None => "/* monaco worker asset not found */".to_owned(),
        };
        respond(
            StatusCode::OK,
            "text/javascript; charset=utf-8",
            "no-store",
            body,
        )
    }

    /// A file of Monaco's min build. `rest` is the path after `/vendor/monaco/`, still percent-encoded.
    async fn monaco_file(&self, rest: &str) -> Response<Full<Bytes>> {
        let base = self.monaco_base().to_string_lossy().into_owned();
        // `join(base, rest)`: an absolute `rest` stays below `base`.
        let Some(target) = path_within(&base, &format!("{base}{MAIN_SEPARATOR}{rest}")) else {
            return text(StatusCode::FORBIDDEN, "forbidden");
        };
        // `join` keeps a last `/`, and Bun finds no file under a name that ends in one.
        if rest.ends_with('/') {
            return text(StatusCode::NOT_FOUND, "not found");
        }
        let content_type = format!("{}; charset=utf-8", content_type(&target));
        let read = tokio::task::spawn_blocking(move || {
            // `Bun.file(..).exists()` is false for a folder.
            std::fs::metadata(&target)
                .ok()
                .filter(std::fs::Metadata::is_file)
                .and_then(|_| std::fs::read(&target).ok())
        });
        match read.await.ok().flatten() {
            Some(bytes) => respond(StatusCode::OK, &content_type, "max-age=86400", bytes),
            None => text(StatusCode::NOT_FOUND, "not found"),
        }
    }

    fn monaco_base(&self) -> PathBuf {
        self.desktop
            .join("node_modules")
            .join("monaco-editor")
            .join("min")
            .join("vs")
    }
}

/// `url.searchParams.get("label") ?? ""`.
fn label(query: Option<&str>) -> String {
    let pairs = url::form_urlencoded::parse(query.unwrap_or_default().as_bytes());
    pairs
        .into_iter()
        .find(|(name, _)| name == "label")
        .map(|(_, value)| value.into_owned())
        .unwrap_or_default()
}

/// The first file in `assets` that `^<key>\.worker-.*\.js$` matches, in byte order as Node lists a folder.
fn first_worker(assets: &std::path::Path, key: &str) -> Option<String> {
    let start = format!("{key}.worker-");
    let mut names: Vec<String> = std::fs::read_dir(assets)
        .ok()?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    names.sort_unstable();
    names.into_iter().find(|name| {
        name.strip_prefix(&start)
            .and_then(|n| n.strip_suffix(".js"))
            // `.` in a JavaScript pattern takes no line end.
            .is_some_and(|middle| !middle.contains(['\n', '\r', '\u{2028}', '\u{2029}']))
    })
}

/// `CT[ext] ?? "application/octet-stream"`, `ext` from the last `.` of the whole path on (the last character when
/// there is none).
fn content_type(target: &str) -> &'static str {
    let ext = match target.rfind('.') {
        Some(at) => &target[at..],
        None => target
            .char_indices()
            .next_back()
            .map_or("", |(at, _)| &target[at..]),
    };
    match ext {
        ".html" => "text/html",
        ".css" => "text/css",
        ".js" => "text/javascript",
        ".svg" => "image/svg+xml",
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".webp" => "image/webp",
        ".mp4" => "video/mp4",
        ".woff2" => "font/woff2",
        ".woff" => "font/woff",
        ".ttf" => "font/ttf",
        _ => "application/octet-stream",
    }
}

/// A JSON string as `JSON.stringify` writes it.
fn quoted(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

/// `new Response("...", { status })`.
fn text(status: StatusCode, body: &'static str) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(Bytes::from_static(body.as_bytes())));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain;charset=utf-8"),
    );
    response
}

fn respond(
    status: StatusCode,
    content_type: &str,
    cache: &'static str,
    body: impl Into<Bytes>,
) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(body.into()));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The front door resolves `..` before this; called directly, a path out of the folder is refused.
    #[tokio::test]
    async fn a_file_out_of_the_monaco_folder_is_forbidden() {
        let bundled = Bundled::new(std::env::temp_dir().join("no-desktop"), "t".to_owned());
        for path in [
            "/vendor/monaco/../../secret",
            "/vendor/monaco/..",
            "/vendor/monaco/a/../../x",
        ] {
            let asked = Asked {
                path,
                query: None,
                token: None,
            };
            let answer = bundled.answer(asked).await.expect("of the group");
            assert_eq!(answer.status(), StatusCode::FORBIDDEN, "{path}");
        }
    }

    #[test]
    fn the_type_comes_from_the_last_dot_of_the_whole_path() {
        assert_eq!(content_type("/a/b.js"), "text/javascript");
        assert_eq!(content_type("/a.b/c"), "application/octet-stream");
        assert_eq!(content_type("/a/B.JS"), "application/octet-stream");
        assert_eq!(content_type("/a/f.ttf"), "font/ttf");
        assert_eq!(content_type("/a/x.jpeg"), "image/jpeg");
        assert_eq!(content_type(""), "application/octet-stream");
    }
}
