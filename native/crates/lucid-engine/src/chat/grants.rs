// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Folders the user gives the contained agent for good (`desktop/sandbox_grants.ts` and its three routes in
//! `desktop/dev.ts`), Windows only.
//!
//! The agent's `sandbox_grant_dir` asks the user first; a yes is parked here, in memory, for one claim within five
//! minutes, and `/api/sandbox/grant` does nothing without it. The Security panel adds a folder only by the system's own
//! dialog and removes one. The saved list lives in the engine's data folder, which the contained agent is never given.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_base::exe_path::powershell_exe;
use lucid_base::native_dialog::{NativePickOpts, pick_folder_native};
use lucid_base::port_guard::iso_string;
use lucid_policy::incident_store::engine_data_root;
use lucid_policy::managed_config::managed_sandbox_folders_locked;
use lucid_policy::sandbox_control::refuse_grant_path;
use lucid_session::agent_turn::Folder;
use lucid_session::util::slice_utf16;
use lucid_workspace::agent_folder::real_path;
use serde_json::{Map, Value, json};

use super::beside::locked;
use super::launch::Launcher;
use crate::internal::{GateDecision, GateKind};
use crate::log::log;

/// A yes older than this is claimed by nobody.
const PENDING_MAX_AGE: Duration = Duration::from_mins(5);

/// Why no folder can be granted without a list to put it in.
const NO_STORE: &str =
    "folder grants need the desktop app's data folder (LUCID_DATA_ROOT outside ~/.omp)";
const MANAGED: &str = "your organization manages which folders the sandbox can reach";
const UNCONFIRMED: &str = "imported from the old list in ~/.omp, which the agent could edit; not used until you add the folder again";

/// Read, or read and write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Rx,
    Rw,
}

impl Mode {
    const fn word(self) -> &'static str {
        match self {
            Self::Rx => "rx",
            Self::Rw => "rw",
        }
    }

    pub(super) const fn of(folder: &Folder) -> Self {
        if folder.write { Self::Rw } else { Self::Rx }
    }
}

struct Pending {
    path: String,
    mode: Mode,
    at: Instant,
}

/// The one approval that waits for its claim, and the lock of the saved list.
#[derive(Default)]
pub(super) struct Grants {
    pending: Mutex<Option<Pending>>,
    list: Mutex<()>,
    imported: Once,
}

/// The key two Windows paths are compared under.
fn normalized(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

impl Grants {
    /// Parks the user's yes for `path`. Only the latest can be claimed.
    pub(super) fn approve(&self, path: &str, mode: Mode) {
        *locked(&self.pending) = Some(Pending {
            path: path.to_owned(),
            mode,
            at: Instant::now(),
        });
    }

    /// Takes the yes away, whether it fits or not: a claim that does not fit leaves none behind.
    fn claim(&self, path: &str, mode: Mode, now: Instant) -> Result<(), &'static str> {
        let pending = locked(&self.pending).take().ok_or("no pending approval")?;
        if now.saturating_duration_since(pending.at) > PENDING_MAX_AGE {
            return Err("the approval expired");
        }
        if normalized(&pending.path) != normalized(path) {
            return Err("path does not match the approval");
        }
        if pending.mode != mode {
            return Err("mode does not match the approval");
        }
        Ok(())
    }
}

/// The saved list: `LUCID_SANDBOX_GRANTS_FILE`, else in the engine's data folder; `None` without one.
fn file(env: &HashMap<String, String>, home: &Path) -> Option<PathBuf> {
    if let Some(named) = env
        .get("LUCID_SANDBOX_GRANTS_FILE")
        .filter(|v| !v.is_empty())
    {
        return Some(PathBuf::from(named));
    }
    let root = engine_data_root(
        env.get("LUCID_DATA_ROOT").map(String::as_str),
        home.to_str(),
    )?;
    Some(root.join("sandbox-grants.json"))
}

/// The rows of `file` that are whole; none when it cannot be read.
fn load(file: &Path) -> Vec<Value> {
    let text = fs::read(file).unwrap_or_default();
    let Ok(Value::Object(mut stored)) = serde_json::from_slice(&text) else {
        return Vec::new();
    };
    let Some(Value::Array(rows)) = stored.remove("grants") else {
        return Vec::new();
    };
    let whole = |g: &Value| {
        g.get("path").is_some_and(Value::is_string)
            && matches!(g.get("mode").and_then(Value::as_str), Some("rx" | "rw"))
            && g.get("grantedAt").is_some_and(Value::is_string)
            && g.get("reason").is_some_and(Value::is_string)
    };
    rows.into_iter().filter(whole).collect()
}

fn save(file: &Path, rows: &[Value]) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let text = serde_json::to_string_pretty(&json!({ "grants": rows }))?;
    lucid_base::atomic_file::write_atomic(file, text.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(file, fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn path_of(row: &Value) -> &str {
    row.get("path").and_then(Value::as_str).unwrap_or_default()
}

/// The list with `row` first, and no other row of its folder.
fn added(mut rows: Vec<Value>, row: Value) -> Vec<Value> {
    let key = normalized(path_of(&row));
    rows.retain(|g| normalized(path_of(g)) != key);
    rows.insert(0, row);
    rows
}

fn row(path: &str, mode: Mode, reason: &str) -> Value {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let ms = since.map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    json!({ "path": path, "mode": mode.word(), "grantedAt": iso_string(ms).unwrap_or_default(), "reason": reason })
}

/// A saved row's folder as a literal local path, or `None` when it is too broad or not literal.
fn literal(row: &Value, home: &str, data_root: Option<&str>) -> Option<String> {
    let path = path_of(row).replace('/', "\\");
    let path = path.trim_end_matches('\\');
    if refuse_grant_path(path, home, data_root).is_some() {
        return None;
    }
    // After `x:\`: no `.` or `..` segment, no empty one, no device, stream or wildcard sign.
    let rest = path.get(2..)?;
    let plain = rest
        .split('\\')
        .skip(1)
        .all(|s| !matches!(s, "" | "." | ".."));
    let signs = |c: char| c < ' ' || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|');
    (plain && !rest.contains(signs)).then(|| path.to_owned())
}

/// Once: the rows of the list of before, in `~/.omp`, which the agent could write, are listed as unconfirmed, never
/// used for a start, and that file is removed.
fn import_old(file: &Path, old: &Path, home: &str, data_root: Option<&str>) {
    if !old.exists() {
        return;
    }
    let mut rows = load(file);
    let mut seen: Vec<String> = rows.iter().map(|g| normalized(path_of(g))).collect();
    let candidates = load(old);
    let mut imported = 0;
    for candidate in &candidates {
        let Some(path) = literal(candidate, home, data_root) else {
            continue;
        };
        if seen.contains(&normalized(&path)) {
            continue;
        }
        seen.push(normalized(&path));
        let mode = match candidate.get("mode").and_then(Value::as_str) {
            Some("rw") => Mode::Rw,
            _ => Mode::Rx,
        };
        let mut new = row(&path, mode, UNCONFIRMED);
        new["unconfirmed"] = true.into();
        rows.push(new);
        imported += 1;
    }
    if imported > 0
        && let Err(e) = save(file, &rows)
    {
        // The old file stays, so the next start tries again.
        log(format_args!(
            "sandbox: the old folder grant list was not imported: {e}"
        ));
        return;
    }
    log(format_args!(
        "sandbox: imported {imported} of {} saved folder grants from ~/.omp as unconfirmed; add a folder again in Security to use it",
        candidates.len()
    ));
    if let Err(e) = fs::remove_file(old) {
        log(format_args!(
            "sandbox: the old folder grant list was not removed: {e}"
        ));
    }
}

/// The helper `lucid-appcontainer.exe` and what else the machine is asked.
pub(super) trait Machine {
    /// The helper's exit code and error output.
    fn helper(&self, args: &[&str]) -> (i32, String);
    /// The helper as administrator, behind the system's prompt. Whether it ran and ended well; only a check afterwards
    /// says what it did.
    fn elevated(&self, args: &[&str]) -> bool;
    /// `path` with every junction, link, short name and substituted drive resolved; `None` when it is not there.
    fn real_path(&self, path: &str) -> Option<String>;
}

struct ThisMachine<'a> {
    helper: PathBuf,
    env: &'a HashMap<String, String>,
}

impl Machine for ThisMachine<'_> {
    fn helper(&self, args: &[&str]) -> (i32, String) {
        match Command::new(&self.helper).args(args).output() {
            Ok(done) => (
                done.status.code().unwrap_or(3),
                String::from_utf8_lossy(&done.stderr).trim().to_owned(),
            ),
            Err(e) => (3, e.to_string()),
        }
    }

    fn elevated(&self, args: &[&str]) -> bool {
        let script = elevation(&self.helper.to_string_lossy(), args);
        Command::new(powershell_exe(self.env))
            .args(["-NoProfile", "-Command", &script])
            .output()
            .is_ok_and(|done| done.status.success())
    }

    fn real_path(&self, path: &str) -> Option<String> {
        Path::new(path).exists().then(|| real_path(path).ok())?
    }
}

/// The PowerShell line that starts the helper as administrator. `Start-Process` joins its arguments with spaces and
/// quotes none, so each is quoted for the command line the helper reads: a folder with a space stays one folder.
fn elevation(helper: &str, args: &[&str]) -> String {
    let quoted = |a: &str| format!("'{}'", a.replace('\'', "''"));
    let argument = |a: &&str| {
        // Backslashes before the closing quote are doubled, or they would hide it.
        let end = a.len() - a.trim_end_matches('\\').len();
        quoted(&format!("\"{a}{}\"", "\\".repeat(end)))
    };
    let list: Vec<String> = args.iter().map(argument).collect();
    format!(
        "$p = Start-Process -FilePath {} -ArgumentList {} -Verb RunAs -Wait -PassThru; exit $p.ExitCode",
        quoted(helper),
        list.join(",")
    )
}

/// What an elevated retry that did not help says.
fn elevated_failed(how: &str, code: i32, said: &str) -> String {
    let why = if said.is_empty() {
        format!("exit {code}")
    } else {
        said.to_owned()
    };
    format!("elevated retry {how} · {why}")
}

const NO_EFFECT: &str = "did not take effect";
const NOT_RUN: &str = "was refused";

fn failed(code: i32, said: String) -> String {
    if said.is_empty() {
        format!("helper exit {code}")
    } else {
        said
    }
}

/// Puts the sandbox's right on `path`. `Ok` and `Err` are what is said about it.
fn apply(
    machine: &dyn Machine,
    mode: Mode,
    path: &str,
    home: &str,
    data_root: Option<&str>,
) -> Result<String, String> {
    // Every caller gets the same breadth check, and a junction, link, short name or substituted drive cannot carry the
    // right to a folder the path does not name.
    if let Some(refused) = refuse_grant_path(path, home, data_root) {
        return Err(refused);
    }
    let real = machine
        .real_path(path)
        .ok_or("the directory is unavailable")?;
    if normalized(&real) != normalized(path) {
        return Err("choose the resolved local directory directly".into());
    }
    // A grant adds rights. It cannot take write away.
    if mode == Mode::Rx && machine.helper(&["--verify-grant", "rw", path]).0 == 0 {
        return Err("Revoke the existing read-write grant before adding read-only access.".into());
    }
    let args = ["--apply-acl", mode.word(), path];
    let (code, said) = machine.helper(&args);
    if code == 0 {
        return Ok(format!("acl grant {} applied", mode.word()));
    }
    if said.contains("err=5") {
        if !machine.elevated(&args) {
            return Err(elevated_failed(NOT_RUN, code, &said));
        }
        if machine.helper(&["--verify-grant", mode.word(), path]).0 == 0 {
            return Ok(format!("acl grant {} applied (elevated)", mode.word()));
        }
        return Err(elevated_failed(NO_EFFECT, code, &said));
    }
    Err(failed(code, said))
}

/// Takes every right of the sandbox off `path`.
fn revoke(machine: &dyn Machine, path: &str) -> Result<String, String> {
    let (code, said) = machine.helper(&["--revoke-acl", path]);
    if code == 0 {
        return Ok("acl revoked".into());
    }
    if said.contains("err=5") {
        if !machine.elevated(&["--revoke-acl", path]) {
            return Err(elevated_failed(NOT_RUN, code, &said));
        }
        if machine.helper(&["--check-acl", path]).0 != 0 {
            return Ok("acl revoked (elevated)".into());
        }
        return Err(elevated_failed(NO_EFFECT, code, &said));
    }
    Err(failed(code, said))
}

const fn decided<T, E>(done: &Result<T, E>) -> &'static str {
    if done.is_ok() { "allow" } else { "block" }
}

/// What one of the three routes needs of this computer.
struct Here<'a> {
    launcher: &'a Launcher,
    grants: &'a Grants,
    home: String,
    data_root: Option<String>,
    file: Option<PathBuf>,
}

impl<'a> Here<'a> {
    fn of(launcher: &'a Launcher) -> Self {
        let (env, home) = (launcher.env(), launcher.home());
        let data_root = engine_data_root(
            env.get("LUCID_DATA_ROOT").map(String::as_str),
            home.to_str(),
        );
        let here = Self {
            launcher,
            grants: launcher.grants(),
            home: home.to_string_lossy().into_owned(),
            data_root: data_root.map(|r| r.to_string_lossy().into_owned()),
            file: file(env, home),
        };
        here.import_old();
        here
    }

    fn import_old(&self) {
        let named = self
            .launcher
            .env()
            .contains_key("LUCID_SANDBOX_GRANTS_FILE");
        let Some(file) = self.file.as_ref().filter(|_| !named) else {
            return;
        };
        self.grants.imported.call_once(|| {
            let _list = locked(&self.grants.list);
            let old = self.launcher.home().join(".omp/lucid-sandbox-grants.json");
            import_old(file, &old, &self.home, self.data_root.as_deref());
        });
    }

    fn helper(&self) -> PathBuf {
        self.launcher.repo_root().join("bin/lucid-appcontainer.exe")
    }

    fn machine(&self) -> ThisMachine<'a> {
        ThisMachine {
            helper: self.helper(),
            env: self.launcher.env(),
        }
    }

    fn managed(&self) -> bool {
        managed_sandbox_folders_locked(self.launcher.policy().policy.config())
    }

    fn save_added(&self, file: &Path, path: &str, mode: Mode, reason: &str) -> io::Result<()> {
        let _list = locked(&self.grants.list);
        save(file, &added(load(file), row(path, mode, reason)))
    }

    fn audit(&self, kind: GateKind, decision: &'static str, tool: &str, reason: &str) {
        let decision = GateDecision {
            kind,
            decision,
            severity: "medium",
            tool: tool.to_owned(),
            tier: None,
            reason: slice_utf16(reason, 200).to_owned(),
            session_id: None,
            why: None,
        };
        let calls = self.launcher.calls().clone();
        self.launcher.runtime().spawn(async move {
            if let Err(e) = calls.record_decision(&decision).await {
                log(format_args!(
                    "chat: a folder grant is not in the audit: {e}"
                ));
            }
        });
    }

    /// `POST /api/sandbox/grant`: the agent's claim of the user's yes. Every outcome is an answer it can read.
    fn grant(&self, body: &Map<String, Value>) -> Value {
        let word = |key: &str| body.get(key).and_then(Value::as_str).unwrap_or_default();
        let path = word("path").trim();
        let mode = if word("mode") == "read-write" {
            Mode::Rw
        } else {
            Mode::Rx
        };
        let reason = slice_utf16(word("reason"), 200);
        match self.claimed(path, mode, reason) {
            Ok(detail) => {
                let access = if mode == Mode::Rw {
                    "read-write"
                } else {
                    "read-only"
                };
                log(format_args!(
                    "sandbox grant: granted {} on {path}",
                    mode.word()
                ));
                json!({ "granted": true, "detail": format!("granted {access} access to {path} until revoked in Security ({detail}). Restart affected MXC agents to use it.") })
            }
            Err(why) => {
                let shown = if path.is_empty() { "(no path)" } else { path };
                log(format_args!(
                    "sandbox grant: refused: {why} · {} {shown}",
                    mode.word()
                ));
                json!({ "granted": false, "detail": why })
            }
        }
    }

    fn claimed(&self, path: &str, mode: Mode, reason: &str) -> Result<String, String> {
        if !cfg!(windows) {
            return Err("directory grants are Windows-only (AppContainer ACEs)".into());
        }
        if !self.helper().exists() {
            return Err("the bundled lucid-appcontainer helper is missing".into());
        }
        // No right on a folder without a row that the panel lists and removes.
        let file = self.file.as_ref().ok_or(NO_STORE)?;
        if let Some(refused) = refuse_grant_path(path, &self.home, self.data_root.as_deref()) {
            return Err(refused);
        }
        if self.managed() {
            return Err(MANAGED.into());
        }
        self.grants
            .claim(path, mode, Instant::now())
            .map_err(|why| {
                format!("no matching user approval ({why}) - ask again so the user sees the dialog")
            })?;
        match fs::metadata(path) {
            Ok(found) if found.is_dir() => {}
            Ok(_) => return Err("not a directory".into()),
            Err(_) => return Err("folder is missing or inaccessible".into()),
        }
        let applied = apply(
            &self.machine(),
            mode,
            path,
            &self.home,
            self.data_root.as_deref(),
        );
        let said = match &applied {
            Ok(_) => "acl granted".to_owned(),
            Err(why) => format!("acl grant failed: {why}"),
        };
        let said = format!("{said} · {} {path}", mode.word());
        self.audit(
            GateKind::Folder,
            decided(&applied),
            "sandbox_grant_dir",
            &said,
        );
        let detail = applied.map_err(|why| format!("the ACL grant did not apply: {why}"))?;
        self.save_added(file, path, mode, reason)
            .map_err(|e| format!("the grant is applied and could not be saved: {e}"))?;
        Ok(detail)
    }

    /// `POST /api/security/sandbox-grant/add`: the path never comes from the caller. The system's own dialog asks the
    /// user, so nothing that holds a token can name the folder.
    fn add(&self, body: &Map<String, Value>) -> Value {
        let mode = match body.get("mode").and_then(Value::as_str) {
            Some("rw") => Mode::Rw,
            _ => Mode::Rx,
        };
        let no = |why: &str| json!({ "added": false, "detail": why });
        if !cfg!(windows) || !self.helper().exists() {
            return no("the Windows sandbox helper is not available on this host");
        }
        if self.managed() {
            return no(&format!("{MANAGED}; ask your administrator to add one"));
        }
        let Some(file) = self.file.as_ref() else {
            return no(NO_STORE);
        };
        let access = if mode == Mode::Rw {
            "read-write"
        } else {
            "read-only"
        };
        let picked = pick_folder_native(&NativePickOpts {
            title: Some(format!(
                "Give the LUCID sandbox {access} access to a folder"
            )),
            button_label: Some(format!("Allow {access}")),
            helper_fallback: Some(self.helper().to_string_lossy().into_owned()),
        });
        if !picked.supported {
            let why = picked.reason.as_deref().unwrap_or("unknown cause");
            return no(&format!("no folder dialog could open: {why}"));
        }
        let Some(path) = picked.path.filter(|p| !p.is_empty()) else {
            return json!({ "added": false, "cancelled": true, "detail": "cancelled" });
        };
        if let Some(refused) = refuse_grant_path(&path, &self.home, self.data_root.as_deref()) {
            return no(&refused);
        }
        let applied = apply(
            &self.machine(),
            mode,
            &path,
            &self.home,
            self.data_root.as_deref(),
        );
        let said = match &applied {
            Ok(_) => "acl granted by the user".to_owned(),
            Err(why) => format!("acl grant failed: {why}"),
        };
        let said = format!("{said} · {} {path}", mode.word());
        self.audit(GateKind::Folder, decided(&applied), "sandbox_panel", &said);
        if let Err(why) = applied {
            return no(&format!("the permission did not apply: {why}"));
        }
        if let Err(e) = self.save_added(file, &path, mode, "added by you in the Security panel") {
            return no(&format!(
                "the permission is applied and could not be saved: {e}"
            ));
        }
        log(format_args!(
            "sandbox grant: user added {} on {path}",
            mode.word()
        ));
        let access = if mode == Mode::Rw {
            "Read-write"
        } else {
            "Read-only"
        };
        json!({ "added": true, "path": path, "detail": format!("{access} access saved for {path}. Restart affected MXC agents to use it.") })
    }

    /// `POST /api/security/sandbox-grant/revoke`. A row leaves the list only when the right is gone: one that stayed
    /// while the list forgot it would be access that nobody sees.
    fn revoke(&self, body: &Map<String, Value>) -> Value {
        let path = body
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if path.is_empty() {
            return json!({ "revoked": false, "detail": "no path" });
        }
        if !cfg!(windows) || !self.helper().exists() {
            return json!({ "revoked": false, "detail": "the bundled lucid-appcontainer helper is missing - cannot remove the ACE" });
        }
        let mut removed = revoke(&self.machine(), path);
        if removed.is_ok()
            && let Some(file) = &self.file
        {
            let _list = locked(&self.grants.list);
            let key = normalized(path);
            let mut rows = load(file);
            rows.retain(|g| normalized(path_of(g)) != key);
            if let Err(e) = save(file, &rows) {
                removed = Err(format!(
                    "the ACE is removed and the list could not be saved: {e}"
                ));
            }
        }
        let decision = decided(&removed);
        let (said, detail) = match removed {
            Ok(detail) => ("acl revoked".to_owned(), detail),
            Err(why) => (format!("revoke failed: {why}"), why),
        };
        self.audit(
            GateKind::FolderRevoke,
            decision,
            "sandbox_grant_dir",
            &format!("{said} · {path}"),
        );
        log(format_args!("sandbox grant: {said} · {path}"));
        json!({ "revoked": decision == "allow", "detail": detail })
    }
}

/// Which of the three routes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    Grant,
    Add,
    Revoke,
}

impl Route {
    pub(super) fn of(path: &str) -> Option<Self> {
        match path {
            "/api/sandbox/grant" => Some(Self::Grant),
            "/api/security/sandbox-grant/add" => Some(Self::Add),
            "/api/security/sandbox-grant/revoke" => Some(Self::Revoke),
            _ => None,
        }
    }
}

/// Takes the list of before over, once: the start of the chat's agent does, as the TypeScript engine did at its own
/// start, so that the panel lists what is in it.
pub(super) fn import_old_list(launcher: &Launcher) {
    let _here = Here::of(launcher);
}

/// The `data` of the answer to `route`. Blocks: the dialog and the system's prompt wait for the user.
pub(super) fn answer(launcher: &Launcher, route: Route, body: &[u8]) -> Value {
    let body = match serde_json::from_slice(body) {
        Ok(Value::Object(body)) => body,
        _ => Map::new(),
    };
    let here = Here::of(launcher);
    match route {
        Route::Grant => here.grant(&body),
        Route::Add => here.add(&body),
        Route::Revoke => here.revoke(&body),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    const HOME: &str = r"C:\Users\dev";

    #[test]
    fn a_yes_is_claimed_once_for_the_same_folder_and_mode_in_time() {
        let grants = Grants::default();
        let now = Instant::now();
        assert_eq!(
            grants.claim(r"D:\data", Mode::Rx, now),
            Err("no pending approval")
        );
        grants.approve(r"D:\Data\", Mode::Rw);
        assert_eq!(grants.claim("d:/data", Mode::Rw, now), Ok(()));
        assert_eq!(
            grants.claim(r"D:\data", Mode::Rw, now),
            Err("no pending approval")
        );
        // A claim that does not fit takes the yes with it.
        grants.approve(r"D:\data", Mode::Rx);
        assert_eq!(
            grants.claim(r"D:\data", Mode::Rw, now),
            Err("mode does not match the approval")
        );
        assert_eq!(
            grants.claim(r"D:\data", Mode::Rx, now),
            Err("no pending approval")
        );
        grants.approve(r"D:\data", Mode::Rx);
        assert_eq!(
            grants.claim(r"D:\data\sub", Mode::Rx, now),
            Err("path does not match the approval")
        );
        grants.approve(r"D:\data", Mode::Rx);
        let late = Instant::now() + PENDING_MAX_AGE + Duration::from_secs(1);
        assert_eq!(
            grants.claim(r"D:\data", Mode::Rx, late),
            Err("the approval expired")
        );
    }

    #[test]
    fn a_saved_row_is_taken_only_as_a_literal_local_folder() {
        let of = |path: &str| {
            literal(
                &json!({ "path": path }),
                HOME,
                Some(r"C:\Users\dev\AppData\LUCID"),
            )
        };
        assert_eq!(of("D:/data/x/"), Some(r"D:\data\x".into()));
        for bad in [
            r"\\server\share",
            r"D:",
            r"D:\",
            HOME,
            r"C:\Users",
            r"C:\Windows\Temp",
            r"C:\Users\dev\AppData\LUCID\x",
            r"D:\data\..\other",
            r"D:\data\.",
            r"D:\data\\x",
            r"D:\data:stream",
            r"D:\da*ta",
            "D:\\da\u{1}ta",
            r"relative\x",
        ] {
            assert_eq!(of(bad), None, "{bad}");
        }
    }

    /// The helper of a test: what it answers to each call, in order, and what it was asked.
    struct Fake {
        answers: RefCell<Vec<(i32, &'static str)>>,
        asked: RefCell<Vec<String>>,
        elevates: bool,
        real: Option<&'static str>,
    }

    impl Fake {
        fn new(answers: &[(i32, &'static str)], real: Option<&'static str>) -> Self {
            Self {
                answers: RefCell::new(answers.to_vec()),
                asked: RefCell::default(),
                elevates: false,
                real,
            }
        }

        /// The user says yes to the system's prompt.
        fn elevating(mut self) -> Self {
            self.elevates = true;
            self
        }

        fn asked(&self) -> String {
            self.asked.borrow().join("; ")
        }
    }

    impl Machine for Fake {
        fn helper(&self, args: &[&str]) -> (i32, String) {
            self.asked.borrow_mut().push(args.join(" "));
            let (code, said) = self.answers.borrow_mut().remove(0);
            (code, said.to_owned())
        }

        fn elevated(&self, args: &[&str]) -> bool {
            self.asked
                .borrow_mut()
                .push(format!("elevated {}", args.join(" ")));
            self.elevates
        }

        fn real_path(&self, _path: &str) -> Option<String> {
            self.real.map(str::to_owned)
        }
    }

    #[test]
    fn a_right_goes_only_on_the_folder_that_is_named() {
        let path = r"D:\data\My Files";
        let put = |fake: &Fake, mode| apply(fake, mode, path, HOME, None);
        let elsewhere = Fake::new(&[], Some(r"D:\other"));
        assert_eq!(
            put(&elsewhere, Mode::Rw),
            Err("choose the resolved local directory directly".into())
        );
        let gone = Fake::new(&[], None);
        assert_eq!(
            put(&gone, Mode::Rw),
            Err("the directory is unavailable".into())
        );
        assert_eq!(
            format!("{}{}", elsewhere.asked(), gone.asked()),
            "",
            "no right was touched"
        );

        let writes = Fake::new(&[(0, "")], Some(r"d:\DATA\my files"));
        assert!(
            put(&writes, Mode::Rx)
                .unwrap_err()
                .starts_with("Revoke the existing read-write grant")
        );
        let denied = Fake::new(&[(1, ""), (3, "err=5"), (0, "")], Some(path)).elevating();
        assert_eq!(
            put(&denied, Mode::Rx),
            Ok("acl grant rx applied (elevated)".into())
        );
        assert_eq!(
            denied.asked(),
            r"--verify-grant rw D:\data\My Files; --apply-acl rx D:\data\My Files; elevated --apply-acl rx D:\data\My Files; --verify-grant rx D:\data\My Files"
        );
        let refused = Fake::new(&[(3, "err=5")], Some(path));
        assert_eq!(
            put(&refused, Mode::Rw),
            Err("elevated retry was refused · err=5".into())
        );
        let unproven = Fake::new(&[(3, "err=5"), (1, "")], Some(path)).elevating();
        assert_eq!(
            put(&unproven, Mode::Rw),
            Err("elevated retry did not take effect · err=5".into())
        );
        assert_eq!(
            put(&Fake::new(&[(2, "")], Some(path)), Mode::Rw),
            Err("helper exit 2".into())
        );

        let still = Fake::new(&[(3, "err=5"), (0, "")], None).elevating();
        assert_eq!(
            revoke(&still, path),
            Err("elevated retry did not take effect · err=5".into())
        );
        let gone = Fake::new(&[(3, "err=5"), (1, "")], None).elevating();
        assert_eq!(revoke(&gone, path), Ok("acl revoked (elevated)".into()));
    }

    #[test]
    fn a_folder_with_a_space_stays_one_argument_of_the_elevated_helper() {
        let line = elevation(
            r"C:\LUCID\bin\lucid-appcontainer.exe",
            &["--apply-acl", "rw", r"D:\It's my\"],
        );
        assert_eq!(
            line,
            r#"$p = Start-Process -FilePath 'C:\LUCID\bin\lucid-appcontainer.exe' -ArgumentList '"--apply-acl"','"rw"','"D:\It''s my\\"' -Verb RunAs -Wait -PassThru; exit $p.ExitCode"#
        );
    }

    #[test]
    fn the_list_keeps_one_row_a_folder_and_the_old_one_is_listed_and_not_trusted() {
        let root = std::env::temp_dir().join(format!("lucid-grants-test-{}", std::process::id()));
        let (new, old) = (root.join("new.json"), root.join("old.json"));
        save(&new, &added(Vec::new(), row(r"D:\data", Mode::Rw, "first"))).unwrap();
        save(
            &new,
            &added(load(&new), row("d:/data/", Mode::Rx, "second")),
        )
        .unwrap();
        let rows = load(&new);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["reason"], "second");
        fs::write(&old, r#"{"pending":{"path":"D:\\x"},"grants":[{"path":"D:\\data","mode":"rw","grantedAt":"x","reason":"y"},{"path":"E:\\more","mode":"rw","grantedAt":"x","reason":"y"},{"path":"E:\\","mode":"rw","grantedAt":"x","reason":"y"},{"path":7}]}"#).unwrap();
        import_old(&new, &old, HOME, None);
        let rows = load(&new);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (rows[1]["path"].as_str(), rows[1]["unconfirmed"].as_bool()),
            (Some(r"E:\more"), Some(true))
        );
        assert!(!old.exists());
        assert!(!fs::read_to_string(&new).unwrap().contains("pending"));
        fs::remove_dir_all(root).unwrap();
    }
}
