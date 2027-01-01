// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `browser-relay`: `/api/browser-relay/status` and `POST /api/browser-relay/install` of `desktop/dev.ts`,
//! over a port of `desktop/browser_relay_host.ts`. It reads and writes the per-user native-messaging host of omp's
//! relay, whose launcher runs LUCID's gated launcher (ADR-0724), and registers it at each start of the TypeScript
//! engine as that engine does while it owns the group.
//!
//! Two things only the TypeScript engine knows, and they are asked of it (`/internal/browser-relay/host`): the omp it
//! resolved, and the gated launcher's command, which names the Bun it runs on.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use hyper::StatusCode;
use lucid_base::atomic_file::err_code;
use lucid_base::child::run_captured;
use lucid_base::exe_path::system32_exe;
use lucid_base::node_path;
use lucid_cli::start_folder::{lucid_start, resolve_for};
use lucid_policy::managed_config::{
    BrowserRelayMode, BrowserRelayPolicy, PolicySources, load_policy, managed_browser_relay,
};
use regex::Regex;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::sync::watch;

use crate::engine::EngineState;
use crate::internal::{CallError, RelayHost};
use crate::local::{Asked, Local, Outcome};
use crate::log::log;
use crate::owner_switch::Guards;
use crate::owners::OwnerTable;

#[cfg(all(test, unix))]
mod differential;

const GROUP: &str = "browser-relay";
const HOST_NAME: &str = "sh.omp.browser";
const REG_KEY: &str = r"HKCU\Software\Google\Chrome\NativeMessagingHosts\sh.omp.browser";
const MANIFEST_FILE: &str = "sh.omp.browser.json";
const HOST_ARGS: [&str; 2] = ["browser-relay", "native-host"];

const REG_WAIT: Duration = Duration::from_secs(15);
const INSTALL_WAIT: Duration = Duration::from_mins(1);
/// Loading the extension into the browser can restart it, which takes longer.
const INSTALL_CHROME_WAIT: Duration = Duration::from_mins(2);
const OUTPUT_MAX: usize = 4 * 1024 * 1024;
/// A manifest, a launcher or the install registry is far smaller.
const READ_MAX: u64 = 1024 * 1024;

const BESIDE: &str = "This preview does not install the browser relay. The installed LUCID does.";
const NO_HOST_COMMAND: &str = "LUCID could not find its bundled bun and gated launcher, so it cannot register the browser relay host.";

/// How the TypeScript engine is asked what only it knows; `true` asks for its omp as well. Blocks.
pub type AskHost = Box<dyn Fn(bool) -> Result<RelayHost, CallError> + Send + Sync>;

/// Why a request has no result.
enum Stop {
    /// The install was not attempted (`RelayInstallRefused`).
    Refused(String),
    /// The engine has no omp it can start, and says why.
    NoOmp(String),
    /// The engine was not asked what only it knows.
    Engine(CallError),
}

impl Stop {
    fn outcome(self) -> Outcome {
        match self {
            Self::Refused(why) => {
                unstored(StatusCode::FORBIDDEN, &json!({ "ok": false, "error": why }))
            }
            Self::NoOmp(detail) => Outcome::json(
                &json!({ "ok": false, "error": "the omp agent cannot be started", "detail": detail }),
            ),
            // The engine answered with an error, as its route would have.
            Self::Engine(CallError::Refused(why)) => internal_error(&why),
            Self::Engine(e) => {
                log(format_args!("the browser relay: {e}"));
                unstored(
                    StatusCode::SERVICE_UNAVAILABLE,
                    &json!({ "ok": false, "error": "the TypeScript engine did not answer", "code": "engine_down" }),
                )
            }
        }
    }
}

fn unstored(status: StatusCode, body: &Value) -> Outcome {
    Outcome::Unstored(status, body.to_string().into())
}

/// What the engine's route answers when it throws: `json()`, so 200.
fn internal_error(cause: &dyn fmt::Display) -> Outcome {
    log(format_args!("a request failed: {cause}"));
    Outcome::json(&json!({ "ok": false, "error": "internal error" }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PolicyView {
    mode: &'static str,
    extension_dir: Option<String>,
    managed: bool,
}

/// `RelayHostStatus`, its fields in the order the TypeScript writes them.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the fields of the TypeScript answer"
)]
struct Status {
    supported: bool,
    platform: &'static str,
    host_name: &'static str,
    extension_dir: String,
    extension_id: String,
    policy: PolicyView,
    registered: bool,
    manifest_path: Option<String>,
    launcher_path: Option<String>,
    launcher_target: Option<Vec<String>>,
    launcher_gated: Option<bool>,
    allowed_extension_ids: Vec<String>,
    extension_id_allowed: bool,
    extension_installed: bool,
    endpoints: Vec<String>,
    state: &'static str,
    problems: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Installed {
    ok: bool,
    how: Option<&'static str>,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    extension_dir: String,
    extension_id: String,
    status: Status,
}

/// What `autoRegisterRelayHost` returns.
#[derive(Serialize)]
struct Registered {
    ran: bool,
    reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Installed>,
}

/// The extension folder of an install and the id the browser gives it.
struct Folder {
    dir: String,
    id: String,
}

/// What a child program left.
struct Ran {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
}

/// The browser relay host of this machine and user.
pub struct BrowserRelay {
    /// As Node names it.
    platform: &'static str,
    home: String,
    /// The TypeScript engine's working folder, whose drive a Windows path without one is on.
    cwd: String,
    env: HashMap<String, String>,
    sources: PolicySources,
    /// Read at the first use and kept, as the TypeScript engine keeps its policy.
    policy: OnceLock<BrowserRelayPolicy>,
    ask: AskHost,
    /// One install at a time: two would share the names of the files written beside their place.
    installing: Mutex<()>,
}

impl fmt::Debug for BrowserRelay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowserRelay").finish_non_exhaustive()
    }
}

/// `process.platform`.
fn host_platform() -> &'static str {
    if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        std::env::consts::OS
    }
}

impl BrowserRelay {
    /// `env` is this program's, which the TypeScript engine was started with, in `cwd`.
    #[must_use]
    pub fn new(
        home: &Path,
        cwd: &Path,
        env: HashMap<String, String>,
        sources: PolicySources,
        ask: AskHost,
    ) -> Self {
        Self {
            platform: host_platform(),
            home: home.to_string_lossy().into_owned(),
            cwd: cwd.to_string_lossy().into_owned(),
            env,
            sources,
            policy: OnceLock::new(),
            ask,
            installing: Mutex::new(()),
        }
    }

    fn policy(&self) -> &BrowserRelayPolicy {
        self.policy
            .get_or_init(|| managed_browser_relay(load_policy(&self.sources).policy.config()))
    }

    /// This install runs beside an installed LUCID and leaves the host to it.
    fn beside(&self) -> bool {
        self.env
            .get("LUCID_JOB_TASK_OWNER")
            .is_some_and(|v| !node_path::trim(v).is_empty())
    }

    fn supported(&self) -> bool {
        matches!(self.platform, "win32" | "darwin" | "linux")
    }

    fn set(&self, name: &str) -> Option<&str> {
        self.env
            .get(name)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    fn join(&self, parts: &[&str]) -> String {
        node_path::join(self.platform, parts)
    }

    fn host_dir(&self) -> String {
        let config = self.set("PI_CONFIG_DIR").unwrap_or(".omp");
        self.join(&[&self.home, config, "browser-relay"])
    }

    fn lucid_host_dir(&self) -> String {
        self.join(&[&self.host_dir(), "lucid"])
    }

    fn launcher_name(&self) -> &'static str {
        if self.platform == "win32" {
            "native-host.cmd"
        } else {
            "native-host"
        }
    }

    /// Where each Chromium browser looks for the host's manifest on macOS and Linux.
    fn browser_manifest_files(&self) -> Vec<String> {
        let (base, browsers): (String, [&str; 7]) = match self.platform {
            "darwin" => (
                self.join(&[&self.home, "Library", "Application Support"]),
                [
                    "Google/Chrome",
                    "Google/Chrome Beta",
                    "Google/Chrome Dev",
                    "Google/Chrome Canary",
                    "Chromium",
                    "BraveSoftware/Brave-Browser",
                    "net.imput.helium",
                ],
            ),
            "linux" => (
                self.set("XDG_CONFIG_HOME")
                    .map_or_else(|| self.join(&[&self.home, ".config"]), str::to_owned),
                [
                    "google-chrome",
                    "google-chrome-beta",
                    "google-chrome-unstable",
                    "google-chrome-canary",
                    "chromium",
                    "BraveSoftware/Brave-Browser",
                    "net.imput.helium",
                ],
            ),
            _ => return Vec::new(),
        };
        browsers
            .iter()
            .map(|browser| self.join(&[&base, browser, "NativeMessagingHosts", MANIFEST_FILE]))
            .collect()
    }

    /// The id the browser gives `dir` loaded unpacked: links are kept on Windows and resolved elsewhere.
    fn unpacked_id(&self, dir: &str) -> String {
        let absolute = resolve_for(self.platform, &self.cwd, &[dir]);
        let real = (self.platform != "win32")
            .then(|| fs::canonicalize(&absolute).ok())
            .flatten()
            .map(|p| p.to_string_lossy().into_owned());
        extension_id(&real.unwrap_or(absolute), self.platform)
    }

    /// The manifest files that exist, in lookup order. Windows: the one the registry names.
    fn registered_manifests(&self) -> (bool, Vec<String>) {
        if self.platform == "win32" {
            let reg = system32_exe("reg.exe", &self.env);
            let argv = [reg, "query".into(), REG_KEY.into(), "/ve".into()];
            let ran = self.run(&argv, REG_WAIT);
            let file = (ran.code == Some(0))
                .then(|| parse_reg_default(&ran.stdout))
                .flatten();
            return (file.is_some(), file.into_iter().collect());
        }
        let files: Vec<String> = self
            .browser_manifest_files()
            .into_iter()
            .filter(|f| fs::metadata(f).is_ok())
            .collect();
        (!files.is_empty(), files)
    }

    fn live_endpoints(&self) -> Vec<String> {
        let dir = self.join(&[&self.host_dir(), "endpoints"]);
        let Ok(names) = fs::read_dir(dir) else {
            return Vec::new();
        };
        names
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let (pid, port) = name.split_once('-')?;
                let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
                if !digits(pid) || !digits(port) {
                    return None;
                }
                let pid = pid.parse::<i32>().ok().filter(|p| *p >= 1)?;
                let port = port.parse::<u16>().ok().filter(|p| *p >= 1)?;
                pid_alive(pid).then(|| format!("http://127.0.0.1:{port}"))
            })
            .collect()
    }

    fn status(&self, policy: &BrowserRelayPolicy) -> Result<Status, Stop> {
        self.status_knowing(policy, None)
    }

    /// The status. With `host` the TypeScript engine is not asked again.
    fn status_knowing(
        &self,
        policy: &BrowserRelayPolicy,
        host: Option<&RelayHost>,
    ) -> Result<Status, Stop> {
        let extension_dir = policy
            .extension_dir
            .clone()
            .unwrap_or_else(|| self.join(&[&self.host_dir(), "extension"]));
        let mut status = Status {
            supported: self.supported(),
            platform: self.platform,
            host_name: HOST_NAME,
            extension_id: self.unpacked_id(&extension_dir),
            extension_dir,
            policy: PolicyView {
                mode: match policy.mode {
                    BrowserRelayMode::Off => "off",
                    BrowserRelayMode::User => "user",
                    BrowserRelayMode::Auto => "auto",
                },
                extension_dir: policy.extension_dir.clone(),
                managed: policy.managed,
            },
            registered: false,
            manifest_path: None,
            launcher_path: None,
            launcher_target: None,
            launcher_gated: None,
            allowed_extension_ids: Vec::new(),
            extension_id_allowed: false,
            extension_installed: false,
            endpoints: Vec::new(),
            state: "unsupported",
            problems: Vec::new(),
            note: None,
        };
        if self.beside() {
            status.supported = false;
            status.problems.push(BESIDE.to_owned());
            status.note = Some(BESIDE);
            return Ok(status);
        }
        if !self.supported() {
            status.problems.push(format!(
                "The Chrome browser relay is not available on {}.",
                self.platform
            ));
            return Ok(status);
        }
        self.look(&mut status, host)?;
        Ok(status)
    }

    /// Fills in what the host on this machine is.
    fn look(&self, status: &mut Status, host: Option<&RelayHost>) -> Result<(), Stop> {
        let (registered, files) = self.registered_manifests();
        let mut allowed = BTreeSet::new();
        let mut manifest_read = false;
        for manifest in files.iter().filter_map(|f| parse_manifest(&read_text(f)?)) {
            manifest_read = true;
            allowed.extend(manifest.ids);
            status.launcher_path = status.launcher_path.take().or(manifest.launcher);
        }
        let problems = &mut status.problems;
        if registered && !manifest_read {
            problems.push("The registered host manifest is missing or unreadable.".to_owned());
        }
        if let Some(launcher) = &status.launcher_path {
            status.launcher_target =
                read_text(launcher).and_then(|t| parse_launcher(&t, self.platform));
            if status.launcher_target.is_none() {
                problems.push("The host launcher is missing or is not an omp launcher.".to_owned());
            }
        } else if manifest_read {
            problems.push("The host manifest names no launcher.".to_owned());
        }
        status.launcher_gated = match &status.launcher_target {
            Some(argv) => {
                let asked;
                let gated = if let Some(host) = host {
                    &host.host_command
                } else {
                    asked = (self.ask)(false).map_err(Stop::Engine)?;
                    &asked.host_command
                };
                Some(launcher_gated(argv, gated.as_deref(), self.platform))
            }
            None => status.launcher_path.is_some().then_some(false),
        };
        if status.launcher_target.is_some() && status.launcher_gated == Some(false) {
            problems.push("The host launcher does not run LUCID's gated launcher, so side-panel sessions would skip the security gate.".to_owned());
        }
        status.extension_id_allowed = allowed.contains(&status.extension_id);
        status.extension_installed =
            fs::metadata(self.join(&[&status.extension_dir, "manifest.json"])).is_ok();
        if registered {
            if !status.extension_id_allowed {
                problems.push(
                    "The host does not admit the extension in the extension folder.".to_owned(),
                );
            }
            if !status.extension_installed {
                problems.push("The extension folder has no extension in it.".to_owned());
            }
        }
        status.state = if !registered {
            "unregistered"
        } else if problems.is_empty() {
            "ready"
        } else {
            "needs-repair"
        };
        status.registered = registered;
        status.manifest_path = files.into_iter().next();
        status.allowed_extension_ids = allowed.into_iter().collect();
        status.endpoints = self.live_endpoints();
        Ok(())
    }

    /// Runs `argv` in LUCID's start folder, as `runChild` does. Never fails.
    fn run(&self, argv: &[String], wait: Duration) -> Ran {
        let failed = |stderr: String| Ran {
            code: None,
            stdout: String::new(),
            stderr,
            timed_out: false,
        };
        let start = match lucid_start(&self.env, None) {
            Ok(start) => start,
            Err(e) => return failed(e.to_string()),
        };
        let Some((program, rest)) = argv.split_first() else {
            return failed("no program".to_owned());
        };
        let mut command = Command::new(program);
        command
            .args(rest)
            .current_dir(start.cwd)
            .env_clear()
            .envs(start.env);
        match run_captured(command, wait, OUTPUT_MAX) {
            Ok(done) => Ran {
                code: done.code,
                stdout: String::from_utf8_lossy(&done.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&done.stderr).into_owned(),
                timed_out: done.timed_out,
            },
            Err(e) if e.raw_os_error().is_some() => {
                failed(reason(&e, &format!("posix_spawn '{program}'")))
            }
            Err(e) => failed(e.to_string()),
        }
    }

    /// Writes LUCID's launcher (running `command`) and the manifest admitting `ids`, and registers it on Windows.
    fn write_host_only(&self, ids: Vec<String>, command: &[String]) -> Result<(), String> {
        let lucid = self.lucid_host_dir();
        let launcher = self.join(&[&lucid, self.launcher_name()]);
        write_file(&launcher, &launcher_text(self.platform, command), 0o700)?;
        let content = manifest_text(&launcher, ids);
        let targets = if self.platform == "win32" {
            vec![self.join(&[&lucid, MANIFEST_FILE])]
        } else {
            self.browser_manifest_files()
        };
        for target in &targets {
            write_file(target, &content, 0o666)?;
        }
        // omp's version sync repoints the registered manifests at its own launcher only while that launcher exists.
        let omps = self.join(&[&self.host_dir(), self.launcher_name()]);
        match fs::remove_file(&omps) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(reason(&e, &format!("rm '{omps}'")));
            }
            _ => {}
        }
        if self.platform == "win32"
            && let Some(manifest) = targets.first()
        {
            let reg = system32_exe("reg.exe", &self.env);
            let argv = [
                reg.as_str(),
                "add",
                REG_KEY,
                "/ve",
                "/t",
                "REG_SZ",
                "/d",
                manifest,
                "/f",
            ]
            .map(str::to_owned);
            let ran = self.run(&argv, REG_WAIT);
            if ran.code != Some(0) {
                let said = if ran.stderr.is_empty() {
                    &ran.stdout
                } else {
                    &ran.stderr
                };
                let said = node_path::trim(said);
                let code = ran
                    .code
                    .map_or_else(|| "null".to_owned(), |c| c.to_string());
                return Err(format!(
                    "Could not register the native messaging host: {}",
                    if said.is_empty() {
                        format!("reg.exe exited {code}")
                    } else {
                        said.to_owned()
                    }
                ));
            }
        }
        Ok(())
    }

    /// The ids the registered manifests admit now, and those of every folder omp's install registry has.
    fn known_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .registered_manifests()
            .1
            .iter()
            .filter_map(|f| parse_manifest(&read_text(f)?))
            .flat_map(|m| m.ids)
            .collect();
        let registry = read_text(&self.join(&[&self.host_dir(), "installs.json"]))
            .and_then(|t| serde_json::from_str::<Value>(&t).ok());
        let rows = registry
            .as_ref()
            .and_then(|r| r.get("installs")?.as_array());
        ids.extend(
            rows.into_iter()
                .flatten()
                .filter_map(|row| row.get("dir")?.as_str())
                .map(|dir| extension_id(dir, self.platform)),
        );
        ids
    }

    fn installed(
        &self,
        policy: &BrowserRelayPolicy,
        how: Option<&'static str>,
        // `Ok`: it was installed. Either way, what to say.
        said: Result<&str, &str>,
        detail: Option<String>,
        folder: Folder,
        host: &RelayHost,
    ) -> Result<Installed, Stop> {
        let status = self.status_knowing(policy, Some(host))?;
        // A host that registered but still has something wrong says so.
        let message = match (said, status.problems.first()) {
            (Ok(message), Some(problem)) => format!("{message} {problem}"),
            (Ok(message) | Err(message), _) => message.to_owned(),
        };
        Ok(Installed {
            ok: said.is_ok(),
            how,
            message,
            detail,
            extension_dir: folder.dir,
            extension_id: folder.id,
            status,
        })
    }

    /// `installRelayHost`: installs or repairs the host.
    #[expect(clippy::fn_params_excessive_bools, reason = "`loadIntoChrome`")]
    fn install(
        &self,
        policy: &BrowserRelayPolicy,
        requested: Option<&str>,
        load_into_chrome: bool,
    ) -> Result<Installed, Stop> {
        let refused = |why: &str| Err(Stop::Refused(why.to_owned()));
        if policy.mode == BrowserRelayMode::Off {
            return refused(
                "Your organization has switched the Chrome browser relay off, so it cannot be installed.",
            );
        }
        if self.beside() {
            return refused(BESIDE);
        }
        if !self.supported() {
            return Err(Stop::Refused(format!(
                "The Chrome browser relay is not available on {}.",
                self.platform
            )));
        }
        if requested.is_some_and(|dir| !node_path::is_absolute(self.platform, dir)) {
            return refused("The extension folder must be an absolute path.");
        }
        // Asked once, before the first write: an engine that goes away later cannot leave the install half done.
        let host = (self.ask)(true).map_err(Stop::Engine)?;
        if let Some(why) = host.failed {
            return Err(Stop::NoOmp(why));
        }
        // A bare `omp` would be found on PATH: the one omp the launcher must never be left to find on its own.
        let Some(omp) = host
            .omp_bin
            .clone()
            .filter(|bin| node_path::is_absolute(self.platform, bin))
        else {
            return refused(
                "LUCID could not find its bundled omp, so the browser relay cannot be installed.",
            );
        };
        // Policy wins over a request: the admin's folder is the one whose id the allowlist names.
        let chosen = policy.extension_dir.as_deref().or(requested);
        let extension_dir = resolve_for(
            self.platform,
            &self.cwd,
            &[&chosen.map_or_else(
                || self.join(&[&self.host_dir(), "extension"]),
                str::to_owned,
            )],
        );
        // The id as it is before the install makes the folder.
        let folder = Folder {
            id: self.unpacked_id(&extension_dir),
            dir: extension_dir,
        };
        let mut detail = None;
        let (how, failed) = if can_write(&folder.dir) {
            let mut argv = vec![omp, "browser-relay".to_owned(), "install".to_owned()];
            if !load_into_chrome {
                argv.push("--no-chrome".to_owned());
            }
            argv.extend(["--dir".to_owned(), folder.dir.clone()]);
            let wait = if load_into_chrome {
                INSTALL_CHROME_WAIT
            } else {
                INSTALL_WAIT
            };
            let ran = self.run(&argv, wait);
            detail = last_lines(&format!("{}\n{}", ran.stdout, ran.stderr));
            let failed = if ran.timed_out {
                Some("omp did not finish installing the browser relay in time.".to_owned())
            } else if ran.code == Some(0) {
                None
            } else {
                let code = ran
                    .code
                    .map_or_else(|| "none".to_owned(), |c| c.to_string());
                Some(format!(
                    "omp could not install the browser relay (exit {code})."
                ))
            };
            ("omp", failed)
        } else {
            // An admin-provisioned read-only folder: register the host for its id and leave the files alone.
            let Some(command) = &host.host_command else {
                return self.installed(policy, None, Err(NO_HOST_COMMAND), None, folder, &host);
            };
            let mut ids = self.known_ids();
            ids.push(folder.id.clone());
            if let Err(e) = self.write_host_only(ids, command) {
                return self.installed(policy, None, Err(&e), None, folder, &host);
            }
            ("host-only", None)
        };
        // omp wrote a launcher that runs plain omp, whose sessions would skip the gate: point it at the gated one.
        // Also after a failed install, which may have registered its launcher before it failed.
        if let Err(e) = self.gate_launcher(policy, &host, &folder.id)?
            && failed.is_none()
        {
            return self.installed(policy, Some(how), Err(&e), detail, folder, &host);
        }
        if let Some(message) = failed {
            return self.installed(policy, None, Err(&message), detail, folder, &host);
        }
        let message = if how == "omp" {
            "The Chrome browser relay is installed."
        } else {
            "The browser relay host is registered for the folder your administrator manages."
        };
        self.installed(policy, Some(how), Ok(message), detail, folder, &host)
    }

    /// Points a registered launcher that runs plain omp at the gated one, admitting `id` too. The inner error says
    /// why it could not.
    fn gate_launcher(
        &self,
        policy: &BrowserRelayPolicy,
        host: &RelayHost,
        id: &str,
    ) -> Result<Result<(), String>, Stop> {
        let after = self.status_knowing(policy, Some(host))?;
        if !after.registered || after.launcher_gated != Some(false) {
            return Ok(Ok(()));
        }
        let mut ids = after.allowed_extension_ids;
        ids.push(id.to_owned());
        Ok(match &host.host_command {
            Some(command) => self.write_host_only(ids, command),
            None => Err(NO_HOST_COMMAND.to_owned()),
        })
    }

    /// `autoRegisterRelayHost`: under `auto` it registers the host, under `user` it repairs one the user installed
    /// whose launcher is no longer the gated one. It never loads the extension into the browser.
    fn auto_register(&self) -> Result<Registered, Stop> {
        let policy = self.policy();
        let skipped = |reason: &str| {
            Ok(Registered {
                ran: false,
                reason: reason.to_owned(),
                result: None,
            })
        };
        if policy.mode == BrowserRelayMode::Off {
            return skipped("policy is off");
        }
        if self.beside() {
            return skipped("left to the installed LUCID");
        }
        if !self.supported() {
            return skipped(&format!("not available on {}", self.platform));
        }
        let _one = self
            .installing
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let status = self.status(policy)?;
        if status.state == "ready" {
            return skipped("already registered");
        }
        if policy.mode == BrowserRelayMode::User && status.launcher_gated != Some(false) {
            return skipped(if status.registered {
                "nothing to repair"
            } else {
                "not installed"
            });
        }
        let result = self.install(policy, None, false)?;
        Ok(Registered {
            ran: true,
            reason: result.message.clone(),
            result: Some(result),
        })
    }

    /// What the TypeScript engine does at its start while it owns the group. Blocks; a failure is only logged.
    fn register(&self) {
        match self.auto_register() {
            Ok(Registered {
                reason,
                result: Some(result),
                ..
            }) => {
                let done = if result.ok {
                    "registered"
                } else {
                    "not registered"
                };
                log(format_args!("[browser-relay] {done}: {reason}"));
            }
            Ok(_) => {}
            Err(stop) => {
                let why = match stop {
                    Stop::Refused(why) | Stop::NoOmp(why) => why,
                    Stop::Engine(e) => e.to_string(),
                };
                log(format_args!(
                    "[browser-relay] auto registration failed: {why}"
                ));
            }
        }
    }

    /// Registers the host once for each engine that comes up while this program owns the group, until the sender of
    /// `engine` is gone.
    pub async fn register_when_up(
        self: Arc<Self>,
        mut engine: watch::Receiver<EngineState>,
        served: watch::Receiver<OwnerTable>,
        guards: Guards,
    ) {
        while engine
            .wait_for(|s| matches!(s, EngineState::Up(_)))
            .await
            .is_ok()
        {
            // Waited for while a change of owner is under way; none when the group is the engine's.
            if let Some(at_work) = guards.take(&served, GROUP, Duration::MAX).await {
                let relay = Arc::clone(&self);
                let done = tokio::task::spawn_blocking(move || {
                    let _at_work = at_work;
                    relay.register();
                });
                if let Err(e) = done.await {
                    log(format_args!(
                        "[browser-relay] auto registration failed: {e}"
                    ));
                }
            }
            if engine
                .wait_for(|s| !matches!(s, EngineState::Up(_)))
                .await
                .is_err()
            {
                return;
            }
        }
    }

    fn install_reply(&self, body: &[u8]) -> Outcome {
        let body: Value = match serde_json::from_slice(body) {
            Ok(Value::Null) => return internal_error(&"the body is null"),
            Ok(body) => body,
            Err(e) => return internal_error(&e),
        };
        let requested = body
            .get("extensionDir")
            .and_then(Value::as_str)
            .map(node_path::trim)
            .filter(|dir| !dir.is_empty());
        let load = body.get("loadIntoChrome") == Some(&Value::Bool(true));
        let _one = self
            .installing
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match self.install(self.policy(), requested, load) {
            Ok(done) => {
                let mut answer = json!({ "ok": done.ok, "data": done });
                if !done.ok {
                    answer["error"] = done.message.into();
                }
                Outcome::json(&answer)
            }
            Err(stop) => stop.outcome(),
        }
    }
}

impl Local for BrowserRelay {
    fn group(&self) -> &'static str {
        GROUP
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        match (asked.method, asked.path) {
            (_, "/api/browser-relay/status") => match self.status(self.policy()) {
                Ok(status) => Outcome::data(&status),
                Err(stop) => stop.outcome(),
            },
            ("POST", "/api/browser-relay/install") => self.install_reply(body),
            _ => Outcome::error(StatusCode::NOT_FOUND, "not found"),
        }
    }
}

/// `process.kill(pid, 0)` does not throw: the process exists and is one this user may signal.
#[cfg(unix)]
fn pid_alive(pid: i32) -> bool {
    rustix::process::Pid::from_raw(pid)
        .is_some_and(|pid| rustix::process::test_kill_process(pid).is_ok())
}

#[cfg(windows)]
fn pid_alive(pid: i32) -> bool {
    lucid_base::processes::pid_alive(i64::from(pid))
}

/// A failed system call, worded as Bun words it.
fn reason(e: &io::Error, call: &str) -> String {
    let Some(code) = err_code(e) else {
        return format!("{e}, {call}");
    };
    let text = e.to_string();
    let words = text.split(" (os error").next().unwrap_or_default();
    format!("{code}: {}, {call}", words.to_lowercase())
}

/// The text of a plain file of a normal size, `None` for any other and for one that cannot be read.
fn read_text(file: &str) -> Option<String> {
    let mut options = OpenOptions::new();
    options.read(true);
    // A pipe opens at once and is turned down below, instead of waiting for a writer.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(
        &mut options,
        rustix::fs::OFlags::NONBLOCK.bits().cast_signed(),
    );
    let file = options.open(file).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(READ_MAX + 1).read_to_end(&mut bytes).ok()?;
    u64::try_from(bytes.len())
        .is_ok_and(|n| n <= READ_MAX)
        .then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// A new file. What is at its name already, a link too, is removed and never written through.
fn create_new(path: &str, mode: u32) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, mode);
    #[cfg(not(unix))]
    let _ = mode;
    match options.open(path) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            fs::remove_file(path)?;
            options.open(path)
        }
        opened => opened,
    }
}

/// Writes a file atomically, making its folder. `mode` counts as the umask leaves it.
fn write_file(file: &str, text: &str, mode: u32) -> Result<(), String> {
    if let Some(folder) = Path::new(file).parent() {
        fs::create_dir_all(folder)
            .map_err(|e| reason(&e, &format!("mkdir '{}'", folder.display())))?;
    }
    let staged = format!("{file}.{}.tmp", std::process::id());
    let written = create_new(&staged, mode)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .map_err(|e| reason(&e, &format!("open '{staged}'")))
        .and_then(|()| {
            fs::rename(&staged, file)
                .map_err(|e| reason(&e, &format!("rename '{staged}' -> '{file}'")))
        });
    if written.is_err() {
        // Not there when it could not be made.
        let _ = fs::remove_file(&staged);
    }
    written
}

/// Can a file be made in `dir`, which is made if absent?
fn can_write(dir: &str) -> bool {
    let probe = Path::new(dir).join(format!(".lucid-write-probe-{}", std::process::id()));
    let probe = probe.to_string_lossy();
    fs::create_dir_all(dir).is_ok()
        && create_new(&probe, 0o666).is_ok()
        && fs::remove_file(&*probe).is_ok()
}

/// Chromium's id of an unpacked extension folder: the first 128 bits of the SHA-256 of the path's native bytes
/// (UTF-16LE on Windows, with an upper-case drive letter), as the letters a to p.
fn extension_id(path: &str, platform: &str) -> String {
    let hash = if platform == "win32" {
        let mut path = path.to_owned();
        if path.as_bytes().get(1) == Some(&b':')
            && let Some(drive) = path.get_mut(..1)
        {
            drive.make_ascii_uppercase();
        }
        let bytes: Vec<u8> = path.encode_utf16().flat_map(u16::to_le_bytes).collect();
        Sha256::digest(bytes)
    } else {
        Sha256::digest(path.as_bytes())
    };
    let letter = |digit: u8| char::from(b'a' + digit);
    hash.iter()
        .take(16)
        .flat_map(|b| [letter(b >> 4), letter(b & 15)])
        .collect()
}

/// The launcher the browser runs: omp's text for `command` + `browser-relay native-host`.
fn launcher_text(platform: &str, command: &[String]) -> String {
    let argv = command.iter().map(String::as_str).chain(HOST_ARGS);
    if platform != "win32" {
        let quoted: Vec<String> = argv
            .map(|a| format!("'{}'", a.replace('\'', r"'\''")))
            .collect();
        return format!("#!/bin/sh\nexec {}\n", quoted.join(" "));
    }
    let quoted: Vec<String> = argv
        .map(|a| format!("\"{}\"", a.replace('%', "%%")))
        .collect();
    format!(
        "@echo off\r\nsetlocal DisableDelayedExpansion\r\n{}\r\nexit /b %errorlevel%\r\n",
        quoted.join(" ")
    )
}

/// The manifest the browser reads, which admits exactly these extension ids.
fn manifest_text(launcher: &str, ids: Vec<String>) -> String {
    let origins: Vec<String> = BTreeSet::from_iter(ids)
        .into_iter()
        .map(|id| format!("chrome-extension://{id}/"))
        .collect();
    let manifest = json!({
        "name": HOST_NAME,
        "description": "omp browser native messaging host",
        "path": launcher,
        "type": "stdio",
        "allowed_origins": origins,
    });
    format!("{manifest:#}\n")
}

/// The default value of `reg query <key> /ve`, whose value name prints localized.
fn parse_reg_default(output: &str) -> Option<String> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^\s+(?:\([^)\r\n]*\)|<NO NAME>)\s+REG_SZ\s+(.+?)\s*$")
            .expect("valid pattern")
    });
    Some(LINE.captures(output)?.get(1)?.as_str().to_owned())
}

/// Splits the arguments of `exec 'a' 'b'` as omp's quoting writes them.
fn split_posix_argv(line: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut current: Option<String> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                let (quoted, rest) = chars.as_str().split_once('\'')?;
                current.get_or_insert_default().push_str(quoted);
                chars = rest.chars();
            }
            // A backslash at the very end stands for itself.
            '\\' => current
                .get_or_insert_default()
                .push(chars.next().unwrap_or('\\')),
            ' ' | '\t' => out.extend(current.take()),
            c => current.get_or_insert_default().push(c),
        }
    }
    out.extend(current);
    Some(out)
}

/// The argv a launcher of omp runs before `browser-relay native-host`; `None` for any other file.
fn parse_launcher(text: &str, platform: &str) -> Option<Vec<String>> {
    let mut argv = if platform == "win32" {
        let line = text.split('\n').find(|l| l.starts_with('"'))?;
        // Every second piece lies between two quotes; a last one has no closing quote.
        let pieces: Vec<&str> = line.split('"').collect();
        let closed = pieces.len().saturating_sub(1);
        pieces
            .iter()
            .take(closed)
            .skip(1)
            .step_by(2)
            .map(|a| a.replace("%%", "%"))
            .collect::<Vec<_>>()
    } else {
        let line = text
            .split(['\n', '\r', '\u{2028}', '\u{2029}'])
            .find_map(|l| l.strip_prefix("exec ").filter(|rest| !rest.is_empty()))?;
        split_posix_argv(line)?
    };
    let command = argv.len().checked_sub(HOST_ARGS.len()).filter(|n| *n > 0)?;
    (argv.get(command..)? == HOST_ARGS).then(|| {
        argv.truncate(command);
        argv
    })
}

struct Manifest {
    launcher: Option<String>,
    ids: Vec<String>,
}

/// The launcher and the admitted ids of a manifest; `None` when it is not one for this host.
fn parse_manifest(text: &str) -> Option<Manifest> {
    let manifest: Value = serde_json::from_str(text).ok()?;
    if manifest.get("name")?.as_str() != Some(HOST_NAME) {
        return None;
    }
    let id = |origin: &Value| {
        let rest = origin.as_str()?.strip_prefix("chrome-extension://")?;
        let id = rest.strip_suffix('/').unwrap_or(rest);
        (id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))).then(|| id.to_owned())
    };
    let origins = manifest.get("allowed_origins").and_then(Value::as_array);
    Some(Manifest {
        launcher: manifest
            .get("path")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
            .map(str::to_owned),
        ids: origins.into_iter().flatten().filter_map(id).collect(),
    })
}

/// Is a launcher's argv exactly LUCID's gated launcher? Paths compare normalized, on Windows without regard to case.
fn launcher_gated(argv: &[String], gated: Option<&[String]>, platform: &str) -> bool {
    let normal = |p: &String| {
        let p = node_path::normalize(platform, p);
        if platform == "win32" {
            p.to_lowercase()
        } else {
            p
        }
    };
    gated.is_some_and(|gated| {
        argv.len() == gated.len() && argv.iter().map(normal).eq(gated.iter().map(normal))
    })
}

/// The last six lines of what a program said, `None` when it said nothing.
fn last_lines(said: &str) -> Option<String> {
    let lines: Vec<&str> = node_path::trim(said)
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let text = lines.get(lines.len().saturating_sub(6)..)?.join("\n");
    (!text.is_empty()).then_some(text)
}
