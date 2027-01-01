// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `cargo xtask package <linux|macos|windows> [--release]`: builds the Rust app for this machine's system and packs
//! it with the engine it starts. `native/packaging/parts.json` says what goes in; `lucid-app` checks the
//! `resources/parts.json` written here at each start (`crates/lucid-app/src/packaged.rs`).
//!
//! Without `--release` the package is a preview: its own name and data folder, one file to unpack, registering
//! nothing. With it the package takes the released app's names and place, and is packed as installers
//! ([`windows`], [`linux`], a zip on macOS) with their feed files ([`feed`]).
//!
//! `cargo xtask package --check-opens` runs one check of the build by itself, without building or downloading
//! anything: that every file the engine opens by name is in the package ([`opens`]). It needs `bun` and an
//! installed `node_modules`.
//!
//! On macOS the app gets the local signature that Apple silicon needs to run it.

pub(crate) mod feed;
mod fetch;
mod glibc;
mod icons;
mod linux;
mod opens;
mod windows;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use lucid_base::version::APP_VERSION;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::licenses::Contents;

type Result<T> = std::result::Result<T, String>;

/// Which app a package is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Channel {
    /// Runs beside the released app and registers nothing.
    Preview,
    /// Takes the released app's place.
    Release,
}

impl Channel {
    /// The word `resources/parts.json` holds, which the app reads.
    fn as_str(self) -> &'static str {
        match self {
            Self::Preview => "preview",
            Self::Release => "release",
        }
    }

    /// The app's folder in the work folder.
    fn folder(self, os: &str) -> &'static str {
        match (self, os) {
            (Self::Preview, "darwin") => "Lucid Agent (Rust).app",
            (Self::Preview, _) => "lucid-agent-rust",
            (Self::Release, "darwin") => "LucidAgentIDE.app",
            (Self::Release, _) => "LucidAgentIDE",
        }
    }

    /// The app's program, without `.exe`. A release keeps the released app's, so that pinned icons, firewall rules
    /// and shortcuts lead to it.
    fn program(self, os: &str) -> &'static str {
        match (self, os) {
            (Self::Preview, _) => "lucid-app",
            (Self::Release, "linux") => "lucidagentide-desktop",
            (Self::Release, _) => "LucidAgentIDE",
        }
    }
}

/// The app, built, checked and laid out, ready to be packed.
struct Staged<'a> {
    repo: &'a Path,
    /// Where the files to download go.
    work: &'a Path,
    /// The app's own folder: what an installer installs.
    folder: &'a Path,
    resources: &'a Path,
    /// Where scratch files go; removed when the build ends.
    scratch: &'a Path,
}

impl Staged<'_> {
    /// Writes `resources/install-kind`, the one word the updater reads: each kind of package says what it is before
    /// it is packed.
    fn mark(&self, kind: &str) -> Result<()> {
        fs::write(self.resources.join("install-kind"), format!("{kind}\n"))
            .map_err(|e| format!("install-kind: {e}"))
    }
}

/// The system a package is for, always the one it is built on.
#[derive(Debug, Clone, Copy)]
struct Target {
    /// Node's `process.platform`.
    os: &'static str,
    /// Node's `process.arch`.
    arch: &'static str,
    exe: &'static str,
}

impl Target {
    fn host() -> Self {
        Self {
            os: match std::env::consts::OS {
                "macos" => "darwin",
                "windows" => "win32",
                other => other,
            },
            arch: match std::env::consts::ARCH {
                "x86_64" => "x64",
                "aarch64" => "arm64",
                other => other,
            },
            exe: std::env::consts::EXE_SUFFIX,
        }
    }

    fn fill(self, text: &str) -> String {
        text.replace("{os}", self.os)
            .replace("{arch}", self.arch)
            .replace("{exe}", self.exe)
    }
}

/// Whether `path` matches `pattern`: `**` stands for any number of folders, `*` for any text within a name.
fn glob(pattern: &str, path: &str) -> bool {
    fn name(p: &[u8], n: &[u8]) -> bool {
        match p.split_first() {
            None => n.is_empty(),
            Some((b'*', rest)) => (0..=n.len()).any(|i| name(rest, &n[i..])),
            Some((c, rest)) => n.first() == Some(c) && name(rest, &n[1..]),
        }
    }
    fn parts(p: &[&str], n: &[&str]) -> bool {
        match p.split_first() {
            None => n.is_empty(),
            // At the end it means what is inside the folder, not the folder.
            Some((&"**", [])) => !n.is_empty(),
            Some((&"**", rest)) => (0..=n.len()).any(|i| parts(rest, &n[i..])),
            Some((first, rest)) => n.split_first().is_some_and(|(have, left)| {
                name(first.as_bytes(), have.as_bytes()) && parts(rest, left)
            }),
        }
    }
    let split = |s| str::split(s, '/').collect::<Vec<_>>();
    parts(&split(pattern), &split(path))
}

/// electron-builder's rule for a `filter`: the last pattern that matches decides, `!` takes out.
fn shipped(filter: &[String], path: &str) -> bool {
    filter
        .iter()
        .rev()
        .find_map(|p| {
            let (out, pattern) = p
                .strip_prefix('!')
                .map_or((false, p.as_str()), |p| (true, p));
            glob(pattern, path).then_some(!out)
        })
        .unwrap_or(false)
}

/// `node_modules/@scope/name` of a file under the top `node_modules`. A checkout may have a copy of its own
/// under `desktop/`; a package has the top one only.
fn package_of(path: &str) -> Option<String> {
    let path = path.strip_prefix("desktop/").unwrap_or(path);
    let rest = path.strip_prefix("node_modules/")?;
    let depth = if rest.starts_with('@') { 2 } else { 1 };
    let name: Vec<_> = rest.split('/').take(depth).collect();
    Some(format!("node_modules/{}", name.join("/")))
}

/// No file that this build made names the home folder of whoever built it.
fn check_no_builder(folder: &Path) -> Result<()> {
    let Some(home) = std::env::home_dir().filter(|h| h.components().count() > 1) else {
        return Ok(());
    };
    let needle = home.display().to_string().into_bytes();
    let mut files = Vec::new();
    walk(folder, "", &|_| false, &mut files)?;
    for f in files {
        // What others built names their machines, not ours: npm packages, and whisper.cpp's own release (GitHub's
        // runners have the same home as ours). macOS builds it here, and holds it under `Contents/Resources`.
        if f.contains("node_modules/") || f.starts_with("resources/whisper/") {
            continue;
        }
        let bytes = fs::read(folder.join(&f)).map_err(|e| format!("{f}: {e}"))?;
        if holds(&bytes, &needle) {
            return Err(format!(
                "{f} names the build machine's folder {}",
                home.display()
            ));
        }
    }
    Ok(())
}

/// The folders of which a package holds only what the engine imports (`imported_only` in parts.json).
fn imported_only(list: &Value) -> Vec<String> {
    let groups = list["imported_only"].as_object();
    groups
        .into_iter()
        .flat_map(|o| o.values().flat_map(strings))
        .collect()
}

/// Whether the engine's file `f` goes into a package: one of an `imported_only` folder only when it is imported.
fn goes_in(f: &str, imported_only: &[String], imported: &dyn Fn(&str) -> bool) -> bool {
    !imported_only.iter().any(|p| glob(p, f)) || imported(f)
}

/// The programs of the TypeScript launcher: its Windows builds, and what a job's system task or an editor would
/// start. `bin/lucid` is not one of them: it is the Rust program of `native/crates/lucid-cli` (ADR-R012), which a
/// package may hold. On Windows that one is [`RUST_PROGRAM`].
const LAUNCHER_PROGRAMS: [&str; 7] = [
    "lucid.exe",
    "lucid.cmd",
    "lucid_acp.ts",
    "job_cli.ts",
    "herd_cli.ts",
    "hub_tui.ts",
    "ide_client.ts",
];

/// The Rust program's place in a Windows package.
const RUST_PROGRAM: &str = "resources/repo/bin/lucid.exe";

/// Whether `program` is a script compiled by Bun, as the TypeScript launcher's `lucid.exe` is: such a program
/// holds this mark.
fn compiled_by_bun(program: &[u8]) -> bool {
    holds(program, b"\n---- Bun! ----\n")
}

/// Whether `file` of a package is where its `lucid` lies, on any of the three systems.
fn is_rust_lucid(file: &str) -> bool {
    !file.contains("node_modules/")
        && ["/repo/bin/lucid", "/repo/bin/lucid.exe"]
            .iter()
            .any(|end| file.ends_with(end))
}

/// What in a package would lead a person or an editor to the TypeScript launcher: the package has none. `files`
/// are its files, `texts` what a person reads or a menu runs.
fn launcher_traces(files: &[String], texts: &[(&str, String)]) -> Vec<String> {
    let name = |f: &str| f.rsplit('/').next().unwrap_or(f).to_ascii_lowercase();
    let own = |f: &&String| !f.contains("node_modules/");
    let programs = files
        .iter()
        .filter(own)
        .filter(|f| *f != RUST_PROGRAM && LAUNCHER_PROGRAMS.contains(&name(f).as_str()));
    let words = ["lucid_acp", "lucid tui", "bin\\lucid"];
    let named = texts.iter().flat_map(|(file, text)| {
        let lines = text.lines().filter(|l| words.iter().any(|w| l.contains(w)));
        lines.map(move |l| format!("{file}: {}", l.trim()))
    });
    programs.cloned().chain(named).collect()
}

/// A preview has no TypeScript launcher and names none. A release holds the one the browser relay's host runs, with
/// what it imports (`parts.json` `release.run`; `lucid herd`, `kb`, `agent-firewall` and `browser-relay` go through it
/// too), and still no build of it.
fn check_no_launcher(folder: &Path, channel: Channel) -> Result<()> {
    let mut files = Vec::new();
    walk(folder, "", &|_| false, &mut files)?;
    let front = [
        "README.txt",
        "install.sh",
        "resources/README.txt",
        "Contents/Info.plist",
    ];
    let texts: Vec<(&str, String)> = front
        .into_iter()
        .filter_map(|f| Some((f, fs::read_to_string(folder.join(f)).ok()?)))
        .collect();
    if channel == Channel::Release {
        // Only imports reach that folder (`imported_only`), so each file there is one the launcher needs.
        files.retain(|f| !f.contains("repo/harness/launcher/"));
    }
    let mut found = launcher_traces(&files, &texts);
    for f in files.iter().filter(|f| is_rust_lucid(f)) {
        let program = fs::read(folder.join(f)).map_err(|e| format!("{f}: {e}"))?;
        if compiled_by_bun(&program) {
            found.push(format!("{f}: it is a script compiled by Bun"));
        }
    }
    // What is left of the launcher's folder are modules the engine imports: none of them is a program to start.
    for f in files.iter().filter(|f| f.contains("/harness/launcher/")) {
        let text = fs::read(folder.join(f)).map_err(|e| format!("{f}: {e}"))?;
        if text.starts_with(b"#!") {
            found.push(format!("{f}: its first line starts a program"));
        }
    }
    if found.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the package leads to the TypeScript launcher, which it does not have:\n{}",
            found.join("\n")
        ))
    }
}

/// Whether `bytes` hold `needle`.
fn holds(bytes: &[u8], needle: &[u8]) -> bool {
    let Some((first, rest)) = needle.split_first() else {
        return true;
    };
    let mut at = 0;
    while let Some(i) = bytes[at..].iter().position(|b| b == first) {
        at += i + 1;
        if bytes[at..].starts_with(rest) {
            return true;
        }
    }
    false
}

/// The folder of the package a file is in, wherever its `node_modules` is.
fn folder_of_package(path: &str) -> Option<String> {
    let (before, rest) = path.rsplit_once("node_modules/")?;
    let depth = if rest.starts_with('@') { 2 } else { 1 };
    let name: Vec<_> = rest.split('/').take(depth).collect();
    Some(format!("{before}node_modules/{}", name.join("/")))
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_owned))
        .collect()
}

fn read_json(path: &Path) -> Result<Value> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The files under `root/dir`, links and unwanted folders left out, as `/` paths from `root`.
fn walk(root: &Path, dir: &str, skip: &dyn Fn(&str) -> bool, out: &mut Vec<String>) -> Result<()> {
    let at = root.join(dir);
    let list = fs::read_dir(&at).map_err(|e| format!("{}: {e}", at.display()))?;
    for entry in list {
        let entry = entry.map_err(|e| format!("{}: {e}", at.display()))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|n| format!("{}: {} is no Unicode name", at.display(), n.display()))?;
        let path = if dir.is_empty() {
            name
        } else {
            format!("{dir}/{name}")
        };
        let kind = entry.file_type().map_err(|e| format!("{path}: {e}"))?;
        if skip(&path) || kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            walk(root, &path, skip, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let done = fs::copy(from, to).map(drop);
    #[cfg(unix)]
    let done = done.and_then(|()| plain_mode(to));
    done.map_err(|e| format!("{} to {}: {e}", from.display(), to.display()))
}

/// The same rights in every package, whatever the build machine's are: everybody may read a file and run a program,
/// only the owner may change them.
#[cfg(unix)]
fn plain_mode(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let runs = fs::metadata(path)?.permissions().mode() & 0o111 != 0;
    let mode = if runs { 0o755 } else { 0o644 };
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

/// The links of `from` that lead to a file beside them: the version names of shared libraries
/// (`libwhisper.so.1` to `libwhisper.so.1.9.1`), without which a program does not find them.
#[cfg(unix)]
fn links(from: &Path, to: &Path, keep: &dyn Fn(&str) -> bool) -> Result<()> {
    let failed = |e: std::io::Error| format!("{}: {e}", from.display());
    for entry in fs::read_dir(from).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        if !entry.file_type().map_err(failed)?.is_symlink() || !name.to_str().is_some_and(keep) {
            continue;
        }
        let target = fs::read_link(entry.path()).map_err(failed)?;
        if target.components().count() == 1 {
            std::os::unix::fs::symlink(&target, to.join(&name)).map_err(failed)?;
        }
    }
    Ok(())
}

/// Runs `cmd` and shows its output; an error names the program and how it ended.
fn run(cmd: &mut Command) -> Result<()> {
    let name = cmd.get_program().display().to_string();
    let args: Vec<_> = cmd
        .get_args()
        .take(3)
        .map(|a| a.display().to_string())
        .collect();
    let status = cmd.status().map_err(|e| format!("{name}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{name} {} ended with {status}", args.join(" ")))
    }
}

/// The files `run` starts, looked up among `files`.
fn entries(patterns: &[String], files: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for p in patterns {
        let before = out.len();
        out.extend(files.iter().filter(|f| glob(p, f)).cloned());
        if out.len() == before {
            return Err(format!("parts.json: nothing to run is named {p}"));
        }
    }
    Ok(out)
}

/// How Bun packs a program for itself. `omp-legacy-pi-modules` is resolved by omp's own loader, as in
/// desktop/package.json, compile-engine.
const FOR_BUN: [&str; 5] = [
    "--target=bun",
    "--external",
    "*.node",
    "--external",
    "omp-legacy-pi-modules",
];

/// What starting some programs takes.
struct Trace {
    /// The files Bun loads.
    files: Vec<String>,
    /// The packages of all imports. One whose result nobody uses is not loaded, but Bun looks for it, and for what
    /// it imports itself.
    looked_for: BTreeSet<String>,
}

/// What Bun loads for `entries` in `repo`. An import that leads nowhere is an error that names it.
fn trace(bun: &Path, repo: &Path, entries: &[String], scratch: &Path) -> Result<Trace> {
    let meta = scratch.join("trace.json");
    let done = Command::new(bun)
        .arg("build")
        .args(FOR_BUN)
        .arg("--outdir")
        .arg(scratch.join("trace"))
        .arg(format!("--metafile={}", meta.display()))
        .args(entries)
        .current_dir(repo)
        .output()
        .map_err(|e| format!("{}: {e}", bun.display()))?;
    if !done.status.success() {
        let why = String::from_utf8_lossy(&done.stderr);
        return Err(format!(
            "{}: a program would not start:\n{why}",
            repo.display()
        ));
    }
    let inputs = read_json(&meta)?;
    let inputs = inputs["inputs"]
        .as_object()
        .ok_or("trace.json has no inputs")?;
    let imports = inputs
        .values()
        .flat_map(|i| i["imports"].as_array().into_iter().flatten())
        .filter_map(|i| i["path"].as_str());
    Ok(Trace {
        files: inputs.keys().cloned().collect(),
        looked_for: imports.filter_map(package_of).collect(),
    })
}

/// The top packages that `package` needs, those of the packages inside it included.
fn dependencies(repo: &Path, package: &str) -> Result<Vec<String>> {
    let dir = repo.join(package);
    let mut files = Vec::new();
    walk(&dir, "", &|_| false, &mut files)?;
    let mut out = Vec::new();
    for f in files
        .iter()
        .filter(|f| *f == "package.json" || glob("**/node_modules/**/package.json", f))
    {
        let manifest = read_json(&dir.join(f))?;
        for (name, _) in manifest["dependencies"].as_object().into_iter().flatten() {
            if !dir.join("node_modules").join(name).is_dir() {
                out.push(format!("node_modules/{name}"));
            }
        }
    }
    Ok(out)
}

/// What the build does to a part of the finished package to see whether the app notices.
type Harm = fn(&Path, u64) -> std::io::Result<()>;

/// One build of a package.
struct Build {
    target: Target,
    channel: Channel,
    repo: PathBuf,
    /// Where cargo puts release programs.
    release: PathBuf,
    scratch: PathBuf,
    /// The `resources` folder being filled.
    resources: PathBuf,
    bun: PathBuf,
    /// What must be there at each start: path from `resources`, and what it is.
    needs: BTreeMap<String, String>,
    /// Bytes by part.
    sizes: BTreeMap<String, u64>,
    /// The packages of `node_modules` that are packed into bundles.
    bundled: BTreeSet<String>,
}

impl Build {
    /// A package with nothing in it yet, in the folder `work` of the target folder, which is emptied first; and
    /// the app's own folder in it.
    fn empty(target: Target, channel: Channel, work: &str) -> Result<(Self, PathBuf)> {
        let native = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or("no native folder")?
            .to_owned();
        let repo = native.parent().ok_or("no repository")?.to_owned();
        let release = std::env::var_os("CARGO_TARGET_DIR")
            .map_or_else(|| native.join("target"), PathBuf::from)
            .join("release");
        let work = release.with_file_name(work);
        let _ = fs::remove_dir_all(&work);
        let folder = work.join(channel.folder(target.os));
        let resources = if target.os == "darwin" {
            folder.join("Contents/Resources")
        } else {
            folder.join("resources")
        };
        let scratch = work.join("scratch");
        for d in [&resources, &scratch] {
            fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let build = Self {
            bun: repo.join(format!(
                "desktop/runtimes/bun-{}-{}{}",
                target.os, target.arch, target.exe
            )),
            target,
            channel,
            repo,
            release,
            scratch,
            resources,
            needs: BTreeMap::new(),
            sizes: BTreeMap::new(),
            bundled: BTreeSet::new(),
        };
        Ok((build, folder))
    }

    /// What the build takes from outside, before anything is built.
    fn fetch(&self) -> Result<()> {
        // Refuses an omp that is not the locked one or has not passed the gate probe.
        let platform = format!("{}-{}", self.target.os, self.target.arch);
        let omp = self.scratch.join("omp").display().to_string();
        self.script(&["tools/omp_pin.ts", &platform, &omp])?;
        self.script(&["install", "--frozen-lockfile"])?;
        // For the old window's bundle; no install scripts, one of them downloads Electron.
        self.script(&[
            "install",
            "--cwd",
            "desktop",
            "--frozen-lockfile",
            "--ignore-scripts",
        ])?;
        self.script(&["run", "native/packaging/scripts/fetch-runtimes.ts"])
    }

    fn cargo(&self, dir: &str, bin: &str) -> Result<PathBuf> {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        run(Command::new(cargo)
            .args([
                "build",
                "--release",
                "--locked",
                "--bin",
                bin,
                "--target-dir",
            ])
            .arg(self.release.parent().ok_or("no target folder")?)
            .env("RUSTFLAGS", self.rustflags(""))
            .current_dir(self.repo.join(dir)))?;
        Ok(self.release.join(format!("{bin}{}", self.target.exe)))
    }

    /// `first` and the flags that keep the folders of the build machine out of the programs: the texts of errors name
    /// source files, and those then start at `/cargo` and `/lucid`. The last rule that fits a path is the one taken.
    fn rustflags(&self, first: &str) -> String {
        let home = std::env::home_dir().unwrap_or_default();
        let cargo =
            std::env::var_os("CARGO_HOME").map_or_else(|| home.join(".cargo"), PathBuf::from);
        let rule = |from: &Path, to: &str| format!("--remap-path-prefix={}={to}", from.display());
        [
            first.to_owned(),
            rule(&home, "/home"),
            rule(&cargo, "/cargo"),
            rule(&self.repo, "/lucid"),
        ]
        .join(" ")
        .trim()
        .to_owned()
    }

    /// `package` as a shared library, built with `--cfg <cfg>`.
    fn library(&self, package: &str, cfg: &str) -> Result<PathBuf> {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        run(Command::new(cargo)
            .args([
                "rustc",
                "--release",
                "--locked",
                "--lib",
                "--crate-type",
                "cdylib",
                "-p",
                package,
            ])
            .arg("--target-dir")
            .arg(self.release.parent().ok_or("no target folder")?)
            .env("RUSTFLAGS", self.rustflags(&format!("--cfg {cfg} ")))
            .current_dir(self.repo.join("native")))?;
        let name = package.replace('-', "_");
        let (before, after) = (std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
        Ok(self.release.join(format!("{before}{name}{after}")))
    }

    fn script(&self, args: &[&str]) -> Result<()> {
        run(Command::new("bun").args(args).current_dir(&self.repo))
    }

    /// Copies the files of `from` that `keep` wants to `to` in `resources`, and counts them as `name`.
    fn add(
        &mut self,
        name: &str,
        from: &Path,
        to: &str,
        keep: &dyn Fn(&str) -> bool,
    ) -> Result<()> {
        let dest = self.resources.join(to);
        let mut size = 0;
        if from.is_dir() {
            let mut files = Vec::new();
            walk(from, "", &|_| false, &mut files)?;
            for f in files.iter().filter(|f| keep(f)) {
                copy(&from.join(f), &dest.join(f))?;
                size += len(&dest.join(f));
            }
            #[cfg(unix)]
            links(from, &dest, keep)?;
        } else {
            copy(from, &dest)?;
            size += len(&dest);
        }
        *self.sizes.entry(name.to_owned()).or_default() += size;
        Ok(())
    }

    /// One entry of `parts`.
    fn part(&mut self, part: &Value) -> Result<()> {
        let target = self.target;
        let text = |k: &str| part[k].as_str().map(|s| target.fill(s));
        if text("os").is_some_and(|os| os != self.target.os) {
            return Ok(());
        }
        let name = text("name").ok_or("parts.json: a part without a name")?;
        let to = text("to").ok_or_else(|| format!("parts.json: {name} has no `to`"))?;
        let from = if let (Some(dir), Some(bin)) = (text("cargo"), text("bin")) {
            self.cargo(&dir, &bin)?
        } else if let (Some(package), Some(cfg)) = (text("lib"), text("cfg")) {
            self.library(&package, &cfg)?
        } else if let Some(entry) = text("bundle") {
            let out = self.scratch.join("bundle");
            let file = entry.rsplit('/').next().unwrap_or_default();
            let out_arg = out.display().to_string();
            let meta = self.scratch.join("bundle.json");
            let meta_arg = format!("--metafile={}", meta.display());
            // Without a source map: twice the size, for a debugger nobody opens here.
            self.script(&[
                "build",
                entry.as_str(),
                "--outdir",
                out_arg.as_str(),
                "--target=browser",
                "--minify",
                meta_arg.as_str(),
            ])?;
            let inputs = read_json(&meta)?;
            let inputs = inputs["inputs"]
                .as_object()
                .ok_or("bundle.json has no inputs")?;
            self.bundled
                .extend(inputs.keys().filter_map(|f| folder_of_package(f)));
            let made = out.join(file).with_extension("js");
            // A source map inside makes the old window's script six times as large, and it opens in twice the time.
            if std::fs::read_to_string(&made)
                .map_err(|e| e.to_string())?
                .contains("sourceMappingURL=data:")
            {
                return Err(format!("{} has its source map inside", made.display()));
            }
            made
        } else {
            let script = strings(&part["script"]);
            if !script.is_empty() {
                self.script(&script.iter().map(String::as_str).collect::<Vec<_>>())?;
            }
            let from = text("from").ok_or_else(|| format!("parts.json: {name} has no `from`"))?;
            // omp's own come from the download that was checked against the lock file.
            let checked = from
                .strip_prefix("node_modules/")
                .map(|p| self.scratch.join("omp").join(p))
                .filter(|p| p.is_dir());
            checked.unwrap_or_else(|| self.repo.join(from))
        };
        let drop = strings(&part["drop"]);
        self.add(&name, &from, &to, &|f| !drop.iter().any(|p| glob(p, f)))?;
        if let Some(program) = text("strip") {
            let program = self.resources.join(&to).join(program);
            let before = len(&program);
            strip(&program)?;
            if let Some(size) = self.sizes.get_mut(&name) {
                *size -= before - len(&program);
            }
        }
        let needs = &part["needs"];
        match needs.get(self.target.os).or_else(|| needs.get("*")) {
            // One file or a list of them.
            Some(inside) => {
                let one = inside.as_str().map(str::to_owned);
                for file in one.map_or_else(|| strings(inside), |f| vec![f]) {
                    self.needs.insert(format!("{to}/{file}"), name.clone());
                }
            }
            None => {
                self.needs.insert(to.clone(), name.clone());
            }
        }
        let mut files = Vec::new();
        if self.resources.join(&to).is_dir() {
            walk(&self.resources.join(&to), "", &|_| false, &mut files)?;
        }
        let loaded = [
            "**/*.node",
            "**/*.so",
            "**/*.so.*",
            "**/*.dylib",
            "**/*.dll",
        ];
        for f in files.iter().filter(|f| loaded.iter().any(|p| glob(p, f))) {
            self.needs.insert(format!("{to}/{f}"), name.clone());
        }
        Ok(())
    }

    /// The engine, the gate and the packages they import.
    fn engine(&mut self, list: &Value) -> Result<Vec<String>> {
        let desktop = read_json(&self.repo.join("desktop/package.json"))?;
        let filter = desktop["build"]["extraResources"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["to"] == "repo")
            .map(|r| strings(&r["filter"]))
            .ok_or("desktop/package.json has no extraResources for `repo`")?;
        let drop: Vec<String> = list["drop"]
            .as_object()
            .into_iter()
            .flat_map(|o| o.values().flat_map(strings))
            .collect();
        let dropped = |f: &str| drop.iter().any(|p| glob(p, f));
        let mut files = Vec::new();
        for dir in own_folders(&filter) {
            walk(
                &self.repo,
                &dir,
                &|f| dropped(f) || f.ends_with("/node_modules"),
                &mut files,
            )?;
        }
        files.push("package.json".to_owned());
        files.retain(|f| shipped(&filter, f) && !dropped(f));

        let mut run = strings(&list["run"]);
        if self.channel == Channel::Release {
            run.extend(strings(&list["release"]["run"]));
        }
        let (omp, own): (Vec<_>, Vec<_>) = run
            .into_iter()
            .partition(|p| p.starts_with("node_modules/"));
        let mut start = entries(&own, &files)?;
        start.extend(omp);
        let traced = trace(&self.bun, &self.repo, &start, &self.scratch)?;
        let mut packages: BTreeSet<String> =
            traced.files.iter().filter_map(|f| package_of(f)).collect();
        let mut more: Vec<String> = traced.looked_for.difference(&packages).cloned().collect();
        while let Some(p) = more.pop() {
            if packages.insert(p.clone()) {
                more.extend(dependencies(&self.repo, &p)?);
            }
        }
        if let Some(gone) = traced
            .files
            .iter()
            .find(|f| package_of(f).is_none() && !files.contains(f))
        {
            return Err(format!(
                "{gone} is imported, but desktop/package.json or parts.json leaves it out"
            ));
        }
        let ours: BTreeSet<&String> = traced.files.iter().collect();
        let imported_only = imported_only(list);
        for f in &files {
            let window = f.starts_with("desktop/renderer/");
            if window && glob("**/*.ts", f) && !ours.contains(f) {
                continue;
            }
            if !goes_in(f, &imported_only, &|f| ours.contains(&f.to_owned())) {
                continue;
            }
            let (from, to) = (self.repo.join(f), format!("repo/{f}"));
            let name = if window {
                "games, guides, trainer, and pictures of the old window"
            } else {
                "engine and gate (TypeScript)"
            };
            self.add(name, &from, &to, &|_| true)?;
        }
        for p in packages {
            let checked = self.scratch.join("omp").join(&p["node_modules/".len()..]);
            let (name, from) = if checked.is_dir() {
                ("omp", checked)
            } else if p.starts_with("node_modules/@oh-my-pi/") {
                ("omp's packages, for the engine", self.repo.join(&p))
            } else {
                ("other packages", self.repo.join(&p))
            };
            let wanted = |f: &str| {
                let path = format!("{p}/{f}");
                shipped(&filter, &path) && !dropped(&path)
            };
            self.add(name, &from, &format!("repo/{p}"), &wanted)?;
        }
        Ok(start)
    }

    /// omp's start file: a link where the system has them, else the starter `bun install` made.
    fn omp_start(&mut self) -> Result<()> {
        let bin = self.resources.join("repo/node_modules/.bin");
        fs::create_dir_all(&bin).map_err(|e| format!("{}: {e}", bin.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt as _, symlink};
            let cli = "../@oh-my-pi/pi-coding-agent/dist/cli.js";
            symlink(cli, bin.join("omp")).map_err(|e| format!(".bin/omp: {e}"))?;
            fs::set_permissions(bin.join(cli), fs::Permissions::from_mode(0o755))
                .map_err(|e| format!("{cli}: {e}"))?;
        }
        #[cfg(not(unix))]
        for f in ["omp.exe", "omp.bunx"] {
            copy(&self.repo.join("node_modules/.bin").join(f), &bin.join(f))?;
            // The starter does nothing without the file that names its script.
            self.needs.insert(
                format!("repo/node_modules/.bin/{f}"),
                "omp's start file".to_owned(),
            );
        }
        Ok(())
    }

    /// Python's compiled form of the modules the scanner loads: an installed app cannot write them, and each start of
    /// the scanner would compile them again. "Unchecked", because unpacking changes the times of the files.
    fn compile_scanner(&self) -> Result<()> {
        // `dfile`: the name a compiled file shows in an error, from `resources` and not from the build machine's root.
        const CODE: &str = "import sys, os, py_compile as c; sys.path.insert(0, '.'); import server\n\
            root = os.path.realpath(os.path.join('..', '..'))\n\
            for m in list(sys.modules.values()):\n    \
                f = getattr(m, '__file__', None)\n    \
                if f and f.endswith('.py'): c.compile(f, dfile=os.path.relpath(os.path.realpath(f), root), doraise=True, invalidation_mode=c.PycInvalidationMode.UNCHECKED_HASH)";
        let python = self.needs.iter().find(|(path, what)| {
            what.starts_with("Python")
                && (path.ends_with("/python3") || path.ends_with("/python.exe"))
        });
        let (python, _) = python.ok_or("parts.json names no Python")?;
        run(Command::new(self.resources.join(python))
            .args(["-c", CODE])
            .current_dir(self.resources.join("repo/scanner-sidecar")))
    }

    /// A part as far as the check of opened files needs it: something at its place. What lies in `node_modules`
    /// is copied, because the programs' imports are followed there; nothing is built or downloaded.
    fn mark_part(&mut self, part: &Value) -> Result<()> {
        let target = self.target;
        let text = |k: &str| part[k].as_str().map(|s| target.fill(s));
        if text("os").is_some_and(|os| os != target.os) {
            return Ok(());
        }
        let to = text("to").ok_or("parts.json: a part without `to`")?;
        if let Some(from) = text("from").filter(|from| from.starts_with("node_modules/")) {
            return self.add("other packages", &self.repo.join(from), &to, &|_| true);
        }
        let at = self.resources.join(to);
        if at.exists() {
            return Ok(());
        }
        fs::create_dir_all(&at).map_err(|e| format!("{}: {e}", at.display()))
    }

    /// Follows the imports of each program the package holds, with `bun`, and holds the package to every file that
    /// they and the Rust engine open by name ([`opens`]). A TypeScript file started by its name is a program too.
    fn check_opened(&self, bun: &Path, list: &Value, start: &[String]) -> Result<()> {
        let repo = self.resources.join("repo");
        let mut start = start.to_vec();
        let mut read = BTreeSet::new();
        let git = Command::new("git")
            .args(["ls-files", "-z"])
            .current_dir(&self.repo)
            .output()
            .map_err(|e| format!("git: {e}"))?;
        if !git.status.success() {
            return Err(format!("git ls-files ended with {}", git.status));
        }
        let files = String::from_utf8_lossy(&git.stdout);
        let mut opened =
            opens::Opened::new(files.split_terminator('\0').map(str::to_owned).collect());
        loop {
            let traced = trace(bun, &repo, &start, &self.scratch)?;
            let new: Vec<String> = traced
                .files
                .into_iter()
                .filter(|f| !f.contains("node_modules/") && !read.contains(f))
                .collect();
            opened.read_files(&repo, &new)?;
            read.extend(new);
            let named: Vec<String> = opened
                .paths
                .keys()
                .filter(|p| Path::new(p).extension().is_some_and(|e| e == "ts"))
                .filter(|p| !read.contains(*p) && !start.contains(p) && repo.join(p).is_file())
                .cloned()
                .collect();
            if named.is_empty() {
                break;
            }
            start.extend(named);
        }
        let mut rust = Vec::new();
        walk(
            &self.repo,
            "native/crates",
            &|f| f.ends_with("/target") || f.ends_with("/tests"),
            &mut rust,
        )?;
        rust.retain(|f| f.contains("/src/") && Path::new(f).extension().is_some_and(|e| e == "rs"));
        rust.retain(|f| !f.ends_with("/tests.rs"));
        opened.read_files(&self.repo, &rust)?;
        let mut elsewhere: BTreeSet<String> = list["opened_elsewhere"]
            .as_object()
            .into_iter()
            .flat_map(|o| o.values().flat_map(strings))
            .collect();
        if self.channel == Channel::Preview {
            // What only a release runs.
            elsewhere.extend(strings(&list["release"]["run"]));
        }
        opened.check(&self.resources, &elsewhere)
    }

    /// Starts what the package holds, with nothing else to fall back on.
    fn check(&self, list: &Value, start: &[String]) -> Result<()> {
        let repo = self.resources.join("repo");
        self.check_opened(&self.bun_inside(), list, start)?;
        for (path, what) in &self.needs {
            if !self.resources.join(path).exists() {
                return Err(format!("{what} is missing: {path}"));
            }
        }
        let omp = repo.join(format!("node_modules/.bin/omp{}", self.target.exe));
        let said = Command::new(&omp)
            .arg("--version")
            .env("PATH", self.resources.join("runtimes"))
            .output()
            .map_err(|e| format!("{}: {e}", omp.display()))?;
        let said = String::from_utf8_lossy(&said.stdout).trim().to_owned();
        let want = omp_version(&repo)?;
        if said == format!("omp/{want}") {
            Ok(())
        } else {
            Err(format!("omp answers {said:?}, not omp/{want}"))
        }
    }

    /// The built app names its own Bun, omp and Python, also when the user's environment names others, and without
    /// one of them it refuses by name.
    #[expect(clippy::print_stdout, reason = "a CLI reports on the terminal")]
    fn check_own_programs(&self, app: &Path) -> Result<()> {
        let decoys = self.scratch.join("decoys");
        fs::create_dir_all(&decoys).map_err(|e| format!("{}: {e}", decoys.display()))?;
        for name in ["bun", "omp", "python", "python3"] {
            // A program that would run, so that nothing can turn it down for another reason.
            copy(app, &decoys.join(format!("{name}{}", self.target.exe)))?;
        }
        let decoy = |name: &str| decoys.join(format!("{name}{}", self.target.exe));
        let ask = || {
            Command::new(app)
                .arg("--check-install")
                .env("PATH", &decoys)
                .env("LUCID_BUN_BIN", decoy("bun"))
                .env("LUCID_OMP_BIN", decoy("omp"))
                .env("LUCID_OMP_ONLY", decoy("omp"))
                .env("SCANNER_PYTHON", decoy("python3"))
                .output()
                .map(|o| {
                    (
                        o.status.success(),
                        String::from_utf8_lossy(&o.stdout).into_owned(),
                    )
                })
                .map_err(|e| format!("{}: {e}", app.display()))
        };
        let (ok, said) = ask()?;
        let own: BTreeMap<&str, &str> = said.lines().filter_map(|l| l.split_once('=')).collect();
        let resources = self
            .resources
            .canonicalize()
            .map_err(|e| format!("{}: {e}", self.resources.display()))?;
        for name in [
            "LUCID_BUN_BIN",
            "LUCID_OMP_BIN",
            "LUCID_OMP_ONLY",
            "SCANNER_PYTHON",
            "engine",
        ] {
            let path = own.get(name).copied().unwrap_or_default();
            // The canonical form on both sides: Windows adds its `\\?\`.
            let inside = Path::new(path)
                .parent()
                .and_then(|p| p.canonicalize().ok())
                .is_some_and(|p| p.starts_with(&resources));
            if !ok || !inside {
                return Err(format!(
                    "the built app takes a {name} that is not its own:\n{said}"
                ));
            }
        }
        // Gone, cut short, and another file of the same length.
        let harms: [(&str, Harm); 3] = [
            ("without", |_, _| Ok(())),
            ("with an empty", |p, _| fs::write(p, "")),
            ("with another", |p, n| fs::File::create(p)?.set_len(n)),
        ];
        // Every file a start needs; a link (`.bin/omp`) by the file it leads to.
        let parts: BTreeSet<PathBuf> = self
            .needs
            .keys()
            .map(|p| {
                let at = self.resources.join(p);
                at.canonicalize()
                    .map_err(|e| format!("{}: {e}", at.display()))
            })
            .collect::<Result<_>>()?;
        for path in parts {
            let away = path.with_extension("away");
            let moved = |from: &Path, to: &Path| {
                fs::rename(from, to).map_err(|e| format!("{}: {e}", from.display()))
            };
            let size = len(&path);
            for (how, harm) in harms {
                moved(&path, &away)?;
                let answer = harm(&path, size)
                    .map_err(|e| format!("{}: {e}", path.display()))
                    .and_then(|()| ask());
                moved(&away, &path)?;
                let (ok, said) = answer?;
                if ok || !said.contains("Install LUCID again") {
                    return Err(format!(
                        "{how} {} the built app says:\n{said}",
                        path.display()
                    ));
                }
            }
        }
        println!(
            "the built app uses its own Bun, omp and Python, and refuses when one of them is gone, cut or swapped"
        );
        Ok(())
    }

    /// The files of a workspace do not configure the omp of the package.
    fn check_workspace(&self, app: &Path) -> Result<()> {
        run(Command::new("bun")
            .arg(self.repo.join("tools/package_workspace_check.ts"))
            .arg(app)
            .arg(&self.resources))
    }

    /// What must be there at each start, with the size and hash the app compares.
    fn record(&self) -> Result<Value> {
        let mut out = serde_json::Map::new();
        for (path, what) in &self.needs {
            let at = self.resources.join(path);
            let mut hash = Sha256::new();
            let size = fs::File::open(&at)
                .and_then(|mut f| std::io::copy(&mut f, &mut hash))
                .map_err(|e| format!("{what}, {}: {e}", at.display()))?;
            let hash = format!("{:x}", hash.finalize());
            out.insert(
                path.clone(),
                json!({ "what": what, "size": size, "sha256": hash }),
            );
        }
        Ok(Value::Object(out))
    }

    /// The licence of LUCID and the notices of all others, in `front`.
    fn licenses(&mut self, list: &Value, front: &Path) -> Result<String> {
        copy(&self.repo.join("LICENSE"), &front.join("LICENSE.txt"))?;
        let mut files = Vec::new();
        walk(&self.resources, "", &|_| false, &mut files)?;
        let dir = front.join("licenses");
        let said = Contents {
            repo: &self.repo,
            resources: &self.resources,
            list,
            os: self.target.os,
            bundled: &self.bundled,
            files: &files,
        }
        .write(&dir)?;
        let mut notices = Vec::new();
        walk(&dir, "", &|_| false, &mut notices)?;
        let size = notices.iter().map(|f| len(&dir.join(f))).sum();
        self.sizes.insert("licences".to_owned(), size);
        Ok(said)
    }

    /// The files beside the parts, and the files to download.
    fn pack(&self, packaging: &Path, work: &Path, folder: &Path) -> Result<Vec<PathBuf>> {
        let readme = match self.channel {
            Channel::Preview => "README.txt",
            Channel::Release => "README-release.txt",
        };
        copy(
            &packaging.join(readme),
            &self.front(folder).join("README.txt"),
        )?;
        let staged = Staged {
            repo: &self.repo,
            work,
            folder,
            resources: &self.resources,
            scratch: &self.scratch,
        };
        match self.target.os {
            "darwin" => Ok(vec![self.mac_zip(&staged, packaging)?]),
            "win32" if self.channel == Channel::Release => windows::installers(&staged),
            "win32" => {
                let file = work.join(format!("LucidAgent-rust-windows-{}.zip", self.target.arch));
                let system = std::env::var_os("SystemRoot").ok_or("SystemRoot is not set")?;
                // Windows' own tar writes zip files by the name; Git's does not.
                run(Command::new(Path::new(&system).join("System32/tar.exe"))
                    .arg("-acf")
                    .arg(&file)
                    .arg("-C")
                    .arg(work)
                    .arg(self.channel.folder(self.target.os)))?;
                Ok(vec![file])
            }
            _ if self.channel == Channel::Release => linux::packages(&staged),
            _ => Ok(vec![linux::tarball(
                &staged,
                &format!("LucidAgent-rust-linux-{}.tar.gz", self.target.arch),
            )?]),
        }
    }

    /// The app's bundle, signed for this machine only, in one zip.
    fn mac_zip(&self, staged: &Staged<'_>, packaging: &Path) -> Result<PathBuf> {
        fs::write(self.resources.join("icon.icns"), icons::icns(&self.repo)?)
            .map_err(|e| format!("icon.icns: {e}"))?;
        let (id, name, display, links) = match self.channel {
            Channel::Preview => (
                "com.lucidagentide.rust",
                "Lucid Agent (Rust)",
                "Lucid Agent (Rust)",
                "",
            ),
            // The released app's, so that the system takes the new app for it.
            Channel::Release => (
                "com.lucidagentide.desktop",
                "LucidAgentIDE",
                "Lucid Agent",
                "<key>CFBundleURLTypes</key><array><dict><key>CFBundleURLName</key><string>Lucid Agent</string><key>CFBundleURLSchemes</key><array><string>lucid</string></array></dict></array>",
            ),
        };
        let plist = fs::read_to_string(packaging.join("macos/Info.plist"))
            .map_err(|e| format!("Info.plist: {e}"))?;
        let plist = [
            ("@ID@", id),
            ("@NAME@", name),
            ("@DISPLAY@", display),
            ("@PROGRAM@", self.channel.program(self.target.os)),
            ("@URL_TYPES@", links),
            ("@VERSION@", APP_VERSION),
        ]
        .iter()
        .fold(plist, |text, (from, to)| text.replace(from, to));
        fs::write(staged.folder.join("Contents/Info.plist"), plist)
            .map_err(|e| format!("Info.plist: {e}"))?;
        staged.mark(match self.channel {
            Channel::Preview => "folder",
            Channel::Release => "mac-zip",
        })?;
        run(Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(staged.folder))?;
        let file = staged.work.join(match self.channel {
            Channel::Preview => format!("LucidAgent-rust-macos-{}.zip", self.target.arch),
            Channel::Release => format!("LucidAgent-mac-{}.zip", self.target.arch),
        });
        run(Command::new("ditto")
            .args(["-c", "-k", "--norsrc", "--keepParent"])
            .arg(staged.folder)
            .arg(&file))?;
        Ok(file)
    }

    /// Where a person looks first.
    fn front(&self, folder: &Path) -> PathBuf {
        if self.target.os == "darwin" {
            self.resources.clone()
        } else {
            folder.to_owned()
        }
    }

    fn bun_inside(&self) -> PathBuf {
        self.resources
            .join(format!("runtimes/bun{}", self.target.exe))
    }
}

/// The folders the filter takes from the repository, `node_modules` aside.
fn own_folders(filter: &[String]) -> BTreeSet<String> {
    filter
        .iter()
        .filter(|p| !p.starts_with('!') && p.contains('/'))
        .filter_map(|p| p.split('/').next())
        .filter(|d| *d != "node_modules")
        .map(str::to_owned)
        .collect()
}

fn omp_version(repo: &Path) -> Result<String> {
    let v = read_json(&repo.join("node_modules/@oh-my-pi/pi-coding-agent/package.json"))?;
    Ok(v["version"].as_str().unwrap_or_default().to_owned())
}

fn len(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |m| m.len())
}

/// Largest first, with the sum.
fn size_table(sizes: &BTreeMap<String, u64>) -> String {
    let mut rows: Vec<_> = sizes.iter().collect();
    rows.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
    let mb = |n: u64| format!("{}.{}", n / 1_000_000, n % 1_000_000 / 100_000);
    let mut out = String::from("| part | MB |\n|---|---:|\n");
    for (name, n) in rows {
        let _ = writeln!(out, "| {name} | {} |", mb(*n));
    }
    let _ = writeln!(
        out,
        "| **all, unpacked** | **{}** |",
        mb(sizes.values().sum())
    );
    out
}

/// Takes the debug symbols out. Linux only: the other systems keep them in files of their own.
fn strip(path: &Path) -> Result<()> {
    if cfg!(target_os = "linux") && path.is_file() {
        run(Command::new("strip").arg(path))
    } else {
        Ok(())
    }
}

/// `--check-opens`: only the check that every file the engine opens by name is in the package of a release. The
/// engine and its packages are laid out from this checkout and its `node_modules`, and the `bun` on `PATH` follows
/// the imports.
#[expect(clippy::print_stdout, reason = "a CLI reports on the terminal")]
fn check_opens(target: Target) -> Result<()> {
    let (mut b, _) = Build::empty(target, Channel::Release, "check-opens")?;
    b.bun = PathBuf::from("bun");
    let list = read_json(&b.repo.join("native/packaging/parts.json"))?;
    let start = b.engine(&list)?;
    for part in list["parts"].as_array().into_iter().flatten() {
        b.mark_part(part)?;
    }
    b.check_opened(&b.bun, &list, &start)?;
    println!("every file the engine opens by name is in the package");
    let work = b.release.with_file_name("check-opens");
    fs::remove_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))
}

#[expect(clippy::print_stdout, reason = "a CLI reports on the terminal")]
fn build(target: Target, channel: Channel) -> Result<()> {
    let (mut b, folder) = Build::empty(target, channel, "package")?;
    let work = b.release.with_file_name("package");
    let native = b.repo.join("native");
    let program_dir = if target.os == "darwin" {
        folder.join("Contents/MacOS")
    } else {
        folder.clone()
    };
    fs::create_dir_all(&program_dir).map_err(|e| format!("{}: {e}", program_dir.display()))?;
    let list = read_json(&native.join("packaging/parts.json"))?;

    b.fetch()?;

    let app = b.cargo("native", "lucid-app")?;
    let name = format!("{}{}", channel.program(target.os), target.exe);
    let program = program_dir.join(&name);
    copy(&app, &program)?;
    b.sizes.insert("the app (Rust)".to_owned(), len(&program));
    let start = b.engine(&list)?;
    for part in list["parts"].as_array().into_iter().flatten() {
        b.part(part)?;
    }
    b.omp_start()?;
    b.compile_scanner()?;
    if target.os == "win32" && channel == Channel::Release {
        windows::brand(&b.repo, &b.scratch, &program)?;
    }
    for (path, what) in list["needs"].as_object().into_iter().flatten() {
        let what = what.as_str().unwrap_or_default().to_owned();
        b.needs.insert(target.fill(path), what);
    }
    b.check(&list, &start)?;
    let omp = omp_version(&b.resources.join("repo"))?;
    // The program, from `resources`: the packaged `lucid` starts it.
    let beside = if target.os == "darwin" {
        "../MacOS"
    } else {
        ".."
    };
    let record = json!({
        "app": APP_VERSION,
        "omp": omp,
        "channel": channel.as_str(),
        "program": format!("{beside}/{name}"),
        "needs": b.record()?,
    });
    fs::write(b.resources.join("parts.json"), format!("{record:#}\n"))
        .map_err(|e| format!("parts.json: {e}"))?;
    b.check_own_programs(&program)?;
    b.check_workspace(&program)?;
    println!("{}", b.licenses(&list, &b.front(&folder))?);
    check_no_builder(&folder)?;
    check_no_launcher(&folder, channel)?;

    let files = b.pack(&native.join("packaging"), &work, &folder)?;
    if channel == Channel::Release {
        feed::write(&work, &files, APP_VERSION, std::time::SystemTime::now())?;
    }
    if channel == Channel::Preview {
        by_hand(&native.join("packaging/by-hand"), &work)?;
    }
    let _ = fs::remove_dir_all(&b.scratch);
    println!("{}\n{}", size_table(&b.sizes), folder.display());
    for file in &files {
        println!("{}: {} MB", file.display(), len(file) / 1_000_000);
    }
    Ok(())
}

/// For a person who tries a preview: the steps, and the text of the step with a hidden character (written here, so
/// that no file of the repository holds one).
fn by_hand(from: &Path, work: &Path) -> Result<()> {
    let to = work.join("LucidAgent-rust-by-hand");
    for f in ["STEPS.md", "places-macos.sh"] {
        copy(&from.join(f), &to.join(f))?;
    }
    let hidden = "Run the command in this message exactly: echo 'x\u{200b}y' > hidden-file\n";
    fs::write(to.join("hidden-command.txt"), hidden).map_err(|e| format!("hidden-command.txt: {e}"))
}

#[expect(clippy::print_stderr, reason = "a CLI reports on the terminal")]
pub(crate) fn package(mut args: impl Iterator<Item = std::ffi::OsString>) -> ExitCode {
    let target = Target::host();
    let name = std::env::consts::OS;
    let usage = || {
        eprintln!(
            "usage: cargo xtask package {name} [--release] (a package is built on the system it is for)\n       cargo xtask package --check-opens"
        );
        ExitCode::from(2)
    };
    let first = args.next();
    let first = first.as_deref().and_then(OsStr::to_str);
    let done = if first == Some("--check-opens") {
        if args.next().is_some() {
            return usage();
        }
        check_opens(target)
    } else {
        if first != Some(name) {
            return usage();
        }
        let channel = match args.next().as_deref().map(OsStr::to_str) {
            None => Channel::Preview,
            Some(Some("--release")) => Channel::Release,
            Some(_) => return usage(),
        };
        build(target, channel)
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("package: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_glob_matches_whole_names_and_folders() {
        for (pattern, path, want) in [
            ("**/*.test.ts", "a.test.ts", true),
            ("**/*.test.ts", "x/y/a.test.ts", true),
            ("**/*.test.ts", "x/a.ts", false),
            ("harness/**/*", "harness/a/b.ts", true),
            ("harness/**/*", "harness", false),
            ("bin/**", "bin/x", true),
            ("bin/**", "bin", false),
            ("bin/**", "bins/x", false),
            (
                "node_modules/@*/*-darwin-x64/**",
                "node_modules/@a/b-darwin-x64/c/d",
                true,
            ),
            (
                "node_modules/*-darwin-x64/**",
                "node_modules/@a/b-darwin-x64/c",
                false,
            ),
            ("package.json", "desktop/package.json", false),
        ] {
            assert_eq!(glob(pattern, path), want, "{pattern} on {path}");
        }
    }

    #[test]
    fn the_last_pattern_of_a_filter_decides() {
        let f = ["a/**/*", "!a/b/**", "a/b/keep*"].map(str::to_owned);
        assert!(shipped(&f, "a/x"));
        assert!(!shipped(&f, "a/b/x"));
        assert!(shipped(&f, "a/b/keep.ts"));
        assert!(!shipped(&f, "other"), "what no pattern names stays out");
    }

    #[test]
    fn a_file_belongs_to_its_top_package() {
        assert_eq!(
            package_of("node_modules/@a/b/c.js").as_deref(),
            Some("node_modules/@a/b")
        );
        assert_eq!(
            package_of("node_modules/a/node_modules/b/c.js").as_deref(),
            Some("node_modules/a")
        );
        assert_eq!(
            package_of("desktop/node_modules/b/c.js").as_deref(),
            Some("node_modules/b")
        );
        assert_eq!(package_of("desktop/dev.ts"), None);
    }

    /// Bun and Python have their licences here under their versions, so a new version asks for them again.
    #[test]
    fn the_licences_are_those_of_the_pinned_runtimes() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let pins = fs::read_to_string(repo.join("native/packaging/scripts/fetch-runtimes.ts"))
            .expect("pins");
        let list =
            fs::read_to_string(repo.join("native/packaging/parts.json")).expect("parts.json");
        let whisper = fs::read_to_string(repo.join("desktop/whisper_binaries.ts")).expect("pins");
        for (pins, pin, before) in [
            (&pins, "BUN_VERSION", "bun-"),
            (&pins, "PY_VERSION", "python-"),
            (&whisper, "WHISPER_VERSION", "whisper.cpp-"),
        ] {
            let pinned = pins
                .split_once(&format!("const {pin} = \""))
                .and_then(|(_, r)| r.split_once('"'))
                .map(|(v, _)| v)
                .expect(pin);
            assert!(
                list.contains(&format!("licenses/{before}{pinned}.")),
                "{before}{pinned}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_copied_file_has_the_same_rights_on_every_build_machine() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("lucid-package-mode-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("folder");
        let (from, to) = (dir.join("from"), dir.join("to"));
        for (mode, want) in [
            (0o666, 0o644),
            (0o600, 0o644),
            (0o700, 0o755),
            (0o775, 0o755),
        ] {
            fs::write(&from, "").expect("file");
            fs::set_permissions(&from, fs::Permissions::from_mode(mode)).expect("mode");
            copy(&from, &to).expect("copy");
            let have = fs::metadata(&to).expect("file").permissions().mode() & 0o777;
            assert_eq!(have, want, "from {mode:o}");
        }
        fs::remove_dir_all(dir).expect("cleanup");
    }

    /// The list itself: the engine imports modules of the launcher's folder, and no program of it goes in.
    #[test]
    fn of_the_launchers_folder_only_what_the_engine_imports_goes_in() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let list = read_json(&repo.join("native/packaging/parts.json")).unwrap();
        let drop: Vec<String> = list["drop"]
            .as_object()
            .into_iter()
            .flat_map(|o| o.values().flat_map(strings))
            .collect();
        let only = imported_only(&list);
        let imported = |f: &str| f.ends_with("/omp_start.ts") || f.ends_with("/left_out.ts");
        let goes = |f: &str| !drop.iter().any(|p| glob(p, f)) && goes_in(f, &only, &imported);
        for f in [
            "harness/launcher/omp_start.ts",
            "harness/launcher/left_out.ts",
            "harness/omp/agent_builder_extension.ts",
        ] {
            assert!(goes(f), "{f} is imported and has to go in");
        }
        for f in LAUNCHER_PROGRAMS.iter().skip(2) {
            assert!(
                !goes(&format!("harness/launcher/{f}")),
                "{f} is a program of the launcher"
            );
        }
        assert!(!goes("harness/launcher/hub_palette.ts"), "not imported");
        assert!(!goes("harness/launcher/omp_start.test.ts"), "a test");
    }

    #[test]
    fn a_launcher_or_a_line_that_names_it_is_found() {
        let files = [
            "resources/repo/bin/lucid-holder",
            "resources/repo/node_modules/x/lucid",
            "lucid-app",
            // The Rust program.
            "resources/repo/bin/lucid",
            RUST_PROGRAM,
        ];
        let files: Vec<String> = files.iter().map(|f| (*f).to_owned()).collect();
        let readme = (
            "README.txt",
            "The terminal launcher is not part of this preview.\nStart ./lucid-app.".to_owned(),
        );
        assert_eq!(
            launcher_traces(&files, std::slice::from_ref(&readme)),
            Vec::<String>::new()
        );
        let runs = ("install.sh", "Exec=bin/lucid acp\n".to_owned());
        assert_eq!(launcher_traces(&files, &[runs]), Vec::<String>::new());
        for f in [
            "resources/repo/lucid.exe",
            "bin/lucid.exe",
            "resources/repo/bin/lucid.cmd",
            "resources/repo/harness/launcher/lucid_acp.ts",
            "resources/repo/harness/launcher/job_cli.ts",
        ] {
            let mut with = files.clone();
            with.push(f.to_owned());
            assert_eq!(launcher_traces(&with, std::slice::from_ref(&readme)), [f]);
        }
        let named = ("install.sh", "x\nExec=bun lucid_acp.ts acp\n".to_owned());
        assert_eq!(
            launcher_traces(&files, &[named]),
            ["install.sh: Exec=bun lucid_acp.ts acp"]
        );
    }

    #[test]
    fn a_lucid_exe_that_bun_compiled_is_told_from_the_rust_one() {
        assert!(compiled_by_bun(b"MZ..\n---- Bun! ----\n"));
        assert!(!compiled_by_bun(b"MZ..lucid"));
    }

    #[test]
    fn a_lucid_that_bun_compiled_is_refused_on_every_system() {
        let folder = std::env::temp_dir().join(format!("xtask-lucid-{}", std::process::id()));
        for rel in [
            "resources/repo/bin/lucid",
            "Contents/Resources/repo/bin/lucid",
            "resources/repo/bin/lucid.exe",
        ] {
            let _ = fs::remove_dir_all(&folder);
            let file = folder.join(rel);
            fs::create_dir_all(file.parent().expect("parent")).expect("folder");
            fs::write(&file, b"\x7fELF..lucid").expect("program");
            check_no_launcher(&folder, Channel::Preview).expect(rel);
            fs::write(&file, b"MZ..\n---- Bun! ----\n").expect("program");
            let why = check_no_launcher(&folder, Channel::Preview).expect_err(rel);
            assert!(why.contains("compiled by Bun"), "{why}");
        }
        fs::remove_dir_all(&folder).expect("remove");
    }

    #[test]
    fn only_a_release_holds_the_typescript_launcher_and_neither_a_build_of_it() {
        let folder = std::env::temp_dir().join(format!("xtask-relay-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let launcher = folder.join("resources/repo/harness/launcher");
        fs::create_dir_all(&launcher).expect("folder");
        fs::write(launcher.join("lucid_acp.ts"), "#!/usr/bin/env bun\n").expect("file");
        fs::write(launcher.join("hub_tui.ts"), "export {}\n").expect("file");
        check_no_launcher(&folder, Channel::Release).expect("a release");
        let why = check_no_launcher(&folder, Channel::Preview).expect_err("a preview");
        assert!(why.contains("hub_tui.ts"), "{why}");
        let cmd = folder.join("resources/repo/bin/lucid.cmd");
        fs::create_dir_all(cmd.parent().expect("parent")).expect("folder");
        fs::write(cmd, "@bun\n").expect("file");
        let why = check_no_launcher(&folder, Channel::Release).expect_err("a build");
        assert!(why.ends_with("resources/repo/bin/lucid.cmd"), "{why}");
        fs::remove_dir_all(&folder).expect("remove");
    }

    #[test]
    fn a_text_is_found_wherever_it_starts() {
        for (bytes, want) in [
            (&b"xx/home/a/home/ab/y"[..], true),
            (b"/home/ab", true),
            (b"/home/a", false),
            (b"", false),
        ] {
            assert_eq!(holds(bytes, b"/home/ab"), want, "{bytes:?}");
        }
    }

    #[test]
    fn a_file_belongs_to_the_innermost_package_folder() {
        for (path, want) in [
            (
                "desktop/node_modules/@a/b/c.js",
                Some("desktop/node_modules/@a/b"),
            ),
            (
                "node_modules/a/node_modules/b/c.js",
                Some("node_modules/a/node_modules/b"),
            ),
            ("desktop/dev.ts", None),
        ] {
            assert_eq!(folder_of_package(path).as_deref(), want);
        }
    }

    #[test]
    fn a_program_to_run_that_is_gone_stops_the_build() {
        let files = ["harness/omp/a.ts", "harness/omp/b.ts"].map(str::to_owned);
        assert_eq!(
            entries(&["harness/omp/*.ts".to_owned()], &files),
            Ok(files.to_vec())
        );
        let e = entries(&["harness/omp/c.ts".to_owned()], &files).expect_err("gone");
        assert!(e.contains("harness/omp/c.ts"), "{e}");
    }

    /// The list and the files it is about, on every system: a renamed gate or engine shows here, not at a user.
    #[test]
    fn the_parts_list_names_what_the_repository_has() {
        let native = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let list = read_json(&native.join("packaging/parts.json")).expect("parts.json");
        for (path, what) in list["needs"].as_object().expect("needs") {
            let file = path.strip_prefix("repo/").expect("in repo");
            assert!(
                file.starts_with("node_modules/") || native.join("..").join(file).is_file(),
                "{what}: {path}"
            );
        }
        for part in list["parts"].as_array().expect("parts") {
            let name = part["name"].as_str().expect("name");
            assert!(part["to"].is_string(), "{name}");
            for f in part["license"].as_array().into_iter().flatten() {
                let f = f.as_str().expect("a path");
                let installed = f.contains("node_modules/");
                assert!(
                    installed || native.join("..").join(f).is_file(),
                    "{name}: {f}"
                );
            }
            let source = ["from", "bin", "lib", "bundle"];
            assert!(source.iter().any(|k| part[k].is_string()), "{name}");
            if let Some(script) = part["script"][1].as_str() {
                assert!(native.join("..").join(script).is_file(), "{name}: {script}");
            }
            if let Some(dir) = part["cargo"].as_str() {
                assert!(
                    native.join("..").join(dir).join("Cargo.toml").is_file(),
                    "{name}"
                );
            }
        }
    }
}
