// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/whisper_binary_stage.ts`: stage the pinned whisper.cpp `whisper-server` at run time, for a run
//! without a bundled one. It downloads the release asset that `whisper_binaries` pins (URL, sha256, size), checks it
//! fail-closed, extracts only the members [`keep_whisper_member`] keeps and puts them flat into the folder
//! (`~/.omp/whisper/bin`) that `resolve_whisper_bin` looks in.
//!
//! Both archive kinds are read with the system `tar` (`System32\tar.exe` on Windows reads a `.zip` as well), where the
//! TypeScript reads a `.zip` with its own reader. macOS has no prebuilt server and keeps the guided source build.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use lucid_base::exe_path::{is_executable, system_tool};
use sha2::{Digest as _, Sha256};

use crate::whisper_binaries::{WhisperBinarySpec, keep_whisper_member, whisper_binary_spec};
use crate::whisper_manager::HttpResponse;

/// TS `StageResult`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StageResult {
    /// The server is in place at `path`.
    Ok {
        /// The staged server binary.
        path: String,
    },
    /// Nothing usable was staged.
    Err {
        /// What the user is told.
        reason: String,
    },
}

/// TS `StageIO`, with the environment the system `tar` is looked up in.
#[expect(
    missing_debug_implementations,
    reason = "holds a borrowed `dyn Fn`, which has no Debug"
)]
pub struct StageIo<'a> {
    /// TS `fetch(url)`; `Err` is a rejected promise.
    pub fetch: &'a dyn Fn(&str) -> Result<HttpResponse, String>,
    /// Node `process.platform`.
    pub platform: &'a str,
    /// Node `process.arch`.
    pub arch: &'a str,
    /// The environment `PATH` and `SystemRoot` are read from.
    pub env: &'a HashMap<String, String>,
}

fn fail(reason: impl Into<String>) -> StageResult {
    StageResult::Err {
        reason: reason.into(),
    }
}

/// Download, check and extract the pinned whisper-server into `dest_dir`. A size or hash mismatch discards the
/// download; `dest_dir` gets nothing until the archive has passed both.
pub fn stage_whisper_binary(dest_dir: &Path, io: &StageIo<'_>) -> StageResult {
    let Some(spec) = whisper_binary_spec(io.platform, io.arch) else {
        return fail(format!(
            "no pinned whisper.cpp build for {}-{} - set LUCID_WHISPER_BIN to a whisper-server you built.",
            io.platform, io.arch
        ));
    };
    let WhisperBinarySpec::Prebuilt {
        asset,
        url,
        sha256,
        bytes,
        member,
    } = spec
    else {
        return fail(
            "macOS builds whisper-server from source: run `bun run whisper` in desktop/ (needs cmake), or set LUCID_WHISPER_BIN.",
        );
    };
    let archive = match download(io, url) {
        Ok(a) => a,
        Err(reason) => return fail(reason),
    };
    let got = u64::try_from(archive.len()).unwrap_or(u64::MAX);
    if got != bytes {
        return fail(format!(
            "whisper-server download size mismatch (got {got}, pinned {bytes})"
        ));
    }
    let digest = hex(&Sha256::digest(&archive));
    if digest != sha256 {
        return fail(format!(
            "whisper-server download hash mismatch (got {}\u{2026}, pinned {}\u{2026})",
            &digest[..12],
            &sha256[..12]
        ));
    }
    if let Err(e) = std::fs::create_dir_all(dest_dir) {
        return fail(format!("whisper-server extract failed: {e}"));
    }
    if let Err(reason) = extract(&archive, asset, dest_dir, io) {
        return fail(reason);
    }
    let bin = dest_dir.join(member);
    if !bin.is_file() {
        return fail(format!("archive did not contain {member}"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        // A file system without modes keeps what it has.
        let _ = std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755));
    }
    StageResult::Ok {
        path: bin.to_string_lossy().into_owned(),
    }
}

fn download(io: &StageIo<'_>, url: &str) -> Result<Vec<u8>, String> {
    let failed = |e: &dyn std::fmt::Display| format!("whisper-server download failed: {e}");
    let res = (io.fetch)(url).map_err(|e| failed(&e))?;
    if !res.ok {
        return Err(format!(
            "whisper-server download failed (HTTP {})",
            res.status
        ));
    }
    let mut archive = Vec::new();
    if let Some(mut body) = res.body {
        body.read_to_end(&mut archive).map_err(|e| failed(&e))?;
    }
    Ok(archive)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// A scratch folder that is removed with everything in it when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn extract(archive: &[u8], asset: &str, dest_dir: &Path, io: &StageIo<'_>) -> Result<(), String> {
    static N: AtomicU64 = AtomicU64::new(0);
    let failed = |e: &dyn std::fmt::Display| format!("whisper-server extract failed: {e}");
    // Beside the folder it goes into, which is the user's own, and new: a folder that is there already is not used.
    let parent = dest_dir.parent().unwrap_or(dest_dir);
    let place = parent.join(format!(
        ".whisper-stage-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&place).map_err(|e| failed(&e))?;
    let scratch = Scratch(place);
    let file = scratch.0.join(asset);
    std::fs::write(&file, archive).map_err(|e| failed(&e))?;
    let tar = system_tool("tar", io.env, io.platform, is_executable).map_err(|e| failed(&e))?;
    #[expect(
        clippy::case_sensitive_file_extension_comparisons,
        reason = "the asset names are pinned, as in the TypeScript"
    )]
    let flags = if asset.ends_with(".zip") {
        "-xf"
    } else {
        "-xzf"
    };
    let out = Command::new(tar)
        .arg(flags)
        .arg(&file)
        .arg("-C")
        .arg(&scratch.0)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| failed(&e))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "tar extract failed: {}",
            stderr.chars().take(200).collect::<String>()
        ));
    }
    std::fs::remove_file(&file).map_err(|e| failed(&e))?;
    copy_kept(&scratch.0, dest_dir).map_err(|e| failed(&e))
}

/// Copies every kept member under `from` flat into `to`.
fn copy_kept(from: &Path, to: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            copy_kept(&path, to)?;
        } else if let Some(name) = path.file_name().and_then(|n| n.to_str())
            && keep_whisper_member(name)
        {
            std::fs::copy(&path, to.join(name))?;
        }
    }
    Ok(())
}
