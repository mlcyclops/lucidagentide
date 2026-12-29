// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Engine start and supervision (port of the engine half of `desktop/main.ts`).
//!
//! Pure decision cores first, each a port of one TypeScript module:
//! [`launch`] (spawn command and environment), [`port_guard`] (the nonce handshake), [`orphan`]
//! (reaping our own orphan), [`parent_watch`], [`discovery`]; `lucid_base::leftover_reaper` has the leftovers of
//! an unclean run. [`front_door`] puts the program in front of the engine that owns its port. [`launch_keys`] holds the per-launch token and nonce, [`supervisor`] the start, health,
//! restart and stop loop over a [`supervisor::Spawner`] seam.

mod js;

pub mod discovery;
pub mod front_door;
pub mod launch;
pub mod launch_keys;
pub mod orphan;
pub mod parent_watch;
pub mod port_guard;
pub mod supervisor;

/// A program and its argv, as the TypeScript `{ cmd, args }` specs: spawned directly, never through a
/// shell string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    /// The program.
    pub cmd: String,
    /// Its arguments.
    pub args: Vec<String>,
}

impl CommandSpec {
    fn new(cmd: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            cmd: cmd.into(),
            args,
        }
    }
}

/// `system32Exe` (`desktop/exe_path.ts:87`): `<SystemRoot>\System32\<name>`, `C:\Windows` when
/// `SystemRoot` is unset or not fully qualified. `system_root` is the `SystemRoot` env value.
pub fn system32_exe(name: &str, system_root: Option<&str>) -> String {
    let root = system_root
        .filter(|r| win_fully_qualified(r))
        .unwrap_or("C:\\Windows");
    win_join(&[root, "System32", name])
}

/// `powershellExe` (`desktop/exe_path.ts:93`): Windows PowerShell 5.1 by absolute path.
pub fn powershell_exe(system_root: Option<&str>) -> String {
    system32_exe("WindowsPowerShell\\v1.0\\powershell.exe", system_root)
}

/// `path.win32.isAbsolute`-strict form Node calls fully qualified: `X:\`, `X:/` or a UNC `\\`.
fn win_fully_qualified(p: &str) -> bool {
    let b = p.as_bytes();
    let sep = |c: Option<&u8>| matches!(c, Some(b'\\' | b'/'));
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && sep(b.get(2)))
        || (sep(b.first()) && sep(b.get(1)))
}

/// `path.win32.join` for the absolute, dot-free parts used here: `/` becomes `\` and separator runs
/// collapse (a leading UNC `\\` kept).
fn win_join(parts: &[&str]) -> String {
    let joined = parts.join("\\").replace('/', "\\");
    let unc = joined.starts_with("\\\\");
    let mut out = String::with_capacity(joined.len());
    for c in joined.chars() {
        if c == '\\' && out.ends_with('\\') && !(unc && out.len() == 1) {
            continue;
        }
        out.push(c);
    }
    out
}
