// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The variables omp gets: names on a list, provider keys by the vault's rules, and LUCID's own.

use std::collections::{BTreeMap, HashMap};
use std::env::consts::{ARCH, OS};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use lucid_base::exe_path::{is_executable, program_path};
use lucid_vault::env_file::parse_dot_env;
use lucid_vault::env_name_policy::{
    may_hold_global_env, may_hold_workspace_env, provider_config_envs,
};

use super::{LaunchError, on_disk};
use crate::fsio;

/// What omp, its tools and the programs a person runs in a shell need of the user's variables.
/// Everything else the user started LUCID with stays out.
const USER: &[&str] = &[
    // Who and where.
    "HOME",
    "LANG",
    "LANGUAGE",
    "LOGNAME",
    "PATH",
    "SHELL",
    "TERM",
    "COLORTERM",
    "TMPDIR",
    "TZ",
    "USER",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_DIRS",
    "XDG_CONFIG_HOME",
    "XDG_CURRENT_DESKTOP",
    "XDG_DATA_DIRS",
    "XDG_DATA_HOME",
    "XDG_RUNTIME_DIR",
    "XDG_SESSION_TYPE",
    "XDG_STATE_HOME",
    // The desktop, keys and signatures.
    "DBUS_SESSION_BUS_ADDRESS",
    "DISPLAY",
    "GNUPGHOME",
    "GPG_TTY",
    "SSH_AGENT_PID",
    "SSH_AUTH_SOCK",
    "WAYLAND_DISPLAY",
    "WSL_DISTRO_NAME",
    "WSL_INTEROP",
    "XAUTHORITY",
    // Windows.
    "ALLUSERSPROFILE",
    "APPDATA",
    "COMMONPROGRAMFILES",
    "COMMONPROGRAMFILES(X86)",
    "COMMONPROGRAMW6432",
    "COMPUTERNAME",
    "COMSPEC",
    "HOMEDRIVE",
    "HOMEPATH",
    "LOCALAPPDATA",
    "NUMBER_OF_PROCESSORS",
    "OS",
    "PATHEXT",
    "PROCESSOR_ARCHITECTURE",
    "PROCESSOR_ARCHITEW6432",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMW6432",
    "PUBLIC",
    "SESSIONNAME",
    "SYSTEMDRIVE",
    "SYSTEMROOT",
    "TEMP",
    "TMP",
    "USERDOMAIN",
    "USERNAME",
    "USERPROFILE",
    "WINDIR",
    // The network, as the user set it up for his programs.
    "ALL_PROXY",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "all_proxy",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "NODE_TLS_REJECT_UNAUTHORIZED",
    "SSL_CERT_DIR",
    "SSL_CERT_FILE",
    // Where tools are installed.
    "ANDROID_HOME",
    "ANDROID_SDK_ROOT",
    "BUN_INSTALL",
    "CARGO_HOME",
    "CONDA_PREFIX",
    "DENO_INSTALL",
    "DOTNET_ROOT",
    "GOPATH",
    "GOROOT",
    "HOMEBREW_CELLAR",
    "HOMEBREW_PREFIX",
    "HOMEBREW_REPOSITORY",
    "JAVA_HOME",
    "MISE_CONFIG_DIR",
    "MISE_DATA_DIR",
    "NIX_PATH",
    "NIX_PROFILES",
    "NVM_DIR",
    "PNPM_HOME",
    "PYENV_ROOT",
    "RBENV_ROOT",
    "RUSTUP_HOME",
    "SDKMAN_DIR",
    "VOLTA_HOME",
    // AskSage, read by LUCID's extension.
    "ASKSAGE_BASE_URL",
    "ASKSAGE_DATASETS",
    "ASKSAGE_PERSONA",
    "ASKSAGE_QUERY_MODEL",
];

/// Set at every start: what decides which omp folder is the user's, and what scans.
const PINNED: [&str; 5] = [
    CONFIG_DIR,
    AGENT_DIR,
    PROFILE,
    SCANNER_DIR,
    "SCANNER_PYTHON",
];
const CONFIG_DIR: &str = "PI_CONFIG_DIR";
const AGENT_DIR: &str = "PI_CODING_AGENT_DIR";
const PROFILE: &str = "OMP_PROFILE";
const SCANNER_DIR: &str = "LUCID_SCANNER_DIR";

/// LUCID's variables that a start sets itself, and those that belong to the engine alone.
const NOT_FROM_HOST: [&str; 11] = [
    "LUCID_MODEL",
    "LUCID_IDENTITY",
    "LUCID_IDENTITY_SOURCE",
    "LUCID_REPO",
    "LUCID_JUDGE_LOCAL_PROVIDERS",
    "LUCID_JUDGE_BANS",
    "LUCID_VAULT_REDACT_NAMES",
    SCANNER_DIR,
    "LUCID_MAIN_TOKEN",
    "LUCID_VAULT_MAIN_TOKEN",
    "LUCID_ENGINE_HANDOFF",
];
const PROXIES: [&str; 3] = ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"];
/// This machine: LUCID's extensions talk to the engine there.
const LOCAL: [&str; 3] = ["127.0.0.1", "localhost", "::1"];

/// Where omp gets its variables from. This process's own environment is no source by itself.
/// `Debug` prints names only.
#[derive(Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "a new source must be a compile error at every host"
)]
pub struct Environment {
    /// What the user started LUCID with. Only names on LUCID's list and those of the providers are
    /// taken from it.
    pub user: BTreeMap<String, String>,
    /// The vault's provider keys and provider settings. They win over the user's.
    pub keys: BTreeMap<String, String>,
    /// `LUCID_` variables for the extensions: the engine's addresses, its data files.
    pub lucid: BTreeMap<String, String>,
}

impl fmt::Debug for Environment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Environment")
            .field("user", &self.user.len())
            .field("keys", &self.keys.keys())
            .field("lucid", &self.lucid.keys())
            .finish()
    }
}

/// Whether two names are the same variable on this system.
fn same(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// Set `name`, and nothing else that is the same variable.
pub(super) fn put(env: &mut BTreeMap<String, String>, name: &str, value: String) {
    if cfg!(windows) {
        env.retain(|there, _| !same(there, name));
    }
    env.insert(name.to_owned(), value);
}

/// omp's folders for this user.
pub(super) struct OmpFolders {
    config_dir: String,
    agent_dir: PathBuf,
    profile: String,
    /// All of them, by their real paths.
    roots: Vec<PathBuf>,
}

impl OmpFolders {
    /// Whether `path` is one of them or lies in one, also through a link.
    pub(super) fn holds(&self, path: &Path) -> bool {
        let path = resolved(path);
        self.roots.iter().any(|root| within(root, &path))
    }
}

fn within(root: &Path, path: &Path) -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        lower(path).starts_with(lower(root))
    } else {
        path.starts_with(root)
    }
}

/// The real path of what is there of `path`, and the rest as it is.
fn resolved(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    path.ancestors()
        .find_map(|there| {
            let rest = path.strip_prefix(there).ok()?;
            Some(fs::canonicalize(there).ok()?.join(rest))
        })
        .unwrap_or(path)
}

impl Environment {
    fn user(&self, name: &str) -> Option<&str> {
        self.user
            .iter()
            .find(|(there, value)| same(there, name) && !value.is_empty())
            .map(|(_, value)| value.as_str())
    }

    /// The user's home folder.
    pub(super) fn home(&self) -> Result<PathBuf, LaunchError> {
        let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        self.user(name)
            .map(PathBuf::from)
            .filter(|home| home.is_absolute())
            .ok_or_else(|| {
                LaunchError::Environment(format!("{name} names no home folder by an absolute path"))
            })
    }

    /// Where omp keeps the user's settings, as omp finds it: what the user set for this start, else
    /// in one of his own `.env` files, else omp's default.
    pub(super) fn omp_folders(&self) -> Result<OmpFolders, LaunchError> {
        let home = self.home()?;
        let first = home.join(self.user(CONFIG_DIR).unwrap_or(".omp"));
        let agent = self
            .user(AGENT_DIR)
            .map_or_else(|| first.join("agent"), PathBuf::from);
        // omp's order; the first that names a variable wins.
        let files = [&agent, &first, &home].map(|dir| self.env_file(&dir.join(".env")));
        let from = |names: [&str; 2]| {
            files.iter().find_map(|file| {
                let set = |name: &&str| file.get(*name).filter(|value| !value.is_empty());
                names.iter().find_map(set).cloned()
            })
        };
        let set = |name: &str| self.user(name).map(str::to_owned);
        let config_dir = set(CONFIG_DIR)
            .or_else(|| from(["OMP_CONFIG_DIR", CONFIG_DIR]))
            .unwrap_or_else(|| ".omp".into());
        let root = home.join(&config_dir);
        let agent_dir = set(AGENT_DIR)
            .or_else(|| from(["OMP_CODING_AGENT_DIR", AGENT_DIR]))
            .map_or_else(|| root.join("agent"), PathBuf::from);
        let profile = set(PROFILE)
            .or_else(|| set("PI_PROFILE"))
            .or_else(|| from([PROFILE, "PI_PROFILE"]))
            .map(|profile| profile.trim().to_owned())
            .filter(|profile| !profile.is_empty())
            .unwrap_or_else(|| "default".into());
        let roots = [home.join(".omp"), root, agent_dir.clone()]
            .map(|dir| resolved(&dir))
            .into();
        Ok(OmpFolders {
            config_dir,
            agent_dir,
            profile,
            roots,
        })
    }

    /// The folder with the settings of the profile in use.
    pub(super) fn agent_dir(&self) -> Result<PathBuf, LaunchError> {
        let omp = self.omp_folders()?;
        Ok(if omp.profile == "default" {
            omp.agent_dir
        } else {
            let root = self.home()?.join(omp.config_dir);
            root.join("profiles").join(omp.profile).join("agent")
        })
    }

    /// The variables of one of the user's `.env` files; none when it cannot be read, as for omp.
    fn env_file(&self, path: &Path) -> BTreeMap<String, String> {
        let text = fsio::read_text(path, 1024 * 1024).unwrap_or_default();
        let mut own = BTreeMap::new();
        for a in parse_dot_env(&text).assignments {
            let value = self.expand(&a.value, &own);
            own.insert(a.name, value);
        }
        own
    }

    /// `$NAME` and `${NAME}`, from the user's variables or from `own`.
    fn expand(&self, text: &str, own: &BTreeMap<String, String>) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            let after = &rest[at + 1..];
            let braced = after.strip_prefix('{').and_then(|b| b.split_once('}'));
            let (name, next) = braced.unwrap_or_else(|| {
                let word = |c: char| !(c.is_ascii_alphanumeric() || c == '_');
                after.split_at(after.find(word).unwrap_or(after.len()))
            });
            if name.is_empty() {
                out.push('$');
            }
            let value = self
                .user(name)
                .or_else(|| own.get(name).map(String::as_str));
            out.push_str(value.unwrap_or_default());
            rest = next;
        }
        out.push_str(rest);
        out
    }

    /// The whole environment of an omp that runs LUCID's files in `repo`, but for what belongs to
    /// one session.
    pub(super) fn build(
        &self,
        repo: &str,
        secrets: &BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>, LaunchError> {
        let not = |name: &str, what: &str| {
            Err(LaunchError::Environment(format!(
                "{name} is no name for {what}"
            )))
        };
        let providers = provider_config_envs();
        let mut env = BTreeMap::new();
        for (name, value) in &self.user {
            let listed = USER.iter().any(|known| same(known, name))
                || name.starts_with("LC_")
                || providers.contains(name.as_str());
            if listed {
                put(&mut env, name, value.clone());
            }
        }
        for (name, value) in &self.keys {
            if !may_hold_global_env(name) {
                return not(name, "a key of a provider");
            }
            put(&mut env, name, value.clone());
        }
        for (name, value) in secrets {
            if !may_hold_workspace_env(name) {
                return not(name, "a secret of a workspace");
            }
            put(&mut env, name, value.clone());
        }
        for (name, value) in &self.lucid {
            if !name.starts_with("LUCID_") || NOT_FROM_HOST.contains(&name.as_str()) {
                return not(name, "a variable of LUCID's extensions");
            }
            put(&mut env, name, value.clone());
        }
        let omp = self.omp_folders()?;
        let agent_dir = omp.agent_dir.to_string_lossy().into_owned();
        let (scanner, python) = self.scanner(Path::new(repo))?;
        for path in [&scanner, &python] {
            if omp.holds(path) {
                return Err(LaunchError::InOmpFolder(path.clone()));
            }
        }
        let text = |path: PathBuf| path.to_string_lossy().into_owned();
        let values = [
            omp.config_dir,
            agent_dir,
            omp.profile,
            text(scanner),
            text(python),
        ];
        for (name, value) in PINNED.into_iter().zip(values) {
            put(&mut env, name, value);
        }
        reach_this_machine(&mut env);
        Ok(env)
    }

    /// The scanner's folder and its Python: what the user started LUCID with when it is there, else
    /// LUCID's own.
    fn scanner(&self, repo: &Path) -> Result<(PathBuf, PathBuf), LaunchError> {
        let user = |name| self.user(name).map(PathBuf::from);
        let dir = user(SCANNER_DIR)
            .filter(|dir| dir.is_absolute() && dir.join("server.py").is_file())
            .unwrap_or_else(|| repo.join("scanner-sidecar"));
        on_disk(dir.join("server.py"))?;
        let platform = match OS {
            "windows" => "win32",
            "macos" => "darwin",
            other => other,
        };
        let arch = match ARCH {
            "x86_64" => "x64",
            "aarch64" => "arm64",
            other => other,
        };
        let shipped = format!("python-{platform}-{arch}");
        let (names, venv): (&[&str], &str) = if cfg!(windows) {
            (&["python.exe"], "Scripts/python.exe")
        } else {
            (
                &["bin/python3", "bin/python3.12", "bin/python"],
                "bin/python",
            )
        };
        let runtimes = [repo.join("../runtimes"), repo.join("desktop/runtimes")];
        let app = if cfg!(windows) {
            user("APPDATA")
        } else if cfg!(target_os = "macos") {
            Some(self.home()?.join("Library/Application Support"))
        } else {
            user("XDG_CONFIG_HOME").or(Some(self.home()?.join(".config")))
        };
        let python = user("SCANNER_PYTHON")
            .into_iter()
            .chain(runtimes.iter().flat_map(|base| {
                let base = base.join(&shipped);
                names.iter().map(move |name| base.join(name))
            }))
            .chain([dir.join(".venv").join(venv)])
            .chain(app.map(|app| app.join("LucidAgentIDE/runtimes/scanner-venv").join(venv)))
            .find(|python| python.is_absolute() && python.is_file())
            .or_else(|| {
                let env: HashMap<_, _> = self.user.clone().into_iter().collect();
                let name = if cfg!(windows) { "python" } else { "python3" };
                program_path(name, &env, platform, is_executable).map(PathBuf::from)
            })
            .ok_or_else(|| LaunchError::Environment("no Python for the scanner".into()))?;
        Ok((dir, python))
    }
}

/// With a proxy, calls to this machine still go there directly.
fn reach_this_machine(env: &mut BTreeMap<String, String>) {
    let proxied = env.iter().any(|(name, value)| {
        !value.is_empty() && PROXIES.iter().any(|p| name.eq_ignore_ascii_case(p))
    });
    if !proxied {
        return;
    }
    let mut direct: Vec<String> = Vec::new();
    let user = env
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("NO_PROXY"));
    let entries = user.flat_map(|(_, value)| value.split(',')).map(str::trim);
    for entry in entries.chain(LOCAL).filter(|entry| !entry.is_empty()) {
        if !direct.iter().any(|there| there == entry) {
            direct.push(entry.to_owned());
        }
    }
    let direct = direct.join(",");
    put(env, "NO_PROXY", direct.clone());
    if !cfg!(windows) {
        put(env, "no_proxy", direct);
    }
}
