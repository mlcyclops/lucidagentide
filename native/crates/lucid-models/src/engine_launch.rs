// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::path::{Component, Path, PathBuf};

/// `path.join` for the host OS: skips empty parts, then collapses `.` and `..` lexically.
fn join(parts: &[&str]) -> String {
    let joined = parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    let mut out: Vec<Component<'_>> = Vec::new();
    for part in Path::new(&joined).components() {
        match (part, out.last()) {
            (Component::CurDir, _) | (Component::ParentDir, Some(Component::RootDir)) => {}
            (Component::ParentDir, Some(Component::Normal(_))) => {
                out.pop();
            }
            _ => out.push(part),
        }
    }
    if out.is_empty() {
        return ".".into();
    }
    // Every component is a slice of a `&str`, so the conversion loses nothing.
    out.iter()
        .collect::<PathBuf>()
        .to_string_lossy()
        .into_owned()
}

/// `path.dirname` for the host OS, for use inside [`join`]: a bare name gives `""`, a root gives itself.
fn dirname(path: &str) -> &str {
    Path::new(path)
        .parent()
        .and_then(Path::to_str)
        .unwrap_or(path)
}

/// `lucid-engine` or `lucid-engine.exe` when platform == "win32".
pub fn engine_exe_name(platform: &str) -> String {
    format!(
        "lucid-engine{}",
        if platform == "win32" { ".exe" } else { "" }
    )
}

/// `node:path` join semantics for the host OS: the result is LEXICALLY NORMALIZED (`..` collapsed), as `join(dirname(exec), "..", "desktop")`.
pub fn engine_desktop_dir(
    import_meta_dir: &str,
    exec_path: &str,
    exists: &dyn Fn(&str) -> bool,
) -> String {
    if exists(&join(&[import_meta_dir, "renderer"])) {
        return import_meta_dir.to_string();
    }
    join(&[dirname(exec_path), "..", "desktop"])
}

/// The command line that starts the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineSpawn {
    /// Program to run: the compiled engine binary or the Bun executable.
    pub cmd: String,
    /// Arguments passed to `cmd`.
    pub args: Vec<String>,
    /// True when `cmd` is the compiled `lucid-engine` binary.
    pub compiled: bool,
}

/// Inputs to [`resolve_engine_spawn`].
pub struct EngineSpawnOpts<'a> {
    /// True when running from a packaged install.
    pub packaged: bool,
    /// Repository (or install) root the `bin` directory sits under.
    pub repo_root: &'a str,
    /// Path to the Bun executable used for the source fallback.
    pub bun: &'a str,
    /// File existence probe.
    pub exists: &'a dyn Fn(&str) -> bool,
    /// `process.platform` value, such as `win32` or `linux`.
    pub platform: &'a str,
}

impl std::fmt::Debug for EngineSpawnOpts<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineSpawnOpts")
            .field("packaged", &self.packaged)
            .field("repo_root", &self.repo_root)
            .field("bun", &self.bun)
            .field("platform", &self.platform)
            .finish_non_exhaustive()
    }
}

/// Packaged installs run `<repo_root>/bin/lucid-engine[.exe]` when it exists; otherwise `bun run desktop/dev.ts`.
pub fn resolve_engine_spawn(o: &EngineSpawnOpts<'_>) -> EngineSpawn {
    if o.packaged {
        let exe = join(&[o.repo_root, "bin", &engine_exe_name(o.platform)]);
        if (o.exists)(&exe) {
            return EngineSpawn {
                cmd: exe,
                args: vec![],
                compiled: true,
            };
        }
    }
    EngineSpawn {
        cmd: o.bun.to_string(),
        args: vec!["run".into(), "desktop/dev.ts".into()],
        compiled: false,
    }
}
