// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_hyperframes.ts`: render one `HyperFrames` composition on this machine.
//!
//! A pure planner decides what to run as fixed argument vectors; the runner is the only place those vectors
//! meet a process ([`HyperframesSpawn`]), the job ledger and the artifact store. Only `lint` and `render`
//! ever run, the child gets an allowlisted environment with telemetry off, and under CUI lockdown a
//! composition that references an external URL is refused. The runner never fails: every refusal is a value
//! naming its stage.

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::creator_blender::SpawnResult;
use crate::creator_image::{
    ArtifactIo, ArtifactKind, CreatorArtifact, MAX_MEDIA_BYTES, StoreArtifactInput, store_artifact,
};
use crate::creator_jobs::{JobIo, JobOutcome, finish_job, record_job_artifact};
use crate::creator_openfilm::scan_project;
use crate::jsutil::{JS_WS, js_trim, prefix_utf16, slice_utf16, tail_utf16};

/// Subcommands that reach a cloud service. Never run, wherever they appear.
pub const HYPERFRAMES_REFUSED_WORDS: [&str; 8] = [
    "cloud", "publish", "auth", "login", "logout", "lambda", "cloudrun", "deploy",
];

/// Env keys the child may inherit: what Chrome, `FFmpeg` and node need to start, nothing that holds a secret.
const ENV_ALLOW: &[&str] = &[
    "PATH",
    "Path",
    "PATHEXT",
    "SystemRoot",
    "SYSTEMROOT",
    "windir",
    "SystemDrive",
    "COMSPEC",
    "TEMP",
    "TMP",
    "TMPDIR",
    "HOME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "LANG",
    "LC_ALL",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_RUNTIME_DIR",
    "DISPLAY",
    "FONTCONFIG_PATH",
    "PUPPETEER_CACHE_DIR",
    "PUPPETEER_EXECUTABLE_PATH",
    "HYPERFRAMES_BROWSER_PATH",
];

const DEFAULT_TIMEOUT_MS: u64 = 1_800_000;
const LINT_TIMEOUT_MS: u64 = 120_000;
/// The largest page read for the URL scan.
pub(crate) const MAX_SOURCE_BYTES: u64 = 16 * 1024 * 1024;

/// A render's container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum HyperframesFormat {
    /// `video/mp4`.
    #[default]
    Mp4,
    /// `video/webm`.
    Webm,
    /// `video/quicktime`.
    Mov,
}

impl HyperframesFormat {
    /// Every format.
    pub const ALL: [Self; 3] = [Self::Mp4, Self::Webm, Self::Mov];

    /// The CLI word and file extension.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Webm => "webm",
            Self::Mov => "mov",
        }
    }

    /// The media type.
    pub const fn mime(self) -> &'static str {
        match self {
            Self::Mp4 => "video/mp4",
            Self::Webm => "video/webm",
            Self::Mov => "video/quicktime",
        }
    }
}

const QUALITIES: [&str; 3] = ["draft", "standard", "high"];

/// The child's environment. Keys are from a fixed allowlist, so no secret can be in it.
pub type ChildEnv = BTreeMap<&'static str, OsString>;

/// The allowlisted part of `base`. Windows names variables without case, so there a name the allowlist
/// spells twice (`PATH`, `Path`) is passed once, as the first spelling.
pub(crate) fn allowed_env(base: &[(OsString, OsString)], allow: &[&'static str]) -> ChildEnv {
    let mut env = ChildEnv::new();
    for &key in allow {
        if cfg!(windows) && env.keys().any(|taken| taken.eq_ignore_ascii_case(key)) {
            continue;
        }
        let found = base.iter().find(|(name, _)| {
            if cfg!(windows) {
                name.eq_ignore_ascii_case(key)
            } else {
                name == key
            }
        });
        if let Some((_, value)) = found.filter(|(_, v)| !v.is_empty()) {
            env.insert(key, value.clone());
        }
    }
    env
}

/// The allowlist above, then the two opt-outs, which nothing can override.
pub fn hyperframes_env(base: &[(OsString, OsString)]) -> ChildEnv {
    let mut env = allowed_env(base, ENV_ALLOW);
    env.insert("HYPERFRAMES_NO_TELEMETRY", "1".into());
    env.insert("DO_NOT_TRACK", "1".into());
    env
}

/// The launcher an endpoint declares.
#[derive(Clone, Copy)]
pub struct HyperframesDeclared<'a> {
    /// The executable (endpoint `command`).
    pub exe: &'a str,
    /// Leading args (endpoint `args`), such as the CLI entry script when `exe` is node.
    pub prefix_args: &'a [String],
}

impl fmt::Debug for HyperframesDeclared<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HyperframesDeclared")
            .field("args", &self.prefix_args.len())
            .finish_non_exhaustive()
    }
}

/// Whether `s` holds a C0 control or DEL.
pub(crate) fn argv_unsafe(s: &str) -> bool {
    s.bytes().any(|b| b < 0x20 || b == 0x7f)
}

/// A name a shell would run. Trailing dots and spaces are removed before the extension is read.
pub(crate) fn is_shell_launcher(exe: &str) -> bool {
    let name = exe.trim_end_matches([' ', '.']);
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        ["cmd", "bat", "ps1", "vbs", "sh"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s))
    })
}

/// Check the declared launcher and give the start of every argv.
///
/// # Errors
///
/// Why nothing may run: no executable, control characters, a shell launcher or a refused subcommand.
pub fn check_hyperframes_launcher(d: &HyperframesDeclared<'_>) -> Result<Vec<String>, String> {
    let exe = js_trim(d.exe);
    if exe.is_empty() {
        return Err(
            "No HyperFrames executable is declared. Add it in Creator Studio first.".to_string(),
        );
    }
    if argv_unsafe(exe) {
        return Err("The HyperFrames executable path carries control characters.".to_string());
    }
    if is_shell_launcher(exe) {
        return Err(format!(
            "{exe} is a shell launcher. Declare the native hyperframes binary, or node plus the package's CLI entry (node_modules/hyperframes/...) as the first arg, so no shell interprets the argv."
        ));
    }
    for arg in d.prefix_args {
        if argv_unsafe(arg) {
            return Err("A declared HyperFrames arg carries control characters.".to_string());
        }
        let word = js_trim(arg);
        if HYPERFRAMES_REFUSED_WORDS.contains(&word.to_lowercase().as_str()) {
            return Err(format!(
                "The declared args name the \"{word}\" subcommand, which LUCID never runs: nothing renders off this machine."
            ));
        }
    }
    let mut head = vec![exe.to_string()];
    head.extend_from_slice(d.prefix_args);
    Ok(head)
}

/// `<exe> [prefix] --version`, the probe's fixed argv.
///
/// # Errors
///
/// As [`check_hyperframes_launcher`].
pub fn hyperframes_version_argv(d: &HyperframesDeclared<'_>) -> Result<Vec<String>, String> {
    let mut argv = check_hyperframes_launcher(d)?;
    argv.push("--version".to_string());
    Ok(argv)
}

/// Backslashes to slashes, no trailing slash.
pub(crate) fn normal(path: &str) -> String {
    let mut out = path.replace('\\', "/");
    out.truncate(out.trim_end_matches('/').len());
    out
}

/// A drive or root path.
pub(crate) fn is_absolute(path: &str) -> bool {
    let mut p = normal(path);
    p.push('/');
    let b = p.as_bytes();
    b.first() == Some(&b'/')
        || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/')
}

/// The project folder: absolute, no `..`, no leading dash and inside a managed root when there are any.
/// `product` and `marker` name it in the refusal.
pub(crate) fn check_project_dir<'a>(
    project_dir: &'a str,
    roots: &[String],
    product: &str,
    marker: &str,
) -> Result<&'a str, String> {
    let dir = js_trim(project_dir);
    if dir.is_empty() {
        return Err(format!(
            "Name the {product} project folder (the one holding {marker})."
        ));
    }
    if argv_unsafe(dir) {
        return Err("That project path carries control characters.".to_string());
    }
    if !is_absolute(dir) {
        return Err("The project folder must be an absolute path.".to_string());
    }
    let path = normal(dir);
    if path.split('/').any(|part| part == "..") {
        return Err("The project folder must not climb with `..`.".to_string());
    }
    if dir.starts_with('-') {
        return Err("The project folder must not start with a dash.".to_string());
    }
    let mut roots = roots
        .iter()
        .map(|r| normal(r).to_lowercase())
        .filter(|r| !r.is_empty())
        .peekable();
    if roots.peek().is_some() {
        let path = path.to_lowercase();
        let inside = |root: String| {
            path.strip_prefix(&root)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        if !roots.any(inside) {
            return Err(
                "That project folder is outside the workspace roots your organization allows."
                    .to_string(),
            );
        }
    }
    Ok(dir)
}

/// What [`plan_hyperframes_render`] decides from.
#[derive(Debug, Clone, Copy)]
pub struct HyperframesPlanInput<'a> {
    /// The launcher.
    pub declared: HyperframesDeclared<'a>,
    /// The folder holding `index.html`.
    pub project_dir: &'a str,
    /// LUCID's own output path, derived from the job id.
    pub out_path: &'a str,
    /// `mp4` (default), `webm` or `mov`.
    pub format: Option<&'a str>,
    /// `draft`, `standard` (default) or `high`.
    pub quality: Option<&'a str>,
    /// Managed workspace roots; empty means unconfined by policy.
    pub roots: &'a [String],
}

/// What would run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HyperframesPlan {
    /// The lint argv.
    pub lint_argv: Vec<String>,
    /// The render argv.
    pub render_argv: Vec<String>,
    /// The project folder.
    pub project_dir: String,
    /// The output path.
    pub out_path: String,
    /// The container.
    pub format: HyperframesFormat,
}

impl HyperframesPlan {
    /// The output's media type.
    pub const fn mime(&self) -> &'static str {
        self.format.mime()
    }
}

/// Decide what would run. Pure.
///
/// # Errors
///
/// Why nothing will run.
pub fn plan_hyperframes_render(
    input: &HyperframesPlanInput<'_>,
) -> Result<HyperframesPlan, String> {
    let head = check_hyperframes_launcher(&input.declared)?;
    let format = input.format.unwrap_or("mp4");
    let quality = input.quality.unwrap_or("standard");
    let Some(format) = HyperframesFormat::ALL
        .into_iter()
        .find(|f| f.as_str() == format)
    else {
        return Err("format must be one of mp4, webm, mov.".to_string());
    };
    if !QUALITIES.contains(&quality) {
        return Err("quality must be one of draft, standard, high.".to_string());
    }
    let dir = check_project_dir(input.project_dir, input.roots, "HyperFrames", "index.html")?;
    if input.out_path.is_empty() || !is_absolute(input.out_path) {
        return Err("The render output path must be absolute.".to_string());
    }
    let argv = |words: &[&str]| {
        let mut argv = head.clone();
        argv.extend(words.iter().map(|w| (*w).to_string()));
        argv
    };
    Ok(HyperframesPlan {
        lint_argv: argv(&["lint", dir]),
        render_argv: argv(&[
            "render",
            dir,
            "--format",
            format.as_str(),
            "--quality",
            quality,
            "--workers",
            "1",
            "--output",
            input.out_path,
        ]),
        project_dir: dir.to_string(),
        out_path: input.out_path.to_string(),
        format,
    })
}

static EXTERNAL_REFS: LazyLock<[Regex; 4]> = LazyLock::new(|| {
    [
        // An attribute.
        format!(
            r#"(?i-u:\b(?:src|href|poster|data-src|srcset|action|xlink:href))[{JS_WS}]*=[{JS_WS}]*["']?[{JS_WS}]*((?:(?i-u:https?:))?//[^"'{JS_WS}>]+)"#
        ),
        // CSS `url()`.
        format!(r#"(?i-u:url)\([{JS_WS}]*["']?[{JS_WS}]*((?:(?i-u:https?:))?//[^"'){JS_WS}]+)"#),
        // CSS `@import`.
        format!(r#"(?i-u:@import)[{JS_WS}]+["']((?:(?i-u:https?:))?//[^"']+)"#),
        // A script import.
        format!(r#"(?i-u:\bimport)[{JS_WS}]*\(?[{JS_WS}]*["']((?:(?i-u:https?:))?//[^"']+)"#),
    ]
    .map(|p| Regex::new(&p).expect("a constant pattern compiles"))
});

/// URLs or paths, each once, in first-seen order.
#[derive(Debug, Default)]
pub(crate) struct Refs {
    pub(crate) list: Vec<String>,
    seen: HashSet<String>,
}

impl Refs {
    /// Add `url`, cut at 200 units, unless it is there.
    pub(crate) fn add(&mut self, url: &str) {
        let url = prefix_utf16(url, 200);
        if !self.seen.contains(url) {
            self.seen.insert(url.to_string());
            self.list.push(url.to_string());
        }
    }
}

/// Every external http(s) or protocol-relative URL an HTML composition references in an attribute, CSS
/// `url()` or an import. A `data:` or relative URL is local and not reported.
pub fn find_external_refs(html: &str) -> Vec<String> {
    let mut out = Refs::default();
    for pattern in EXTERNAL_REFS.iter() {
        for found in pattern.captures_iter(html) {
            out.add(&found[1]);
        }
    }
    out.list
}

/// How to run one argv.
#[derive(Debug, Clone, Copy)]
pub struct HyperframesSpawnOptions<'a> {
    /// Working directory.
    pub cwd: &'a str,
    /// Kill the child after this long.
    pub timeout_ms: u64,
    /// The whole environment: nothing inherits the engine's.
    pub env: &'a ChildEnv,
    /// CUI lockdown: the child and everything it starts reach nothing beyond this machine's loopback.
    pub offline: bool,
}

/// What a child about to start can reach.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a new answer must be handled")]
pub enum ChildNetwork {
    /// Nothing beyond this machine's loopback, for the child and everything it starts.
    Blocked,
    /// The network.
    Open {
        /// Why it cannot be blocked, in words for the log.
        reason: String,
    },
}

/// Runs an argv. The implementor owns the process, clears the environment before setting `env`, kills on the
/// timeout and bounds the captured output.
///
/// A locked run needs the child's network blocked by the caller, which is the implementor. The scan of the
/// project refuses early and readably, and is not that block. So under lockdown
/// [`network`](Self::network) is asked before every start, and any answer but [`ChildNetwork::Blocked`]
/// means the child does not start.
pub trait HyperframesSpawn {
    /// Whether [`spawn`](Self::spawn) with these `opts`, which have `offline` set, keeps the child off the
    /// network. There is no default.
    ///
    /// # Errors
    ///
    /// Why it cannot be said. Nothing is started then.
    fn network(
        &mut self,
        argv: &[String],
        opts: &HyperframesSpawnOptions<'_>,
    ) -> Result<ChildNetwork, String>;

    /// Run `argv[0]` with the rest as arguments, without a shell.
    ///
    /// # Errors
    ///
    /// Why the process did not run.
    fn spawn(
        &mut self,
        argv: &[String],
        opts: &HyperframesSpawnOptions<'_>,
    ) -> Result<SpawnResult, String>;
}

/// Start a child, under lockdown only with its network blocked.
pub(crate) fn start_child(
    spawner: &mut impl HyperframesSpawn,
    argv: &[String],
    opts: &HyperframesSpawnOptions<'_>,
) -> Result<SpawnResult, String> {
    if opts.offline {
        match spawner.network(argv, opts) {
            Ok(ChildNetwork::Blocked) => {}
            Ok(ChildNetwork::Open { reason }) | Err(reason) => {
                return Err(format!(
                    "CUI lockdown: the child's network is not blocked: {reason}"
                ));
            }
        }
    }
    spawner.spawn(argv, opts)
}

/// One name in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    /// The name, not the path.
    pub name: String,
    /// What it is, without following a link.
    pub kind: DirEntryKind,
}

/// What a folder entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DirEntryKind {
    /// A plain file.
    File,
    /// A plain folder.
    Dir,
    /// A link, junction, device or anything else.
    Other,
}

/// The project and output files a render reads. A read of more than `max_bytes` is an error, and so is
/// anything that is not a regular file (check the opened handle, not the path).
pub trait RenderFiles {
    /// Whether a path exists.
    fn exists(&self, path: &str) -> bool;
    /// A text file, invalid UTF-8 replaced.
    ///
    /// # Errors
    ///
    /// Missing, unreadable or too big.
    fn read_text(&mut self, path: &str, max_bytes: u64) -> io::Result<String>;
    /// A file's bytes.
    ///
    /// # Errors
    ///
    /// Missing, unreadable or too big.
    fn read_bytes(&mut self, path: &str, max_bytes: u64) -> io::Result<Vec<u8>>;
    /// A file's size.
    ///
    /// # Errors
    ///
    /// Missing or unreadable.
    fn file_size(&mut self, path: &str) -> io::Result<u64>;
    /// A folder's entries. An error, not a partial list, when the folder is too big to list.
    ///
    /// # Errors
    ///
    /// Missing, unreadable or too big.
    fn list_dir(&mut self, dir: &str) -> io::Result<Vec<DirEntry>>;
}

/// The seams a render needs.
pub struct HyperframesDeps<'a, S: HyperframesSpawn, F: RenderFiles, J: JobIo, A: ArtifactIo> {
    /// The process.
    pub spawn: &'a mut S,
    /// Project and output files.
    pub files: &'a mut F,
    /// The job ledger.
    pub job_io: &'a mut J,
    /// The artifact store.
    pub artifact_io: &'a mut A,
    /// The engine's environment (`std::env::vars_os`), filtered before the child sees it.
    pub env: &'a [(OsString, OsString)],
    /// Epoch ms.
    pub now: &'a dyn Fn() -> i64,
}

impl<S: HyperframesSpawn, F: RenderFiles, J: JobIo, A: ArtifactIo> fmt::Debug
    for HyperframesDeps<'_, S, F, J, A>
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HyperframesDeps").finish_non_exhaustive()
    }
}

/// Where a run stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum HyperframesStage {
    /// No executable.
    MissingExe,
    /// No `index.html`.
    MissingProject,
    /// External URLs under lockdown.
    ExternalRefs,
    /// Lint failed.
    Lint,
    /// The render failed.
    Render,
    /// The video could not be stored.
    Store,
    /// Rendered.
    Done,
}

/// Why a run may not start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HyperframesRefusal {
    /// Where.
    pub stage: HyperframesStage,
    /// Why.
    pub error: String,
}

/// The first three of `refs`, for a message.
pub(crate) fn first_refs(refs: &[String]) -> String {
    refs[..refs.len().min(3)].join(", ")
}

/// Check the files the plan names, before a job is recorded, so a typo never leaves a failed row. The answer
/// is a note for the run.
///
/// # Errors
///
/// A missing executable or `index.html`, an unreadable one, or external URLs under lockdown.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "`locked` is the lockdown flag, as in the TS signature"
)]
pub fn preflight_hyperframes(
    files: &mut impl RenderFiles,
    plan: &HyperframesPlan,
    exe: &str,
    locked: bool,
) -> Result<String, HyperframesRefusal> {
    let refuse = |stage, error| Err(HyperframesRefusal { stage, error });
    if !files.exists(exe) {
        return refuse(
            HyperframesStage::MissingExe,
            format!("The HyperFrames executable is not there: {exe}."),
        );
    }
    let dir = &plan.project_dir;
    let index = format!("{}/index.html", normal(dir));
    if !files.exists(&index) {
        return refuse(
            HyperframesStage::MissingProject,
            format!("There is no index.html in {dir}. Nothing was started."),
        );
    }
    let Ok(html) = files.read_text(&index, MAX_SOURCE_BYTES) else {
        return refuse(
            HyperframesStage::MissingProject,
            format!("index.html in {dir} could not be read."),
        );
    };
    let refs = find_external_refs(&html);
    if refs.is_empty() {
        // Stricter than the original: under lockdown the rest of the project is scanned as OpenFilm's is.
        if locked {
            scan_project(files, &normal(dir), true)
                .refuse_locked("the project", "Headless Chrome", "render")
                .map_err(|error| HyperframesRefusal {
                    stage: HyperframesStage::ExternalRefs,
                    error,
                })?;
        }
        return Ok(String::new());
    }
    let shown = first_refs(&refs);
    if locked {
        let count = refs.len();
        let s = if count == 1 { "" } else { "s" };
        return refuse(
            HyperframesStage::ExternalRefs,
            format!(
                "CUI lockdown: index.html references {count} external URL{s} ({shown}). Headless Chrome would fetch them during the render; vendor the assets into the project first."
            ),
        );
    }
    Ok(format!(
        "index.html references external URLs ({shown}); the render is not offline and not deterministic until they are vendored."
    ))
}

/// The job's line and limits.
#[derive(Debug, Clone, Copy)]
pub struct HyperframesRunOptions<'a> {
    /// Stored as the artifact's prompt.
    pub label: &'a str,
    /// Kill the render after this long.
    pub timeout_ms: Option<f64>,
    /// The preflight's note.
    pub note: &'a str,
    /// The CUI lockdown.
    pub locked: bool,
}

/// What a run returns.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HyperframesRunResult {
    /// Rendered and stored.
    pub ok: bool,
    /// Where it stopped.
    pub stage: HyperframesStage,
    /// Why not.
    pub error: String,
    /// The stored video.
    pub artifact: Option<CreatorArtifact>,
    /// What ran, in words.
    pub note: String,
}

/// JS `s.trim().split("\n").slice(-6).join("\n").slice(-800)`.
pub(crate) fn last_lines(s: &str) -> &str {
    let s = js_trim(s);
    let start = s.rmatch_indices('\n').nth(5).map_or(0, |(i, _)| i + 1);
    tail_utf16(&s[start..], 800)
}

/// A positive timeout, at most a day; anything else is `default`.
pub(crate) fn run_timeout_ms(asked: Option<f64>, default: u64) -> u64 {
    /// A day.
    const MAX: f64 = 86_400_000.0;
    asked
        .filter(|t| t.is_finite() && *t > 0.0)
        .map_or(default, |t| {
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "between 1 and a day"
            )]
            let ms = t.clamp(1.0, MAX) as u64;
            ms
        })
}

/// The exit code in words.
pub(crate) fn exit_words(code: Option<i64>) -> String {
    code.map_or_else(|| "killed".to_string(), |c| c.to_string())
}

/// What the child said, on whichever stream.
pub(crate) fn said(out: &SpawnResult) -> &str {
    if out.stderr.is_empty() {
        &out.stdout
    } else {
        &out.stderr
    }
}

/// Lint, render, store and settle the job. The caller has created and started the job.
pub fn run_hyperframes_render<S, F, J, A>(
    deps: &mut HyperframesDeps<'_, S, F, J, A>,
    base: &str,
    job_id: &str,
    plan: &HyperframesPlan,
    opts: &HyperframesRunOptions<'_>,
) -> HyperframesRunResult
where
    S: HyperframesSpawn,
    F: RenderFiles,
    J: JobIo,
    A: ArtifactIo,
{
    match render(deps, base, job_id, plan, opts) {
        Ok((artifact, elapsed)) => {
            finish_job(deps.job_io, base, job_id, JobOutcome::Done, "");
            let note = format!("{} Rendered in {elapsed}ms.", opts.note);
            HyperframesRunResult {
                ok: true,
                stage: HyperframesStage::Done,
                error: String::new(),
                artifact: Some(artifact),
                note: js_trim(&note).to_string(),
            }
        }
        Err(HyperframesRefusal { stage, error }) => {
            finish_job(deps.job_io, base, job_id, JobOutcome::Failed, &error);
            HyperframesRunResult {
                ok: false,
                stage,
                error,
                artifact: None,
                note: opts.note.to_string(),
            }
        }
    }
}

/// The stored video and how long the render took.
fn render<S, F, J, A>(
    deps: &mut HyperframesDeps<'_, S, F, J, A>,
    base: &str,
    job_id: &str,
    plan: &HyperframesPlan,
    opts: &HyperframesRunOptions<'_>,
) -> Result<(CreatorArtifact, i64), HyperframesRefusal>
where
    S: HyperframesSpawn,
    F: RenderFiles,
    J: JobIo,
    A: ArtifactIo,
{
    let fail = |stage, error: String| HyperframesRefusal { stage, error };
    let env = hyperframes_env(deps.env);
    let mut spawn_opts = HyperframesSpawnOptions {
        cwd: &plan.project_dir,
        timeout_ms: LINT_TIMEOUT_MS,
        env: &env,
        offline: opts.locked,
    };
    let lint = start_child(deps.spawn, &plan.lint_argv, &spawn_opts).map_err(|e| {
        let why = slice_utf16(&e, 300);
        fail(
            HyperframesStage::Lint,
            format!("hyperframes lint did not run: {why}"),
        )
    })?;
    if lint.code != Some(0) {
        let (code, words) = (exit_words(lint.code), last_lines(said(&lint)));
        return Err(fail(
            HyperframesStage::Lint,
            format!("hyperframes lint failed (exit {code}). {words}"),
        ));
    }

    let started_at = (deps.now)();
    spawn_opts.timeout_ms = run_timeout_ms(opts.timeout_ms, DEFAULT_TIMEOUT_MS);
    let out = start_child(deps.spawn, &plan.render_argv, &spawn_opts).map_err(|e| {
        let why = slice_utf16(&e, 300);
        fail(
            HyperframesStage::Render,
            format!("hyperframes render did not run: {why}"),
        )
    })?;
    if out.code != Some(0) {
        let (code, words) = (exit_words(out.code), last_lines(said(&out)));
        return Err(fail(
            HyperframesStage::Render,
            format!("hyperframes render failed (exit {code}). {words}"),
        ));
    }
    if !deps.files.exists(&plan.out_path) {
        return Err(fail(
            HyperframesStage::Render,
            "hyperframes render exited 0 but wrote no output file.".to_string(),
        ));
    }
    let max = u64::try_from(MAX_MEDIA_BYTES).expect("usize fits u64");
    let bytes = deps.files.read_bytes(&plan.out_path, max).map_err(|_| {
        fail(
            HyperframesStage::Store,
            "The rendered file could not be read back.".to_string(),
        )
    })?;
    let stored = store_artifact(
        deps.artifact_io,
        base,
        &StoreArtifactInput {
            kind: ArtifactKind::Video,
            bytes: &bytes,
            mime: plan.mime(),
            source: "hyperframes",
            prompt: Some(opts.label),
            ..StoreArtifactInput::default()
        },
    )
    .map_err(|e| fail(HyperframesStage::Store, e))?;
    record_job_artifact(deps.job_io, base, job_id, &stored.artifact.id);
    let elapsed = (deps.now)().saturating_sub(started_at).max(0);
    Ok((stored.artifact, elapsed))
}
