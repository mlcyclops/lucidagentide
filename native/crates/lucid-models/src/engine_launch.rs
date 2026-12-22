// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// `node:path` posix `join` / `normalize` / `dirname`, the three calls the TS makes.

/// `path.posix.normalize`.
fn normalize(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let absolute = path.starts_with('/');
    let trailing = path.ends_with('/');
    let mut out: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => match out.last() {
                Some(&last) if last != ".." => {
                    out.pop();
                }
                _ if absolute => {}
                _ => out.push(".."),
            },
            s => out.push(s),
        }
    }
    let mut r = out.join("/");
    if r.is_empty() {
        return if absolute {
            "/".into()
        } else if trailing {
            "./".into()
        } else {
            ".".into()
        };
    }
    if trailing {
        r.push('/');
    }
    if absolute { format!("/{r}") } else { r }
}

/// `path.posix.join`.
fn join(parts: &[&str]) -> String {
    let joined = parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("/");
    if joined.is_empty() {
        ".".into()
    } else {
        normalize(&joined)
    }
}

/// `path.posix.dirname`.
fn dirname(path: &str) -> String {
    let b = path.as_bytes();
    if b.is_empty() {
        return ".".into();
    }
    let has_root = b[0] == b'/';
    let mut end = None;
    let mut matched_slash = true;
    for i in (1..b.len()).rev() {
        if b[i] == b'/' {
            if !matched_slash {
                end = Some(i);
                break;
            }
        } else {
            matched_slash = false;
        }
    }
    match end {
        None if has_root => "/".into(),
        None => ".".into(),
        Some(1) if has_root => "//".into(),
        Some(e) => path[..e].to_string(),
    }
}

/// `lucid-engine` or `lucid-engine.exe` when platform == "win32".
pub fn engine_exe_name(platform: &str) -> String {
    format!(
        "lucid-engine{}",
        if platform == "win32" { ".exe" } else { "" }
    )
}

/// node:path join semantics: the result is LEXICALLY NORMALIZED (`..` collapsed), as `join(dirname(exec), "..", "desktop")`.
pub fn engine_desktop_dir(
    import_meta_dir: &str,
    exec_path: &str,
    exists: &dyn Fn(&str) -> bool,
) -> String {
    if exists(&join(&[import_meta_dir, "renderer"])) {
        return import_meta_dir.to_string();
    }
    join(&[&dirname(exec_path), "..", "desktop"])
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
