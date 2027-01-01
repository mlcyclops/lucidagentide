// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The variables omp gets: what the user started LUCID with but for a few names, provider keys by
//! the vault's rules, and LUCID's own.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::env::consts::{ARCH, OS};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use lucid_base::exe_path::{is_executable, program_path};
use lucid_vault::env_file::parse_dot_env;
use lucid_vault::env_name_policy::{may_hold_global_env, may_hold_workspace_env};
use serde_json::Value;

use super::{LaunchError, Models, on_disk};
use crate::fsio;

/// The names a start decides about, shared with `harness/omp/dotenv_read.ts`, which keeps them out
/// of what omp reads from the user's own `.env` files.
const NAMES: &str = include_str!("../../../../../harness/omp/env_names.json");

/// What goes along even when the agent gets named variables only.
const ALWAYS: &[&str] = if cfg!(windows) {
    &[
        "PATH",
        "HOME",
        "LANG",
        "LANGUAGE",
        "TMPDIR",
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
        "SYSTEMDRIVE",
        "SYSTEMROOT",
        "TEMP",
        "TMP",
        "USERDOMAIN",
        "USERNAME",
        "USERPROFILE",
        "WINDIR",
    ]
} else {
    &["PATH", "HOME", "LANG", "LANGUAGE", "TMPDIR", "TEMP", "TMP"]
};

fn always(name: &str) -> bool {
    ALWAYS.iter().any(|known| same(known, name)) || name.starts_with("LC_")
}

/// The settings of `AskSage`, read by LUCID's extension.
const ASKSAGE: [&str; 4] = [
    "ASKSAGE_BASE_URL",
    "ASKSAGE_DATASETS",
    "ASKSAGE_PERSONA",
    "ASKSAGE_QUERY_MODEL",
];

/// What `env_names.json` says about the environment LUCID was started with. Its other lists are
/// about the user's files.
struct Names {
    out: Vec<String>,
    out_start: Vec<String>,
    absolute: Vec<String>,
    address: Vec<String>,
    address_end: Vec<String>,
    managed_start: Vec<String>,
}

impl Names {
    fn get() -> &'static Self {
        static READ: LazyLock<Names> = LazyLock::new(|| {
            let all: Value = serde_json::from_str(NAMES).expect("env_names.json is JSON");
            let list = |key: &str| -> Vec<String> {
                let names = all[key].as_array().into_iter().flatten();
                names.filter_map(Value::as_str).map(str::to_owned).collect()
            };
            Names {
                out: list("out"),
                out_start: list("outStart"),
                absolute: list("absolute"),
                address: list("address"),
                address_end: list("addressEnd"),
                managed_start: list("managedStart"),
            }
        });
        &READ
    }

    /// The name as the lists have it: omp reads `OMP_X` as `PI_X` too.
    fn known(name: &str) -> String {
        let name = if cfg!(windows) {
            name.to_ascii_uppercase()
        } else {
            name.to_owned()
        };
        match name.strip_prefix("OMP_") {
            Some(rest) => format!("PI_{rest}"),
            None => name,
        }
    }

    /// Whether the user's `name` stays out of the session. With [`Models::Managed`]
    /// the addresses of providers come from LUCID only, and there is none for telemetry.
    fn stays_out(&self, name: &str, models: &Models) -> bool {
        let name = Self::known(name);
        let starts = |list: &[String]| list.iter().any(|start| name.starts_with(start.as_str()));
        self.out.contains(&name)
            || starts(&self.out_start)
            || matches!(models, Models::Managed(_))
                && (self.address.contains(&name)
                    || starts(&self.managed_start)
                    || self
                        .address_end
                        .iter()
                        .any(|end| name.ends_with(end.as_str())))
    }
}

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
const NOT_FROM_HOST: [&str; 17] = [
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
    "LUCID_GIT_PAT",
    "LUCID_FIGMA_TOKEN",
    "LUCID_OMP_BUN",
    "LUCID_OMP_SCRIPT",
    ENV_ONLY,
    PERMITTED_MODELS,
];
/// Names separated by commas, for `dotenv_read.ts`.
const ENV_ONLY: &str = "LUCID_ENV_ONLY";
/// For `managed_models.ts`.
pub(super) const PERMITTED_MODELS: &str = "LUCID_PERMITTED_MODELS";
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
    /// What the user started LUCID with. omp and the agent's shell get it, but for the names in
    /// `harness/omp/env_names.json` and every `LUCID_` name.
    pub user: BTreeMap<String, String>,
    /// "Give the agent only these variables": of `user` and of the user's own `.env`
    /// files only these exact names, and always `PATH`, `HOME`, the names for the locale and for
    /// temporary files, and those Windows itself needs. None: no such setting.
    pub only: Option<BTreeSet<String>>,
    /// The vault's provider keys and provider settings, and those of `AskSage`. They win over the
    /// user's.
    pub keys: BTreeMap<String, String>,
    /// `LUCID_` variables for the extensions: the engine's addresses, its data files.
    pub lucid: BTreeMap<String, String>,
}

impl fmt::Debug for Environment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Environment")
            .field("user", &self.user.len())
            .field("only", &self.only)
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
    /// The variables of the user's own files, the first that names one first.
    files: [BTreeMap<String, String>; 3],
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

pub(super) fn within(root: &Path, path: &Path) -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        lower(path).starts_with(lower(root))
    } else {
        path.starts_with(root)
    }
}

/// The real path of what is there of `path`, and the rest as it is.
pub(super) fn resolved(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    path.ancestors()
        .find_map(|there| {
            let rest = path.strip_prefix(there).ok()?;
            Some(fs::canonicalize(there).ok()?.join(rest))
        })
        .unwrap_or(path)
}

impl Environment {
    pub(super) fn user(&self, name: &str) -> Option<&str> {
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
            files,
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

    /// What even a program of LUCID's own needs to run.
    pub(super) fn basics(&self) -> impl Iterator<Item = (&String, &String)> {
        self.user.iter().filter(|(name, _)| always(name))
    }

    /// The value of the user's `name` as the session gets it. None: it stays out.
    fn of_user(
        &self,
        name: &str,
        value: &str,
        workspace: &Path,
        models: &Models,
    ) -> Option<String> {
        let names = Names::get();
        let fits = !name.is_empty() && !name.contains(['=', '\0']) && !value.contains('\0');
        let asked = |only: &BTreeSet<String>| always(name) || only.iter().any(|o| same(o, name));
        if !fits || names.stays_out(name, models) || !self.only.as_ref().is_none_or(asked) {
            return None;
        }
        if !names.absolute.contains(&Names::known(name)) {
            return Some(value.to_owned());
        }
        let workspace = resolved(workspace);
        let outside = |path: &PathBuf| path.is_absolute() && !within(&workspace, &resolved(path));
        let kept = std::env::join_paths(std::env::split_paths(value).filter(outside)).ok()?;
        kept.into_string().ok().filter(|kept| !kept.is_empty())
    }

    /// The user's variables for the redaction, by the shape of their names: those in `env`, and
    /// those omp takes from the user's own files.
    pub(super) fn credentials(
        &self,
        env: &BTreeMap<String, String>,
    ) -> Result<BTreeSet<String>, LaunchError> {
        let files = self.omp_folders()?.files;
        let all = env.iter().chain(files.iter().flatten());
        Ok(all
            .filter(|(name, value)| {
                is_credential(name)
                    && !name.starts_with("LUCID_")
                    && value.chars().count() >= 8
                    && !is_path(value)
            })
            .map(|(name, _)| name.clone())
            .collect())
    }

    /// The whole environment of an omp that runs LUCID's files in `repo` for sessions in
    /// `workspace`, but for what belongs to one session.
    pub(super) fn build(
        &self,
        repo: &str,
        workspace: &Path,
        secrets: &BTreeMap<String, String>,
        models: &Models,
    ) -> Result<BTreeMap<String, String>, LaunchError> {
        let not = |name: &str, what: &str| {
            Err(LaunchError::Environment(format!(
                "{name} is no name for {what}"
            )))
        };
        let mut env = BTreeMap::new();
        for (name, value) in &self.user {
            if let Some(value) = self.of_user(name, value, workspace, models) {
                put(&mut env, name, value);
            }
        }
        for (name, value) in &self.keys {
            if !may_hold_global_env(name) && !ASKSAGE.contains(&name.as_str()) {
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
        if let Some(only) = &self.only {
            let only: Vec<&str> = only.iter().map(String::as_str).collect();
            put(&mut env, ENV_ONLY, only.join(","));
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

/// Shaped like the name of a credential: it is, or ends in `_`, KEY, TOKEN, SECRET, PASSWORD or
/// PASSWD, and a few more (`CREDENTIAL_NAME` of ADR-0849).
// ponytail: `lucid_policy::env_names` has the same rule; use that once it is on this branch.
fn is_credential(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    n.chars().all(word)
        && !n.starts_with(|c: char| c.is_ascii_digit())
        && (matches!(
            n.rsplit('_').next(),
            Some("KEY" | "TOKEN" | "SECRET" | "PASSWORD" | "PASSWD")
        ) || n.ends_with("_PWD")
            || n.ends_with("_ACCESS_KEY_ID")
            || matches!(n.as_str(), "PGPASSWORD" | "SECRET_KEY_BASE"))
}

/// Whether `value` names a file or a folder: an absolute path to one, or to a place in a folder
/// that is there.
fn is_path(value: &str) -> bool {
    let path = Path::new(value);
    let folder = path.parent().filter(|folder| folder.parent().is_some());
    path.is_absolute() && (path.exists() || folder.is_some_and(Path::is_dir))
}

/// Calls to this machine go there directly, whatever proxy the user has or a file names.
fn reach_this_machine(env: &mut BTreeMap<String, String>) {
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
