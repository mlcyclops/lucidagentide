// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `workspace` route family of `bridge.ts`. See `PORTING.md` for the methods it covers.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{ApiError, Client};

/// An on/off choice for a route flag. Passed instead of `bool` (clippy `fn_params_excessive_bools`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Toggle {
    /// Set the flag.
    On,
    /// Leave the flag unset.
    Off,
}

impl Toggle {
    fn is_on(self) -> bool {
        matches!(self, Self::On)
    }
}

/// The purpose a new `.agents` framework is scaffolded for (`WorkspacePurpose`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum WorkspacePurpose {
    /// An application repo.
    App,
    /// A documentation folder.
    Docs,
    /// An analysis folder.
    Analysis,
    /// Anything else.
    Other,
}

/// A folder in the recents list (`WorkspaceInfo.recent`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RecentWorkspace {
    /// Absolute path.
    pub path: String,
    /// Display name.
    pub name: String,
    /// Whether the folder is a git repo.
    pub is_git: bool,
}

/// The active workspace and its recents (`WorkspaceInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct WorkspaceInfo {
    /// The active folder.
    pub current: String,
    /// Its display name.
    pub name: String,
    /// Whether it is a git repo.
    pub is_git: bool,
    /// Recent folders, most recent first.
    pub recent: Vec<RecentWorkspace>,
}

/// The answer to `cloneWorkspace`: the workspace after the attempt, plus the clone outcome.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct CloneOutcome {
    /// The workspace after the attempt (switched to the clone on success).
    #[serde(flatten)]
    pub workspace: WorkspaceInfo,
    /// Whether the clone succeeded.
    pub cloned: bool,
    /// Why it failed, when it did. The PAT is redacted by the engine.
    pub error: Option<String>,
}

/// Where the folder sits on disk (flattened into [`WorkspaceSetupProfile`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SetupLayout {
    /// Whether it is a git repo.
    pub is_git: bool,
    /// Whether it has no user files.
    pub is_empty: bool,
}

/// What the folder already holds (flattened into [`WorkspaceSetupProfile`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SetupContent {
    /// Whether an `.agents` framework is already present.
    pub has_agents_framework: bool,
    /// Whether it holds code.
    pub has_code: bool,
}

/// The profile of the current folder for the workspace-setup offer (`WorkspaceProfile` + `asked`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct WorkspaceSetupProfile {
    /// The folder profiled.
    pub path: String,
    /// Layout flags.
    #[serde(flatten)]
    pub layout: SetupLayout,
    /// Content flags.
    #[serde(flatten)]
    pub content: SetupContent,
    /// Detected stack names.
    pub stack: Vec<String>,
    /// Number of user files counted.
    pub file_count: u64,
    /// Whether the offer was already answered for this folder.
    pub asked: bool,
}

/// The result of scaffolding `.agents` (`AgentsInitResult`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct AgentsInitResult {
    /// Whether the scaffold succeeded.
    pub ok: bool,
    /// Files created.
    pub created: Vec<String>,
    /// Files left alone because they exist.
    pub skipped: Vec<String>,
    /// Why it failed, when it did.
    pub error: Option<String>,
}

/// The answer to `workspaceSetupDismiss`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SetupAsked {
    /// Always true after a dismissal.
    pub asked: bool,
}

/// Where a repo was found (`RepoSource`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum RepoSource {
    /// The repo the session's tool calls touched.
    Activity,
    /// The repo containing the working folder.
    Folder,
    /// A source this client does not know.
    #[serde(other)]
    Unknown,
}

/// A git host (`GitProvider`). Unknown values read as [`GitProvider::Other`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum GitProvider {
    /// GitHub.
    Github,
    /// GitLab.
    Gitlab,
    /// Azure DevOps.
    Azure,
    /// Bitbucket.
    Bitbucket,
    /// Anything else.
    #[serde(other)]
    Other,
}

/// Where a repo's commits go (`RepoPush`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RepoPush {
    /// The git remote name.
    pub remote: String,
    /// The remote branch; empty on a detached HEAD.
    pub branch: String,
    /// The remote host.
    pub host: String,
    /// The host's provider.
    pub provider: GitProvider,
    /// The owner path; empty for a local remote.
    #[serde(default)]
    pub owner: String,
    /// The repository name.
    #[serde(default)]
    pub repo: String,
    /// The repo's web page; empty when there is none.
    #[serde(default)]
    pub web_url: String,
}

/// One git repo (`RepoView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RepoView {
    /// The repo root.
    pub root: String,
    /// Display name.
    pub name: String,
    /// Current branch.
    pub branch: String,
    /// Current head commit.
    pub head: String,
    /// Whether this is a linked worktree.
    pub worktree: bool,
    /// Number of remotes.
    pub remotes: u32,
    /// Push target, when the repo pushes somewhere.
    pub push: Option<RepoPush>,
}

/// Which repo a session works on (`RepoContext`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RepoContext {
    /// The session's working folder.
    pub cwd: String,
    /// The repo to show, when there is one.
    pub repo: Option<RepoView>,
    /// Where `repo` was found.
    pub source: Option<RepoSource>,
    /// Other repos the session touched, most recent first.
    pub others: Vec<RepoView>,
}

/// Where a local repo choice came from (`RepoChoiceSource`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum RepoChoiceSource {
    /// The workspace folder.
    Workspace,
    /// A Fleet lane's folder.
    Lane,
    /// A recent workspace.
    Recent,
    /// A folder from a report.
    Report,
    /// A checkout beside the workspace.
    Nearby,
    /// A clone under the clone root.
    Clone,
    /// A source this client does not know.
    #[serde(other)]
    Unknown,
}

/// A local repo a session can start in (`LocalRepoChoice`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LocalRepoChoice {
    /// Absolute path.
    pub path: String,
    /// Display name.
    pub name: String,
    /// Where it was found.
    pub source: RepoChoiceSource,
    /// Whether it is a git repo.
    pub is_git: bool,
    /// Current branch.
    pub branch: String,
    /// `owner/repo` of the push target; empty when the repo pushes nowhere.
    pub slug: String,
    /// The push target's provider; empty when the repo pushes nowhere.
    pub provider: String,
    /// Whether this is a linked worktree.
    #[serde(default)]
    pub worktree: bool,
}

/// A GitHub repo the user can clone (`RemoteRepoChoice`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RemoteRepoChoice {
    /// `owner/repo`.
    pub slug: String,
    /// Display name.
    pub name: String,
    /// https clone URL, never with credentials.
    pub clone_url: String,
    /// Whether the repo is private.
    pub private: bool,
    /// Last push, as the engine reports it.
    pub pushed_at: i64,
    /// Repo description.
    pub description: String,
}

/// How the GitHub list was read (`GithubRepoList.via`). Unknown values read as [`GithubVia::None`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum GithubVia {
    /// Through the `gh` CLI.
    Gh,
    /// Through the host token.
    Token,
    /// Not readable.
    #[serde(other)]
    None,
}

/// The GitHub repo list (`GithubRepoList`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct GithubRepoList {
    /// The repos.
    pub repos: Vec<RemoteRepoChoice>,
    /// How they were read.
    pub via: GithubVia,
    /// Why the list is empty, when it is.
    pub error: Option<String>,
}

/// One version a release cleanup removed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RemovedVersion {
    /// Install id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Removed version.
    pub version: String,
}

/// The last release cleanup report (`ReleaseCleanupView`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ReleaseCleanupView {
    /// Version upgraded from.
    pub from: String,
    /// Version upgraded to.
    pub to: String,
    /// When the cleanup ran.
    pub at: String,
    /// Versions removed.
    pub removed: Vec<RemovedVersion>,
    /// Environment overrides the cleanup ignored.
    pub env_ignored: Vec<String>,
}

/// The developer-mode view (`DevView`). The diagnostic lists the renderer shows as raw rows (`snapshot`,
/// `asksage`, `gate`, `audit`) stay JSON.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DevView {
    /// Whether developer mode is on.
    pub enabled: bool,
    /// Telemetry, runs and exports, `None` when nothing was captured.
    #[serde(default)]
    pub snapshot: Option<Value>,
    /// Quarantined and approved tool blocks.
    #[serde(default)]
    pub blocks: Option<DevBlocks>,
    /// Captured prompt and response transcripts.
    #[serde(default)]
    pub turns: Vec<TurnView>,
    /// `AskSage` tool-loop diagnostics.
    pub asksage: Option<Vec<Value>>,
    /// Gate-decision diagnostics.
    pub gate: Option<Vec<Value>>,
    /// The security-event stream and sink status.
    pub audit: Option<Value>,
    /// The loopback and OAuth-callback watcher.
    pub netdiag: Option<NetDiagView>,
}

/// The `blocks` part of [`DevView`].
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct DevBlocks {
    /// Blocks still quarantined.
    pub quarantined: Vec<crate::security::BlockRecord>,
    /// Blocks a human approved.
    pub approved: Vec<crate::security::BlockRecord>,
    /// All blocks.
    pub total: u64,
}

/// One captured transcript turn (`TurnView`), sanitized; the raw text is referenced by hash.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TurnView {
    /// Turn id.
    pub id: String,
    /// Session id.
    pub session_id: String,
    /// Order in the session.
    pub seq: f64,
    /// Speaker role.
    pub role: String,
    /// Sanitized text.
    pub sanitized: String,
    /// SHA-256 of the raw text.
    pub raw_sha256: String,
    /// Trust label.
    pub trust: String,
    /// Timestamp.
    pub at: String,
}

/// One socket the watcher saw (`NetSocketView`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct NetSocketView {
    /// Protocol.
    pub proto: String,
    /// Local address.
    pub local: String,
    /// Remote address.
    pub foreign: String,
    /// Socket state.
    pub state: String,
    /// Owning process id.
    pub pid: String,
    /// Owning process name.
    pub proc: String,
    /// Local port.
    pub port: f64,
    /// Bound to loopback.
    pub loopback: bool,
}

/// One watcher event (`NetEventView`). `kind` is `listener`, `open`, `close` or `probe`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct NetEventView {
    /// Epoch milliseconds.
    pub at: f64,
    /// Event kind.
    pub kind: String,
    /// What happened.
    pub text: String,
    /// The port, when one is involved.
    pub port: Option<f64>,
    /// The process, when known.
    pub proc: Option<String>,
    /// Marked as a likely OAuth callback.
    pub candidate: Option<bool>,
}

/// One port probe of the watcher. `state` is `open`, `closed` or `timeout`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct NetProbe {
    /// The port.
    pub port: f64,
    /// The result.
    pub state: String,
}

/// The loopback and OAuth-callback watcher (`NetDiagView`, developer mode only).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct NetDiagView {
    /// The watcher runs.
    pub watching: bool,
    /// The engine's platform.
    pub platform: String,
    /// The platform is supported.
    pub supported: bool,
    /// Watched ports.
    pub ports: Vec<f64>,
    /// Probe results.
    pub probes: Vec<NetProbe>,
    /// Listening sockets.
    pub listeners: Vec<NetSocketView>,
    /// Open connections.
    pub connections: Vec<NetSocketView>,
    /// DNS lines.
    pub dns: Vec<String>,
    /// Events.
    pub events: Vec<NetEventView>,
    /// Watch start, epoch milliseconds.
    pub started_at: Option<f64>,
}

/// The native folder dialog result (`NativePickResult`). A cancel is `supported: true, path: None`; the
/// caller must not re-prompt. `supported: false` means no dialog here.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct NativePick {
    /// Whether a native dialog opened.
    pub supported: bool,
    /// The picked absolute path, or `None` on cancel.
    pub path: Option<String>,
    /// Why the dialog could not open, when known.
    pub reason: Option<String>,
}

/// Options for the native folder dialog (`PickFolderOpts`). Empty fields are omitted from the body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PickFolderOpts {
    /// Dialog title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Initial folder. The engine does not read it today; it is sent as the renderer sends it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_path: Option<String>,
    /// Confirm button label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub button_label: Option<String>,
}

/// One folder in a directory listing (`FsList.dirs`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FsDir {
    /// Name.
    pub name: String,
    /// Absolute path.
    pub path: String,
    /// Whether it is a git repo.
    pub is_git: bool,
}

/// A directory listing (`FsList`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct FsList {
    /// The listed folder.
    pub path: String,
    /// Its parent, or `None` at a root.
    pub parent: Option<String>,
    /// The user's home folder.
    pub home: String,
    /// Whether the folder is a git repo.
    pub is_git: bool,
    /// Subfolders.
    pub dirs: Vec<FsDir>,
}

/// A local previewable file, as its content (`/api/preview/file`). `bytes` is base64 when present.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PreviewFile {
    /// The HTML document.
    pub html: String,
    /// Display label.
    pub label: String,
    /// What kind of preview this is.
    pub kind: String,
    /// MIME type.
    pub mime: String,
    /// Base64 content, for an image.
    pub bytes: Option<String>,
}

/// Whether a target resolves, and how (`/api/preview/probe` with a `remote` flag).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct PreviewProbeInfo {
    /// Whether the target resolves.
    pub resolves: bool,
    /// `remote` for a loopback dev server, else the file kind.
    pub kind: Option<String>,
    /// Size in bytes, when known.
    pub bytes: Option<u64>,
    /// HTTP status of a loopback probe.
    pub status: Option<u16>,
    /// Why it does not resolve.
    pub error: Option<String>,
}

/// A saved preview image (`/api/preview/image`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct PreviewImage {
    /// The saved HTML file's path.
    pub path: String,
}

/// Whether the preview-shot cache now holds a shot (`/api/preview/shot-cache`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ShotCached {
    /// True when a shot is cached.
    pub cached: bool,
}

/// Whether the engine resolved an inspect request (`/api/preview/inspect/result`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct InspectResolved {
    /// True when a held request was waiting on that id.
    pub resolved: bool,
}

/// Whether a folder is an Electron app and how it would launch (`/api/preview/electron-detect`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ElectronDetect {
    /// Whether it looks like an Electron app.
    pub electron: bool,
    /// Why it was or was not detected.
    pub reasons: Vec<String>,
    /// The app folder.
    pub app_dir: Option<String>,
    /// Whether a runtime is available to launch it.
    pub launchable: bool,
    /// The runtime that would launch it.
    pub via: Option<String>,
}

/// The outcome of a user-initiated Electron launch (`/api/preview/electron-launch`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ElectronLaunch {
    /// Whether the app started.
    pub launched: bool,
    /// The runtime used.
    pub via: Option<String>,
    /// The app folder.
    pub app_dir: Option<String>,
    /// Why it did not start.
    pub reason: Option<String>,
}

/// Percent-encodes like `encodeURIComponent`: every byte outside `A-Za-z0-9-_.!~*'()` becomes `%XX`.
fn encode(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 0xF)]));
        }
    }
    out
}

/// The path and query of `GET /api/preview/file`: a local previewable file's content.
#[must_use]
pub fn preview_file_path(path: &str) -> String {
    format!("/api/preview/file?path={}", encode(path))
}

/// The path and query that serve a local file as a preview document (`previewServeUrl`), relative to the
/// engine origin. The token travels as `t` because an iframe `src` cannot set a header; it is omitted when
/// empty. `nonce` makes every load a fresh navigation (the renderer passes the time in base 36) and is
/// appended as given.
#[must_use]
pub fn preview_serve_url(path: &str, token: &str, nonce: &str) -> String {
    let mut url = format!("/api/preview/serve?path={}", encode(path));
    if !token.is_empty() {
        url.push_str("&t=");
        url.push_str(&encode(token));
    }
    url.push_str("&v=");
    url.push_str(nonce);
    url
}

impl Client {
    /// `GET /api/dev`: developer-mode state.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn dev(&self) -> Result<Option<DevView>, ApiError> {
        self.get_data("/api/dev").await
    }

    /// `POST /api/dev`: turn developer mode on or off. The engine respawns its agent child on a real change.
    /// It answers with its whole `GuiSettings`, which the renderer leaves untyped, so it is passed through.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_developer_mode(&self, enabled: Toggle) -> Result<Option<Value>, ApiError> {
        self.post_data("/api/dev", &json!({ "enabled": enabled.is_on() }))
            .await
    }

    /// `GET /api/repo/context`: which repo the session works on.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn repo_context(&self) -> Result<Option<RepoContext>, ApiError> {
        self.get_data("/api/repo/context").await
    }

    /// `GET /api/repo/choices`: local folders a session can start in.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn repo_choices(&self) -> Result<Option<Vec<LocalRepoChoice>>, ApiError> {
        self.get_data("/api/repo/choices").await
    }

    /// `GET /api/repo/github[?refresh=1]`: the GitHub repos the user can clone.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn repo_github(&self, refresh: Toggle) -> Result<Option<GithubRepoList>, ApiError> {
        let path = if refresh.is_on() {
            "/api/repo/github?refresh=1"
        } else {
            "/api/repo/github"
        };
        self.get_data(path).await
    }

    /// `GET /api/release-cleanup`: the last release cleanup report, if one is pending.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn release_cleanup(&self) -> Result<Option<ReleaseCleanupView>, ApiError> {
        self.get_data("/api/release-cleanup").await
    }

    /// `POST /api/release-cleanup/ack`: dismiss the pending report. The engine answers `true` when a report
    /// existed and was acknowledged, `false` when there was none.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn release_cleanup_ack(&self) -> Result<Option<bool>, ApiError> {
        self.post_data("/api/release-cleanup/ack", &json!({})).await
    }

    /// `GET /api/workspace`: the active workspace and its recents.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn workspace(&self) -> Result<Option<WorkspaceInfo>, ApiError> {
        self.get_data("/api/workspace").await
    }

    /// `POST /api/workspace`: switch the workspace. The engine restarts its agent child.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn set_workspace(&self, path: &str) -> Result<Option<WorkspaceInfo>, ApiError> {
        self.post_data("/api/workspace", &json!({ "path": path }))
            .await
    }

    /// `POST /api/workspace/clone`: clone a repo and switch to it on success. `pat` is the general
    /// Settings git token (ADR-0216), sent as `patSaved` so the engine uses it on the public hosts
    /// only (ADR-0846); an empty one is omitted from the body.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn clone_workspace(
        &self,
        url: &str,
        pat: Option<&str>,
    ) -> Result<Option<CloneOutcome>, ApiError> {
        let mut body = json!({ "url": url });
        if let Some(pat) = pat.filter(|p| !p.is_empty()) {
            body["pat"] = Value::from(pat);
            body["patSaved"] = Value::from(true);
        }
        self.post_data("/api/workspace/clone", &body).await
    }

    /// `POST /api/workspace/recent-remove`: drop a folder from the recents. The active workspace is untouched.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn remove_recent_workspace(
        &self,
        path: &str,
    ) -> Result<Option<WorkspaceInfo>, ApiError> {
        self.post_data("/api/workspace/recent-remove", &json!({ "path": path }))
            .await
    }

    /// `GET /api/workspace/setup-profile`: profile of the current folder for the setup offer.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn workspace_setup_profile(&self) -> Result<Option<WorkspaceSetupProfile>, ApiError> {
        self.get_data("/api/workspace/setup-profile").await
    }

    /// `POST /api/workspace/agents-init`: scaffold the `.agents` framework. The engine answers `data` even
    /// when scaffolding fails (`ok: false`); an invalid purpose answers no `data`, read here as `None`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn agents_init(
        &self,
        purpose: WorkspacePurpose,
        scan: Toggle,
    ) -> Result<Option<AgentsInitResult>, ApiError> {
        self.post_data(
            "/api/workspace/agents-init",
            &json!({ "purpose": purpose, "scan": scan.is_on() }),
        )
        .await
    }

    /// `POST /api/workspace/setup-dismiss`: record that the setup offer was answered for this folder.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn workspace_setup_dismiss(&self) -> Result<Option<SetupAsked>, ApiError> {
        self.post_data("/api/workspace/setup-dismiss", &json!({}))
            .await
    }

    /// `POST /api/fs/pickfolder`: open the OS folder dialog on the engine's machine. It blocks on the
    /// user, so it is never cached. Cancel is `supported: true, path: None`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn pick_folder_native(
        &self,
        opts: &PickFolderOpts,
    ) -> Result<Option<NativePick>, ApiError> {
        self.post_data("/api/fs/pickfolder", opts).await
    }

    /// `GET /api/fs/list[?path=]`: list the subfolders of a folder inside the managed workspace roots.
    /// An empty `path` is omitted from the query, so the engine picks its default.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn list_dir(&self, path: Option<&str>) -> Result<Option<FsList>, ApiError> {
        match path.filter(|p| !p.is_empty()) {
            Some(p) => {
                self.get_data(&format!("/api/fs/list?path={}", encode(p)))
                    .await
            }
            None => self.get_data("/api/fs/list").await,
        }
    }

    /// `GET /api/preview/egress-check?url=`: may a remote URL load in the preview. A missing answer reads as
    /// `false`, as the renderer does.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn preview_egress_allows(&self, url: &str) -> Result<bool, ApiError> {
        #[derive(Deserialize)]
        struct Allow {
            allow: bool,
        }
        let got: Option<Allow> = self
            .get_data(&format!("/api/preview/egress-check?url={}", encode(url)))
            .await?;
        Ok(got.is_some_and(|a| a.allow))
    }

    /// `GET /api/preview/file?path=`: a local previewable file's content. The engine answers `ok: false`
    /// (no `data`) for a missing, oversize or non-previewable file, read here as `None`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn preview_file(&self, path: &str) -> Result<Option<PreviewFile>, ApiError> {
        self.get_data(&preview_file_path(path)).await
    }

    /// `GET /api/preview/probe?path=`: does a local target resolve. A missing answer reads as `false`.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn preview_probe(&self, path: &str) -> Result<bool, ApiError> {
        Ok(self.preview_probe_info(path, Toggle::Off).await?.resolves)
    }

    /// `GET /api/preview/probe?path=[&remote=1]`: as [`Client::preview_probe`], with the reason and the
    /// loopback status. `remote` asks a loopback dev server too; anything else is refused by the engine.
    /// A missing answer reads as not resolving, with `error` saying the engine did not answer.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn preview_probe_info(
        &self,
        path: &str,
        remote: Toggle,
    ) -> Result<PreviewProbeInfo, ApiError> {
        let remote = if remote.is_on() { "&remote=1" } else { "" };
        let got = self
            .get_data(&format!("/api/preview/probe?path={}{remote}", encode(path)))
            .await?;
        Ok(got.unwrap_or_else(|| PreviewProbeInfo {
            resolves: false,
            kind: None,
            bytes: None,
            status: None,
            error: Some("the engine did not answer".to_owned()),
        }))
    }

    /// `POST /api/preview/image`: save a PNG, JPEG, WebP or GIF data URL as a preview page. The engine
    /// answers `ok: false` (no `data`) for an invalid image, read here as `None`.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn preview_image(&self, data_url: &str) -> Result<Option<PreviewImage>, ApiError> {
        self.post_data("/api/preview/image", &json!({ "dataUrl": data_url }))
            .await
    }

    /// `POST /api/preview/shot-cache`: cache the current preview as a PNG data URL. Ignored by the engine
    /// unless it starts with `data:image/`; the answer says whether a shot is cached.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn cache_preview_shot(&self, png: &str) -> Result<Option<ShotCached>, ApiError> {
        self.post_data("/api/preview/shot-cache", &json!({ "png": png }))
            .await
    }

    /// `GET /api/preview/inspect/next`: the next queued inspect command, or `{ "none": true }`. Its shape is
    /// the engine's relay command, kept as JSON.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn preview_inspect_next(&self) -> Result<Option<Value>, ApiError> {
        self.get_data("/api/preview/inspect/next").await
    }

    /// `POST /api/preview/inspect/result`: post the renderer's answer to a held inspect request. `result`
    /// is the renderer's JSON, passed through unchanged.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn preview_inspect_result(
        &self,
        id: &str,
        result: &Value,
    ) -> Result<Option<InspectResolved>, ApiError> {
        self.post_data(
            "/api/preview/inspect/result",
            &json!({ "id": id, "result": result }),
        )
        .await
    }

    /// `GET /api/preview/electron-detect?path=`: is a folder an Electron app, and could it launch.
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn preview_electron_detect(
        &self,
        path: &str,
    ) -> Result<Option<ElectronDetect>, ApiError> {
        self.get_data(&format!(
            "/api/preview/electron-detect?path={}",
            encode(path)
        ))
        .await
    }

    /// `POST /api/preview/electron-launch`: start an Electron app as its own OS process, outside LUCID.
    /// The engine refuses a folder that is not an Electron app (`launched: false` with a reason).
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn preview_electron_launch(
        &self,
        path: &str,
    ) -> Result<Option<ElectronLaunch>, ApiError> {
        self.post_data("/api/preview/electron-launch", &json!({ "path": path }))
            .await
    }
}
