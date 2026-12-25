// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What `main.ts` spawns as the engine and with which environment: `desktop/engine_launch.ts`
//! (P-WINBOOT.2, ADR-0260), the identity half of `desktop/build_flavor.ts` (CREATOR-0, ADR-0279), the
//! port and userData identity of `desktop/main.ts` (P-PORTGUARD.4, ADR-0458), `startDevServer`'s env
//! (`desktop/main.ts:500-579`) and the PATH of `ensureRuntimes` (`desktop/runtime.ts:197-256`). All pure.

#![expect(
    clippy::float_cmp,
    reason = "pids and ports are JS numbers compared exactly, as the TypeScript `===` does"
)]

use std::fmt;
use std::path::{Path, PathBuf};

use lucid_base::omp_helper::IDLE_GRACE;

use super::front_door::StartLine;
use super::js;
use super::launch_keys::{Nonce, Token};

/// `engineExeName` (`engine_launch.ts:21`).
pub fn engine_exe_name(platform: &str) -> &'static str {
    if platform == "win32" {
        "lucid-engine.exe"
    } else {
        "lucid-engine"
    }
}

/// `engineDesktopDir` (`engine_launch.ts:30`): `import_meta_dir` when it has `renderer/`, else
/// `<dirname(exec_path)>/../desktop`.
pub fn engine_desktop_dir(
    import_meta_dir: &Path,
    exec_path: &Path,
    exists: impl Fn(&Path) -> bool,
) -> PathBuf {
    if exists(&import_meta_dir.join("renderer")) {
        return import_meta_dir.to_owned();
    }
    let bin = exec_path.parent().unwrap_or(exec_path);
    bin.parent().unwrap_or(bin).join("desktop")
}

/// Which command boots the engine (`engine_launch.ts:35`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineSpawn {
    /// Program.
    pub cmd: PathBuf,
    /// Arguments.
    pub args: Vec<String>,
    /// The compiled `bin/lucid-engine` (vs the `bun run desktop/dev.ts` fallback).
    pub compiled: bool,
}

/// Electron's `app.isPackaged`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Install {
    /// An installed, packaged build.
    Packaged,
    /// A dev run from the repo.
    Dev,
}

/// `resolveEngineSpawn` (`engine_launch.ts:50`): packaged and the compiled binary exists → it; else
/// `<bun> run desktop/dev.ts`.
pub fn resolve_engine_spawn(
    install: Install,
    repo_root: &Path,
    bun: &Path,
    exists: impl Fn(&Path) -> bool,
    platform: &str,
) -> EngineSpawn {
    if install == Install::Packaged {
        let exe = repo_root.join("bin").join(engine_exe_name(platform));
        if exists(&exe) {
            return EngineSpawn {
                cmd: exe,
                args: Vec::new(),
                compiled: true,
            };
        }
    }
    EngineSpawn {
        cmd: bun.to_owned(),
        args: vec!["run".into(), "desktop/dev.ts".into()],
        compiled: false,
    }
}

/// The build flavor (`build_flavor.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BuildFlavor {
    /// The standard build.
    Agent,
    /// `LucidCreator`.
    Creator,
}

/// The identity fields of a flavor the engine env and ports need (`build_flavor.ts:37`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlavorInfo {
    /// Flavor.
    pub flavor: BuildFlavor,
    /// `"agent"` or `"creator"`.
    pub name: &'static str,
    /// True for Creator.
    pub creator_build: bool,
    /// electron-builder appId.
    pub app_id: &'static str,
    /// Product name.
    pub product_name: &'static str,
    /// Display name.
    pub display_name: &'static str,
    /// Default engine port.
    pub default_port: u16,
    /// Default relay port.
    pub default_relay_port: u16,
    /// Default managed whisper port.
    pub default_whisper_port: u16,
    /// Deep-link scheme.
    pub auth_protocol: &'static str,
}

/// The standard build (`build_flavor.ts:74`).
pub const AGENT_FLAVOR: FlavorInfo = FlavorInfo {
    flavor: BuildFlavor::Agent,
    name: "agent",
    creator_build: false,
    app_id: "com.lucidagentide.desktop",
    product_name: "LucidAgentIDE",
    display_name: "Lucid Agent",
    default_port: 5319,
    default_relay_port: 8790,
    default_whisper_port: 9111,
    auth_protocol: "lucid",
};

/// `LucidCreator` (`build_flavor.ts:88`).
pub const CREATOR_FLAVOR: FlavorInfo = FlavorInfo {
    flavor: BuildFlavor::Creator,
    name: "creator",
    creator_build: true,
    app_id: "com.lucidcreator.desktop",
    product_name: "LucidCreator",
    display_name: "Lucid Creator",
    default_port: 5320,
    default_relay_port: 8791,
    default_whisper_port: 9112,
    auth_protocol: "lucid-creator",
};

/// `flavorInfo` (`build_flavor.ts:107`).
pub fn flavor_info(flavor: BuildFlavor) -> &'static FlavorInfo {
    match flavor {
        BuildFlavor::Creator => &CREATOR_FLAVOR,
        BuildFlavor::Agent => &AGENT_FLAVOR,
    }
}

/// `normalizeBuildFlavor` (`build_flavor.ts:103`): only `creator` (trimmed, any case) is Creator.
pub fn normalize_build_flavor(raw: &str) -> BuildFlavor {
    if js::trim(raw).to_lowercase() == "creator" {
        BuildFlavor::Creator
    } else {
        BuildFlavor::Agent
    }
}

/// `resolveBuildFlavor` (`build_flavor.ts:116`): the packaged `lucidBuildFlavor` (when a non-blank
/// string), then `LUCID_BUILD_FLAVOR`, then Agent.
pub fn resolve_build_flavor(env_flavor: Option<&str>, package_flavor: Option<&str>) -> BuildFlavor {
    [package_flavor, env_flavor]
        .into_iter()
        .flatten()
        .map(js::trim)
        .find(|s| !s.is_empty())
        .map_or(BuildFlavor::Agent, normalize_build_flavor)
}

/// `PORT_EXPLICIT` (`desktop/main.ts:105`): `LUCID_PORT` set and not blank. An explicit port is never rolled.
pub fn port_explicit(lucid_port: Option<&str>) -> bool {
    lucid_port.is_some_and(|p| !js::trim(p).is_empty())
}

/// `IDENTITY_PORT` (`desktop/main.ts:106`): `Number(LUCID_PORT ?? DEFAULT_PORT)`, a JS number (a blank
/// `LUCID_PORT` is 0 and garbage is NaN, both kept: see `PORTING.md`).
pub fn identity_port(lucid_port: Option<&str>, default_port: u16) -> f64 {
    lucid_port.map_or(f64::from(default_port), js::number)
}

/// The userData dir (`desktop/main.ts:123`): suffixed `-<identity port>` off the default port.
pub fn user_data_dir(base: &Path, identity_port: f64, default_port: u16) -> PathBuf {
    if identity_port == f64::from(default_port) {
        return base.to_owned();
    }
    let mut s = base.as_os_str().to_owned();
    s.push(format!("-{}", js::fmt_num(identity_port)));
    PathBuf::from(s)
}

/// `desktop/main.ts:64`: started inside another LUCID's tree (`LUCID_MAIN_PID` non-empty) → drop every
/// inherited `LUCID_*` except `LUCID_PORT`. Returns how many were dropped. Case handling on `win32` is kept as in
/// the original.
pub fn scrub_inherited_env(env: &mut Vec<(String, String)>, platform: &str) -> usize {
    let keys = EnvKeys::for_platform(platform);
    if !env
        .iter()
        .any(|(k, v)| keys.same(k, "LUCID_MAIN_PID") && !v.is_empty())
    {
        return 0;
    }
    let before = env.len();
    env.retain(|(k, _)| !k.starts_with("LUCID_") || k == "LUCID_PORT");
    before - env.len()
}

/// `findBun`'s fallback (`runtime.ts:83`): `<home>/.bun/bin/bun[.exe]`, so a missing bun fails naming
/// that path, never a working-folder lookup of the bare name.
pub fn bun_fallback(home: &Path, platform: &str) -> PathBuf {
    home.join(".bun").join("bin").join(if platform == "win32" {
        "bun.exe"
    } else {
        "bun"
    })
}

/// The `PATH` `ensureRuntimes` hands the engine (`runtime.ts:244-254`): the resolved bun's dir and
/// `<omp_global_dir>/bin` (absolute and existing only), the inherited PATH, then on Windows
/// `<repo>/bin/netcat` when it holds `nc.exe`. Empty pieces drop out.
pub fn runtime_path(
    bun: Option<&Path>,
    omp_global_dir: &Path,
    inherited_path: Option<&str>,
    repo_root: &Path,
    platform: &str,
    exists: impl Fn(&Path) -> bool,
) -> String {
    let win = platform == "win32";
    let sep = if win { ";" } else { ":" };
    let mut parts: Vec<String> = [
        bun.and_then(Path::parent).map(Path::to_owned),
        Some(omp_global_dir.join("bin")),
    ]
    .into_iter()
    .flatten()
    .filter(|d| d.is_absolute() && exists(d))
    .map(|d| d.display().to_string())
    .collect();
    parts.push(inherited_path.unwrap_or_default().to_owned());
    let netcat = repo_root.join("bin").join("netcat");
    if win && exists(&netcat.join("nc.exe")) {
        parts.push(netcat.display().to_string());
    }
    parts.retain(|p| !p.is_empty());
    parts.join(sep)
}

/// How env keys compare.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum EnvKeys {
    /// POSIX: `Path` and `PATH` are two variables.
    #[default]
    CaseSensitive,
    /// Windows: ASCII case is ignored.
    AsciiCaseInsensitive,
}

impl EnvKeys {
    /// The rule of a `process.platform`.
    pub fn for_platform(platform: &str) -> Self {
        if platform == "win32" {
            Self::AsciiCaseInsensitive
        } else {
            Self::CaseSensitive
        }
    }

    /// Whether `a` and `b` name the same variable.
    #[must_use]
    pub fn same(self, a: &str, b: &str) -> bool {
        match self {
            Self::CaseSensitive => a == b,
            Self::AsciiCaseInsensitive => a.eq_ignore_ascii_case(b),
        }
    }
}

/// A child environment. Values may be secrets (tokens, provider keys), so `Debug` lists keys only.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct EnvPlan {
    vars: Vec<(String, String)>,
    keys: EnvKeys,
}

impl EnvPlan {
    /// An empty plan comparing keys by `keys`.
    pub fn new(keys: EnvKeys) -> Self {
        Self {
            vars: Vec::new(),
            keys,
        }
    }

    /// Set `k`, replacing an earlier value in place (JS object spread order); on Windows an earlier
    /// key differing only in case (`Path` vs `PATH`) is replaced, key name included.
    pub fn set(&mut self, k: impl Into<String>, v: impl Into<String>) {
        let (k, v) = (k.into(), v.into());
        let keys = self.keys;
        match self.vars.iter_mut().find(|(ek, _)| keys.same(ek, &k)) {
            Some(e) => *e = (k, v),
            None => self.vars.push((k, v)),
        }
    }

    /// Leave `k` out.
    pub fn remove(&mut self, k: &str) {
        let keys = self.keys;
        self.vars.retain(|(ek, _)| !keys.same(ek, k));
    }

    /// Merge `vars` over this plan, later wins.
    pub fn extend<'a>(&mut self, vars: impl IntoIterator<Item = &'a (String, String)>) {
        for (k, v) in vars {
            self.set(k.clone(), v.clone());
        }
    }

    /// One value.
    pub fn get(&self, k: &str) -> Option<&str> {
        self.vars
            .iter()
            .find(|(ek, _)| self.keys.same(ek, k))
            .map(|(_, v)| v.as_str())
    }

    /// How this plan compares keys.
    pub fn keys(&self) -> EnvKeys {
        self.keys
    }

    /// Every pair, in insertion order.
    pub fn vars(&self) -> &[(String, String)] {
        &self.vars
    }
}

impl fmt::Debug for EnvPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set()
            .entries(self.vars.iter().map(|(k, _)| k))
            .finish()
    }
}

/// Everything `startDevServer` reads to build the engine's env (`desktop/main.ts:500-551`). `Debug`
/// prints env keys only.
#[derive(Clone)]
pub struct EngineEnvInputs<'a> {
    /// The main process env after [`scrub_inherited_env`] (`process.env`).
    pub inherited: &'a [(String, String)],
    /// `ensureRuntimes` output: `LUCID_BUN_BIN`, `LUCID_OMP_BIN`, `SCANNER_PYTHON`, `PATH`.
    pub runtime_env: &'a [(String, String)],
    /// `prepareLocalProviders` output (provider keys; owner: vault unit).
    pub local_provider_env: &'a [(String, String)],
    /// `prepareCredEnv` output (credential env; owner: vault unit).
    pub cred_env: &'a [(String, String)],
    /// The resolved flavor.
    pub flavor: &'a FlavorInfo,
    /// The fixed build capability list (`engineBuildCapabilitiesEnv`, already normalized).
    pub build_capabilities: &'a [String],
    /// The (port-suffixed) userData dir.
    pub user_data: &'a Path,
    /// `homedir()`.
    pub home: &'a Path,
    /// `process.resourcesPath` when packaged, None in a dev run.
    pub resources_path: Option<&'a Path>,
    /// Where the engine binds now (JS number; see [`identity_port`]).
    pub port: f64,
    /// The identity port (JS number).
    pub identity_port: f64,
    /// This launch's port-roll holder text, if the default port was busy.
    pub port_roll_holder: Option<&'a str>,
    /// `LUCID_MAIN_TOKEN`.
    pub main_token: &'a Token,
    /// `LUCID_VAULT_MAIN_TOKEN`.
    pub vault_main_token: &'a Token,
    /// `LUCID_ENGINE_NONCE`.
    pub engine_nonce: &'a Nonce,
    /// `process.pid`.
    pub main_pid: u32,
    /// `process.execPath`: the host executable.
    pub host_exe: &'a Path,
    /// The Bun that runs server plugins (`LUCID_ELECTRON_EXE`).
    pub plugin_exe: &'a Path,
    /// `process.platform` string (Windows env keys ignore case).
    pub platform: &'a str,
}

impl fmt::Debug for EngineEnvInputs<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let keys = |v: &[(String, String)]| v.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
        f.debug_struct("EngineEnvInputs")
            .field("inherited", &keys(self.inherited))
            .field("runtime_env", &keys(self.runtime_env))
            .field("local_provider_env", &keys(self.local_provider_env))
            .field("cred_env", &keys(self.cred_env))
            .field("flavor", &self.flavor.name)
            .field("user_data", &self.user_data)
            .field("port", &self.port)
            .field("identity_port", &self.identity_port)
            .field("main_token", self.main_token)
            .field("vault_main_token", self.vault_main_token)
            .field("engine_nonce", self.engine_nonce)
            .field("main_pid", &self.main_pid)
            .field("platform", &self.platform)
            .finish_non_exhaustive()
    }
}

impl EngineEnvInputs<'_> {
    /// `process.env[k] || fallback`.
    fn inherited_or(&self, k: &str, fallback: impl FnOnce() -> String) -> String {
        self.inherited
            .iter()
            .find(|(ek, _)| EnvKeys::for_platform(self.platform).same(ek, k))
            .map(|(_, v)| v)
            .filter(|v| !v.is_empty())
            .map_or_else(fallback, Clone::clone)
    }
}

/// The engine's full environment (`desktop/main.ts:551`): `process.env`, then runtime, local provider,
/// credential and flavor env, then the fixed launch variables, later wins.
pub fn engine_env(i: &EngineEnvInputs<'_>) -> EnvPlan {
    let ud = |p: &str| i.user_data.join(p).display().to_string();
    let mut env = EnvPlan::new(EnvKeys::for_platform(i.platform));
    env.extend(i.inherited);
    env.extend(i.runtime_env);
    env.extend(i.local_provider_env);
    env.extend(i.cred_env);
    // It announces a line on standard input. Whoever writes one sets it (`front_door::put_in_front`); without one the
    // engine would wait for it.
    env.remove("LUCID_ENGINE_HANDOFF");
    // flavorEnv (desktop/main.ts:522)
    env.set("LUCID_BUILD_FLAVOR", i.flavor.name);
    env.set("LUCID_BUILD_CAPABILITIES", i.build_capabilities.join(","));
    env.set("LUCID_APP_ID", i.flavor.app_id);
    env.set("LUCID_PRODUCT_NAME", i.flavor.product_name);
    env.set("LUCID_DISPLAY_NAME", i.flavor.display_name);
    env.set("LUCID_AUTH_PROTOCOL", i.flavor.auth_protocol);
    env.set("LUCID_DATA_ROOT", i.user_data.display().to_string());
    // Held lanes' runtime copy is made at the first lane, not at the engine's start (`desktop/lane_runtime.ts`).
    env.set(
        "LUCID_LANE_RUNTIME",
        i.inherited_or("LUCID_LANE_RUNTIME", || "lean".to_owned()),
    );
    // CRED_DIR (desktop/main.ts:879)
    let cred_dir = i.inherited_or("LUCID_CRED_VAULT_DIR", || {
        if i.flavor.creator_build {
            ud("lucid-cred-vault")
        } else {
            i.home
                .join(".omp")
                .join("lucid-cred-vault")
                .display()
                .to_string()
        }
    });
    env.set("LUCID_CRED_VAULT_DIR", cred_dir);
    if i.flavor.creator_build {
        env.set(
            "LUCID_GUI_SETTINGS_FILE",
            i.inherited_or("LUCID_GUI_SETTINGS_FILE", || ud("lucid-gui.json")),
        );
        env.set(
            "LUCID_PERSONAL_DIR",
            i.inherited_or("LUCID_PERSONAL_DIR", || ud("personal")),
        );
        env.set(
            "LUCID_CREATOR_DIR",
            i.inherited_or("LUCID_CREATOR_DIR", || ud("creator")),
        );
        env.set(
            "LUCID_RELAY_PORT",
            i.inherited_or("LUCID_RELAY_PORT", || {
                i.flavor.default_relay_port.to_string()
            }),
        );
        env.set(
            "LUCID_WHISPER_PORT",
            i.inherited_or("LUCID_WHISPER_PORT", || {
                i.flavor.default_whisper_port.to_string()
            }),
        );
    }
    env.set(
        "LUCID_RESOURCES",
        i.resources_path
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
    );
    env.set("PORT", js::fmt_num(i.port));
    env.set("LUCID_IDENTITY_PORT", js::fmt_num(i.identity_port));
    env.set(
        "LUCID_PORT_ROLL_HOLDER",
        i.port_roll_holder.unwrap_or_default(),
    );
    env.set("LUCID_MAIN_TOKEN", i.main_token.expose());
    env.set("LUCID_VAULT_MAIN_TOKEN", i.vault_main_token.expose());
    env.set("LUCID_ENGINE_NONCE", i.engine_nonce.expose());
    env.set("LUCID_MAIN_PID", i.main_pid.to_string());
    env.set(
        "LUCID_HOST_EXE",
        i.host_exe
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    );
    env.set("LUCID_ELECTRON_EXE", i.plugin_exe.display().to_string());
    env
}

/// The engine spawn: program, args, cwd (the repo root) and env. stdin is ignored unless there is a line for it, stdout and stderr
/// piped, no console window (`desktop/main.ts:544-560`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnPlan {
    /// Program.
    pub program: PathBuf,
    /// Arguments.
    pub args: Vec<String>,
    /// Working directory (`REPO`).
    pub cwd: PathBuf,
    /// Full environment (the child gets exactly this, nothing inherited on top).
    pub env: EnvPlan,
    /// Compiled engine or the `bun run` fallback.
    pub compiled: bool,
    /// Written to its stdin, which is then closed. `None`: stdin is ignored.
    pub line: Option<StartLine>,
}

impl SpawnPlan {
    /// `main.ts`'s `engineDesc`, the incident block's "expected engine" (`desktop/main.ts:542`).
    pub fn description(&self) -> &'static str {
        if self.compiled {
            "compiled bin/lucid-engine"
        } else {
            "bun run desktop/dev.ts"
        }
    }
}

/// `REPO` (`desktop/main.ts:1630`): `<resources>/repo` packaged, else the app path's parent.
pub fn repo_root(resources_path: Option<&Path>, app_path: &Path) -> PathBuf {
    resources_path.map_or_else(
        || app_path.parent().unwrap_or(app_path).to_owned(),
        |r| r.join("repo"),
    )
}

/// Tells omp's helper how long to stay when the app has closed ([`IDLE_GRACE`]), unless the user has set that.
fn set_idle_grace(env: &mut EnvPlan) {
    let (name, ms) = IDLE_GRACE;
    if env.get(name).is_none() {
        env.set(name, ms);
    }
}

/// The whole `startDevServer` spawn: [`resolve_engine_spawn`] plus [`engine_env`] and `set_idle_grace`.
pub fn plan(spawn: EngineSpawn, repo_root: &Path, inputs: &EngineEnvInputs<'_>) -> SpawnPlan {
    let mut env = engine_env(inputs);
    set_idle_grace(&mut env);
    SpawnPlan {
        program: spawn.cmd,
        args: spawn.args,
        cwd: repo_root.to_owned(),
        env,
        compiled: spawn.compiled,
        line: None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    fn fixture() -> Value {
        serde_json::from_str(include_str!(
            "../../../../fixtures/lucid-shell/engine/launch.json"
        ))
        .expect("fixture")
    }

    fn set_of(v: &Value) -> Vec<PathBuf> {
        v.as_array()
            .expect("arr")
            .iter()
            .map(|p| PathBuf::from(p.as_str().expect("p")))
            .collect()
    }

    #[test]
    fn golden_launch_and_flavor() {
        let f = fixture();
        for c in f["exeName"].as_array().expect("exe") {
            assert_eq!(
                engine_exe_name(c["platform"].as_str().expect("p")),
                c["name"]
            );
        }
        for c in f["desktopDir"].as_array().expect("dd") {
            let have = set_of(&c["existing"]);
            let got = engine_desktop_dir(
                Path::new(c["importMetaDir"].as_str().expect("i")),
                Path::new(c["execPath"].as_str().expect("e")),
                |p| have.iter().any(|h| h == p),
            );
            assert_eq!(got, Path::new(c["dir"].as_str().expect("d")));
        }
        for c in f["spawn"].as_array().expect("spawn") {
            let have = set_of(&c["existing"]);
            let got = resolve_engine_spawn(
                if c["packaged"] == true {
                    Install::Packaged
                } else {
                    Install::Dev
                },
                Path::new(c["repoRoot"].as_str().expect("r")),
                Path::new(c["bun"].as_str().expect("b")),
                |p| have.iter().any(|h| h == p),
                c["platform"].as_str().expect("p"),
            );
            let w = &c["spawn"];
            assert_eq!(got.cmd, Path::new(w["cmd"].as_str().expect("cmd")));
            assert_eq!(
                got.args,
                serde_json::from_value::<Vec<String>>(w["args"].clone()).expect("args")
            );
            assert_eq!(got.compiled, w["compiled"] == true);
        }
        for c in f["flavor"].as_array().expect("flavor") {
            let got = flavor_info(resolve_build_flavor(c["env"].as_str(), c["pkg"].as_str()));
            let w = &c["info"];
            assert_eq!(got.name, c["flavor"]);
            assert_eq!(
                (
                    got.app_id,
                    got.product_name,
                    got.display_name,
                    got.auth_protocol,
                    got.creator_build
                ),
                (
                    w["appId"].as_str().expect("a"),
                    w["productName"].as_str().expect("p"),
                    w["displayName"].as_str().expect("d"),
                    w["authProtocol"].as_str().expect("x"),
                    w["creatorBuild"] == true
                )
            );
            assert_eq!(
                [
                    got.default_port,
                    got.default_relay_port,
                    got.default_whisper_port
                ]
                .map(u64::from)
                .to_vec(),
                ["defaultPort", "defaultRelayPort", "defaultWhisperPort"]
                    .map(|k| w[k].as_u64().expect("port"))
                    .to_vec()
            );
        }
        for c in f["normalize"].as_array().expect("n") {
            assert_eq!(
                flavor_info(normalize_build_flavor(c["raw"].as_str().expect("r"))).name,
                c["flavor"]
            );
        }
    }

    #[test]
    fn ports_and_identity() {
        assert_eq!(identity_port(None, 5319), 5319.0);
        assert_eq!(identity_port(Some("5400"), 5319), 5400.0);
        assert_eq!(identity_port(Some(" "), 5319), 0.0); // kept quirk: blank is Number("") = 0
        assert!(identity_port(Some("x"), 5319).is_nan());
        assert!(!port_explicit(Some(" ")) && port_explicit(Some("1")) && !port_explicit(None));
        assert_eq!(
            user_data_dir(Path::new("/u/LucidAgentIDE"), 5319.0, 5319),
            Path::new("/u/LucidAgentIDE")
        );
        assert_eq!(
            user_data_dir(Path::new("/u/LucidAgentIDE"), 5400.0, 5319),
            Path::new("/u/LucidAgentIDE-5400")
        );
        let mut env = vec![
            ("LUCID_MAIN_PID".into(), "9".into()),
            ("LUCID_PORT".into(), "1".into()),
            ("LUCID_X".into(), "y".into()),
            ("HOME".into(), "/h".into()),
        ];
        assert_eq!(scrub_inherited_env(&mut env, "linux"), 2);
        assert_eq!(
            env,
            [
                ("LUCID_PORT".to_owned(), "1".to_owned()),
                ("HOME".to_owned(), "/h".to_owned())
            ]
        );
        // An absolute dir on this host: `/b` has no drive on Windows and is dropped there.
        let b = if cfg!(windows) { "C:/b" } else { "/b" };
        let p = runtime_path(
            Some(&Path::new(b).join("bun")),
            Path::new("/g"),
            Some("/usr/bin"),
            Path::new("/r"),
            "linux",
            |d| d == Path::new(b),
        );
        assert_eq!(p, format!("{b}:/usr/bin"));
        let w = runtime_path(
            None,
            Path::new("rel"),
            None,
            Path::new("C:/r"),
            "win32",
            |_| true,
        );
        assert!(w.ends_with("netcat") && !w.contains("rel"), "{w}");
    }

    #[test]
    fn windows_env_keys_ignore_case() {
        let mut env = vec![
            ("lucid_main_pid".to_owned(), "9".to_owned()),
            ("Lucid_X".to_owned(), "y".to_owned()),
            ("LUCID_Y".to_owned(), "z".to_owned()),
        ];
        assert_eq!(scrub_inherited_env(&mut env.clone(), "linux"), 0);
        // `win32`: case handling as in the original.
        assert_eq!(scrub_inherited_env(&mut env, "win32"), 1);
        assert_eq!(
            env.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            ["lucid_main_pid", "Lucid_X"]
        );

        let token = Token::new("t".into());
        let nonce = Nonce::new("n".into());
        let inherited = vec![
            ("Path".to_owned(), "C:\\old".to_owned()),
            ("lucid_cred_vault_dir".to_owned(), "D:\\v".to_owned()),
        ];
        let runtime = vec![("PATH".to_owned(), "C:\\bun;C:\\old".to_owned())];
        let mut inputs = EngineEnvInputs {
            inherited: &inherited,
            runtime_env: &runtime,
            local_provider_env: &[],
            cred_env: &[],
            flavor: &AGENT_FLAVOR,
            build_capabilities: &[],
            user_data: Path::new("C:/u"),
            home: Path::new("C:/h"),
            resources_path: None,
            port: 5319.0,
            identity_port: 5319.0,
            port_roll_holder: None,
            main_token: &token,
            vault_main_token: &token,
            engine_nonce: &nonce,
            main_pid: 1,
            host_exe: Path::new("C:/l/lucid.exe"),
            plugin_exe: Path::new("C:/l/bun.exe"),
            platform: "win32",
        };
        let win = engine_env(&inputs);
        let paths: Vec<_> = win
            .vars()
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("path"))
            .collect();
        assert_eq!(paths, [&("PATH".to_owned(), "C:\\bun;C:\\old".to_owned())]);
        assert_eq!(win.get("path"), Some("C:\\bun;C:\\old"));
        assert_eq!(win.get("LUCID_CRED_VAULT_DIR"), Some("D:\\v"));
        inputs.platform = "linux";
        let posix = engine_env(&inputs);
        assert_eq!(posix.get("Path"), Some("C:\\old"));
        assert_eq!(posix.get("PATH"), Some("C:\\bun;C:\\old"));
    }

    /// The engine copies the lane runtime only when a lane needs it (`desktop/lane_runtime.ts`); a value the user
    /// set is kept.
    #[test]
    fn the_engine_is_told_to_copy_the_lane_runtime_at_the_first_lane() {
        let token = Token::new("t".into());
        let nonce = Nonce::new("n".into());
        let lane_runtime = |inherited: &[(String, String)]| {
            engine_env(&EngineEnvInputs {
                inherited,
                runtime_env: &[],
                local_provider_env: &[],
                cred_env: &[],
                flavor: &AGENT_FLAVOR,
                build_capabilities: &[],
                user_data: Path::new("/u"),
                home: Path::new("/h"),
                resources_path: None,
                port: 5319.0,
                identity_port: 5319.0,
                port_roll_holder: None,
                main_token: &token,
                vault_main_token: &token,
                engine_nonce: &nonce,
                main_pid: 1,
                host_exe: Path::new("/l/lucid"),
                platform: "linux",
            })
            .get("LUCID_LANE_RUNTIME")
            .map(str::to_owned)
        };
        assert_eq!(lane_runtime(&[]).as_deref(), Some("lean"));
        let set = |v: &str| vec![("LUCID_LANE_RUNTIME".to_owned(), v.to_owned())];
        assert_eq!(lane_runtime(&set("")).as_deref(), Some("lean"));
        assert_eq!(lane_runtime(&set("install")).as_deref(), Some("install"));
    }

    #[test]
    fn the_users_own_idle_grace_stays() {
        let mut env = EnvPlan::default();
        env.set("OMP_DAEMON_IDLE_GRACE_MS", "9");
        set_idle_grace(&mut env);
        assert_eq!(env.get("OMP_DAEMON_IDLE_GRACE_MS"), Some("9"));
    }

    #[test]
    fn plan_env_is_complete_ordered_and_redacted() {
        let main_token = Token::new("MAIN-SECRET-0123".into());
        let vault_token = Token::new("VAULT-SECRET-4567".into());
        let nonce = Nonce::new("NONCE-SECRET-89ab".into());
        let inherited = vec![
            ("PATH".into(), "/old".into()),
            ("LUCID_GUI_SETTINGS_FILE".into(), "/custom.json".into()),
            ("PORT".into(), "1".into()),
            ("LUCID_ENGINE_HANDOFF".into(), "stdin".into()),
        ];
        let runtime = vec![("PATH".into(), "/b:/old".into())];
        let creds = vec![("LUCID_FIGMA_TOKEN".into(), "FIGMA-SECRET".into())];
        let caps = vec!["a".to_owned(), "b".to_owned()];
        let inputs = EngineEnvInputs {
            inherited: &inherited,
            runtime_env: &runtime,
            local_provider_env: &[],
            cred_env: &creds,
            flavor: &CREATOR_FLAVOR,
            build_capabilities: &caps,
            user_data: Path::new("/u/LucidCreator-5400"),
            home: Path::new("/h"),
            resources_path: None,
            port: 40123.0,
            identity_port: 5400.0,
            port_roll_holder: Some("bun (pid 7)"),
            main_token: &main_token,
            vault_main_token: &vault_token,
            engine_nonce: &nonce,
            main_pid: 4242,
            host_exe: Path::new("/opt/lucid/lucid-app"),
            plugin_exe: Path::new("/b/bun"),
            platform: "linux",
        };
        let spawn = resolve_engine_spawn(
            Install::Dev,
            Path::new("/repo"),
            Path::new("/b/bun"),
            |_| false,
            "linux",
        );
        let p = plan(spawn, Path::new("/repo"), &inputs);
        assert_eq!(
            (p.program.as_path(), p.args.as_slice(), p.cwd.as_path()),
            (
                Path::new("/b/bun"),
                &["run".to_owned(), "desktop/dev.ts".to_owned()][..],
                Path::new("/repo")
            )
        );
        let e = &p.env;
        for (k, v) in [
            ("PATH", "/b:/old"),
            ("PORT", "40123"),
            ("LUCID_IDENTITY_PORT", "5400"),
            ("LUCID_PORT_ROLL_HOLDER", "bun (pid 7)"),
            ("LUCID_MAIN_PID", "4242"),
            ("LUCID_MAIN_TOKEN", "MAIN-SECRET-0123"),
            ("LUCID_VAULT_MAIN_TOKEN", "VAULT-SECRET-4567"),
            ("LUCID_ENGINE_NONCE", "NONCE-SECRET-89ab"),
            ("LUCID_BUILD_FLAVOR", "creator"),
            ("LUCID_BUILD_CAPABILITIES", "a,b"),
            ("LUCID_DATA_ROOT", "/u/LucidCreator-5400"),
            ("LUCID_GUI_SETTINGS_FILE", "/custom.json"),
            ("LUCID_RELAY_PORT", "8791"),
            ("LUCID_WHISPER_PORT", "9112"),
            ("LUCID_RESOURCES", ""),
            ("LUCID_HOST_EXE", "lucid-app"),
            ("LUCID_ELECTRON_EXE", "/b/bun"),
            ("LUCID_FIGMA_TOKEN", "FIGMA-SECRET"),
            ("OMP_DAEMON_IDLE_GRACE_MS", "1000"),
        ] {
            assert_eq!(e.get(k), Some(v), "{k}");
        }
        assert_eq!(e.get("LUCID_ENGINE_HANDOFF"), None, "there is no line");
        // Joined with the host's separator (`\` on Windows).
        let ud = Path::new("/u/LucidCreator-5400");
        for (k, leaf) in [
            ("LUCID_CRED_VAULT_DIR", "lucid-cred-vault"),
            ("LUCID_PERSONAL_DIR", "personal"),
            ("LUCID_CREATOR_DIR", "creator"),
        ] {
            let want = ud.join(leaf).display().to_string();
            assert_eq!(e.get(k), Some(want.as_str()), "{k}");
        }
        let dbg = format!("{p:?}{inputs:?}");
        for secret in [
            "MAIN-SECRET",
            "VAULT-SECRET",
            "NONCE-SECRET",
            "FIGMA-SECRET",
        ] {
            assert!(!dbg.contains(secret), "{secret} leaked in Debug");
        }
        assert!(dbg.contains("LUCID_MAIN_TOKEN"));
    }
}
