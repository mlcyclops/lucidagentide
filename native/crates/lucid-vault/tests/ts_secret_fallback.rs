// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ports of `desktop/secret_fallback.test.ts` (fake secrets only), plus the Rust port's own edge cases
//! (`char_*`). The file system and its permissions are real.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
#[cfg(unix)]
use std::sync::{Arc, mpsc};
use std::time::Duration;

use lucid_base::synced_path::{SyncedPathEnv, is_synced_path};
use lucid_vault::secret_fallback::*;

/// A scratch folder removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("lucid-fallback-test-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch");
        Scratch(dir)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn host(home: &Path) -> HostEnv {
    HostEnv {
        env: HashMap::new(),
        home: home.to_str().expect("utf-8 temp dir").to_owned(),
        platform: HostEnv::current().platform,
    }
}

fn dirs<'a>(home: &Path, bases: &[&Path]) -> DirOptions<'a> {
    DirOptions {
        bases: Some(bases.iter().map(|p| p.to_path_buf()).collect()),
        ..DirOptions::new(host(home))
    }
}

fn entries(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .expect("readable")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect()
}

#[expect(clippy::unnecessary_wraps, reason = "the restrict seam's signature")]
fn no_restrict(_: &Path) -> io::Result<()> {
    Ok(())
}
fn always(_: &Path) -> bool {
    true
}
fn never(_: &Path) -> bool {
    false
}
fn eperm(_: &Path) -> io::Result<()> {
    Err(io::Error::other("EPERM"))
}

#[test]
fn ts_secret_fallback_private_temp_base_skips_a_synced_base_and_the_workspace_takes_the_next_private_one()
 {
    let root = Scratch::new();
    let synced = root.path().join("OneDrive - Contoso");
    let workspace = root.path().join("project");
    let in_workspace = workspace.join("tmp");
    let ok = root.path().join("local-temp");
    for d in [&synced, &in_workspace, &ok] {
        fs::create_dir_all(d).expect("mkdir");
    }
    let opts = DirOptions {
        workspace: Some(workspace.clone()),
        ..dirs(root.path(), &[&synced, &workspace, &in_workspace, &ok])
    };
    assert_eq!(private_temp_base(&opts).expect("a base"), ok);
}

#[test]
fn ts_secret_fallback_private_temp_base_refuses_when_every_candidate_is_synced_missing_or_in_the_workspace()
 {
    let root = Scratch::new();
    let synced = root.path().join("Dropbox");
    fs::create_dir(&synced).expect("mkdir");
    let opts = dirs(
        root.path(),
        &[
            &synced,
            &root.path().join("missing"),
            Path::new("relative/dir"),
        ],
    );
    assert!(private_temp_base(&opts).is_err());
}

#[test]
fn ts_secret_fallback_create_user_only_file_real_host_permissions_readable_by_this_user_only_outside_synced_folders()
 {
    let base = Scratch::new();
    let host = HostEnv::current();
    let platform = host.platform.clone();
    let sync_host = host.clone();
    let opts = DirOptions {
        bases: Some(vec![base.path().to_path_buf()]),
        ..DirOptions::new(host)
    };
    let made = create_user_only_file("OPENAI_API_KEY", &opts).expect("created");
    assert!(made.file.is_file());
    assert_eq!(made.file.parent(), Some(made.dir.as_path()));
    assert!(is_user_only(&made.dir, &platform));
    assert!(is_user_only(&made.file, &platform));
    assert!(made.file.ends_with("paste-OPENAI_API_KEY-here.txt"));
    let sync = SyncedPathEnv {
        env: &sync_host.env,
        home: &sync_host.home,
        platform: &sync_host.platform,
    };
    assert!(!is_synced_path(made.file.to_str().expect("utf-8"), &sync));
}

#[test]
#[cfg_attr(not(windows), ignore = "Windows ACLs need Windows")]
fn ts_secret_fallback_create_user_only_file_an_explicit_entry_for_another_trustee_is_removed() {
    let d = Scratch::new();
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let icacls = Path::new(&root).join("System32").join("icacls.exe");
    let granted = std::process::Command::new(icacls)
        .arg(d.path())
        .args(["/grant", "*S-1-5-32-545:(OI)(CI)R"])
        .output()
        .expect("icacls runs");
    assert!(granted.status.success());
    restrict_to_user(d.path(), "win32").expect("restricted");
    assert!(is_user_only(d.path(), "win32"));
}

#[test]
fn ts_secret_fallback_create_user_only_file_fail_closed_a_restrict_failure_refuses_and_leaves_no_folder()
 {
    let base = Scratch::new();
    let opts = DirOptions {
        restrict: Some(&eperm),
        ..dirs(base.path(), &[base.path()])
    };
    let refused = create_user_only_file("x", &opts).expect_err("refused");
    assert_eq!(
        refused.to_string(),
        "the temp file could not be created: EPERM"
    );
    assert_eq!(entries(base.path()).len(), 0);
}

#[test]
fn ts_secret_fallback_create_user_only_file_fail_closed_unverified_permissions_refuse_and_leave_nothing()
 {
    let base = Scratch::new();
    let opts = DirOptions {
        restrict: Some(&no_restrict),
        user_only: Some(&never),
        ..dirs(base.path(), &[base.path()])
    };
    assert!(create_user_only_file("x", &opts).is_err());
    assert_eq!(entries(base.path()).len(), 0);
}

fn seamed<'a>(base: &Path) -> DirOptions<'a> {
    DirOptions {
        restrict: Some(&no_restrict),
        user_only: Some(&always),
        ..dirs(base, &[base])
    }
}

#[test]
fn ts_secret_fallback_create_user_only_dir_refuses_when_the_user_only_seam_says_false_and_leaves_nothing()
 {
    let base = Scratch::new();
    let opts = DirOptions {
        user_only: Some(&never),
        ..seamed(base.path())
    };
    assert!(create_user_only_dir("lucid-vdest-", &opts).is_err());
    assert_eq!(entries(base.path()).len(), 0);
}

#[test]
fn ts_secret_fallback_create_user_only_dir_the_dir_holds_an_owner_marker_with_this_pid() {
    let base = Scratch::new();
    let d = create_user_only_dir(FALLBACK_DIR_PREFIX, &seamed(base.path())).expect("dir");
    let marker = fs::read_to_string(d.join("owner.pid")).expect("marker");
    assert_eq!(marker, std::process::id().to_string());
}

#[cfg(unix)]
fn leftover(base: &Path, name: &str, pid: Option<u32>) -> PathBuf {
    let d = base.join(name);
    fs::create_dir(&d).expect("mkdir");
    fs::write(
        d.join("put.request.json"),
        "sk-live-LEFTOVER-PLAINTEXT-000001",
    )
    .expect("write");
    if let Some(pid) = pid {
        fs::write(d.join("owner.pid"), pid.to_string()).expect("write");
    }
    d
}

#[cfg(unix)]
#[test]
fn ts_secret_fallback_sweep_wipes_then_removes_orphans_keeps_a_live_owner_takes_own_dirs_only_with_include_own()
 {
    let base = Scratch::new();
    let mut child = std::process::Command::new("true").spawn().expect("spawn");
    let dead = child.id();
    child.wait().expect("wait");
    let unmarked = leftover(base.path(), "lucid-secret-orphan1", None);
    let dead_owned = leftover(base.path(), "lucid-vdest-dead01", Some(dead));
    let live = leftover(
        base.path(),
        "lucid-vdest-live01",
        Some(std::os::unix::process::parent_id()),
    );
    let unrelated = leftover(base.path(), "other-dir-keep", None);
    let own = create_user_only_dir("lucid-vdest-", &seamed(base.path())).expect("own");
    let seen = RefCell::new(Vec::new());
    let record = |f: &Path| seen.borrow_mut().push(fs::read(f).expect("still there"));
    let prefixes = [FALLBACK_DIR_PREFIX, "lucid-vdest-"];
    let opts = SweepOptions {
        bases: Some(vec![base.path().to_path_buf()]),
        after_overwrite: Some(&record),
        ..SweepOptions::new(host(base.path()))
    };
    let r = sweep_orphan_temp_dirs(&prefixes, &opts);
    assert_eq!(
        r,
        SweepResult {
            removed: 2,
            kept: 2
        }
    );
    for d in [&unmarked, &dead_owned] {
        assert!(!d.exists(), "{d:?}");
    }
    for d in [&live, &unrelated, &own] {
        assert!(d.exists(), "{d:?}");
    }
    assert!(seen.borrow().len() >= 2);
    assert!(seen.borrow().iter().all(|s| s.iter().all(|b| *b == 0)));
    let opts = SweepOptions {
        include_own: true,
        bases: Some(vec![base.path().to_path_buf()]),
        ..SweepOptions::new(host(base.path()))
    };
    let r = sweep_orphan_temp_dirs(&["lucid-vdest-"], &opts);
    assert_eq!(
        r,
        SweepResult {
            removed: 1,
            kept: 1
        }
    );
    assert!(!own.exists());
    assert!(live.exists());
}

#[test]
fn ts_secret_fallback_wipe_and_delete_overwrites_every_byte_with_zeros_before_removal() {
    let d = Scratch::new();
    let f = d.path().join("s.txt");
    fs::write(&f, "sk-live-THIS-IS-THE-SECRET-0123456789").expect("write");
    let seen = RefCell::new(Vec::new());
    wipe_and_delete_with(&f, &|p| seen.borrow_mut().push(fs::read(p).expect("there")))
        .expect("wiped");
    assert_eq!(seen.borrow().len(), 1);
    assert_eq!(seen.borrow()[0], vec![0u8; 37]);
    assert!(!f.exists());
}

/// Options whose editor records the file, with the poll driven by hand.
struct Stubbed {
    base: Scratch,
    opened: RefCell<Vec<PathBuf>>,
}

impl Stubbed {
    fn new() -> Stubbed {
        Stubbed {
            base: Scratch::new(),
            opened: RefCell::default(),
        }
    }
    fn start_with(&self, ticker: Ticker, timeout: Duration) -> FallbackSession {
        let open = |f: &Path| {
            self.opened.borrow_mut().push(f.to_path_buf());
            Ok(())
        };
        let opts = FallbackOptions {
            open_editor: Some(&open),
            ticker,
            timeout,
            ..FallbackOptions::new("GITHUB_TOKEN", seamed(self.base.path()))
        };
        start_fallback(&opts).expect("started")
    }
    fn start(&self) -> FallbackSession {
        self.start_with(Ticker::Manual, Duration::from_secs(600))
    }
}

fn value(read: FallbackRead) -> String {
    match read {
        FallbackRead::Value(v) => v,
        other => panic!("expected a value, got {other:?}"),
    }
}

#[test]
fn ts_secret_fallback_start_fallback_opens_the_editor_reads_a_stable_save_once_then_deletes() {
    let stub = Stubbed::new();
    let s = stub.start();
    let path = s.path().to_path_buf();
    assert_eq!(stub.opened.borrow().as_slice(), std::slice::from_ref(&path));
    fs::write(&path, "  ghp_value-from-the-text-file  \r\n").expect("save");
    s.poll();
    assert!(path.exists(), "one sighting is not a stable save yet");
    s.poll();
    assert_eq!(value(s.wait()), "  ghp_value-from-the-text-file  \r\n");
    assert!(!path.exists());
    assert!(!path.parent().expect("dir").exists());
}

#[test]
fn ts_secret_fallback_start_fallback_a_whitespace_only_save_is_not_taken() {
    let stub = Stubbed::new();
    let s = stub.start();
    fs::write(s.path(), "\r\n  \r\n").expect("save");
    s.poll();
    s.poll();
    assert!(s.path().exists());
    assert_eq!(s.try_wait(), None);
    fs::write(s.path(), "real-value").expect("save");
    s.poll();
    s.poll();
    assert_eq!(value(s.wait()), "real-value");
}

#[test]
fn ts_secret_fallback_start_fallback_an_oversized_file_is_refused_unread_and_wiped() {
    let stub = Stubbed::new();
    let s = stub.start();
    let size = usize::try_from(MAX_SECRET_FILE_BYTES + 1).expect("fits");
    fs::write(s.path(), vec![0x41; size]).expect("save");
    s.poll();
    assert!(matches!(s.wait(), FallbackRead::Refused(_)));
    assert!(!s.path().exists());
}

#[test]
fn ts_secret_fallback_start_fallback_dispose_before_a_save_resolves_closed_and_removes_everything()
{
    let stub = Stubbed::new();
    let s = stub.start();
    s.dispose();
    s.dispose();
    assert_eq!(s.wait(), FallbackRead::Closed);
    assert!(!s.path().parent().expect("dir").exists());
}

#[test]
fn ts_secret_fallback_start_fallback_an_editor_that_cannot_start_refuses_and_leaves_nothing() {
    let base = Scratch::new();
    let fail = |_: &Path| Err(io::Error::from(io::ErrorKind::NotFound));
    let opts = FallbackOptions {
        open_editor: Some(&fail),
        ticker: Ticker::Manual,
        ..FallbackOptions::new("GITHUB_TOKEN", seamed(base.path()))
    };
    let refused = start_fallback(&opts).expect_err("refused");
    assert_eq!(
        refused.to_string(),
        "no text editor could be opened on this computer"
    );
    assert_eq!(entries(base.path()).len(), 0);
}

#[test]
fn ts_secret_fallback_pure_helpers_decode_secret_file_reads_utf16le_and_strips_a_utf8_bom() {
    let mut le = vec![0xff, 0xfe];
    le.extend("key-1".encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(decode_secret_file(&le), "key-1");
    assert_eq!(decode_secret_file(b"\xef\xbb\xbfkey-2"), "key-2");
    assert_eq!(decode_secret_file(b"key-3"), "key-3");
}

#[test]
fn ts_secret_fallback_pure_helpers_icacls_parsing_only_the_users_own_aces_pass() {
    let path = "C:\\Users\\ada\\AppData\\Local\\Temp\\lucid-secret-ab12";
    let who = parse_whoami_user("\"desktop-1\\ada\",\"S-1-5-21-1-2-3-1001\"\r\n").expect("parses");
    assert_eq!(
        (who.name.as_str(), who.sid.as_str()),
        ("desktop-1\\ada", "S-1-5-21-1-2-3-1001")
    );
    let mine = format!(
        "{path} DESKTOP-1\\ada:(OI)(CI)(F)\r\n\r\nSuccessfully processed 1 files; Failed processing 0 files\r\n"
    );
    assert_eq!(parse_icacls_trustees(&mine, path), ["DESKTOP-1\\ada"]);
    assert!(icacls_user_only(&mine, path, &who));
    let shared = format!(
        "{path} DESKTOP-1\\ada:(OI)(CI)(F)\r\n    NT AUTHORITY\\SYSTEM:(I)(OI)(CI)(F)\r\n    BUILTIN\\Administrators:(I)(OI)(CI)(F)\r\n"
    );
    assert!(!icacls_user_only(&shared, path, &who));
    assert!(!icacls_user_only(
        "Successfully processed 0 files\r\n",
        path,
        &who
    ));
}

#[test]
fn ts_secret_fallback_pure_helpers_the_os_editor_is_a_fixed_program_with_the_path_as_its_own_argument()
 {
    let env = HashMap::new();
    assert_eq!(
        editor_command("C:\\t\\a b.txt", "win32", &env),
        ["C:\\Windows\\System32\\notepad.exe", "C:\\t\\a b.txt"]
    );
    assert_eq!(
        editor_command("/t/a.txt", "darwin", &env),
        ["open", "-e", "/t/a.txt"]
    );
    assert_eq!(
        editor_command("/t/a.txt", "linux", &env),
        ["xdg-open", "/t/a.txt"]
    );
}

#[test]
fn char_secret_fallback_the_interval_ticker_reads_a_save_without_being_driven() {
    let stub = Stubbed::new();
    let s = stub.start_with(
        Ticker::Every(Duration::from_millis(20)),
        Duration::from_secs(60),
    );
    fs::write(s.path(), "real-value").expect("save");
    assert_eq!(value(s.wait()), "real-value");
    assert!(!s.path().exists());
}

#[test]
fn char_secret_fallback_the_deadline_closes_the_session_and_removes_everything() {
    let stub = Stubbed::new();
    let s = stub.start_with(Ticker::Manual, Duration::from_millis(20));
    assert_eq!(s.wait(), FallbackRead::Closed);
    assert!(!s.path().parent().expect("dir").exists());
}

#[test]
fn char_secret_fallback_dropping_a_session_wipes_and_removes_its_folder() {
    let stub = Stubbed::new();
    let s = stub.start();
    let path = s.path().to_path_buf();
    drop(s);
    assert!(!path.parent().expect("dir").exists());
}

#[test]
fn char_secret_fallback_debug_never_prints_a_value() {
    let stub = Stubbed::new();
    let s = stub.start();
    fs::write(s.path(), "sk-fake-PRINTME").expect("save");
    s.poll();
    s.poll();
    let shown_session = format!("{s:?}");
    let read = s.wait();
    let shown = format!("{shown_session} {read:?}");
    assert!(!shown.contains("PRINTME"), "{shown}");
}

#[test]
fn char_secret_fallback_a_label_is_reduced_to_a_safe_file_name() {
    let base = Scratch::new();
    let name = |label: &str| {
        let made = create_user_only_file(label, &seamed(base.path())).expect("created");
        made.file
            .file_name()
            .expect("name")
            .to_string_lossy()
            .into_owned()
    };
    assert_eq!(name("../../etc/pass wd"), "paste-etc-pass-wd-here.txt");
    assert_eq!(name("\u{1f600}"), "paste-secret-here.txt");
    assert_eq!(
        name(&"a".repeat(60)),
        format!("paste-{}-here.txt", "a".repeat(40))
    );
}

#[test]
fn char_secret_fallback_decode_secret_file_handles_utf16be_and_odd_lengths() {
    assert_eq!(decode_secret_file(b"\xfe\xff\0k\0e\0y"), "key");
    assert_eq!(decode_secret_file(b"\xfe\xff\0k\0"), "k");
    assert_eq!(decode_secret_file(b"\xff\xfek\0e"), "k");
    assert_eq!(decode_secret_file(b""), "");
}

#[test]
fn char_secret_fallback_a_missing_file_is_already_wiped() {
    let d = Scratch::new();
    wipe_and_delete(&d.path().join("gone")).expect("nothing to do");
}

#[cfg(unix)]
#[test]
fn char_secret_fallback_group_or_world_bits_are_not_user_only() {
    use std::os::unix::fs::PermissionsExt;
    let d = Scratch::new();
    let f = d.path().join("f");
    fs::write(&f, "x").expect("write");
    for (mode, expected) in [(0o600, true), (0o700, true), (0o640, false), (0o604, false)] {
        fs::set_permissions(&f, fs::Permissions::from_mode(mode)).expect("chmod");
        assert_eq!(is_user_only(&f, "linux"), expected, "{mode:o}");
    }
    assert!(!is_user_only(&d.path().join("missing"), "linux"));
    assert!(restrict_to_user(&d.path().join("missing"), "linux").is_err());
}

#[cfg(unix)]
#[test]
fn char_secret_fallback_the_sweep_never_follows_a_link_out_of_the_temp_base() {
    let base = Scratch::new();
    let outside = Scratch::new();
    let victim = outside.path().join("keep.txt");
    fs::write(&victim, "keep me").expect("write");
    let orphan = base.path().join("lucid-secret-orphan");
    fs::create_dir(&orphan).expect("mkdir");
    std::os::unix::fs::symlink(&victim, orphan.join("file-link")).expect("link");
    std::os::unix::fs::symlink(outside.path(), base.path().join("lucid-secret-dirlink"))
        .expect("link");
    let opts = SweepOptions {
        bases: Some(vec![base.path().to_path_buf()]),
        ..SweepOptions::new(host(base.path()))
    };
    let r = sweep_orphan_temp_dirs(&[FALLBACK_DIR_PREFIX], &opts);
    assert_eq!(
        r,
        SweepResult {
            removed: 1,
            kept: 0
        }
    );
    assert_eq!(fs::read_to_string(&victim).expect("intact"), "keep me");
}

#[cfg(unix)]
#[test]
fn char_secret_fallback_a_workspace_child_named_like_a_parent_is_still_inside_the_workspace() {
    let root = Scratch::new();
    let workspace = root.path().join("project");
    let odd = workspace.join("..cache");
    fs::create_dir_all(&odd).expect("mkdir");
    let opts = DirOptions {
        workspace: Some(workspace),
        ..dirs(root.path(), &[&odd])
    };
    assert!(private_temp_base(&opts).is_err());
}

#[test]
fn char_secret_fallback_the_platform_temp_candidates() {
    let root = Scratch::new();
    let mut h = host(root.path());
    h.platform = "linux".into();
    h.env.insert("XDG_RUNTIME_DIR".into(), "/run/user/1".into());
    h.env.insert("TMPDIR".into(), "/var/t/".into());
    assert_eq!(
        temp_base_candidates(&h),
        [PathBuf::from("/run/user/1"), PathBuf::from("/var/t")]
    );
    h.platform = "darwin".into();
    h.env.remove("TMPDIR");
    assert_eq!(temp_base_candidates(&h), [PathBuf::from("/tmp")]);
    h.platform = "win32".into();
    h.env.insert("TEMP".into(), "C:\\T\\".into());
    h.env.insert("LOCALAPPDATA".into(), "C:\\L".into());
    let got = temp_base_candidates(&h);
    assert_eq!(got[0], PathBuf::from("C:\\T"));
    assert_eq!(got[1], Path::new("C:\\L").join("Temp"));
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
}

/// Root ignores the permissions some tests rely on. `ours` is something this process created.
#[cfg(unix)]
fn is_root(ours: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    fs::metadata(ours).expect("metadata").uid() == 0
}

#[cfg(unix)]
#[test]
fn char_secret_fallback_a_file_that_cannot_be_removed_is_reported_and_retried_on_drop() {
    let stub = Stubbed::new();
    if is_root(stub.base.path()) {
        return;
    }
    let s = stub.start();
    let file = s.path().to_path_buf();
    let dir = file.parent().expect("dir").to_path_buf();
    fs::write(&file, "sk-fake-LEFT").expect("save");
    set_mode(&file, 0o400);
    set_mode(&dir, 0o500);
    s.poll();
    s.poll();
    let (read, left) = (s.wait(), s.left_behind());
    let on_disk = fs::read_to_string(&file);
    // Restored before the assertions, so a failure still lets the scratch folder be removed.
    set_mode(&dir, 0o700);
    set_mode(&file, 0o600);
    assert_eq!(value(read), "sk-fake-LEFT");
    assert_eq!(on_disk.expect("still there"), "sk-fake-LEFT");
    assert!(left, "the caller is told the file was left behind");
    drop(s);
    assert!(!dir.exists(), "dropping the session tries again");

    let s = stub.start();
    s.dispose();
    assert!(!s.left_behind());
}

#[test]
fn char_secret_fallback_settling_zeroes_the_bytes_before_the_file_is_deleted() {
    let stub = Stubbed::new();
    for saved in [true, false] {
        let s = stub.start();
        // A second name for the same file, so its bytes can be read after the delete.
        let link = stub.base.path().join(format!("link-{saved}"));
        fs::hard_link(s.path(), &link).expect("hard link");
        fs::write(s.path(), "sk-fake-ZERO").expect("save");
        if saved {
            s.poll();
            s.poll();
            assert_eq!(value(s.wait()), "sk-fake-ZERO");
        } else {
            s.dispose();
        }
        assert!(!s.path().exists());
        assert_eq!(fs::read(&link).expect("link"), [0u8; 12], "saved={saved}");
    }
}

#[cfg(unix)]
#[test]
fn char_secret_fallback_a_fifo_in_place_of_the_secret_file_does_not_hang_the_poll() {
    let stub = Stubbed::new();
    let s = Arc::new(stub.start());
    fs::remove_file(s.path()).expect("remove");
    let made = std::process::Command::new("mkfifo")
        .arg(s.path())
        .status()
        .expect("mkfifo");
    assert!(made.success());
    let (done, waited) = mpsc::channel();
    let poller = Arc::clone(&s);
    std::thread::spawn(move || {
        poller.poll();
        done.send(()).expect("the test is waiting");
    });
    // The limit only runs out when the open blocks.
    waited
        .recv_timeout(Duration::from_secs(10))
        .expect("the poll returned");
    assert_eq!(s.try_wait(), None);
}

#[test]
fn char_secret_fallback_an_editor_that_panics_leaves_nothing() {
    let base = Scratch::new();
    let panics = |_: &Path| -> io::Result<()> { panic!("editor") };
    let opts = FallbackOptions {
        open_editor: Some(&panics),
        ticker: Ticker::Manual,
        ..FallbackOptions::new("GITHUB_TOKEN", seamed(base.path()))
    };
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| start_fallback(&opts)));
    assert!(outcome.is_err());
    assert_eq!(entries(base.path()).len(), 0);
}

#[cfg(unix)]
#[test]
fn char_secret_fallback_a_symlinked_owner_marker_is_not_believed() {
    let base = Scratch::new();
    let outside = Scratch::new();
    let pid_file = outside.path().join("pid");
    let live = std::os::unix::process::parent_id().to_string();
    fs::write(&pid_file, &live).expect("pid");
    let orphan = leftover(base.path(), "lucid-secret-linked", None);
    std::os::unix::fs::symlink(&pid_file, orphan.join("owner.pid")).expect("symlink");
    let opts = SweepOptions {
        bases: Some(vec![base.path().to_path_buf()]),
        ..SweepOptions::new(host(base.path()))
    };
    let r = sweep_orphan_temp_dirs(&[FALLBACK_DIR_PREFIX], &opts);
    assert_eq!(
        r,
        SweepResult {
            removed: 1,
            kept: 0
        }
    );
    assert_eq!(fs::read_to_string(&pid_file).expect("untouched"), live);
}

#[cfg(unix)]
#[test]
fn char_secret_fallback_a_live_owner_we_may_not_signal_keeps_its_folder() {
    let base = Scratch::new();
    // Signalling pid 1 is refused (EPERM) for anyone but root.
    if is_root(base.path()) {
        return;
    }
    let orphan = leftover(base.path(), "lucid-secret-init", Some(1));
    let opts = SweepOptions {
        bases: Some(vec![base.path().to_path_buf()]),
        ..SweepOptions::new(host(base.path()))
    };
    let r = sweep_orphan_temp_dirs(&[FALLBACK_DIR_PREFIX], &opts);
    assert_eq!(
        r,
        SweepResult {
            removed: 0,
            kept: 1
        }
    );
    assert!(orphan.exists());
}
