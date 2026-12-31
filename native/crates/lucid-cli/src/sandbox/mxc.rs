// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The start through Microsoft's `wxc-exec.exe` (`harness/runs/sandbox_mxc.ts`, `harness/runs/mxc_assets.ts` and the
//! checks of `desktop/mxc_runtime.ts`).
//!
//! The executor reads what a container is given from a file, never from its command line, which other programs can
//! read: the file holds the session's environment. The file lies in a folder no container is given, and the caller
//! deletes it with [`release`].

use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::time::{Duration, SystemTime};

use lucid_base::child::run_held;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::appcontainer::MONIKER;
use super::win_paths::{join, overlap};
use super::windows::{check_command, meet};
use super::{ProfileCaps, SandboxCtx, SandboxPlan, proxy_child_env};

/// The folder a request is written in, by its name.
const REQUESTS: &str = "mxc-requests";
/// How old a request is that a start left behind.
const STALE: Duration = Duration::from_secs(120);
const MARKER: &str = "lucid-mxc-stdio-ok";

/// A pinned file: its name, its length and its SHA-256.
type Pin = (&'static str, u64, &'static str);

/// The files of `platform` (`win32-x64`, `win32-arm64`) that may be started (`MXC_ASSETS`).
pub(super) fn pins(platform: &str) -> &'static [Pin] {
    match platform {
        "win32-x64" => &[
            (
                "wxc-exec.exe",
                12_002_664,
                "8a6d1db4dd1846981127d9014741be18b094d07be967765dff6754bda1d40259",
            ),
            (
                "wxc-host-prep.exe",
                1_275_200,
                "c07c94acf62844c5c20590a2d3e7944d0beaaf424df934afc8c83d531bf72825",
            ),
        ],
        "win32-arm64" => &[
            (
                "wxc-exec.exe",
                5_810_496,
                "a1dc1218e26dfae2e463ebede99591ab9b4adcc4efe5d09cc3302b053997244e",
            ),
            (
                "wxc-host-prep.exe",
                804_704,
                "d7b0adff28285d0bc5395f9409fb435f33fcca75a6465beae04bb2079f96345d",
            ),
        ],
        _ => &[],
    }
}

/// How strongly Windows contains the session (`MxcTier`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the closed set of the pinned executor"
)]
pub enum MxcTier {
    /// A container of the kernel.
    BaseContainer,
    /// An `AppContainer` with a filter on the file system.
    AppContainerBfs,
    /// An `AppContainer` with entries in the access lists.
    AppContainerDacl,
}

impl MxcTier {
    /// The tier the executor calls `name`.
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "base-container" => Some(Self::BaseContainer),
            "appcontainer-bfs" => Some(Self::AppContainerBfs),
            "appcontainer-dacl" => Some(Self::AppContainerDacl),
            _ => None,
        }
    }

    /// The name the executor gives it.
    pub fn name(self) -> &'static str {
        match self {
            Self::BaseContainer => "base-container",
            Self::AppContainerBfs => "appcontainer-bfs",
            Self::AppContainerDacl => "appcontainer-dacl",
        }
    }
}

/// The executor of this machine, checked and asked for its tier (`MxcHost`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by callers and tests"
)]
pub struct Mxc {
    /// `wxc-exec.exe`, by its absolute path.
    pub exe: String,
    /// What it can do here.
    pub tier: MxcTier,
    /// The folder the requests are written in, which no container is given.
    pub requests: String,
}

/// What `wxc-exec --probe` said (`parseMxcProbe`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Probed {
    pub(super) tier: MxcTier,
    /// The steps an administrator still has to take.
    pub(super) prep_needed: Vec<&'static str>,
}

/// The answer of `wxc-exec --probe`, `None` for one that cannot be read.
pub(super) fn parse_probe(stdout: &str) -> Option<Probed> {
    let answer: Value = serde_json::from_str(stdout).ok()?;
    let tier = MxcTier::named(answer.get("tier")?.as_str()?)?;
    let warnings = answer.get("warnings").and_then(Value::as_array);
    let named = |step: &&str| {
        let mut all = warnings.into_iter().flatten();
        all.any(|w| w.as_str().is_some_and(|w| w.contains(step)))
    };
    let steps = ["prepare-system-drive", "prepare-null-device"];
    Some(Probed {
        tier,
        prep_needed: steps.into_iter().filter(named).collect(),
    })
}

/// Each path once, in any case, without those of `not`.
fn once<'a>(paths: impl Iterator<Item = &'a String>, not: &[&String]) -> Vec<&'a String> {
    let mut out: Vec<&String> = Vec::new();
    let is = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    for path in paths.filter(|p| !p.is_empty()) {
        if !out.iter().any(|o| is(o, path)) && !not.iter().any(|n| is(n, path)) {
            out.push(path);
        }
    }
    out
}

/// What the executor is asked for (`mxcRequest`).
pub(super) fn request(caps: ProfileCaps, ctx: &SandboxCtx, tier: MxcTier) -> Value {
    let proxy = ctx.proxy.as_ref().filter(|_| caps.can_network);
    let grants = &ctx.windows;
    let mut env = grants.env.clone();
    for (name, value) in proxy.map_or_else(Vec::new, |p| proxy_child_env(&p.http_proxy_url)) {
        match env.iter_mut().find(|(n, _)| *n == name) {
            Some(there) => there.1 = value,
            None => env.push((name, value)),
        }
    }
    let env: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let start = ctx.start_folder.as_ref();
    let writable = std::iter::once(&ctx.workspace)
        .chain(&grants.rw)
        .chain(&grants.tmp_dir);
    let rw = once(writable, &[]);
    // The stricter of two entries for one path would win.
    let rx = once(start.into_iter().chain(&grants.rx), &rw);
    let loopback = if proxy.is_some() && tier == MxcTier::BaseContainer {
        "allow"
    } else {
        "deny"
    };
    let filesystem = json!({ "readwritePaths": rw, "readonlyPaths": rx });
    body(start.unwrap_or(&ctx.workspace), &env, &filesystem, loopback)
}

fn body(cwd: &str, env: &[String], filesystem: &Value, loopback: &str) -> Value {
    json!({
        "version": "1.0.0",
        "containment": "processcontainer",
        "containerId": MONIKER,
        "process": { "cwd": cwd, "env": env, "inheritDefaultEnv": true },
        "filesystem": filesystem,
        "network": {
            "egress": { "default": "deny" },
            "ingress": { "default": "deny", "hostLoopback": loopback },
        },
        // Without windows omp's own library does not load; the clipboard and typed input stay cut off.
        "ui": { "disable": false, "clipboard": "none", "injection": false },
    })
}

/// The request of the smallest container, which is given only `folder` and has no network (`mxcProbeArgv`).
pub(super) fn probe_request(folder: &str) -> Value {
    let filesystem = json!({ "readwritePaths": [folder], "readonlyPaths": [] });
    body(folder, &[], &filesystem, "deny")
}

/// Whether `name` is one [`stage`] gives a request.
fn is_request(name: &str) -> bool {
    name.strip_suffix(".json").is_some_and(|hex| {
        hex.len() == 32 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        // Writing to a String does not fail.
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// Writes `request` to a new file in the folder `dir` and returns its path (`stageMxcRequest`). Requests that a start
/// left behind are deleted.
pub(super) fn stage(request: &Value, dir: &str) -> std::io::Result<String> {
    let folder = Path::new(dir);
    fs::create_dir_all(folder)?;
    for entry in fs::read_dir(folder)?.filter_map(Result::ok) {
        let age = || {
            let changed = entry.metadata().and_then(|m| m.modified()).ok()?;
            SystemTime::now().duration_since(changed).ok()
        };
        if entry.file_name().to_str().is_some_and(is_request) && age().is_some_and(|t| t > STALE) {
            // Gone or still held: the next start tries again.
            let _ = fs::remove_file(entry.path());
        }
    }
    let mut random = [0_u8; 16];
    getrandom::fill(&mut random).map_err(std::io::Error::other)?;
    let path = folder.join(format!("{}.json", hex(&random)));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&path)?;
    if let Err(e) = file.write_all(request.to_string().as_bytes()) {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(e);
    }
    Ok(path.to_string_lossy().into_owned())
}

/// The request that `args`, those of a plan of [`wrap`], name. Any other file is none.
fn staged(args: &[String]) -> Option<&Path> {
    let [flag, path, dashes, ..] = args else {
        return None;
    };
    let path = Path::new(path);
    let ours = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(is_request)
        && path.parent().is_some_and(|p| p.ends_with(REQUESTS));
    (flag == "--config" && dashes == "--" && ours).then_some(path)
}

/// Deletes the request that `args`, those of a plan of [`wrap`], name.
pub fn release(args: &[String]) {
    if let Some(path) = staged(args) {
        // Still held by the executor: a later start deletes it.
        let _ = fs::remove_file(path);
    }
}

/// [`release`] once the executor has had time to read the request.
pub fn release_later(args: &[String]) {
    const READ: Duration = Duration::from_secs(30);
    if let Some(path) = staged(args).map(Path::to_path_buf) {
        // Without the thread it is deleted when the session ends.
        let _ = std::thread::Builder::new().spawn(move || {
            std::thread::sleep(READ);
            let _ = fs::remove_file(path);
        });
    }
}

/// Where requests are written (`mxcRequestDir`): in LUCID's data folder, or for a checkout in the user's folder of
/// local data. A data folder in `~/.omp`, which a session may write, is not used.
pub(super) fn request_dir(data_root: Option<&str>, local: &str, home: &str) -> String {
    let omp = join(&[home, ".omp"]);
    match data_root.filter(|r| !r.is_empty() && !overlap(r, &omp)) {
        Some(root) => join(&[root, REQUESTS]),
        None => join(&[local, "LucidAgentIDE", REQUESTS]),
    }
}

/// The plan that starts `argv` through the executor. Its request is on disk from here on: [`release`] deletes it.
///
/// # Errors
/// The request cannot be written, or a container is given the folder it would lie in.
pub fn wrap(
    mxc: &Mxc,
    argv: &[String],
    caps: ProfileCaps,
    ctx: &SandboxCtx,
) -> Result<SandboxPlan, String> {
    let dir = &mxc.requests;
    if let Some(folder) = ctx.windows_folders().find(|p| meet(p, dir)) {
        return Err(format!(
            "the sandbox would be given {folder}, and LUCID writes what a session is started with in {dir}; choose another folder"
        ));
    }
    let path = stage(&request(caps, ctx, mxc.tier), dir)
        .map_err(|e| format!("what the sandbox is started with cannot be written in {dir}: {e}"))?;
    let own = ["--config".to_owned(), path, "--".to_owned()];
    Ok(SandboxPlan {
        cmd: mxc.exe.clone(),
        args: own.into_iter().chain(argv.iter().cloned()).collect(),
        env: Vec::new(),
    })
}

/// Why the files in the folder `dir` are not the pinned ones of `platform`, or `None` when they are
/// (`verifiedMxcExecutors`).
pub(super) fn not_pinned(dir: &str, platform: &str) -> Option<String> {
    pins(platform).iter().find_map(|(name, bytes, pin)| {
        let whole = match fs::read(Path::new(dir).join(name)) {
            Ok(whole) => whole,
            Err(e) => return Some(format!("{name}: {e}")),
        };
        let length = whole.len();
        if u64::try_from(length) != Ok(*bytes) {
            return Some(format!("{platform}/{name}: {length} bytes, pinned {bytes}"));
        }
        let sum = hex(&Sha256::digest(&whole));
        (sum != *pin)
            .then(|| format!("{platform}/{name}: sha256 {sum} does not match the pinned {pin}"))
    })
}

/// Asks the executor what it can do here (`readMxcProbe`).
pub(super) fn read_probe(exe: &str) -> Option<Probed> {
    let mut command = check_command(exe);
    command.arg("--probe");
    let r = run_held(command, Duration::from_secs(15), 1 << 20).ok()?;
    (r.code == Some(0))
        .then(|| parse_probe(&String::from_utf8_lossy(&r.stdout)))
        .flatten()
}

/// Whether the executor starts a program in a container here and its output comes back (`mxcRoundTripProbe`).
///
/// # Errors
/// What was seen instead.
pub(super) fn round_trip(mxc: &Mxc, cmd_exe: &str) -> Result<(), String> {
    let folder = std::env::temp_dir().join("lucid-mxc-probe");
    let text = |e: std::io::Error| e.to_string();
    fs::create_dir_all(&folder).map_err(text)?;
    let path = stage(&probe_request(&folder.to_string_lossy()), &mxc.requests).map_err(text)?;
    let echo = format!("echo {MARKER}");
    let mut command = check_command(&mxc.exe);
    command.args(["--config", &path, "--", cmd_exe, "/c", &echo]);
    let done = run_held(command, Duration::from_secs(30), 1 << 16);
    // The next start deletes one that is still held.
    let _ = fs::remove_file(&path);
    let r = match done {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
            return Err("no exit code (timed out after 30 s)".to_owned());
        }
        Err(e) => return Err(e.to_string()),
    };
    if r.code == Some(0) && String::from_utf8_lossy(&r.stdout).contains(MARKER) {
        return Ok(());
    }
    let head = match r.code {
        Some(0) => "exit 0 but the marker never came back through stdout".to_owned(),
        Some(code) => format!("exit {}", code.cast_unsigned()),
        None => "no exit code".to_owned(),
    };
    let stderr = String::from_utf8_lossy(&r.stderr);
    let said: Vec<&str> = stderr.split_whitespace().collect();
    let said: String = said.join(" ").chars().take(200).collect();
    Err(if said.is_empty() {
        head
    } else {
        format!("{head}: {said}")
    })
}
