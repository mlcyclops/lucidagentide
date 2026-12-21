// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1



/// `lucid-engine` or `lucid-engine.exe` when platform == "win32".
pub fn engine_exe_name(platform: &str) -> String {
    todo!()
}

/// node:path join semantics: the result is LEXICALLY NORMALIZED (`..` collapsed), as `join(dirname(exec), "..", "desktop")`.
pub fn engine_desktop_dir(import_meta_dir: &str, exec_path: &str, exists: &dyn Fn(&str) -> bool) -> String {
    todo!()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineSpawn {
    pub cmd: String,
    pub args: Vec<String>,
    pub compiled: bool,
}

pub struct EngineSpawnOpts<'a> {
    pub packaged: bool,
    pub repo_root: &'a str,
    pub bun: &'a str,
    pub exists: &'a dyn Fn(&str) -> bool,
    pub platform: &'a str,
}

pub fn resolve_engine_spawn(o: &EngineSpawnOpts) -> EngineSpawn {
    todo!()
}

