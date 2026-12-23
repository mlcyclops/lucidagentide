// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/creator_openfilm.ts` (CREATOR-OPENFILM, ADR-0457): check and render one `OpenFilm` film
//! on this machine.
//!
//! A pure planner decides what to run as fixed argument vectors; the runners are the only place those vectors
//! meet a process, the job ledger and the artifact store. Only `--version`, `look` and `render` ever run, with
//! an allowlisted environment and the opt-outs forced. Under CUI lockdown a project that references an external
//! URL, or that cannot be scanned in full, is refused. Everything the film says is untrusted text.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::creator_dgx_vision::untrusted_text;
use crate::creator_hyperframes::{
    ChildEnv, DirEntryKind, HyperframesDeclared, HyperframesFormat, HyperframesSpawn,
    HyperframesSpawnOptions, RenderFiles, add_ref, allowed_env, argv_unsafe, check_project_dir,
    exit_words, find_external_refs, first_refs, is_absolute, is_shell_launcher, last_lines, normal,
    run_timeout_ms, said,
};
use crate::creator_image::{
    ArtifactIo, ArtifactKind, CreatorArtifact, MAX_MEDIA_BYTES, StoreArtifactInput, store_artifact,
};
use crate::creator_jobs::{JobIo, JobOutcome, finish_job, record_job_artifact};
use crate::jsutil::{is_js_ws, js_num_string, js_trim, slice_utf16, to_fixed};

/// The launcher an endpoint declares.
pub type OpenfilmDeclared<'a> = HyperframesDeclared<'a>;

/// Subcommands LUCID never runs, wherever they appear, in any case.
pub const OPENFILM_REFUSED_WORDS: [&str; 6] =
    ["get", "open", "update", "skill", "skills", "doctor"];
/// Launchers that fetch code at run time, by base name without extension.
pub const OPENFILM_PACKAGE_RUNNERS: [&str; 7] =
    ["npx", "npm", "pnpm", "pnpx", "bunx", "yarn", "dlx"];
/// Under CUI lockdown the browser download goes here: a loopback port nothing listens on.
pub const OPENFILM_LOCKED_DOWNLOAD_HOST: &str = "http://127.0.0.1:9";
/// The CLI's "Studio has shown this project" flag, relative to the project.
pub const OPENFILM_OPENED_MARKER: &str = ".film/opened";
/// Where `look` writes its PNGs, relative to the project.
pub const OPENFILM_LOOK_DIR: &str = ".film/cache/look";
/// Most sheets stored from one look.
pub const OPENFILM_MAX_SHEETS: usize = 4;
/// Most frames in one sheet.
pub const OPENFILM_LOOK_COUNT_MAX: u32 = 200;
/// Frames per second when none is asked for.
pub const OPENFILM_FPS_DEFAULT: f64 = 30.0;
/// The largest time on a command line.
pub const OPENFILM_MAX_SECONDS: f64 = 1_000_000.0;
/// Most pages, scripts and stylesheets scanned.
pub const OPENFILM_SCAN_MAX_FILES: usize = 2000;
/// Most folders scanned.
pub const OPENFILM_SCAN_MAX_DIRS: usize = 2000;
/// The largest file scanned.
pub const OPENFILM_SCAN_MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

const ENV_ALLOW: &[&str] = &[
    "PATH",
    "Path",
    "PATHEXT",
    "SystemRoot",
    "SYSTEMROOT",
    "windir",
    "SystemDrive",
    "COMSPEC",
    "OS",
    "TEMP",
    "TMP",
    "TMPDIR",
    "HOME",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
    "CommonProgramFiles",
    "CommonProgramFiles(x86)",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TZ",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_RUNTIME_DIR",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "FONTCONFIG_PATH",
    "FONTCONFIG_FILE",
    "PLAYWRIGHT_BROWSERS_PATH",
];

/// The child's environment: the allowlist, then the forced opt-outs, which nothing can override.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "`locked` is the lockdown flag, as in the TS signature"
)]
pub fn openfilm_env(base: &[(OsString, OsString)], home: &str, locked: bool) -> ChildEnv {
    let mut env = allowed_env(base, ENV_ALLOW);
    env.insert("OPENFILM_NO_BROWSER", "1".into());
    env.insert("OPENFILM_NO_UPDATE_CHECK", "1".into());
    env.insert("DO_NOT_TRACK", "1".into());
    env.insert("OPENFILM_HOME", home.into());
    if locked {
        env.insert(
            "PLAYWRIGHT_DOWNLOAD_HOST",
            OPENFILM_LOCKED_DOWNLOAD_HOST.into(),
        );
        env.insert(
            "PLAYWRIGHT_CHROMIUM_DOWNLOAD_HOST",
            OPENFILM_LOCKED_DOWNLOAD_HOST.into(),
        );
    }
    env
}

/// The file name without its last extension, lowercase.
fn base_name(path: &str) -> String {
    let path = normal(path);
    let name = path
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim_end_matches([' ', '.']);
    name.rsplit_once('.')
        .map_or(name, |(stem, _)| stem)
        .to_lowercase()
}

/// Check the declared launcher and give the start of every argv.
///
/// # Errors
///
/// Why nothing may run: no executable, control characters, a shell launcher, a package runner or a refused
/// subcommand.
pub fn check_openfilm_launcher(d: &OpenfilmDeclared<'_>) -> Result<Vec<String>, String> {
    let exe = js_trim(d.exe);
    if exe.is_empty() {
        return Err(
            "No OpenFilm executable is declared. Add it in Creator Studio first.".to_string(),
        );
    }
    if argv_unsafe(exe) {
        return Err("The OpenFilm executable path carries control characters.".to_string());
    }
    if is_shell_launcher(exe) {
        return Err(format!(
            "{exe} is a shell launcher. Declare node plus node_modules/openfilm/bin/openfilm.mjs as the first arg, so no shell interprets the argv."
        ));
    }
    if OPENFILM_PACKAGE_RUNNERS.contains(&base_name(exe).as_str()) {
        return Err(format!(
            "{exe} is a package runner that fetches code at run time. Install openfilm once, then declare node plus node_modules/openfilm/bin/openfilm.mjs."
        ));
    }
    for arg in d.prefix_args {
        if argv_unsafe(arg) {
            return Err("A declared OpenFilm arg carries control characters.".to_string());
        }
        let word = js_trim(arg);
        if OPENFILM_REFUSED_WORDS.contains(&word.to_lowercase().as_str()) {
            return Err(format!(
                "The declared args name the \"{word}\" subcommand, which LUCID never runs: only look and render do."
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
/// As [`check_openfilm_launcher`].
pub fn openfilm_version_argv(d: &OpenfilmDeclared<'_>) -> Result<Vec<String>, String> {
    let mut argv = check_openfilm_launcher(d)?;
    argv.push("--version".to_string());
    Ok(argv)
}

/// A time as the CLI reads it, plain decimals only.
fn seconds(t: f64) -> Option<String> {
    (t.is_finite() && (0.0..=OPENFILM_MAX_SECONDS).contains(&t))
        .then(|| js_num_string(to_fixed(t, 3)))
}

/// What [`plan_openfilm_look`] decides from.
#[derive(Debug, Clone, Copy)]
pub struct OpenfilmLookPlanInput<'a> {
    /// The launcher.
    pub declared: OpenfilmDeclared<'a>,
    /// The folder holding `film.html`.
    pub project_dir: &'a str,
    /// One frame at full size. Exclusive with `range`.
    pub at: Option<f64>,
    /// A stretch in seconds.
    pub range: Option<(f64, f64)>,
    /// Frames in the sheet, a whole number from 1 to 200.
    pub count: Option<f64>,
    /// Managed workspace roots.
    pub roots: &'a [String],
}

/// What `look` would run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenfilmLookPlan {
    /// The argv.
    pub argv: Vec<String>,
    /// The project folder.
    pub project_dir: String,
}

/// Decide what `look` would run. Pure.
///
/// # Errors
///
/// Why nothing will run.
pub fn plan_openfilm_look(input: &OpenfilmLookPlanInput<'_>) -> Result<OpenfilmLookPlan, String> {
    let mut argv = check_openfilm_launcher(&input.declared)?;
    let dir = check_project_dir(input.project_dir, input.roots, "OpenFilm", "film.html")?;
    if input.at.is_some() && input.range.is_some() {
        return Err("Look at one time or one range, not both.".to_string());
    }
    argv.push("look".to_string());
    if let Some(at) = input.at {
        argv.push(seconds(at).ok_or_else(|| {
            format!("at must be a finite number of seconds from 0 to {OPENFILM_MAX_SECONDS}.")
        })?);
    }
    if let Some((from, to)) = input.range {
        let (Some(a), Some(b)) = (seconds(from), seconds(to)) else {
            return Err(format!(
                "range must be two finite numbers of seconds from 0 to {OPENFILM_MAX_SECONDS}."
            ));
        };
        // Compared as written, after rounding.
        if to_fixed(from, 3) >= to_fixed(to, 3) {
            return Err("range must end after it starts.".to_string());
        }
        argv.push(format!("{a}-{b}"));
    }
    if let Some(n) = input.count {
        if !(n.fract() == 0.0 && (1.0..=f64::from(OPENFILM_LOOK_COUNT_MAX)).contains(&n)) {
            return Err(format!(
                "count must be a whole number from 1 to {OPENFILM_LOOK_COUNT_MAX}."
            ));
        }
        argv.push("--count".to_string());
        argv.push(js_num_string(n));
    }
    Ok(OpenfilmLookPlan {
        argv,
        project_dir: dir.to_string(),
    })
}

/// What [`plan_openfilm_render`] decides from.
#[derive(Debug, Clone, Copy)]
pub struct OpenfilmRenderPlanInput<'a> {
    /// The launcher.
    pub declared: OpenfilmDeclared<'a>,
    /// The folder holding `film.html`.
    pub project_dir: &'a str,
    /// LUCID's own output path.
    pub out_path: &'a str,
    /// `mp4` (default), `webm` or `mov`.
    pub format: Option<&'a str>,
    /// 1 to 240, default 30.
    pub fps: Option<f64>,
    /// `--4k`.
    pub four_k: bool,
    /// `--blur`.
    pub blur: bool,
    /// Managed workspace roots.
    pub roots: &'a [String],
}

/// What `render` would run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenfilmRenderPlan {
    /// The argv.
    pub argv: Vec<String>,
    /// The project folder.
    pub project_dir: String,
    /// The output path.
    pub out_path: String,
    /// The container.
    pub format: HyperframesFormat,
}

impl OpenfilmRenderPlan {
    /// The output's media type.
    pub const fn mime(&self) -> &'static str {
        self.format.mime()
    }
}

/// Decide what `render` would run. Pure.
///
/// # Errors
///
/// Why nothing will run.
pub fn plan_openfilm_render(
    input: &OpenfilmRenderPlanInput<'_>,
) -> Result<OpenfilmRenderPlan, String> {
    let mut argv = check_openfilm_launcher(&input.declared)?;
    let format = input.format.unwrap_or("mp4");
    let Some(format) = HyperframesFormat::ALL
        .into_iter()
        .find(|f| f.as_str() == format)
    else {
        return Err("format must be one of mp4, webm, mov.".to_string());
    };
    let fps = input.fps.unwrap_or(OPENFILM_FPS_DEFAULT);
    if !(1.0..=240.0).contains(&fps) {
        return Err("fps must be a number from 1 to 240.".to_string());
    }
    let dir = check_project_dir(input.project_dir, input.roots, "OpenFilm", "film.html")?;
    let out = input.out_path;
    if out.is_empty()
        || argv_unsafe(out)
        || !is_absolute(out)
        || normal(out).split('/').any(|part| part == "..")
    {
        return Err("The render output path must be absolute.".to_string());
    }
    let extension = format.as_str();
    if !out.to_lowercase().ends_with(&format!(".{extension}")) {
        return Err(format!("The render output path must end in .{extension}."));
    }
    let fps = js_num_string(to_fixed(fps, 3));
    argv.extend(["render", "--out", out, "--fps", &fps, "--workers", "1"].map(str::to_string));
    if format != HyperframesFormat::Mp4 {
        argv.push("--alpha".to_string());
    }
    if input.four_k {
        argv.push("--4k".to_string());
    }
    // No --subtitles: the released CLI rejects it as an unknown option.
    if input.blur {
        argv.push("--blur".to_string());
    }
    Ok(OpenfilmRenderPlan {
        argv,
        project_dir: dir.to_string(),
        out_path: out.to_string(),
        format,
    })
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a constant pattern compiles")
}

/// JS `\s` as class members.
const WS: &str = r"\t\n\x0B\x0C\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";

/// Namespace URIs name a vocabulary; nothing fetches them.
static NAMESPACE: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"^(?i-u:https?://www\.w3\.org/(2000/svg|1999/xhtml|1999/xlink|1998/Math/MathML|XML/1998/namespace|2000/xmlns/?))$",
    )
});
static URL_LITERAL: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r#"["'`][{WS}]*((?:(?i-u:https?:))?//[^"'`{WS}]+)"#
    ))
});
/// A `<script>` or `<style>` element and its text.
static INLINE_CODE: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"(?i-u:<script\b)[^>]*>((?s).*?)(?i-u:</script)[{WS}]*>|(?i-u:<style\b)[^>]*>((?s).*?)(?i-u:</style)[{WS}]*>"
    ))
});

/// Every quoted absolute or protocol-relative URL literal in script or stylesheet text.
pub fn find_url_literals(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for found in URL_LITERAL.captures_iter(text) {
        if !NAMESPACE.is_match(&found[1]) {
            add_ref(&mut out, &found[1]);
        }
    }
    out
}

/// How a project file is read for URLs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Html,
    Css,
    Script,
}

/// The kind of a file that is scanned.
fn kind_of(name: &str) -> Option<Kind> {
    let (_, extension) = name.rsplit_once('.')?;
    Some(match extension.to_ascii_lowercase().as_str() {
        "html" | "htm" => Kind::Html,
        "css" => Kind::Css,
        "js" | "mjs" => Kind::Script,
        _ => return None,
    })
}

/// The external URLs one project file references, by its kind.
pub fn find_openfilm_external_refs(name: &str, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |urls: Vec<String>| urls.iter().for_each(|u| add_ref(&mut out, u));
    match kind_of(name) {
        Some(Kind::Html) => {
            add(find_external_refs(text));
            for found in INLINE_CODE.captures_iter(text) {
                let code = found.get(1).or_else(|| found.get(2));
                add(find_url_literals(code.map_or("", |m| m.as_str())));
            }
        }
        Some(Kind::Css) => {
            add(find_external_refs(text));
            add(find_url_literals(text));
        }
        _ => add(find_url_literals(text)),
    }
    out
}

/// What a walk of the project found.
pub(crate) struct ProjectScan {
    refs: Vec<String>,
    /// Every quoted URL anywhere in a page; only a locked run looks at these.
    literals: Vec<String>,
    unscanned: Vec<String>,
    truncated: bool,
}

/// Walk the project and collect external references. Dot folders and `node_modules` are skipped.
///
/// Stricter than the original: a locked run also counts every quoted URL anywhere in a page, so an event
/// handler or an oddly closed script is not missed.
pub(crate) fn scan_project(files: &mut impl RenderFiles, root: &str) -> ProjectScan {
    let mut scan = ProjectScan {
        refs: Vec::new(),
        literals: Vec::new(),
        unscanned: Vec::new(),
        truncated: false,
    };
    let mut count = 0;
    let mut dirs = 0;
    let mut queue = VecDeque::from([root.to_string()]);
    'walk: while let Some(dir) = queue.pop_front() {
        dirs += 1;
        if dirs > OPENFILM_SCAN_MAX_DIRS {
            scan.truncated = true;
            break;
        }
        let Ok(entries) = files.list_dir(&dir) else {
            scan.unscanned.push(dir);
            continue;
        };
        for entry in entries {
            if entry.name.starts_with('.') || entry.name == "node_modules" {
                continue;
            }
            let path = format!("{dir}/{}", entry.name);
            match entry.kind {
                DirEntryKind::Dir => queue.push_back(path),
                DirEntryKind::Other => scan.unscanned.push(path),
                DirEntryKind::File => {
                    let Some(kind) = kind_of(&entry.name) else {
                        continue;
                    };
                    count += 1;
                    if count > OPENFILM_SCAN_MAX_FILES {
                        scan.truncated = true;
                        break 'walk;
                    }
                    let Ok(text) = read_bounded(files, &path) else {
                        scan.unscanned.push(path);
                        continue;
                    };
                    if kind == Kind::Html {
                        for url in find_url_literals(&text) {
                            add_ref(&mut scan.literals, &untrusted_text(&url, 200));
                        }
                    }
                    for url in find_openfilm_external_refs(&entry.name, &text) {
                        add_ref(&mut scan.refs, &untrusted_text(&url, 200));
                    }
                }
            }
        }
    }
    scan.unscanned = scan
        .unscanned
        .iter()
        .map(|p| {
            let shown = p
                .strip_prefix(root)
                .and_then(|rest| rest.strip_prefix('/'))
                .unwrap_or(p);
            untrusted_text(shown, 120)
        })
        .collect();
    scan
}

fn read_bounded(files: &mut impl RenderFiles, path: &str) -> io::Result<String> {
    if files.file_size(path)? > OPENFILM_SCAN_MAX_FILE_BYTES {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    files.read_text(path, OPENFILM_SCAN_MAX_FILE_BYTES)
}

fn plural(n: usize, word: &str) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("{n} {word}{s}")
}

impl ProjectScan {
    /// Why a locked run may not start. `subject` names what references, `browser` what would fetch and `when`
    /// while doing what.
    pub(crate) fn refuse_locked(
        &self,
        subject: &str,
        browser: &str,
        when: &str,
    ) -> Result<(), String> {
        if !self.unscanned.is_empty() {
            let items = plural(self.unscanned.len(), "project item");
            let shown = first_refs(&self.unscanned);
            let mb = OPENFILM_SCAN_MAX_FILE_BYTES / 1024 / 1024;
            return Err(format!(
                "CUI lockdown: {items} could not be scanned for external URLs ({shown}): a link, an unreadable file, or a file over {mb} MB. Nothing was started."
            ));
        }
        if self.truncated {
            return Err(format!(
                "CUI lockdown: the project holds more than {OPENFILM_SCAN_MAX_FILES} pages, scripts, and stylesheets (or {OPENFILM_SCAN_MAX_DIRS} folders), so it could not be fully scanned for external URLs. Nothing was started."
            ));
        }
        let mut all = self.refs.clone();
        for url in &self.literals {
            add_ref(&mut all, url);
        }
        if !all.is_empty() {
            let urls = plural(all.len(), "external URL");
            let shown = first_refs(&all);
            return Err(format!(
                "CUI lockdown: {subject} references {urls} ({shown}). {browser} would fetch them while {when}; vendor the assets into the project first."
            ));
        }
        Ok(())
    }
}

/// Where a run stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum OpenfilmStage {
    /// No executable.
    MissingExe,
    /// No `film.html`.
    MissingProject,
    /// External URLs under lockdown.
    ExternalRefs,
    /// No usable `OPENFILM_HOME`.
    Env,
    /// The marker could not be written.
    Marker,
    /// `look` failed.
    Look,
    /// `render` failed.
    Render,
    /// The video could not be stored.
    Store,
    /// Finished.
    Done,
}

/// Why a run may not start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OpenfilmRefusal {
    /// Where.
    pub stage: OpenfilmStage,
    /// Why.
    pub error: String,
}

fn refusal(stage: OpenfilmStage, error: impl Into<String>) -> OpenfilmRefusal {
    OpenfilmRefusal {
        stage,
        error: error.into(),
    }
}

/// Check the files the plan names and scan the project, before a job is recorded. The answer is a note.
///
/// # Errors
///
/// A missing executable or `film.html`, or under lockdown an external URL or anything that could not be
/// scanned.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "`locked` is the lockdown flag, as in the TS signature"
)]
pub fn preflight_openfilm(
    files: &mut impl RenderFiles,
    project_dir: &str,
    exe: &str,
    locked: bool,
) -> Result<String, OpenfilmRefusal> {
    if !files.exists(exe) {
        return Err(refusal(
            OpenfilmStage::MissingExe,
            format!("The OpenFilm executable is not there: {exe}."),
        ));
    }
    let root = normal(project_dir);
    if !files.exists(&format!("{root}/film.html")) {
        return Err(refusal(
            OpenfilmStage::MissingProject,
            format!("There is no film.html in {project_dir}. Nothing was started."),
        ));
    }
    let scan = scan_project(files, &root);
    if locked {
        scan.refuse_locked("the film", "Chromium", "drawing")
            .map_err(|error| refusal(OpenfilmStage::ExternalRefs, error))?;
        return Ok(String::new());
    }
    let mut notes = Vec::new();
    if !scan.refs.is_empty() {
        let shown = first_refs(&scan.refs);
        notes.push(format!(
            "The film references external URLs ({shown}); it is not offline and not deterministic until they are vendored."
        ));
    }
    if !scan.unscanned.is_empty() || scan.truncated {
        notes.push("Part of the project could not be scanned for external URLs.".to_string());
    }
    Ok(notes.join(" "))
}

/// A look's parsed output. Every string is film-derived and untrusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenfilmLookParse {
    /// Exit 0, a head line and no errors.
    pub ok: bool,
    /// The exit code.
    pub exit_code: Option<i64>,
    /// The `film ...` line.
    pub head: String,
    /// The error lines.
    pub errors: Vec<String>,
    /// The warning lines.
    pub warnings: Vec<String>,
    /// The passed checks.
    pub passed: Vec<String>,
    /// Sounds and edits.
    pub notes: Vec<String>,
    /// The listed files, resolved against the project but not yet confined.
    pub files: Vec<String>,
}

/// The parse with the files replaced by the stored pictures' artifact ids.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenfilmLookVerdict {
    /// Exit 0, a head line and no errors.
    pub ok: bool,
    /// The exit code.
    pub exit_code: Option<i64>,
    /// The `film ...` line.
    pub head: String,
    /// The error lines.
    pub errors: Vec<String>,
    /// The warning lines.
    pub warnings: Vec<String>,
    /// The passed checks.
    pub passed: Vec<String>,
    /// Sounds and edits.
    pub notes: Vec<String>,
    /// Artifact ids.
    pub sheets: Vec<String>,
}

const LINE_MAX: usize = 600;
const HEAD_MAX: usize = 200;
const LIST_MAX: usize = 200;
const PATH_MAX: usize = 1024;

/// Where a marked line goes.
const ERRORS: usize = 0;
const WARNINGS: usize = 1;
const PASSED: usize = 2;
const NOTES: usize = 3;

/// Parse `look`'s output. `cwd` is the project folder the CLI ran in. Pure.
pub fn parse_openfilm_look(stdout: &str, code: Option<i64>, cwd: &str) -> OpenfilmLookParse {
    let mut head = String::new();
    let mut lists: [Vec<String>; 4] = Default::default();
    let mut files = Vec::new();
    let mut last: Option<usize> = None;
    let stdout = stdout.replace('\r', "");
    for raw in stdout.split('\n') {
        if head.is_empty() {
            if raw
                .strip_prefix("film")
                .is_some_and(|rest| rest.starts_with(is_js_ws))
            {
                head = untrusted_text(raw, HEAD_MAX);
            }
            continue;
        }
        if raw.starts_with("        ") {
            if let Some(line) = last.and_then(|list| lists[list].last_mut()) {
                *line = untrusted_text(&format!("{line} {}", js_trim(raw)), LINE_MAX);
            }
            continue;
        }
        let mut chars = raw.chars();
        let mark = chars.next();
        let rest = js_trim(chars.as_str());
        let (bucket, text) = match mark {
            Some('✗') => (ERRORS, rest),
            Some('!') => (WARNINGS, rest),
            Some('✓') => (PASSED, rest),
            Some('♪' | '✎') => (NOTES, js_trim(raw)),
            other => {
                last = None;
                if other == Some('→') {
                    let path = untrusted_text(rest, PATH_MAX);
                    if !path.is_empty() && files.len() < LIST_MAX {
                        files.push(if is_absolute(&path) || cwd.is_empty() {
                            path
                        } else {
                            format!("{}/{}", normal(cwd), normal(&path))
                        });
                    }
                }
                continue;
            }
        };
        last = None;
        let target = &mut lists[bucket];
        if target.len() < LIST_MAX {
            target.push(untrusted_text(text, LINE_MAX));
            last = Some(bucket);
        }
    }
    let [errors, warnings, passed, notes] = lists;
    OpenfilmLookParse {
        ok: code == Some(0) && errors.is_empty() && !head.is_empty(),
        exit_code: code,
        head,
        errors,
        warnings,
        passed,
        notes,
        files,
    }
}

const DEFAULT_LOOK_TIMEOUT_MS: u64 = 900_000;
const DEFAULT_RENDER_TIMEOUT_MS: u64 = 1_800_000;
const PNG_MAGIC: &[u8] = &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

/// The pixel size of a PNG, or `None` for anything else.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() <= 24 || !bytes.starts_with(PNG_MAGIC) {
        return None;
    }
    let u32_at = |at: usize| {
        let four = bytes[at..at + 4].try_into().expect("four bytes");
        u32::from_be_bytes(four)
    };
    Some((u32_at(16), u32_at(20)))
}

/// Whether `path` is a `.png` inside `<project>/.film/cache/look/`.
#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "the path is lowercased, and a file named `.png` counts"
)]
pub fn is_look_sheet_path(project_dir: &str, path: &str) -> bool {
    let p = normal(path).to_lowercase();
    if !is_absolute(&p)
        || p.split('/').any(|part| part == ".." || part == ".")
        || !p.ends_with(".png")
    {
        return false;
    }
    let dir = format!("{}/{OPENFILM_LOOK_DIR}/", normal(project_dir)).to_lowercase();
    p.len() > dir.len() && p.starts_with(&dir)
}

/// The files a run reads and writes.
pub trait OpenfilmFiles: RenderFiles {
    /// Create `dir` and its parents.
    ///
    /// # Errors
    ///
    /// It could not be created.
    fn ensure_dir(&mut self, dir: &str) -> io::Result<()>;
    /// Create an empty file. Never follow a link or truncate what is there.
    ///
    /// # Errors
    ///
    /// It could not be created.
    fn create_marker(&mut self, path: &str) -> io::Result<()>;
}

/// The seams a run needs.
pub struct OpenfilmDeps<'a, S: HyperframesSpawn, F: OpenfilmFiles, J: JobIo, A: ArtifactIo> {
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

impl<S: HyperframesSpawn, F: OpenfilmFiles, J: JobIo, A: ArtifactIo> fmt::Debug
    for OpenfilmDeps<'_, S, F, J, A>
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenfilmDeps").finish_non_exhaustive()
    }
}

/// The job's line and limits.
#[derive(Debug, Clone, Copy, Default)]
pub struct OpenfilmRunOptions<'a> {
    /// Stored as the artifact's prompt.
    pub label: &'a str,
    /// `OPENFILM_HOME`: a LUCID-owned folder, absolute.
    pub home: &'a str,
    /// The CUI lockdown.
    pub locked: bool,
    /// Kill the child after this long.
    pub timeout_ms: Option<f64>,
    /// The preflight's note.
    pub note: &'a str,
}

/// What [`run_openfilm_look`] returns.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OpenfilmLookRunResult {
    /// The job settled done; the film may still have errors.
    pub ok: bool,
    /// Where it stopped.
    pub stage: OpenfilmStage,
    /// Why not.
    pub error: String,
    /// What `look` said.
    pub verdict: Option<OpenfilmLookVerdict>,
    /// What ran, in words.
    pub note: String,
}

/// What [`run_openfilm_render`] returns.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OpenfilmRenderRunResult {
    /// Rendered and stored.
    pub ok: bool,
    /// Where it stopped.
    pub stage: OpenfilmStage,
    /// Why not.
    pub error: String,
    /// The stored video.
    pub artifact: Option<CreatorArtifact>,
    /// What ran, in words.
    pub note: String,
}

/// The environment plus the `.film/opened` marker, or why the run cannot start safely.
fn prepare(
    files: &mut impl OpenfilmFiles,
    base_env: &[(OsString, OsString)],
    project_dir: &str,
    opts: &OpenfilmRunOptions<'_>,
) -> Result<ChildEnv, OpenfilmRefusal> {
    let home = js_trim(opts.home);
    if home.is_empty() || argv_unsafe(home) || !is_absolute(home) {
        return Err(refusal(
            OpenfilmStage::Env,
            "OPENFILM_HOME must be an absolute LUCID-owned folder.",
        ));
    }
    files.ensure_dir(home).map_err(|_| {
        refusal(
            OpenfilmStage::Env,
            "The OpenFilm home folder could not be created.",
        )
    })?;
    let project = normal(project_dir);
    let marker = format!("{project}/{OPENFILM_OPENED_MARKER}");
    if !files.exists(&marker) {
        files
            .ensure_dir(&format!("{project}/.film"))
            .and_then(|()| files.create_marker(&marker))
            .map_err(|_| {
                refusal(
                    OpenfilmStage::Marker,
                    "Could not write .film/opened in the project; without it openfilm would start a detached Studio server, so nothing was started.",
                )
            })?;
    }
    Ok(openfilm_env(base_env, home, opts.locked))
}

/// Run one child, or say why it did not run.
fn spawn(
    spawner: &mut impl HyperframesSpawn,
    argv: &[String],
    cwd: &str,
    env: &ChildEnv,
    timeout_ms: u64,
) -> Result<crate::creator_blender::SpawnResult, String> {
    let opts = HyperframesSpawnOptions {
        cwd,
        timeout_ms,
        env,
    };
    spawner
        .spawn(argv, &opts)
        .map_err(|e| untrusted_text(&slice_utf16(&e, 300), 300))
}

fn tail(out: &crate::creator_blender::SpawnResult) -> String {
    untrusted_text(last_lines(said(out)), 800)
}

/// Run `openfilm look`, store its pictures and settle the job. The caller has created and started the job.
pub fn run_openfilm_look<S, F, J, A>(
    deps: &mut OpenfilmDeps<'_, S, F, J, A>,
    base: &str,
    job_id: &str,
    plan: &OpenfilmLookPlan,
    opts: &OpenfilmRunOptions<'_>,
) -> OpenfilmLookRunResult
where
    S: HyperframesSpawn,
    F: OpenfilmFiles,
    J: JobIo,
    A: ArtifactIo,
{
    match look(deps, base, job_id, plan, opts) {
        Ok((verdict, skipped)) => {
            finish_job(deps.job_io, base, job_id, JobOutcome::Done, "");
            let mut note = opts.note.to_string();
            if skipped > 0 {
                if !note.is_empty() {
                    note.push(' ');
                }
                let left = plural(skipped, "listed picture");
                let why = format!(
                    "{left} not stored (outside .film/cache/look, not a PNG, or over {OPENFILM_MAX_SHEETS})."
                );
                note.push_str(&why);
            }
            OpenfilmLookRunResult {
                ok: true,
                stage: OpenfilmStage::Done,
                error: String::new(),
                verdict: Some(verdict),
                note,
            }
        }
        Err(OpenfilmRefusal { stage, error }) => {
            finish_job(deps.job_io, base, job_id, JobOutcome::Failed, &error);
            OpenfilmLookRunResult {
                ok: false,
                stage,
                error,
                verdict: None,
                note: opts.note.to_string(),
            }
        }
    }
}

/// The verdict and how many listed pictures were left out.
fn look<S, F, J, A>(
    deps: &mut OpenfilmDeps<'_, S, F, J, A>,
    base: &str,
    job_id: &str,
    plan: &OpenfilmLookPlan,
    opts: &OpenfilmRunOptions<'_>,
) -> Result<(OpenfilmLookVerdict, usize), OpenfilmRefusal>
where
    S: HyperframesSpawn,
    F: OpenfilmFiles,
    J: JobIo,
    A: ArtifactIo,
{
    let env = prepare(deps.files, deps.env, &plan.project_dir, opts)?;
    let timeout = run_timeout_ms(opts.timeout_ms, DEFAULT_LOOK_TIMEOUT_MS);
    let out = spawn(deps.spawn, &plan.argv, &plan.project_dir, &env, timeout).map_err(|e| {
        refusal(
            OpenfilmStage::Look,
            format!("openfilm look did not run: {e}"),
        )
    })?;
    let parsed = parse_openfilm_look(&out.stdout, out.code, &plan.project_dir);
    if !matches!(out.code, Some(0 | 1)) || parsed.head.is_empty() {
        let message = format!(
            "openfilm look failed (exit {}). {}",
            exit_words(out.code),
            tail(&out)
        );
        return Err(refusal(OpenfilmStage::Look, js_trim(&message)));
    }
    let max = u64::try_from(MAX_MEDIA_BYTES).expect("usize fits u64");
    let mut sheets = Vec::new();
    let mut skipped = 0;
    for file in &parsed.files {
        if sheets.len() >= OPENFILM_MAX_SHEETS
            || !is_look_sheet_path(&plan.project_dir, file)
            || !deps.files.exists(file)
        {
            skipped += 1;
            continue;
        }
        let Ok(bytes) = deps.files.read_bytes(file, max) else {
            skipped += 1;
            continue;
        };
        let Some((width, height)) = png_size(&bytes) else {
            skipped += 1;
            continue;
        };
        let stored = store_artifact(
            deps.artifact_io,
            base,
            &StoreArtifactInput {
                kind: ArtifactKind::Image,
                bytes: &bytes,
                mime: "image/png",
                width: f64::from(width),
                height: f64::from(height),
                source: "openfilm",
                prompt: Some(opts.label),
                ..StoreArtifactInput::default()
            },
        );
        match stored {
            Ok(stored) => {
                record_job_artifact(deps.job_io, base, job_id, &stored.artifact.id);
                sheets.push(stored.artifact.id);
            }
            Err(_) => skipped += 1,
        }
    }
    let verdict = OpenfilmLookVerdict {
        ok: parsed.ok,
        exit_code: parsed.exit_code,
        head: parsed.head,
        errors: parsed.errors,
        warnings: parsed.warnings,
        passed: parsed.passed,
        notes: parsed.notes,
        sheets,
    };
    Ok((verdict, skipped))
}

/// Run `openfilm render`, store the video and settle the job. The caller has created and started the job.
pub fn run_openfilm_render<S, F, J, A>(
    deps: &mut OpenfilmDeps<'_, S, F, J, A>,
    base: &str,
    job_id: &str,
    plan: &OpenfilmRenderPlan,
    opts: &OpenfilmRunOptions<'_>,
) -> OpenfilmRenderRunResult
where
    S: HyperframesSpawn,
    F: OpenfilmFiles,
    J: JobIo,
    A: ArtifactIo,
{
    match render(deps, base, job_id, plan, opts) {
        Ok((artifact, elapsed)) => {
            finish_job(deps.job_io, base, job_id, JobOutcome::Done, "");
            let note = format!("{} Rendered in {elapsed}ms.", opts.note);
            OpenfilmRenderRunResult {
                ok: true,
                stage: OpenfilmStage::Done,
                error: String::new(),
                artifact: Some(artifact),
                note: js_trim(&note).to_string(),
            }
        }
        Err(OpenfilmRefusal { stage, error }) => {
            finish_job(deps.job_io, base, job_id, JobOutcome::Failed, &error);
            OpenfilmRenderRunResult {
                ok: false,
                stage,
                error,
                artifact: None,
                note: opts.note.to_string(),
            }
        }
    }
}

fn render<S, F, J, A>(
    deps: &mut OpenfilmDeps<'_, S, F, J, A>,
    base: &str,
    job_id: &str,
    plan: &OpenfilmRenderPlan,
    opts: &OpenfilmRunOptions<'_>,
) -> Result<(CreatorArtifact, i64), OpenfilmRefusal>
where
    S: HyperframesSpawn,
    F: OpenfilmFiles,
    J: JobIo,
    A: ArtifactIo,
{
    let env = prepare(deps.files, deps.env, &plan.project_dir, opts)?;
    let started_at = (deps.now)();
    let timeout = run_timeout_ms(opts.timeout_ms, DEFAULT_RENDER_TIMEOUT_MS);
    let out = spawn(deps.spawn, &plan.argv, &plan.project_dir, &env, timeout).map_err(|e| {
        refusal(
            OpenfilmStage::Render,
            format!("openfilm render did not run: {e}"),
        )
    })?;
    if out.code != Some(0) {
        let message = format!(
            "openfilm render failed (exit {}). {}",
            exit_words(out.code),
            tail(&out)
        );
        return Err(refusal(OpenfilmStage::Render, js_trim(&message)));
    }
    if !deps.files.exists(&plan.out_path) {
        return Err(refusal(
            OpenfilmStage::Render,
            "openfilm render exited 0 but wrote no output file.",
        ));
    }
    let max = u64::try_from(MAX_MEDIA_BYTES).expect("usize fits u64");
    let bytes = deps.files.read_bytes(&plan.out_path, max).map_err(|_| {
        refusal(
            OpenfilmStage::Store,
            "The rendered file could not be read back.",
        )
    })?;
    let stored = store_artifact(
        deps.artifact_io,
        base,
        &StoreArtifactInput {
            kind: ArtifactKind::Video,
            bytes: &bytes,
            mime: plan.mime(),
            source: "openfilm",
            prompt: Some(opts.label),
            ..StoreArtifactInput::default()
        },
    )
    .map_err(|e| refusal(OpenfilmStage::Store, e))?;
    record_job_artifact(deps.job_io, base, job_id, &stored.artifact.id);
    let elapsed = (deps.now)().saturating_sub(started_at).max(0);
    Ok((stored.artifact, elapsed))
}
