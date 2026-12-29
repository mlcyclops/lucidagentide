// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Port of desktop/agent_folder.test.ts (`ts_`), plus characterization tests (`char_`). The three TS
// tests of `rekeySessions` and `relocateLaneLedger` belong to modules that are not ported.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
#![expect(clippy::unwrap_used, reason = "test helpers")]
#![cfg_attr(
    unix,
    expect(
        clippy::field_reassign_with_default,
        reason = "a test host sets the one thing its case is about"
    )
)]
mod common;

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
#[cfg(unix)]
use std::time::SystemTime;
use std::time::{Duration, UNIX_EPOCH};

use common::Tmp;
use lucid_workspace::agent_folder::*;
#[cfg(unix)]
use lucid_workspace::path_rules::PathRules;
use lucid_workspace::path_rules::PathRules::{Posix, Windows};

fn s(p: &Path) -> String {
    p.to_str().unwrap().to_owned()
}
fn fwd(p: &str) -> String {
    p.replace('\\', "/")
}
fn join(root: &str, rel: &str) -> String {
    let mut p = PathBuf::from(root);
    p.extend(rel.split('/'));
    s(&p)
}
fn put(root: &str, rel: &str, bytes: impl AsRef<[u8]>) {
    let abs = PathBuf::from(join(root, rel));
    fs::create_dir_all(abs.parent().unwrap()).unwrap();
    fs::write(abs, bytes).unwrap();
}
fn read(root: &str, rel: &str) -> String {
    fs::read_to_string(join(root, rel)).unwrap()
}
fn exists(p: &str) -> bool {
    Path::new(p).exists()
}
fn tmp() -> Tmp {
    Tmp::new("agent-folder")
}
fn git(cwd: &str, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.email=t@t", "-c", "user.name=t"])
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}
/// A system error with a code, as the engine gets them (`EACCES`, Windows `EPERM`).
fn denied() -> io::Error {
    io::Error::from_raw_os_error(if cfg!(windows) { 5 } else { 13 })
}

#[derive(Debug, Clone, PartialEq)]
struct Job {
    id: String,
    cwd: String,
    name: String,
    lane_id: Option<String>,
}
impl FolderJob for Job {
    fn cwd(&self) -> &str {
        &self.cwd
    }
    fn move_to(&mut self, cwd: String) {
        self.cwd = cwd;
        self.lane_id = None;
    }
}
fn job(id: &str, cwd: &str, name: &str, lane: Option<&str>) -> Job {
    Job {
        id: id.to_owned(),
        cwd: cwd.to_owned(),
        name: name.to_owned(),
        lane_id: lane.map(str::to_owned),
    }
}

type Hook = Box<dyn Fn() + Send + Sync>;
type JournalHook = Box<dyn Fn(Option<&FolderJournal>) + Send + Sync>;
type Lanes = Box<dyn Fn() -> io::Result<Vec<FolderLane>> + Send + Sync>;
type Rename = Box<dyn Fn(&Path, &Path) -> io::Result<()> + Send + Sync>;

#[derive(Default)]
struct Seen {
    settings: FolderState,
    jobs: Vec<Job>,
    journal: Option<FolderJournal>,
    phases: Vec<String>,
    audits: Vec<(bool, String)>,
    /// What the session map made of the probe folder.
    mapped: Vec<Option<String>>,
    holds: usize,
    restarts: usize,
}

/// How an answer the engine asks for comes out.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Hold {
    #[default]
    Runs,
    /// The exit cannot be confirmed.
    Fails,
    /// Says yes and runs nothing.
    Forgets,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    BusyUnknown,
    FolderUnknown,
    SettingsUnreadable,
    StateWrite,
    /// The settings and jobs are written and the write is not confirmed.
    StateUnconfirmed,
    JournalUnreadable,
    JournalWrite,
    NoPlaces,
}

/// The engine's edges, in memory: settings, jobs, journal and audit are plain values; Main works in
/// the saved workspace.
#[derive(Default)]
struct Fake {
    seen: Mutex<Seen>,
    lanes: Option<Lanes>,
    busy: Option<String>,
    /// What the machine's folders are, when not the host's.
    places: Option<Places>,
    /// The questions and writes that fail.
    faults: Vec<Fault>,
    hold: Hold,
    rename: Option<Rename>,
    on_journal: Option<JournalHook>,
    on_sessions: Option<Hook>,
    map_probe: String,
}

impl Fake {
    fn has(&self, fault: Fault) -> bool {
        self.faults.contains(&fault)
    }
    fn seen(&self) -> std::sync::MutexGuard<'_, Seen> {
        self.seen.lock().unwrap()
    }
    /// The settings and jobs, with Main working in `workspace`.
    fn main_in(self, workspace: &str) -> Self {
        self.seen().settings.workspace = Some(workspace.to_owned());
        self
    }
    fn jobs(self, jobs: Vec<Job>) -> Self {
        self.seen().jobs = jobs;
        self
    }
    fn journal(self, journal: FolderJournal) -> Self {
        self.seen().journal = Some(journal);
        self
    }
}

impl FolderHost for Fake {
    type Job = Job;
    fn places(&self) -> Option<Places> {
        if self.has(Fault::NoPlaces) {
            None
        } else {
            self.places.clone().or_else(host_places)
        }
    }
    fn lanes(&self) -> io::Result<Vec<FolderLane>> {
        self.lanes.as_ref().map_or_else(|| Ok(Vec::new()), |f| f())
    }
    fn main_folder(&self) -> io::Result<String> {
        if self.has(Fault::FolderUnknown) {
            return Err(denied());
        }
        let nowhere = || s(&std::env::temp_dir().join("lucid-agent-folder-nowhere"));
        Ok(self
            .seen()
            .settings
            .workspace
            .clone()
            .unwrap_or_else(nowhere))
    }
    fn main_busy(&self) -> io::Result<Option<String>> {
        if self.has(Fault::BusyUnknown) {
            return Err(denied());
        }
        Ok(self.busy.clone())
    }
    fn lock(&self) -> io::Result<Option<FolderLock>> {
        // Nobody else is there: any open file will do.
        fs::File::open(std::env::current_exe()?).map(|f| Some(f.into()))
    }
    fn hold_main(&self, work: &mut dyn FnMut()) -> io::Result<()> {
        self.seen().holds += 1;
        match self.hold {
            Hold::Runs => work(),
            Hold::Fails => return Err(denied()),
            Hold::Forgets => {}
        }
        Ok(())
    }
    fn restart_main(&self) {
        self.seen().restarts += 1;
    }
    fn load_settings(&self) -> io::Result<FolderState> {
        if self.has(Fault::SettingsUnreadable) {
            return Err(denied());
        }
        Ok(self.seen().settings.clone())
    }
    fn update_state(
        &self,
        change: &mut dyn FnMut(&mut FolderState, &mut Vec<Job>),
    ) -> Result<(), SaveError> {
        if self.has(Fault::SettingsUnreadable) || self.has(Fault::StateWrite) {
            return Err(SaveError::NotStored(denied()));
        }
        let mut seen = self.seen();
        let Seen { settings, jobs, .. } = &mut *seen;
        change(settings, jobs);
        if self.has(Fault::StateUnconfirmed) {
            return Err(SaveError::Unconfirmed(denied()));
        }
        Ok(())
    }
    fn rekey_sessions(&self, map: &dyn Fn(&str) -> Option<String>) -> io::Result<usize> {
        let mapped = map(&self.map_probe);
        self.seen().mapped.push(mapped);
        if let Some(f) = &self.on_sessions {
            f();
        }
        Ok(0)
    }
    fn relocate_ledger(&self, _map: &dyn Fn(&str) -> Option<String>) -> io::Result<()> {
        Ok(())
    }
    fn read_journal(&self) -> io::Result<Option<FolderJournal>> {
        if self.has(Fault::JournalUnreadable) {
            return Err(denied());
        }
        Ok(self.seen().journal.clone())
    }
    fn write_journal(&self, journal: Option<&FolderJournal>) -> io::Result<()> {
        if self.has(Fault::JournalWrite) {
            return Err(denied());
        }
        {
            let mut seen = self.seen();
            seen.journal = journal.cloned();
            let phase = journal.map_or("clear", |j| j.phase.as_str());
            seen.phases.push(phase.to_owned());
        }
        if let Some(f) = &self.on_journal {
            f(journal);
        }
        Ok(())
    }
    fn audit(&self, event: &FolderAudit) {
        self.seen().audits.push((event.ok, event.reason.clone()));
    }
    fn job_folders(&self) -> io::Result<Vec<String>> {
        if self.has(Fault::SettingsUnreadable) {
            return Err(denied());
        }
        Ok(self.seen().jobs.iter().map(|j| j.cwd.clone()).collect())
    }
    fn set_journal_aside(&self) -> io::Result<()> {
        self.seen().phases.push("aside".to_owned());
        Ok(())
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.rename
            .as_ref()
            .map_or_else(|| fs::rename(from, to), |f| f(from, to))
    }
}

/// The new folder is on another volume; what LUCID renames beside a folder is not.
fn across_volumes() -> Rename {
    Box::new(|from, to| {
        if [from, to].iter().any(|p| s(p).contains(".lucid-")) {
            return fs::rename(from, to);
        }
        Err(io::Error::from(io::ErrorKind::CrossesDevices))
    })
}

fn req(from: &str, to: &str, mode: FolderMode) -> FolderChangeRequest {
    FolderChangeRequest {
        from: from.to_owned(),
        to: to.to_owned(),
        mode,
        rewrite: true,
    }
}

fn run(from: &str, to: &str, mode: FolderMode, host: &Fake) -> Result<FolderChangeView, String> {
    FolderChanges::default()
        .run(&req(from, to, mode), host)
        .map_err(|e| e.to_string())
}

fn check(from: &str, to: &str, mode: FolderMode) -> Option<String> {
    check_folder_change(&req(from, to, mode), host_places().as_ref())
}

/// This host's places. On macOS the temp folder is under `/var`, a link into `/private`, and a
/// folder named by its real path there is refused as written (as by the TypeScript). The tests name
/// their temp folders by real path, so `/private` is left out; what it holds that is not the temp
/// folder is still reached through `/var` and `/etc` with links resolved.
fn host_places() -> Option<Places> {
    let mut places = Places::host()?;
    if cfg!(target_os = "macos") {
        places.protect.retain(|p| p != "/private");
    }
    Some(places)
}

fn matches(got: Option<String>, part: &str) {
    let got = got.unwrap_or_default();
    assert!(got.contains(part), "{got:?} does not mention {part:?}");
}

// ── path spellings and the segment boundary ───────────────────────────────

fn work_app() -> Vec<Spelling> {
    path_spellings(r"C:\work\app", r"D:\agents\app", r"C:\Users\me", Windows)
}

#[test]
fn ts_agent_folder_native_forward_slash_and_json_escaped_spellings_each_keep_their_spelling() {
    let text = [
        r"cd C:\work\app\src",
        "See C:/work/app/docs.",
        r#"{"cwd": "C:\\work\\app"}"#,
        "file:///C:/work/app/README.md",
    ]
    .join("\n");
    let want = [
        r"cd D:\agents\app\src",
        "See D:/agents/app/docs.",
        r#"{"cwd": "D:\\agents\\app"}"#,
        "file:///D:/agents/app/README.md",
    ]
    .join("\n");
    assert_eq!(repoint_text(&text, &work_app(), Windows), want);
}

#[test]
fn ts_agent_folder_a_sibling_that_only_starts_with_the_same_name_is_never_touched() {
    let text = r"C:/work/app2 and C:\work\app.old and C:/work/app-legacy stay; C:/work/app. moves.";
    assert_eq!(
        repoint_text(text, &work_app(), Windows),
        r"C:/work/app2 and C:\work\app.old and C:/work/app-legacy stay; D:/agents/app. moves."
    );
}

#[test]
fn ts_agent_folder_windows_paths_match_in_any_case_and_keep_the_new_folders_spelling() {
    assert_eq!(
        repoint_text(r"c:\WORK\App\x", &work_app(), Windows),
        r"D:\agents\app\x"
    );
}

#[test]
fn ts_agent_folder_a_home_relative_spelling_and_a_percent_20_file_url_follow_too() {
    let h = path_spellings("/home/me/My App", "/home/me/apps/My App", "/home/me", Posix);
    assert_eq!(
        repoint_text(
            "open ~/My App/notes and file:///home/me/My%20App/a.md",
            &h,
            Posix
        ),
        "open ~/apps/My App/notes and file:///home/me/apps/My%20App/a.md"
    );
}

#[test]
fn ts_agent_folder_posix_paths_are_case_sensitive() {
    let p = path_spellings("/srv/app", "/srv/new", "/home/me", Posix);
    assert_eq!(
        repoint_text("/srv/app/x /SRV/app/x", &p, Posix),
        "/srv/new/x /SRV/app/x"
    );
}

#[test]
fn ts_agent_folder_a_unc_folder_keeps_its_leading_double_separator_to_a_drive_and_back() {
    let to_drive = path_spellings(
        r"\\FastNas\Data\app",
        r"D:\agents\app",
        r"C:\Users\me",
        Windows,
    );
    assert_eq!(
        repoint_text(
            r#"cd \\FastNas\Data\app\src; //FastNas/Data/app/docs; {"p":"\\\\FastNas\\Data\\app"}"#,
            &to_drive,
            Windows
        ),
        r#"cd D:\agents\app\src; D:/agents/app/docs; {"p":"D:\\agents\\app"}"#
    );
    let to_unc = path_spellings(
        r"D:\agents\app",
        r"\\FastNas\Data\app",
        r"C:\Users\me",
        Windows,
    );
    assert_eq!(
        repoint_text(
            r"cd D:\agents\app\src and D:/agents/app/docs",
            &to_unc,
            Windows
        ),
        r"cd \\FastNas\Data\app\src and //FastNas/Data/app/docs"
    );
}

#[test]
fn ts_agent_folder_a_shallow_posix_folder_is_not_rewritten_inside_relative_or_home_paths() {
    let p = path_spellings("/app", "/srv/new", "/home/me", Posix);
    assert_eq!(
        repoint_text(
            "cd /app/x; ./app/y ../app/z ~/app ${HOME}/app %X%/app; file:///app/a",
            &p,
            Posix
        ),
        "cd /srv/new/x; ./app/y ../app/z ~/app ${HOME}/app %X%/app; file:///srv/new/a"
    );
}

#[test]
fn ts_agent_folder_the_segment_boundary_holds_in_any_script() {
    let p = path_spellings("/srv/caf", "/srv/new", "/home/me", Posix);
    assert_eq!(
        repoint_text("/srv/café and /srv/caf/x and /srv/caf.", &p, Posix),
        "/srv/café and /srv/new/x and /srv/new."
    );
}

// ── the Agent's own files ─────────────────────────────────────────────────

#[test]
fn ts_agent_folder_instruction_files_anywhere_and_text_files_under_the_agent_settings_folders() {
    for rel in [
        "AGENTS.md",
        "docs/CLAUDE.md",
        "pkg/GEMINI.md",
        ".agents/skills/x/SKILL.md",
        ".agents/skills/x/scripts/run.mjs",
        ".claude/settings.json",
        ".mcp.json",
        "skills/deploy/notes.txt",
        "HANDOFF.md",
    ] {
        assert!(is_agent_file(rel), "{rel}");
    }
    for rel in [
        "README.md",
        "src/index.ts",
        "docs/guide.md",
        ".agents/skills/x/logo.png",
        "package.json",
    ] {
        assert!(!is_agent_file(rel), "{rel}");
    }
}

#[test]
fn ts_agent_folder_dependencies_build_output_and_git_internals_are_never_walked() {
    let t = tmp();
    let r = s(t.path());
    for rel in [
        "AGENTS.md",
        "node_modules/x/AGENTS.md",
        ".git/AGENTS.md",
        "dist/CLAUDE.md",
        ".agents/skills/a/SKILL.md",
    ] {
        put(&r, rel, "x");
    }
    assert_eq!(
        agent_files(t.path()),
        [".agents/skills/a/SKILL.md", "AGENTS.md"]
    );
}

#[test]
fn ts_agent_folder_a_utf8_bom_the_line_endings_and_the_executable_bit_survive_a_rewrite() {
    let t = tmp();
    let r = s(t.path());
    put(&r, "AGENTS.md", b"\xef\xbb\xbfWork in /old/app\r\n");
    put(&r, "skills/run/run.sh", "#!/bin/sh\ncd /old/app\n");
    #[cfg(unix)]
    set_mode(&join(&r, "skills/run/run.sh"), 0o755);
    let res = rewrite_agent_files(
        t.path(),
        "/old/app",
        "/new/app",
        "/home/me",
        Posix,
        "0123456789abcdef",
    );
    assert_eq!(res.changed, ["AGENTS.md", "skills/run/run.sh"]);
    assert_eq!(res.failed, Vec::<String>::new());
    let bytes = fs::read(join(&r, "AGENTS.md")).unwrap();
    assert_eq!(bytes, b"\xef\xbb\xbfWork in /new/app\r\n");
    #[cfg(unix)]
    assert_eq!(mode(&join(&r, "skills/run/run.sh")), 0o755);
}

#[cfg(unix)]
fn set_mode(p: &str, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
}
#[cfg(unix)]
fn mode(p: &str) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(p).unwrap().permissions().mode() & 0o777
}

const MARK: &str = "0123456789abcdef";

fn block_rewrite_of(root: &str, rel: &str, mark: &str) {
    let name = format!("{rel}.lucid-repoint-{mark}");
    fs::create_dir(join(root, &name)).unwrap(); // its temp name is taken: the write fails
}

#[test]
fn ts_agent_folder_a_file_that_cannot_be_written_is_reported_and_the_others_are_repointed() {
    let t = tmp();
    let r = s(t.path());
    put(&r, "AGENTS.md", "in /old/app");
    put(&r, "CLAUDE.md", "in /old/app");
    block_rewrite_of(&r, "CLAUDE.md", MARK);
    let res = rewrite_agent_files(t.path(), "/old/app", "/new/app", "/home/me", Posix, MARK);
    assert_eq!(res.changed, ["AGENTS.md"]);
    assert_eq!(res.failed, ["CLAUDE.md"]);
    assert_eq!(read(&r, "CLAUDE.md"), "in /old/app");
    assert_eq!(read(&r, "AGENTS.md"), "in /new/app");
}

// ── refusals ──────────────────────────────────────────────────────────────

#[test]
fn ts_agent_folder_the_same_folder_a_relative_path_a_missing_target_a_full_one_inside_itself() {
    use FolderMode::{Copy, Move, Point};
    let t = tmp();
    let r = s(t.path());
    let from = join(&r, "app");
    put(&from, "AGENTS.md", "x");
    put(&r, "full/file.txt", "x");
    matches(check(&from, &format!("{from}/"), Copy), "already");
    matches(check(&from, "relative/dir", Copy), "full folder path");
    matches(check(&from, &join(&r, "nope"), Point), "does not exist");
    matches(check(&from, &join(&r, "full"), Copy), "already has files");
    matches(check(&from, &join(&from, "sub"), Copy), "inside");
    matches(
        check(&join(&r, "gone"), &join(&r, "new"), Copy),
        "not there any more",
    );
    assert_eq!(check(&from, &join(&r, "new"), Copy), None);
    fs::create_dir(join(&r, "empty")).unwrap();
    assert_eq!(check(&from, &join(&r, "empty"), Move), None);
}

fn places() -> Places {
    Places {
        rules: Posix,
        home: "/home/me".to_owned(),
        temp: "/tmp".to_owned(),
        clones: "/home/me/.omp/lucid-workspaces".to_owned(),
        protect: ["/home/me", "/home/me/.omp", "/usr"]
            .map(str::to_owned)
            .to_vec(),
    }
}

#[test]
fn ts_agent_folder_a_drive_root_home_its_parents_and_lucids_own_data_are_refused() {
    let at = |p| unsafe_folder(p, &places());
    matches(at("/"), "root");
    matches(at("/home"), "holds your home folder");
    matches(at("/home/me"), "home folder itself");
    matches(at("/home/me/.omp/x"), "LUCID or the system");
    matches(at("/usr/lib/app"), "LUCID or the system");
    matches(at("/tmp"), "temp");
}

#[test]
fn ts_agent_folder_the_home_folders_children_temp_and_lucids_own_clones_are_the_users() {
    let at = |p| unsafe_folder(p, &places());
    assert_eq!(at("/home/me/projects/app"), None);
    assert_eq!(at("/tmp/work/app"), None);
    assert_eq!(at("/home/me/.omp/lucid-workspaces/repo"), None);
    matches(at("/home/me/.omp/lucid-workspaces"), "LUCID or the system");
}

#[test]
fn char_agent_folder_private_tmp_as_written_is_refused_when_the_temp_folder_is_elsewhere() {
    let elsewhere = Places {
        temp: "/var/folders/x/T".to_owned(),
        protect: ["/home/me", "/private", "/var"].map(str::to_owned).to_vec(),
        ..places()
    };
    matches(
        unsafe_folder("/private/tmp/app", &elsewhere),
        "LUCID or the system",
    );
    assert_eq!(unsafe_folder("/tmp/app", &elsewhere), None);
}

// ── copy, move and point on real folders ──────────────────────────────────

/// A folder whose instruction files name it in several spellings, plus files that must not change.
fn seed_agent(root: &str) -> String {
    let from = join(root, "work/app");
    let f = fwd(&from);
    let b = f.replace('/', "\\");
    put(
        &from,
        "AGENTS.md",
        format!("Work in {f} only.\r\nScripts: {b}\\scripts\r\nNot {f}2.\r\n"),
    );
    put(
        &from,
        ".agents/skills/build/SKILL.md",
        format!("Run node {f}/tools/build.mjs"),
    );
    let mcp = serde_json::json!({ "servers": { "fs": { "args": [b] } } });
    put(&from, ".mcp.json", mcp.to_string());
    put(&from, "README.md", format!("Repo at {f}"));
    put(&from, "node_modules/pkg/AGENTS.md", format!("vendored {f}"));
    put(&from, "assets/logo.bin", [0, 1, 2, 3, 0, 255]);
    from
}

/// The files [`seed_agent`] writes that name the folder. The `.mcp.json` one uses backslashes, which
/// are spellings of a Windows folder only.
fn agent_files_seeded() -> Vec<&'static str> {
    let mut all = vec![".agents/skills/build/SKILL.md", ".mcp.json", "AGENTS.md"];
    if !cfg!(windows) {
        all.remove(1);
    }
    all
}

/// The backslash spelling of the folder after a change from `from` to `to`.
fn back_after(from: &str, to: &str) -> String {
    fwd(if cfg!(windows) { to } else { from }).replace('/', "\\")
}

#[test]
fn ts_agent_folder_copy_everything_lands_the_copys_agent_files_name_the_copy_the_rest_unchanged() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "copies/app-copy");
    let before = read(&from, "AGENTS.md");
    let host = Fake::default();
    let data = run(&from, &to, FolderMode::Copy, &host).unwrap();
    assert_eq!(data.files, agent_files_seeded());
    let (f, t2) = (fwd(&from), fwd(&to));
    let back = back_after(&from, &to);
    assert_eq!(
        read(&to, "AGENTS.md"),
        format!("Work in {t2} only.\r\nScripts: {back}\\scripts\r\nNot {f}2.\r\n")
    );
    let mcp: serde_json::Value = serde_json::from_str(&read(&to, ".mcp.json")).unwrap();
    assert_eq!(mcp["servers"]["fs"]["args"][0], back);
    assert_eq!(read(&to, "README.md"), format!("Repo at {f}"));
    assert_eq!(
        read(&to, "node_modules/pkg/AGENTS.md"),
        format!("vendored {f}")
    );
    assert_eq!(
        fs::read(join(&to, "assets/logo.bin")).unwrap(),
        [0, 1, 2, 3, 0, 255]
    );
    assert_eq!(read(&from, "AGENTS.md"), before);
    assert!(!data.removed_old);
    assert!(!exists(&stage_for(&to)));
    let seen = host.seen();
    assert_eq!(seen.journal, None);
    assert_eq!(seen.phases, ["copying", "commit", "committed", "clear"]);
    assert_eq!(seen.audits.len(), 1);
    assert!(seen.audits[0].0);
}

#[test]
fn ts_agent_folder_move_on_one_volume_one_rename_the_old_folder_is_gone() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "moved/app");
    let host = Fake::default();
    let data = run(&from, &to, FolderMode::Move, &host).unwrap();
    assert!(!exists(&from));
    assert!(data.removed_old);
    assert_eq!(
        read(&to, ".agents/skills/build/SKILL.md"),
        format!("Run node {}/tools/build.mjs", fwd(&to))
    );
    let mut names: Vec<String> = fs::read_dir(&to)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            ".agents",
            ".mcp.json",
            "AGENTS.md",
            "README.md",
            "assets",
            "node_modules"
        ]
    );
    assert_eq!(
        host.seen().phases,
        ["renaming", "commit", "committed", "clear"]
    );
}

#[test]
fn ts_agent_folder_move_across_volumes_copied_checked_progress_reported_old_deleted_last() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "other-volume/app");
    let changes = Arc::new(FolderChanges::default());
    let at_save: Arc<Mutex<Option<(FolderProgress, bool)>>> = Arc::default();
    let hook = {
        let (changes, at_save, from) = (Arc::clone(&changes), Arc::clone(&at_save), from.clone());
        move || {
            let progress = changes.progress().remove(0);
            *at_save.lock().unwrap() = Some((progress, exists(&from)));
        }
    };
    let host = Fake {
        rename: Some(across_volumes()),
        on_sessions: Some(Box::new(hook)),
        ..Fake::default()
    };
    let data = changes
        .run(&req(&from, &to, FolderMode::Move), &host)
        .unwrap();
    let (seen, old_there) = at_save.lock().unwrap().take().unwrap();
    assert_eq!(seen.phase, FolderPhase::Saving);
    assert!(!seen.cancellable);
    assert_eq!(seen.total_files, 6);
    assert_eq!(seen.files, seen.total_files);
    assert_eq!(seen.bytes, seen.total_bytes);
    assert!(old_there); // the state is written before anything is deleted
    assert!(!exists(&from));
    assert!(data.removed_old);
    assert_eq!(data.leftover, None);
    assert_eq!(
        fs::read(join(&to, "assets/logo.bin")).unwrap(),
        [0, 1, 2, 3, 0, 255]
    );
    assert!(read(&to, "AGENTS.md").contains(&format!("Work in {} only.", fwd(&to))));
    assert_eq!(changes.progress(), []);
}

#[test]
fn ts_agent_folder_stop_as_the_copy_starts_made_folders_are_removed_old_and_state_untouched() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "deep/er/app");
    let changes = Arc::new(FolderChanges::default());
    let stopped = Arc::new(Mutex::new(false));
    let hook = {
        let (changes, stopped, from) = (Arc::clone(&changes), Arc::clone(&stopped), from.clone());
        move |j: Option<&FolderJournal>| {
            if j.is_some_and(|j| j.phase == JournalPhase::Copying) {
                *stopped.lock().unwrap() = changes.cancel(&from);
            }
        }
    };
    let host = Fake {
        rename: Some(across_volumes()),
        on_journal: Some(Box::new(hook)),
        ..Fake::default()
    }
    .main_in(&from)
    .jobs(vec![job("a", &from, "A", None)]);
    let res = changes.run(&req(&from, &to, FolderMode::Move), &host);
    assert!(*stopped.lock().unwrap());
    assert_eq!(res.unwrap_err().to_string(), STOPPED_MSG);
    assert_eq!(read(&from, "README.md"), format!("Repo at {}", fwd(&from)));
    assert!(!exists(&join(&r, "deep")));
    let seen = host.seen();
    assert_eq!(seen.settings.workspace.as_deref(), Some(from.as_str()));
    assert_eq!(seen.jobs[0].cwd, from);
    assert_eq!(seen.journal, None);
}

fn recents(from: &str, workspace: &str) -> FolderState {
    let mut state = FolderState::default();
    state.workspace = Some(workspace.to_owned());
    state.recent_workspaces = Some(vec![from.to_owned()]);
    state
}

#[test]
fn ts_agent_folder_a_state_write_that_fails_undoes_the_move() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "new/app");
    let host = Fake {
        faults: vec![Fault::StateWrite],
        ..Fake::default()
    };
    host.seen().settings = recents(&from, &join(&r, "elsewhere"));
    let error = run(&from, &to, FolderMode::Move, &host).unwrap_err();
    assert!(error.contains("undone. Nothing changed"), "{error}");
    assert!(read(&from, "AGENTS.md").contains(&format!("Work in {} only.", fwd(&from))));
    assert!(!exists(&join(&r, "new")));
    let seen = host.seen();
    assert_eq!(
        seen.settings.recent_workspaces.as_deref(),
        Some(&[from][..])
    );
    assert_eq!(seen.journal, None);
}

#[test]
fn ts_agent_folder_settings_whose_save_is_not_confirmed_leave_the_folder_and_the_journal() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "new/app");
    let mut host = Fake {
        faults: vec![Fault::StateUnconfirmed],
        ..Fake::default()
    }
    .main_in(&from)
    .jobs(vec![job("a", &from, "A", None)]);
    let error = run(&from, &to, FolderMode::Move, &host).unwrap_err();
    assert!(error.contains(&format!("The folder is at {to}")), "{error}");
    assert!(!error.contains("Nothing changed"), "{error}");
    assert!(!exists(&from));
    assert!(exists(&join(&to, "AGENTS.md")));
    let phase = |host: &Fake| host.seen().journal.as_ref().map(|j| j.phase);
    assert_eq!(phase(&host), Some(JournalPhase::Commit));
    // The advice of that message while the save is still not confirmed: the journal of the move stays.
    let error = run(&from, &to, FolderMode::Point, &host).unwrap_err();
    assert!(!error.contains("Nothing changed"), "{error}");
    assert_eq!(phase(&host), Some(JournalPhase::Commit));
    assert_eq!(host.seen().restarts, 0);
    // Confirmed: Point at finishes the change, and Main leaves the folder that is gone.
    host.faults.clear();
    run(&from, &to, FolderMode::Point, &host).unwrap();
    let seen = host.seen();
    assert_eq!(seen.settings.workspace.as_deref(), Some(to.as_str()));
    assert_eq!(seen.jobs[0].cwd, to);
    assert_eq!(seen.journal, None);
    assert_eq!(seen.restarts, 1);
}

#[test]
fn ts_agent_folder_a_jobs_write_that_fails_after_a_copy_puts_settings_back_and_removes_it() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "new/app");
    let host = Fake {
        rename: Some(across_volumes()),
        faults: vec![Fault::StateWrite],
        ..Fake::default()
    }
    .jobs(vec![job("a", &from, "A", None)]);
    let before = recents(&from, &join(&r, "elsewhere"));
    host.seen().settings = before.clone();
    assert!(run(&from, &to, FolderMode::Move, &host).is_err());
    assert_eq!(host.seen().settings, before);
    assert!(!exists(&to));
    assert!(exists(&join(&from, "AGENTS.md")));
}

#[test]
fn ts_agent_folder_an_instruction_file_that_cannot_be_rewritten_never_undoes_the_move() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "moved/app");
    let new = to.clone();
    let host = Fake {
        on_journal: Some(Box::new(move |j| {
            if let Some(j) = j.filter(|j| j.phase == JournalPhase::Committed) {
                block_rewrite_of(&new, "AGENTS.md", j.id.as_deref().unwrap());
            }
        })),
        ..Fake::default()
    };
    let data = run(&from, &to, FolderMode::Move, &host).unwrap();
    assert_eq!(data.unchanged, ["AGENTS.md"]);
    let mut others = agent_files_seeded();
    others.pop();
    assert_eq!(data.files, others);
    assert!(!exists(&from));
}

#[test]
fn ts_agent_folder_move_into_an_empty_folder_the_user_made() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "empty");
    fs::create_dir(&to).unwrap();
    let mut request = req(&from, &to, FolderMode::Move);
    request.rewrite = false;
    FolderChanges::default()
        .run(&request, &Fake::default())
        .unwrap();
    // rewrite off: the files keep their text
    assert!(read(&to, "AGENTS.md").contains(&fwd(&from)));
}

#[test]
fn ts_agent_folder_point_nothing_moves_the_chosen_folders_agent_files_are_repointed() {
    let t = tmp();
    let r = s(t.path());
    let from = join(&r, "old-place/app");
    let to = join(&r, "new-place/app");
    put(&to, "CLAUDE.md", format!("Root: {}/src", fwd(&from)));
    let host = Fake::default();
    let data = run(&from, &to, FolderMode::Point, &host).unwrap();
    assert_eq!(data.files, ["CLAUDE.md"]);
    assert_eq!(read(&to, "CLAUDE.md"), format!("Root: {}/src", fwd(&to)));
    assert_eq!(host.seen().phases, Vec::<String>::new()); // nothing on disk to journal
}

// ── agents in the folder ──────────────────────────────────────────────────

#[test]
fn ts_agent_folder_moving_mains_own_folder_stops_main_first_and_restarts_it_in_the_new_one() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "moved/app");
    let host = Fake::default().main_in(&from);
    let data = run(&from, &to, FolderMode::Move, &host).unwrap();
    let seen = host.seen();
    assert_eq!(seen.holds, 1);
    assert!(data.main_moved);
    assert_eq!(seen.restarts, 1);
    assert_eq!(fwd(seen.settings.workspace.as_deref().unwrap()), fwd(&to));
}

#[test]
fn ts_agent_folder_a_busy_main_refuses_any_change_of_its_folder_a_point_included() {
    use FolderMode::{Copy, Move, Point};
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    fs::create_dir(join(&r, "other")).unwrap();
    let host = Fake {
        busy: Some("a turn is running".to_owned()),
        ..Fake::default()
    }
    .main_in(&from);
    for (mode, to) in [(Point, "other"), (Copy, "to-copy"), (Move, "to-move")] {
        assert_eq!(
            run(&from, &join(&r, to), mode, &host),
            Err(
                "Main is working in this folder (a turn is running). Try again when it is done."
                    .to_owned()
            )
        );
    }
    assert_eq!(host.seen().holds, 0);
    assert!(exists(&join(&from, "AGENTS.md")));
}

fn lane(name: &str, cwd: &str, status: LaneStatus) -> FolderLane {
    FolderLane {
        name: name.to_owned(),
        cwd: cwd.to_owned(),
        status,
    }
}

fn with_lanes(lanes: Vec<FolderLane>) -> Fake {
    Fake {
        lanes: Some(Box::new(move || Ok(lanes.clone()))),
        ..Fake::default()
    }
}

#[test]
fn ts_agent_folder_a_move_needs_the_folders_fleet_lanes_stopped_worktree_lanes_included() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let cwd = join(&format!("{from}.lucid-worktrees"), "l1");
    let host = with_lanes(vec![lane("L1", &cwd, LaneStatus::Done)]);
    assert_eq!(
        run(&from, &join(&r, "moved"), FolderMode::Move, &host),
        Err("Stop the Fleet lane in this folder first (L1), then move it.".to_owned())
    );
}

#[test]
fn ts_agent_folder_one_change_at_a_time_per_folder() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let changes = Arc::new(FolderChanges::default());
    let (entered_tx, entered) = mpsc::channel();
    let (release, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let slow = Fake {
        lanes: Some(Box::new(move || {
            entered_tx.send(()).unwrap();
            gate.lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(20))
                .unwrap();
            Ok(Vec::new())
        })),
        ..Fake::default()
    };
    let first = {
        let changes = Arc::clone(&changes);
        let request = req(&from, &join(&r, "a"), FolderMode::Copy);
        std::thread::spawn(move || changes.run(&request, &slow).map(|_| ()))
    };
    entered.recv_timeout(Duration::from_secs(20)).unwrap();
    let second = changes.run(
        &req(&from, &join(&r, "b"), FolderMode::Copy),
        &Fake::default(),
    );
    assert_eq!(
        second.unwrap_err().to_string(),
        "Another folder change is running. Wait for it to finish."
    );
    release.send(()).unwrap();
    first.join().unwrap().unwrap();
}

// ── git ───────────────────────────────────────────────────────────────────

fn repo_in(root: &str) -> String {
    let repo = join(root, "repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    put(&repo, "AGENTS.md", "x");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-qm", "init"]);
    repo
}

fn real(p: &str) -> String {
    fwd(&s(&fs::canonicalize(p).unwrap())).to_lowercase()
}

#[test]
fn ts_agent_folder_a_moved_repositorys_worktree_still_finds_it_a_copy_drops_the_records() {
    let t = tmp();
    let r = s(t.path());
    let repo = repo_in(&r);
    let wt = join(&r, "repo.lucid-worktrees/lane1");
    git(&repo, &["worktree", "add", "-q", "-b", "lane1", &wt]);

    let copy = join(&r, "repo-copy");
    let c = run(&repo, &copy, FolderMode::Copy, &Fake::default()).unwrap();
    assert_eq!(c.worktrees, Some(Worktrees::Dropped));
    assert_eq!(git(&copy, &["worktree", "list"]).lines().count(), 1);
    // the original's worktree is untouched
    assert_eq!(git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]), "lane1");

    let moved = join(&r, "moved/repo");
    let m = run(&repo, &moved, FolderMode::Move, &Fake::default()).unwrap();
    assert_eq!(m.worktrees, Some(Worktrees::Repaired));
    assert_eq!(
        real(&git(&wt, &["rev-parse", "--git-common-dir"])),
        real(&join(&moved, ".git"))
    );
    assert!(git(&moved, &["worktree", "list"]).contains("lane1"));
}

#[test]
fn ts_agent_folder_a_linked_worktree_is_never_copied_a_moved_one_is_repaired() {
    let t = tmp();
    let r = s(t.path());
    let repo = repo_in(&r);
    let wt = join(&r, "wt");
    git(&repo, &["worktree", "add", "-q", "-b", "side", &wt]);
    assert_eq!(
        check(&wt, &join(&r, "wt-copy"), FolderMode::Copy).as_deref(),
        Some(LINKED_WORKTREE_COPY)
    );

    let moved = join(&r, "moved-wt");
    let m = run(&wt, &moved, FolderMode::Move, &Fake::default()).unwrap();
    assert_eq!(m.worktrees, Some(Worktrees::Repaired));
    assert_eq!(git(&moved, &["rev-parse", "--abbrev-ref", "HEAD"]), "side");
    let listed: Vec<String> = git(&repo, &["worktree", "list", "--porcelain"])
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .map(real)
        .collect();
    assert!(listed.contains(&real(&moved)), "{listed:?}");
}

// ── LUCID state that follows ──────────────────────────────────────────────

fn windows_state() -> (FolderState, Vec<Job>) {
    let mut state = FolderState::default();
    state.workspace = Some(r"C:\work\app".to_owned());
    state.recent_workspaces = Some(
        [r"C:\work\app", r"C:\other", r"D:\new\app"]
            .map(str::to_owned)
            .to_vec(),
    );
    state.report_repos = Some(vec!["c:/work/app/sub".to_owned()]);
    let mut asked = serde_json::Map::new();
    asked.insert(r"C:\work\app".to_owned(), 5.into());
    state.workspace_setup_asked = Some(asked);
    let jobs = vec![
        job("a", r"C:\work\app", "A", Some("lane-1")),
        job("b", r"C:\other", "B", Some("lane-2")),
        job("c", r"C:\work\app\pkg", "C", None),
    ];
    (state, jobs)
}

fn repointed(mode: FolderMode, origin: Origin) -> Repointed<Job> {
    let (state, jobs) = windows_state();
    repoint_state(
        &state,
        &jobs,
        r"C:\work\app",
        r"D:\new\app",
        mode,
        origin,
        Windows,
        &|_| None,
    )
}

#[test]
fn ts_agent_folder_move_main_recents_report_repos_setup_marks_and_schedules_all_follow() {
    let r = repointed(FolderMode::Move, Origin::Gone);
    assert!(r.main_moved);
    let all = |xs: &Option<Vec<String>>| -> Vec<String> {
        xs.as_deref().unwrap().iter().map(|p| fwd(p)).collect()
    };
    assert_eq!(fwd(r.settings.workspace.as_deref().unwrap()), "D:/new/app");
    assert_eq!(
        all(&r.settings.recent_workspaces),
        ["D:/new/app", "C:/other"]
    );
    assert_eq!(all(&r.settings.report_repos), ["D:/new/app/sub"]);
    let asked: Vec<String> = r
        .settings
        .workspace_setup_asked
        .unwrap()
        .keys()
        .map(|k| fwd(k))
        .collect();
    assert_eq!(asked, ["D:/new/app"]);
    assert_eq!(r.jobs_moved, 2);
    let cwds: Vec<String> = r.jobs.iter().map(|j| fwd(&j.cwd)).collect();
    assert_eq!(cwds, ["D:/new/app", "C:/other", "D:/new/app/pkg"]);
    let lanes: Vec<Option<&str>> = r.jobs.iter().map(|j| j.lane_id.as_deref()).collect();
    assert_eq!(lanes, [None, Some("lane-2"), None]);
    assert_eq!(r.jobs[0].name, "A");
}

#[test]
fn ts_agent_folder_point_while_the_old_folder_is_there_schedules_follow_main_stays() {
    let r = repointed(FolderMode::Point, Origin::Here);
    let (state, _) = windows_state();
    assert!(!r.main_moved);
    assert_eq!(r.settings.workspace, state.workspace);
    assert_eq!(r.settings.recent_workspaces, state.recent_workspaces);
    assert_eq!(r.jobs_moved, 2);
}

#[test]
fn ts_agent_folder_point_away_from_a_folder_that_is_gone_main_follows_too() {
    assert!(repointed(FolderMode::Point, Origin::Gone).main_moved);
}

#[test]
fn ts_agent_folder_copy_changes_nothing_the_original_agent_keeps_its_state() {
    let r = repointed(FolderMode::Copy, Origin::Here);
    assert_eq!(r.settings, windows_state().0);
    assert_eq!(r.jobs, windows_state().1);
    assert_eq!(r.jobs_moved, 0);
}

#[test]
fn ts_agent_folder_within_is_case_insensitive_on_windows_rebase_keeps_the_new_separator() {
    assert!(within(r"C:\Work\App\x", "c:/work/app", Windows));
    assert!(!within(r"C:\work\app2", r"C:\work\app", Windows));
    assert!(!within("/srv/App/x", "/srv/app", Posix));
    assert_eq!(
        rebase(
            r"C:\work\app\a\b",
            r"C:\work\app",
            r"\\nas\share\app",
            Windows
        ),
        r"\\nas\share\app\a\b"
    );
    assert_eq!(
        rebase("/srv/app/a", "/srv/app", "/opt/app", Posix),
        "/opt/app/a"
    );
}

#[test]
fn ts_agent_folder_a_move_hands_the_chats_a_map_from_the_old_folder_to_the_new_one() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "moved/app");
    for (probe, want) in [
        (join(&from, "pkg"), Some(join(&to, "pkg"))),
        (join(&r, "elsewhere"), None),
    ] {
        let host = Fake {
            map_probe: probe,
            ..Fake::default()
        };
        let mut request = req(&from, &to, FolderMode::Move);
        request.rewrite = false;
        FolderChanges::default().run(&request, &host).unwrap();
        assert_eq!(host.seen().mapped, [want]);
        fs::rename(&to, &from).unwrap();
    }
}

// ── an interrupted change is finished or undone at the next start ─────────

fn journal(from: &str, to: &str, mode: FolderMode, phase: JournalPhase) -> FolderJournal {
    FolderJournal {
        from: from.to_owned(),
        to: to.to_owned(),
        mode,
        rewrite: true,
        phase,
        how: None,
        stage: None,
        id: None,
        pid: None,
        pid_started_at: None,
        typed: None,
        typed_to: None,
        at: 0,
    }
}

/// The next start, whose answer the user sees.
fn restart(host: &Fake) -> Option<Recovered> {
    let answer = recover_folder_change(host);
    if let Some(answer) = &answer {
        recovery_shown(host, answer).unwrap();
    }
    answer
}

#[test]
fn ts_agent_folder_a_copy_in_progress_only_the_stage_named_for_the_new_folder_is_removed() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "copy");
    let stage = stage_for(&to);
    // The copy stopped in the middle of a file.
    let half = read(&from, "AGENTS.md").split_at(8).0.to_owned();
    put(&stage, "folder/AGENTS.md", half);
    let mut j = journal(&from, &to, FolderMode::Copy, JournalPhase::Copying);
    j.stage = Some(stage.clone());
    j.id = Some("0123456789abcdef".to_owned());
    put(&stage, ".lucid-folder-change", "0123456789abcdef");
    let host = Fake::default().journal(j.clone());
    let done = restart(&host).unwrap().done;
    assert!(done.contains("copy was removed"), "{done}");
    assert!(!exists(&stage));
    assert_eq!(host.seen().journal, None);

    let precious = join(&r, "precious");
    put(&precious, "keep.txt", "mine");
    j.stage = Some(precious.clone());
    let host = Fake::default().journal(j);
    restart(&host);
    assert_eq!(read(&precious, "keep.txt"), "mine");
}

#[test]
fn ts_agent_folder_a_move_whose_rename_happened_before_the_kill_gets_state_and_paths_written() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "moved");
    let host = Fake::default()
        .main_in(&from)
        .jobs(vec![job("a", &from, "A", Some("l1"))])
        .journal(journal(
            &from,
            &to,
            FolderMode::Move,
            JournalPhase::Renaming,
        ));
    fs::rename(&from, &to).unwrap(); // the rename the killed engine made
    assert!(restart(&host).unwrap().main_moved);
    assert!(read(&to, "AGENTS.md").contains(&format!("Work in {} only.", fwd(&to))));
    let seen = host.seen();
    assert_eq!(fwd(seen.settings.workspace.as_deref().unwrap()), fwd(&to));
    assert_eq!(fwd(&seen.jobs[0].cwd), fwd(&to));
    assert_eq!(seen.jobs[0].lane_id, None);
    assert_eq!(seen.restarts, 1);
    assert_eq!(seen.journal, None);
}

#[test]
fn ts_agent_folder_a_move_killed_before_its_rename_changes_nothing() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let host = Fake::default().main_in(&from).journal(journal(
        &from,
        &join(&r, "never"),
        FolderMode::Move,
        JournalPhase::Renaming,
    ));
    restart(&host);
    let seen = host.seen();
    assert_eq!(seen.settings.workspace.as_deref(), Some(from.as_str()));
    assert_eq!(seen.journal, None);
}

#[test]
fn ts_agent_folder_the_journal_round_trips_through_its_file() {
    let t = tmp();
    let r = s(t.path());
    let file = t.path().join("j.json");
    let mut j = journal(
        &join(&r, "a"),
        &join(&r, "b"),
        FolderMode::Move,
        JournalPhase::Commit,
    );
    j.how = Some(How::Copy);
    j.stage = Some(join(&r, "b.lucid-copying"));
    j.id = Some("0123456789abcdef".to_owned());
    j.pid = Some(4321);
    j.pid_started_at = Some(1_766_500_000_123);
    j.typed = Some(join(&r, "link/a"));
    j.typed_to = Some(join(&r, "link/b"));
    j.at = 5;
    write_folder_journal(Some(&j), &file).unwrap();
    assert_eq!(read_folder_journal(&file).unwrap(), Some(j));
    // The fields every engine knows, and no other.
    let stored: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    let mut keys: Vec<&str> = stored.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "at",
            "from",
            "how",
            "id",
            "mode",
            "phase",
            "pid",
            "pidStartedAt",
            "rewrite",
            "stage",
            "to",
            "typed",
            "typedTo",
            "v"
        ]
    );
    // What a stop in a write left goes with the next one.
    fs::write(t.path().join("j.json.lucid-tmp"), "half").unwrap();
    write_folder_journal(None, &file).unwrap();
    assert!(!file.exists());
    assert_eq!(read_folder_journal(&file).unwrap(), None);
    assert_eq!(fs::read_dir(t.path()).unwrap().count(), 0);
}

/// What is not a journal this version knows is "cannot tell".
#[test]
fn char_agent_folder_a_journal_that_cannot_be_read_blocks_a_move_and_is_told() {
    let t = tmp();
    let r = s(t.path());
    let file = t.path().join("j.json");
    let j = journal(
        &join(&r, "a"),
        &join(&r, "b"),
        FolderMode::Move,
        JournalPhase::Commit,
    );
    write_folder_journal(Some(&j), &file).unwrap();
    let whole = fs::read_to_string(&file).unwrap();
    let old = serde_json::to_string(&join(&r, "a")).unwrap();
    for text in [
        whole.replace(&old, "\"relative\""),
        whole.replace("\"v\":1", "\"v\":2"),
        whole.replace("commit", "later-step"),
        whole.split_at(20).0.to_owned(),
        String::new(),
    ] {
        assert_ne!(text, whole);
        fs::write(&file, text).unwrap();
        let error = read_folder_journal(&file).unwrap_err().to_string();
        assert!(error.contains("j.json"), "{error}");
    }
    let from = seed_agent(&r);
    let host = Fake {
        faults: vec![Fault::JournalUnreadable],
        ..Fake::default()
    };
    let done = restart(&host).unwrap().done;
    assert!(done.contains("could not read its record"), "{done}");
    matches(
        run(&from, &join(&r, "new"), FolderMode::Move, &host).err(),
        "could not read its record",
    );
    assert!(exists(&join(&from, "AGENTS.md")));
}

// ── the copy check ────────────────────────────────────────────────────────

fn entry(rel: &str, kind: EntryKind, size: u64) -> TreeEntry {
    TreeEntry {
        node: Node::default(),
        rel: rel.to_owned(),
        kind,
        size,
        accessed: UNIX_EPOCH,
        modified: UNIX_EPOCH,
    }
}

#[test]
fn ts_agent_folder_names_the_first_entry_missing_of_another_kind_or_size_or_an_extra_one() {
    use EntryKind::{Dir, File, Link};
    let a = [
        entry("d", Dir, 0),
        entry("d/x", File, 3),
        entry("l", Link, 0),
    ];
    assert_eq!(tree_diff(&a, &a), None);
    let diff = |b: &[TreeEntry]| tree_diff(&a, b).unwrap_or_default();
    assert_eq!(diff(&[a[0].clone(), a[2].clone()]), "d/x is missing");
    assert_eq!(
        diff(&[a[0].clone(), entry("d/x", File, 2), a[2].clone()]),
        "d/x has 2 of 3 bytes"
    );
    assert_eq!(
        diff(&[a[0].clone(), a[1].clone(), entry("l", File, 0)]),
        "l is a file, not a link"
    );
    let mut extra = a.to_vec();
    extra.push(entry("y", File, 1));
    assert!(diff(&extra).contains("1 entries the original does not"));
}

#[test]
fn ts_agent_folder_the_stage_folder_sits_beside_the_new_folder() {
    let to = s(&std::env::temp_dir().join("app"));
    assert_eq!(
        Path::new(&stage_for(&to)).file_name().unwrap(),
        "app.lucid-copying"
    );
}

// ── characterization: every check refuses on an answer it cannot get ──────

/// A folder nothing may be looked up in, restored on drop. `None` when this user looks anyway (root).
#[cfg(unix)]
struct Locked(String, u32);
#[cfg(unix)]
impl Locked {
    fn new(p: &str, bits: u32) -> Option<Locked> {
        let before = mode(p);
        set_mode(p, bits);
        let guard = Locked(p.to_owned(), before);
        let probe = Path::new(p).join("probe");
        let denied = match fs::symlink_metadata(probe) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => true,
            _ => fs::read_dir(p).is_err(),
        };
        denied.then_some(guard)
    }
}
#[cfg(unix)]
impl Drop for Locked {
    fn drop(&mut self) {
        set_mode(&self.0, self.1);
    }
}

#[test]
fn char_agent_folder_an_unknown_mode_is_refused() {
    assert_eq!("move".parse(), Ok(FolderMode::Move));
    for bad in ["", "Move", "delete", "move "] {
        let error = bad.parse::<FolderMode>().unwrap_err();
        assert_eq!(error.to_string(), "Choose point, copy or move.");
    }
}

#[test]
fn char_agent_folder_unknown_home_or_system_folders_refuse_every_change() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    for mode in [FolderMode::Point, FolderMode::Copy, FolderMode::Move] {
        let got = check_folder_change(&req(&from, &join(&r, "new"), mode), None);
        matches(got, "could not tell which folders");
    }
    let host = Fake {
        faults: vec![Fault::NoPlaces],
        ..Fake::default()
    };
    matches(
        run(&from, &join(&r, "new"), FolderMode::Move, &host).err(),
        "could not tell which folders",
    );
    assert!(exists(&from));

    let var = |_: &str| -> Option<OsString> { None };
    let temp = PathBuf::from("/tmp");
    for home in [None, Some(PathBuf::new()), Some(PathBuf::from("relative"))] {
        assert_eq!(Places::new(Posix, var, home, temp.clone()), None);
    }
    // Windows with no SystemRoot: the system's folders are unknown.
    let home = Some(PathBuf::from(r"C:\Users\me"));
    assert_eq!(Places::new(Windows, var, home.clone(), temp.clone()), None);
    let root = |k: &str| (k == "SystemRoot").then(|| OsString::from(r"C:\Windows"));
    assert!(Places::new(Windows, root, home, temp).is_some());
}

#[cfg(unix)]
#[test]
fn char_agent_folder_a_protected_folder_variable_that_is_not_text_is_unknown() {
    use std::os::unix::ffi::OsStringExt;
    let var = |k: &str| match k {
        "SystemRoot" => Some(OsString::from(r"C:\Windows")),
        "APPDATA" => Some(OsString::from_vec(vec![b'C', 0xff])),
        _ => None,
    };
    let home = Some(PathBuf::from(r"C:\Users\me"));
    assert_eq!(Places::new(Windows, var, home, PathBuf::from("/tmp")), None);
}

#[test]
fn char_agent_folder_a_temp_folder_that_is_not_one_gives_no_exemption() {
    for temp in ["", "/", "tmp", "/home", "/home/me"] {
        let mut p = places();
        p.temp = temp.to_owned();
        assert!(
            unsafe_folder("/home/me/.omp/x", &p).is_some(),
            "temp {temp:?}"
        );
        assert!(unsafe_folder("/usr/x", &p).is_some(), "temp {temp:?}");
    }
    let mut p = places();
    p.home = String::new();
    matches(unsafe_folder("/home/me/app", &p), "cannot check");
    matches(unsafe_folder("/srv/../usr/lib", &places()), "system owns");
}

#[cfg(unix)]
#[test]
fn char_agent_folder_a_folder_that_cannot_be_looked_at_is_refused() {
    use FolderMode::{Copy, Move, Point};
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let closed = join(&r, "closed");
    put(&closed, "inner/AGENTS.md", "x");
    let empty = join(&r, "empty");
    fs::create_dir(&empty).unwrap();
    let Some(_parent) = Locked::new(&closed, 0o000) else {
        return;
    };
    let inner = join(&closed, "inner");
    matches(check(&from, &inner, Point), "could not check");
    matches(check(&inner, &join(&r, "new"), Copy), "could not check");
    matches(check(&from, &inner, Copy), "could not check");
    matches(check(&from, &join(&closed, "new"), Move), "could not check");
    // It is there and it is a folder, but what it holds cannot be listed.
    let Some(_empty) = Locked::new(&empty, 0o000) else {
        return;
    };
    matches(check(&from, &empty, Copy), "could not check");
}

#[cfg(unix)]
#[test]
fn char_agent_folder_a_copy_is_refused_when_what_git_is_there_cannot_be_told() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "new");
    std::os::unix::fs::symlink(join(&r, "elsewhere.git"), join(&from, ".git")).unwrap();
    assert_eq!(
        check(&from, &to, FolderMode::Copy).as_deref(),
        Some(LINKED_WORKTREE_COPY)
    );
    fs::remove_file(join(&from, ".git")).unwrap();
    let Some(_locked) = Locked::new(&from, 0o600) else {
        return;
    };
    matches(check(&from, &to, FolderMode::Copy), "could not check");
}

#[test]
fn char_agent_folder_lanes_that_cannot_be_listed_or_read_refuse() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "new");
    let failing = Fake {
        lanes: Some(Box::new(|| Err(denied()))),
        ..Fake::default()
    };
    for mode in [FolderMode::Copy, FolderMode::Move] {
        matches(run(&from, &to, mode, &failing).err(), "did not run");
    }
    // A status this engine does not know counts as working, and a lane with no folder as here.
    for (cwd, status) in [
        (from.as_str(), LaneStatus::from("sleeping")),
        ("", LaneStatus::Working),
    ] {
        let host = with_lanes(vec![lane("L1", cwd, status)]);
        matches(
            run(&from, &to, FolderMode::Copy, &host).err(),
            "An agent is working",
        );
    }
    assert!(!exists(&to));
    let resting = with_lanes(vec![lane("L1", &from, LaneStatus::from("awaiting-input"))]);
    run(&from, &to, FolderMode::Copy, &resting).unwrap();
}

#[test]
fn char_agent_folder_an_unanswered_question_about_main_refuses() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "new");
    let hosts = [
        Fake {
            faults: vec![Fault::FolderUnknown],
            ..Fake::default()
        },
        Fake {
            faults: vec![Fault::BusyUnknown],
            ..Fake::default()
        }
        .main_in(&from),
        Fake {
            faults: vec![Fault::SettingsUnreadable],
            ..Fake::default()
        },
        Fake {
            hold: Hold::Fails,
            ..Fake::default()
        }
        .main_in(&from),
        Fake {
            hold: Hold::Forgets,
            ..Fake::default()
        }
        .main_in(&from),
    ];
    for host in &hosts {
        assert!(run(&from, &to, FolderMode::Move, host).is_err());
        assert!(exists(&join(&from, "AGENTS.md")), "the folder stays");
        assert!(!exists(&to), "nothing lands");
        assert!(host.seen().audits.iter().all(|(ok, _)| !ok));
    }
}

#[test]
fn char_agent_folder_a_journal_that_cannot_be_written_runs_nothing() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "new");
    for mode in [FolderMode::Copy, FolderMode::Move] {
        let host = Fake {
            faults: vec![Fault::JournalWrite],
            ..Fake::default()
        };
        assert!(run(&from, &to, mode, &host).is_err());
        assert!(exists(&from));
        assert!(!exists(&to));
        assert!(!exists(&stage_for(&to)));
    }
}

#[test]
fn char_agent_folder_a_stage_folder_already_there_is_refused_and_left_alone() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "new");
    let stage = stage_for(&to);
    put(&stage, "keep.txt", "mine");
    let error = run(&from, &to, FolderMode::Copy, &Fake::default()).unwrap_err();
    assert!(error.contains("is in the way"), "{error}");
    assert_eq!(read(&stage, "keep.txt"), "mine");
}

#[cfg(unix)]
#[test]
fn char_agent_folder_a_socket_in_the_folder_refuses_the_copy() {
    let t = tmp();
    let r = s(t.path());
    let from = join(&r, "a");
    fs::create_dir(&from).unwrap();
    // The folder stays in the user's own temporary folder: LUCID copies no folder the system owns, and the short
    // folder lies under /tmp (/private/tmp on macOS). Only the path the socket is bound by is short, through a link.
    let short = lucid_base::short_folder::ShortFolder::new().unwrap();
    let link = short.path().join("a");
    std::os::unix::fs::symlink(&from, &link).unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(link.join("s")).unwrap();
    assert!(exists(&join(&from, "s")));
    let error = run(&from, &join(&r, "b"), FolderMode::Copy, &Fake::default()).unwrap_err();
    assert!(error.contains("device, socket or pipe"), "{error}");
    assert!(!exists(&join(&r, "b")));
    assert!(!exists(&stage_for(&join(&r, "b"))));
}

#[cfg(unix)]
#[test]
fn char_agent_folder_a_copy_keeps_links_modes_and_times() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    std::os::unix::fs::symlink("README.md", join(&from, "link")).unwrap();
    set_mode(&join(&from, "README.md"), 0o640);
    let then = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let file = fs::File::options()
        .write(true)
        .open(join(&from, "README.md"))
        .unwrap();
    file.set_modified(then).unwrap();
    let to = join(&r, "copy");
    run(&from, &to, FolderMode::Copy, &Fake::default()).unwrap();
    assert_eq!(
        fs::read_link(join(&to, "link")).unwrap(),
        Path::new("README.md")
    );
    assert_eq!(mode(&join(&to, "README.md")), 0o640);
    let copied = fs::metadata(join(&to, "README.md")).unwrap();
    assert_eq!(copied.modified().unwrap(), then);
}

/// An old folder that changed after the check is kept.
#[test]
fn char_agent_folder_a_move_by_copy_keeps_an_old_folder_that_changed_after_the_check() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "new");
    let late = join(&from, "late.txt");
    let writes = move || fs::write(&late, "written during the change").unwrap();
    let host = Fake {
        rename: Some(across_volumes()),
        on_sessions: Some(Box::new(writes)),
        ..Fake::default()
    };
    let data = run(&from, &to, FolderMode::Move, &host).unwrap();
    assert!(!data.removed_old);
    let leftover = data.leftover.unwrap_or_default();
    assert!(
        leftover.contains("changed while it was copied"),
        "{leftover}"
    );
    assert_eq!(read(&from, "late.txt"), "written during the change");
    assert!(exists(&join(&from, "AGENTS.md")));
}

#[test]
fn char_agent_folder_recovery_keeps_the_journal_when_it_cannot_tell() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let to = join(&r, "moved");
    fs::rename(&from, &to).unwrap();
    let j = journal(&from, &to, FolderMode::Move, JournalPhase::Renaming);
    let blind = Fake {
        faults: vec![Fault::NoPlaces],
        ..Fake::default()
    }
    .journal(j.clone());
    assert_eq!(restart(&blind), None);
    assert_eq!(blind.seen().journal, Some(j.clone()));
    let unreadable = Fake {
        faults: vec![Fault::SettingsUnreadable],
        ..Fake::default()
    }
    .journal(j.clone());
    assert_eq!(restart(&unreadable), None);
    assert_eq!(unreadable.seen().journal, Some(j));

    #[cfg(unix)]
    {
        let closed = join(&r, "closed");
        fs::create_dir(&closed).unwrap();
        let Some(_locked) = Locked::new(&closed, 0o000) else {
            return;
        };
        let j = journal(
            &join(&closed, "app"),
            &to,
            FolderMode::Move,
            JournalPhase::Renaming,
        );
        let host = Fake::default().journal(j.clone());
        assert_eq!(restart(&host), None);
        assert_eq!(host.seen().journal, Some(j));
        assert!(host.seen().settings.workspace.is_none());
    }
}

#[test]
fn char_agent_folder_a_stop_outside_a_copy_is_answered_no() {
    let changes = FolderChanges::default();
    for from in ["", "relative", "/nothing/here"] {
        assert!(!changes.cancel(from));
    }
}

// ── links are resolved ────────────────────────

#[cfg(unix)]
fn link(target: &str, at: &str) {
    std::os::unix::fs::symlink(target, at).unwrap();
}

#[cfg(unix)]
fn real_dir(p: &str) -> String {
    s(&fs::canonicalize(p).unwrap())
}

/// Places whose owned folder is `{root}/owned`, with no temp exemption so a temp dir can stand in.
#[cfg(unix)]
fn places_in(root: &str) -> Places {
    Places {
        rules: PathRules::HOST,
        home: join(root, "home"),
        temp: join(root, "no-temp"),
        clones: join(root, "home/.omp/lucid-workspaces"),
        protect: ["home", "home/.omp", "owned"]
            .map(|d| join(root, d))
            .to_vec(),
    }
}

#[cfg(unix)]
#[test]
fn char_agent_folder_a_link_into_an_owned_folder_is_judged_by_where_it_leads() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    for dir in ["home/.omp/data", "home/projects", "owned/app"] {
        fs::create_dir_all(join(&r, dir)).unwrap();
    }
    link(&join(&r, "home/.omp"), &join(&r, "home/projects/data"));
    link(&join(&r, "owned"), &join(&r, "home/projects/sys"));
    link(&join(&r, "gone"), &join(&r, "home/projects/dangling"));
    let at = |rel: &str| unsafe_folder(&join(&r, rel), &places_in(&r));
    matches(at("home/projects/data/new"), "LUCID or the system");
    matches(at("home/projects/sys/app"), "LUCID or the system");
    matches(at("home/projects/dangling/x"), "cannot check");
    assert_eq!(at("home/projects/app"), None);
}

/// A home folder that resolves into an owned folder, as `/home` to `/var/home`.
#[cfg(unix)]
#[test]
fn char_agent_folder_a_home_that_resolves_into_a_system_folder_keeps_its_children() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    fs::create_dir_all(join(&r, "owned/home/.omp")).unwrap();
    link(&join(&r, "owned/home"), &join(&r, "home"));
    let at = |rel: &str| unsafe_folder(&join(&r, rel), &places_in(&r));
    assert_eq!(at("home/app"), None);
    matches(at("home/.omp/x"), "LUCID or the system");
    // Written as it really is, it is refused as before.
    matches(at("owned/home/app"), "LUCID or the system");
}

#[cfg(unix)]
#[test]
fn char_agent_folder_the_same_or_a_nested_folder_reached_through_a_link_is_refused() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    link(&from, &join(&r, "alias"));
    matches(
        check(&from, &join(&r, "alias"), FolderMode::Move),
        "already",
    );
    matches(
        check(&from, &join(&r, "alias/sub"), FolderMode::Copy),
        "inside",
    );
    matches(
        check(
            &join(&r, "alias/assets"),
            &join(&r, "work"),
            FolderMode::Copy,
        ),
        "contain",
    );
}

#[cfg(unix)]
#[test]
fn char_agent_folder_a_lane_or_main_working_through_a_link_counts() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    let alias = join(&r, "alias");
    link(&from, &alias);
    let host = with_lanes(vec![lane("L1", &alias, LaneStatus::Working)]);
    matches(
        run(&from, &join(&r, "new"), FolderMode::Copy, &host).err(),
        "An agent is working",
    );
    let host = Fake {
        busy: Some("a turn is running".to_owned()),
        ..Fake::default()
    }
    .main_in(&alias);
    matches(
        run(&from, &join(&r, "new"), FolderMode::Move, &host).err(),
        "Main is working",
    );
    assert!(exists(&join(&from, "AGENTS.md")));
}

#[cfg(unix)]
#[test]
fn char_agent_folder_a_copy_keeps_a_private_folder_private() {
    let t = tmp();
    let r = s(t.path());
    let from = seed_agent(&r);
    set_mode(&join(&from, "assets"), 0o700);
    set_mode(&from, 0o750);
    let to = join(&r, "copy");
    run(&from, &to, FolderMode::Copy, &Fake::default()).unwrap();
    assert_eq!(mode(&join(&to, "assets")), 0o700);
    assert_eq!(mode(&to), 0o750);
}

#[cfg(unix)]
#[test]
fn char_agent_folder_recovery_leaves_a_stage_beside_an_owned_folder_alone() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let to = join(&r, "owned/app");
    let stage = stage_for(&to);
    put(&stage, "keep.txt", "mine");
    let mut j = journal(
        &join(&r, "from"),
        &to,
        FolderMode::Copy,
        JournalPhase::Copying,
    );
    j.stage = Some(stage.clone());
    let host = Fake {
        places: Some(places_in(&r)),
        ..Fake::default()
    }
    .journal(j);
    restart(&host);
    assert_eq!(read(&stage, "keep.txt"), "mine");
    assert_eq!(host.seen().journal, None);
}

/// As with macOS's `/tmp`: the name is allowed, and the path it leads to is not when written out.
#[cfg(unix)]
#[test]
fn char_agent_folder_recovery_judges_the_new_folder_as_the_user_named_it() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let real = join(&r, "var/home/me");
    fs::create_dir_all(&real).unwrap();
    link(&join(&r, "var/home"), &join(&r, "home"));
    let typed = join(&r, "home/me");
    let places = Places {
        rules: PathRules::HOST,
        home: typed.clone(),
        temp: join(&r, "no-temp"),
        clones: join(&typed, ".omp/lucid-workspaces"),
        protect: vec![typed.clone(), join(&r, "var")],
    };
    put(&real, "new/AGENTS.md", "x");
    let (old, new) = (join(&typed, "old"), join(&typed, "new"));
    let mut j = journal(
        &join(&real, "old"),
        &join(&real, "new"),
        FolderMode::Move,
        JournalPhase::Renaming,
    );
    // Without the name, and with a name that leads elsewhere, the real path is what is judged.
    put(&r, "elsewhere/AGENTS.md", "x");
    for typed_to in [None, Some(join(&r, "elsewhere"))] {
        j.typed_to = typed_to;
        let host = Fake {
            places: Some(places.clone()),
            ..Fake::default()
        }
        .main_in(&old)
        .journal(j.clone());
        matches(restart(&host).map(|a| a.done), "left as it is");
        assert_eq!(
            host.seen().settings.workspace.as_deref(),
            Some(old.as_str())
        );
    }
    j.typed = Some(old.clone());
    j.typed_to = Some(new.clone());
    let host = Fake {
        places: Some(places),
        ..Fake::default()
    }
    .main_in(&old)
    .journal(j);
    matches(restart(&host).map(|a| a.done), "was finished");
    let seen = host.seen();
    assert_eq!(seen.settings.workspace.as_deref(), Some(new.as_str()));
    assert_eq!(seen.journal, None);
}

// ── desktop/agent_folder_paths.test.ts ────────────────────────────────────

#[cfg(unix)]
fn posix_places(temp: &str, protect: &[&str]) -> Places {
    Places {
        rules: Posix,
        home: "/home/me".to_owned(),
        temp: temp.to_owned(),
        clones: "/home/me/.omp/lucid-workspaces".to_owned(),
        protect: protect.iter().map(|p| (*p).to_owned()).collect(),
    }
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_a_temp_folder_inside_a_protected_folder_of_the_home_does_not_open_it() {
    let places = posix_places("/home/me/.omp", &["/home/me", "/home/me/.omp"]);
    assert!(unsafe_folder("/home/me/.omp/x", &places).is_some());
    let inside = posix_places("/home/me/.omp/tmp", &["/home/me", "/home/me/.omp"]);
    assert!(unsafe_folder("/home/me/.omp/tmp/x", &inside).is_some());
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_windows_temp_folder_under_appdata_stays_the_temp_folder() {
    let mut places = posix_places(
        "/home/me/AppData/Local/Temp",
        &["/home/me", "/home/me/AppData", "/home/me/.omp"],
    );
    places.rules = Windows;
    assert_eq!(
        unsafe_folder("/home/me/AppData/Local/Temp/work", &places),
        None
    );
    assert!(unsafe_folder("/home/me/AppData/Roaming/x", &places).is_some());
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_the_rest_of_private_and_private_tmp_themselves_stay_refused() {
    let places = posix_places("/home/me/t", &["/private"]);
    for p in [
        "/private/etc/work",
        "/private",
        "/private/tmp",
        "/private/tmpx",
    ] {
        assert!(unsafe_folder(p, &places).is_some(), "{p}");
    }
}

// macOS: `$TMPDIR` is `/var/folders/...`, whose real path is `/private/var/folders/...`.
#[cfg(unix)]
#[test]
fn char_agent_folder_the_temp_folder_as_the_system_spells_it_is_open_and_the_system_is_not() {
    let places = posix_places(
        "/var/folders/ab/T/",
        &["/var", "/etc", "/System", "/private"],
    );
    assert_eq!(unsafe_folder("/var/folders/ab/T/app", &places), None);
    for p in [
        "/private/var/folders/ab/T/app",
        "/private/var/folders",
        "/var/folders",
        "/var/folders/ab/T",
        "/private/etc/work",
        "/etc/work",
        "/System/work",
    ] {
        assert!(unsafe_folder(p, &places).is_some(), "{p}");
    }
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_a_temp_folder_that_is_a_protected_folders_top_opens_nothing() {
    let places = posix_places("/srv/owned", &["/srv/owned"]);
    assert!(unsafe_folder("/srv/owned/x", &places).is_some());
    let below = posix_places("/srv/owned/tmp", &["/srv/owned"]);
    assert_eq!(unsafe_folder("/srv/owned/tmp/x", &below), None);
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_a_mount_point_below_the_folder_is_found_in_the_mount_table() {
    let table = "36 35 98:0 / /data rw - ext4 /dev/a rw\n\
                 37 36 98:0 /x /data/app/bound rw shared:1 - ext4 /dev/a rw\n\
                 38 36 0:5 / /data/app/with\\040space rw - tmpfs tmpfs rw\n";
    assert_eq!(
        mount_below("/data/app", table).as_deref(),
        Some("/data/app/bound")
    );
    assert_eq!(
        mount_below("/data/app/with space/..", table),
        None,
        "not normalised"
    );
    assert_eq!(mount_below("/data/app/bound", table), None, "itself");
    let spaced = "38 36 0:5 / /data/app/with\\040space rw - tmpfs tmpfs rw\n";
    assert_eq!(
        mount_below("/data/app", spaced).as_deref(),
        Some("/data/app/with space")
    );
    assert_eq!(mount_below("/data/ap", table), None);
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_a_link_whose_target_is_gone_can_still_be_pointed_elsewhere() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let moved = join(&r, "moved-by-hand");
    put(&moved, "AGENTS.md", "x");
    link(&join(&r, "gone"), &join(&r, "app"));
    let host = Fake::default();
    let done = run(&join(&r, "app"), &moved, FolderMode::Point, &host).unwrap();
    assert_eq!(done.path, moved);
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_point_away_from_a_link_whose_target_is_gone_moves_main_too() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let moved = join(&r, "moved-by-hand");
    put(&moved, "AGENTS.md", "x");
    let app = join(&r, "app");
    link(&join(&r, "gone"), &app);
    let host = Fake::default().main_in(&app);
    let done = run(&app, &moved, FolderMode::Point, &host).unwrap();
    assert!(done.main_moved);
    let seen = host.seen();
    assert_eq!(
        fwd(seen.settings.workspace.as_deref().unwrap()),
        fwd(&moved)
    );
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_a_linked_home_keeps_the_tilde_spelling() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    fs::create_dir_all(join(&r, "data/me")).unwrap();
    link(&join(&r, "data/me"), &join(&r, "me"));
    let pairs = path_spellings(
        &join(&r, "data/me/app"),
        &join(&r, "data/me/app2"),
        &join(&r, "me"),
        Posix,
    );
    assert!(
        pairs.iter().any(|p| p.find == "~/app" && p.put == "~/app2"),
        "{pairs:?}"
    );
}

/// `{r}/work/app` with an instruction file naming the folder through the link `{r}/via`.
#[cfg(unix)]
fn linked_project(r: &str) -> (String, String) {
    let real = join(r, "work/app");
    put(&real, "AGENTS.md", format!("cd {r}/via/app\n"));
    link(&join(r, "work"), &join(r, "via"));
    (real, join(r, "via/app"))
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_files_and_settings_that_name_the_folders_through_a_link_keep_that_spelling()
 {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let (_, via) = linked_project(&r);
    let to = join(&r, "via/app2");
    let host = Fake::default().main_in(&via);
    run(&via, &to, FolderMode::Move, &host).unwrap();
    assert_eq!(
        read(&join(&r, "work/app2"), "AGENTS.md"),
        format!("cd {to}\n")
    );
    assert_eq!(host.seen().settings.workspace.as_deref(), Some(to.as_str()));
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_lucids_state_recorded_under_the_linked_spelling_follows_the_folder() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let (real, via) = linked_project(&r);
    let host = Fake::default()
        .main_in(&real)
        .jobs(vec![job("j", &via, "j", None)]);
    run(&via, &join(&r, "moved"), FolderMode::Move, &host).unwrap();
    let seen = host.seen();
    assert_eq!(seen.settings.workspace, Some(join(&r, "moved")));
    assert_eq!(seen.jobs[0].cwd, join(&r, "moved"));
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_mains_folder_saved_through_a_link_follows_a_move_named_by_the_real_path() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let (real, via) = linked_project(&r);
    let host = Fake::default()
        .main_in(&via)
        .jobs(vec![job("j", &via, "j", None)]);
    run(&real, &join(&r, "moved"), FolderMode::Move, &host).unwrap();
    let seen = host.seen();
    assert_eq!(seen.settings.workspace, Some(join(&r, "moved")));
    assert_eq!(seen.jobs[0].cwd, join(&r, "moved"));
    assert_eq!(seen.holds, 1, "Main is stopped before its folder is moved");
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_mains_folder_saved_as_a_link_to_the_folder_itself_follows_a_move_by_rename()
 {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let real = join(&r, "app");
    put(&real, "AGENTS.md", "x");
    let itself = join(&r, "shortcut");
    link(&real, &itself);
    let host = Fake::default()
        .main_in(&itself)
        .jobs(vec![job("j", &itself, "j", None)]);
    run(&real, &join(&r, "moved"), FolderMode::Move, &host).unwrap();
    let seen = host.seen();
    assert_eq!(seen.settings.workspace, Some(join(&r, "moved")));
    assert_eq!(seen.jobs[0].cwd, join(&r, "moved"));
}

// The three messages that say to choose Point at name the folder as it was typed: its real path may
// be one that Point at refuses.

#[cfg(unix)]
#[test]
fn char_agent_folder_after_an_unconfirmed_save_the_new_folder_is_named_as_typed() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let (real, via) = linked_project(&r);
    let to = join(&r, "via/app2");
    let host = Fake {
        faults: vec![Fault::StateUnconfirmed],
        ..Fake::default()
    }
    .main_in(&real);
    let error = run(&via, &to, FolderMode::Move, &host).unwrap_err();
    assert!(
        error.contains(&format!("The folder is at {to}: choose Point at")),
        "{error}"
    );
}

#[cfg(unix)]
#[test]
fn char_agent_folder_a_folder_that_cannot_be_put_back_is_named_as_typed() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let (real, via) = linked_project(&r);
    let to = join(&r, "via/app2");
    let landed = join(&r, "work/app2");
    let mut host = Fake {
        faults: vec![Fault::StateWrite],
        ..Fake::default()
    }
    .main_in(&real);
    host.rename = Some(Box::new(move |from, to| {
        if s(from) == landed {
            return Err(denied());
        }
        fs::rename(from, to)
    }));
    let error = run(&via, &to, FolderMode::Move, &host).unwrap_err();
    assert!(
        error.contains(&format!("It is at {to}: choose Point at")),
        "{error}"
    );
}

#[cfg(unix)]
#[test]
fn char_agent_folder_recovery_names_the_new_folder_as_typed() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let (real, via) = linked_project(&r);
    let moved = join(&r, "work/app2");
    put(&moved, "AGENTS.md", "x");
    let to = join(&r, "via/app2");
    let mut j = journal(&real, &moved, FolderMode::Move, JournalPhase::Renaming);
    j.typed = Some(via);
    j.typed_to = Some(to.clone());
    let done = restart(&Fake::default().journal(j)).unwrap().done;
    assert!(
        done.contains(&format!("if your files are at {to}, choose Point at")),
        "{done}"
    );
}

#[cfg(unix)]
#[test]
fn char_agent_folder_a_job_saved_under_a_third_spelling_follows_a_move_named_through_a_link() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let (real, via) = linked_project(&r);
    link(&join(&r, "work"), &join(&r, "other"));
    let host =
        Fake::default()
            .main_in(&real)
            .jobs(vec![job("j", &join(&r, "other/app"), "j", None)]);
    run(&via, &join(&r, "via/app2"), FolderMode::Move, &host).unwrap();
    assert_eq!(host.seen().jobs[0].cwd, join(&r, "work/app2"));
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_the_progress_carries_the_spelling_the_change_was_asked_with() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let (real, via) = linked_project(&r);
    let changes = Arc::new(FolderChanges::default());
    let shown = Arc::new(Mutex::new(Vec::new()));
    let mut host = Fake::default();
    let (asked, seen) = (Arc::clone(&changes), Arc::clone(&shown));
    host.on_journal = Some(Box::new(move |_| {
        seen.lock().unwrap().extend(asked.progress());
    }));
    changes
        .run(&req(&via, &join(&r, "moved"), FolderMode::Move), &host)
        .unwrap();
    let shown = shown.lock().unwrap();
    assert!(!shown.is_empty());
    assert!(
        shown.iter().all(|p| p.typed == via && p.from == real),
        "{shown:?}"
    );
}

#[cfg(unix)]
#[test]
fn char_agent_folder_a_link_that_leads_elsewhere_after_the_checks_changes_nothing() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let (real, via) = linked_project(&r);
    fs::create_dir_all(join(&r, "other/app")).unwrap();
    let mut host = Fake::default();
    let (at, elsewhere) = (join(&r, "via"), join(&r, "other"));
    host.lanes = Some(Box::new(move || {
        fs::remove_file(&at)?;
        link(&elsewhere, &at);
        Ok(Vec::new())
    }));
    let refused = run(&via, &join(&r, "moved"), FolderMode::Move, &host);
    matches(refused.err(), "moved while it was being checked");
    assert!(exists(&real) && !exists(&join(&r, "moved")));
}

/// A move across volumes, with `meddle` run on the old folder once LUCID uses the new one.
#[cfg(unix)]
fn moved_by_copy(meddle: impl Fn(&str) + Send + Sync + 'static) -> (Tmp, String, FolderChangeView) {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let from = join(&r, "app");
    put(&from, "note.txt", "aaaa");
    let mut host = Fake::default();
    host.rename = Some(across_volumes());
    let old = from.clone();
    host.on_journal = Some(Box::new(move |j| {
        if j.is_some_and(|j| j.phase == JournalPhase::Committed) {
            meddle(&old);
        }
    }));
    let done = run(&from, &join(&r, "vol/app"), FolderMode::Move, &host).unwrap();
    (t, from, done)
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_a_file_changed_with_its_size_and_time_put_back_keeps_the_old_folder() {
    let (_t, from, done) = moved_by_copy(|old| {
        let file = join(old, "note.txt");
        let was = fs::metadata(&file).unwrap().modified().unwrap();
        // The metadata's own change time moves on; wait for a clock that can show it.
        std::thread::sleep(Duration::from_millis(20));
        fs::write(&file, "bbbb").unwrap();
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(was)
            .unwrap();
    });
    assert_eq!(read(&from, "note.txt"), "bbbb");
    matches(done.leftover, "changed while it was copied");
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_a_file_newer_than_the_copy_is_said_to_be_only_in_the_old_folder() {
    let (_t, from, done) =
        moved_by_copy(|old| fs::write(join(old, "note.txt"), "newer text").unwrap());
    matches(done.leftover, &format!("only in {from}"));
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_a_file_with_two_names_is_deleted_whole_by_a_move_by_copy() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let from = join(&r, "app");
    put(&from, "a.txt", "once");
    fs::hard_link(join(&from, "a.txt"), join(&from, "b.txt")).unwrap();
    let mut host = Fake::default();
    host.rename = Some(across_volumes());
    let done = run(&from, &join(&r, "vol/app"), FolderMode::Move, &host).unwrap();
    assert_eq!(done.leftover, None);
    assert!(!exists(&from));
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_an_undone_move_by_rename_gives_back_the_empty_folder_the_user_chose() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let (from, to) = (join(&r, "app"), join(&r, "empty"));
    put(&from, "AGENTS.md", "x");
    fs::create_dir(&to).unwrap();
    let mut host = Fake::default();
    host.faults = vec![Fault::StateWrite];
    assert!(run(&from, &to, FolderMode::Move, &host).is_err());
    assert!(Path::new(&to).is_dir() && exists(&join(&from, "AGENTS.md")));
    assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_a_folder_holding_a_file_with_lucids_mark_name_copies_it() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let (from, to) = (join(&r, "app"), join(&r, "copy"));
    put(&from, ".lucid-folder-change", "mine");
    run(&from, &to, FolderMode::Copy, &Fake::default()).unwrap();
    assert_eq!(read(&to, ".lucid-folder-change"), "mine");
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_a_file_lucid_cannot_read_is_reported_with_its_reason_not_as_changed() {
    use std::os::unix::fs::PermissionsExt;
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let from = join(&r, "app");
    put(&from, "locked.txt", "x");
    fs::set_permissions(join(&from, "locked.txt"), fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(join(&from, "locked.txt")).is_ok() {
        return; // root reads anything
    }
    let why =
        run(&from, &join(&r, "copy"), FolderMode::Copy, &Fake::default()).expect_err("refused");
    assert!(why.contains("EACCES"), "{why}");
    assert!(!why.contains("changed while"), "{why}");
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_a_link_or_a_pipe_in_the_journals_place_is_not_read() {
    let t = tmp();
    let r = s(t.path());
    let real = join(&r, "real.json");
    write_folder_journal(
        Some(&journal("/a", "/b", FolderMode::Move, JournalPhase::Commit)),
        Path::new(&real),
    )
    .unwrap();
    link(&real, &join(&r, "j.json"));
    let pipe = join(&r, "p.json");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    for file in [join(&r, "j.json"), pipe] {
        assert!(read_folder_journal(Path::new(&file)).is_err(), "{file}");
    }
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_writing_the_journal_never_follows_a_link_at_its_temp_name() {
    let t = tmp();
    let r = s(t.path());
    let file = join(&r, "j.json");
    put(&r, "other.txt", "keep");
    link(&join(&r, "other.txt"), &format!("{file}.lucid-tmp"));
    let j = journal("/a", "/b", FolderMode::Move, JournalPhase::Commit);
    write_folder_journal(Some(&j), Path::new(&file)).unwrap();
    assert_eq!(read(&r, "other.txt"), "keep");
    assert_eq!(
        read_folder_journal(Path::new(&file)).unwrap().unwrap().from,
        "/a"
    );
}

#[test]
fn ts_agent_folder_paths_an_unreadable_journal_is_kept_beside_itself() {
    let t = tmp();
    let file = join(&s(t.path()), "folder-change.json");
    fs::write(&file, "{\"v\":2}").unwrap();
    let aside = set_folder_journal_aside(Path::new(&file)).unwrap();
    assert!(!exists(&file));
    assert_eq!(fs::read_to_string(&aside).unwrap(), "{\"v\":2}");
    assert!(s(&aside).starts_with(&format!("{file}.unread-")));
}

#[cfg(unix)]
fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    u64::try_from(since.as_millis()).unwrap()
}

/// An unfinished move of `{r}/old` to `{r}/new`: only the new folder is there.
#[cfg(unix)]
fn unfinished_move(tmp: &Tmp) -> (String, String, FolderJournal) {
    let r = real_dir(&s(tmp.path()));
    let (old, new) = (join(&r, "old"), join(&r, "new"));
    put(&new, "AGENTS.md", "x");
    let j = journal(&old, &new, FolderMode::Move, JournalPhase::Renaming);
    (old, new, j)
}

#[cfg(unix)]
#[test]
fn char_agent_folder_a_point_at_that_cannot_be_saved_leaves_a_journal_lucid_cannot_read() {
    let t = tmp();
    let (old, new, j) = unfinished_move(&t);
    let mut host = Fake::default().journal(j.clone());
    host.faults = vec![Fault::JournalUnreadable, Fault::StateWrite];
    matches(
        run(&old, &new, FolderMode::Point, &host).err(),
        "Nothing changed",
    );
    assert_eq!(host.seen().journal, Some(j));
}

#[cfg(unix)]
#[test]
fn char_agent_folder_a_point_at_a_subfolder_through_a_link_moves_a_job_once() {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let (a, link) = (join(&r, "a"), join(&r, "link"));
    put(&a, "sub/AGENTS.md", "x");
    std::os::unix::fs::symlink(&a, &link).unwrap();
    for recorded in [&link, &a] {
        let host = Fake::default()
            .main_in(&link)
            .jobs(vec![job("j", recorded, "J", None)]);
        let done = run(&link, &join(&link, "sub"), FolderMode::Point, &host).unwrap();
        assert_eq!(done.jobs_moved, 1, "{recorded}");
        let under = if recorded == &link { &link } else { &a };
        assert_eq!(host.seen().jobs[0].cwd, join(under, "sub"), "{recorded}");
    }
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_point_at_the_folder_the_agent_uses_settles_the_record() {
    let t = tmp();
    let (_, new, j) = unfinished_move(&t);
    let host = Fake::default().journal(j);
    let done = run(&new, &new, FolderMode::Point, &host).unwrap();
    assert_eq!(done.path, new);
    assert_eq!(host.seen().journal, None);
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_point_at_on_that_agent_settles_an_unfinished_change_and_later_changes_run()
{
    let t = tmp();
    let (old, new, j) = unfinished_move(&t);
    let host = Fake::default().journal(j);
    let other = join(&real_dir(&s(t.path())), "other");
    put(&other, "AGENTS.md", "x");
    let refused = run(&other, &format!("{other}-2"), FolderMode::Move, &host);
    matches(refused.err(), "is not finished yet");
    let refused = run(&other, &new, FolderMode::Point, &host);
    matches(refused.err(), "choose Point at on that Agent");
    assert!(host.seen().journal.is_some());
    run(&old, &new, FolderMode::Point, &host).unwrap();
    assert_eq!(host.seen().journal, None);
    run(&other, &format!("{other}-2"), FolderMode::Move, &host).unwrap();
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_a_point_at_that_is_refused_leaves_the_record() {
    let t = tmp();
    let (old, new, j) = unfinished_move(&t);
    let host = Fake::default().journal(j.clone());
    assert!(run(&old, &format!("{new}-gone"), FolderMode::Point, &host).is_err());
    assert_eq!(host.seen().journal, Some(j.clone()));
    // The Agent's own folder that is gone settles nothing either.
    assert!(run(&old, &old, FolderMode::Point, &host).is_err());
    assert_eq!(host.seen().journal, Some(j));
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_a_change_another_lucid_still_runs_is_not_settled_from_here() {
    let t = tmp();
    let (old, new, mut j) = unfinished_move(&t);
    // A running process, and no start time: the pid alone counts.
    let mut other = Command::new("sleep").arg("30").spawn().unwrap();
    j.pid = Some(other.id());
    j.at = now_ms();
    let host = Fake::default().journal(j.clone());
    matches(
        run(&new, &new, FolderMode::Point, &host).err(),
        "Another LUCID",
    );
    matches(
        run(&old, &new, FolderMode::Point, &host).err(),
        "Another LUCID",
    );
    assert_eq!(host.seen().journal, Some(j));
    other.kill().unwrap();
    other.wait().unwrap();
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_point_at_is_the_way_out_of_a_journal_lucid_cannot_read() {
    let t = tmp();
    let (old, new, _) = unfinished_move(&t);
    let mut host = Fake::default();
    host.faults = vec![Fault::JournalUnreadable];
    let refused = run(&new, &format!("{new}-2"), FolderMode::Copy, &host);
    matches(refused.err(), "Choose Point at");
    assert_eq!(host.seen().phases, Vec::<String>::new());
    run(&old, &new, FolderMode::Point, &host).unwrap();
    assert_eq!(host.seen().phases, ["aside"]);
    run(&new, &new, FolderMode::Point, &host).unwrap();
    assert_eq!(host.seen().phases, ["aside", "aside"]);
}

#[cfg(target_os = "linux")]
#[test]
fn ts_agent_folder_paths_a_journal_from_before_this_machine_started_has_no_running_owner() {
    let t = tmp();
    let (old, new, mut j) = unfinished_move(&t);
    // Pid 1 runs; the record is from before it did.
    (j.pid, j.at) = (Some(1), 1);
    let host = Fake::default().journal(j.clone());
    let answer = restart(&host).expect("answered");
    assert!(
        !format!("{answer:?}").contains("left that change alone"),
        "{answer:?}"
    );
    assert_eq!(host.seen().journal, None);
    // With a start time, that decides: another one is another process.
    let mut reused = j.clone();
    reused.pid_started_at = Some(5);
    reused.at = now_ms();
    let host = Fake::default().journal(reused);
    let answer = restart(&host).expect("answered");
    assert!(
        !format!("{answer:?}").contains("another LUCID"),
        "{answer:?}"
    );
    assert_eq!(host.seen().journal, None);
    // Written after the start, the same pid owns it.
    j.at = now_ms();
    let host = Fake::default().journal(j.clone());
    run(&old, &new, FolderMode::Point, &host).expect_err("owned");
    assert_eq!(host.seen().journal, Some(j));
}

#[test]
fn ts_agent_folder_paths_the_journal_lives_in_the_data_root_and_an_old_one_is_only_named() {
    let t = tmp();
    let home = s(t.path());
    let data = join(&home, "data");
    assert_eq!(
        folder_journal_path(Path::new(&data)),
        Path::new(&data).join("folder-change.json")
    );
    assert_eq!(old_journal_notice(Path::new(&home)), None);
    put(&home, ".omp/lucid-folder-change.json", "{}");
    matches(
        old_journal_notice(Path::new(&home)),
        "LUCID did not act on it",
    );
    assert_eq!(read(&home, ".omp/lucid-folder-change.json"), "{}");
}

/// A copy stopped by a kill, with `stage` set up beside `{r}/new`.
#[cfg(unix)]
fn recovered_with_stage(set_up: impl Fn(&str, &str)) -> (Tmp, String, String) {
    let t = tmp();
    let r = real_dir(&s(t.path()));
    let (from, to) = (join(&r, "app"), join(&r, "new"));
    put(&from, "a.txt", "a");
    let stage = stage_for(&to);
    set_up(&r, &stage);
    let mut j = journal(&from, &to, FolderMode::Copy, JournalPhase::Copying);
    (j.stage, j.id) = (Some(stage.clone()), Some("c1".to_owned()));
    let host = Fake::default().journal(j);
    let answer = restart(&host).expect("answered");
    (t, stage, answer.done)
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_a_stage_that_is_a_link_to_a_marked_folder_is_not_touched() {
    let (t, stage, done) = recovered_with_stage(|r, stage| {
        put(r, "elsewhere/.lucid-folder-change", "c1");
        put(r, "elsewhere/keep.txt", "k");
        link(&join(r, "elsewhere"), stage);
    });
    assert!(done.contains(&stage), "{done}");
    assert_eq!(read(&s(t.path()), "elsewhere/keep.txt"), "k");
}

#[cfg(unix)]
#[test]
fn ts_agent_folder_paths_a_mark_that_is_a_pipe_does_not_hold_recovery() {
    let (_t, stage, done) = recovered_with_stage(|_, stage| {
        fs::create_dir(stage).unwrap();
        let mark = format!("{stage}/.lucid-folder-change");
        assert!(Command::new("mkfifo").arg(mark).status().unwrap().success());
    });
    assert!(done.contains(&stage), "{done}");
}
