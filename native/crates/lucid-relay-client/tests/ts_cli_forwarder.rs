//! Port of `desktop/cli_forwarder.test.ts`.
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use lucid_relay_client::cli_forwarder::{
    FORWARDER_MARKER, ForwarderOutcome, install_cli_forwarder,
};

static SEQ: AtomicUsize = AtomicUsize::new(0);

/// mkdtempSync stand-in: a fresh, unique dir under the system temp dir.
fn mkdtemp() -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!("lucid-fwd-rs-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).expect("create temp dir");
    p
}

struct Fixture {
    local_app_data: PathBuf,
    resources_path: PathBuf,
    file: PathBuf,
}

fn fixture() -> Fixture {
    let root = mkdtemp();
    let resources_path = root.join("resources");
    fs::create_dir_all(resources_path.join("repo").join("bin")).expect("create bin dir");
    fs::write(
        resources_path.join("repo").join("bin").join("lucid.exe"),
        "MZ",
    )
    .expect("write lucid.exe");
    Fixture {
        local_app_data: root.join("local"),
        resources_path,
        file: root
            .join("local")
            .join("Microsoft")
            .join("WindowsApps")
            .join("lucid.cmd"),
    }
}

fn install(f: &Fixture) -> ForwarderOutcome {
    install_cli_forwarder(&f.local_app_data, &f.resources_path)
}

#[test]
fn ts_cli_forwarder_writes_a_marked_forwarder_that_calls_the_installed_bin_lucid_exe_then_leaves_a_current_one_alone()
 {
    let f = fixture();
    assert_eq!(install(&f), ForwarderOutcome::Written);
    let text = fs::read_to_string(&f.file).unwrap();
    assert!(
        text.split("\r\n")
            .nth(1)
            .unwrap()
            .starts_with(FORWARDER_MARKER)
    );
    let exe = f.resources_path.join("repo").join("bin").join("lucid.exe");
    assert!(text.contains(&format!("\"{}\" %*", exe.to_str().unwrap())));
    assert_eq!(install(&f), ForwarderOutcome::Current);
}

#[test]
fn ts_cli_forwarder_a_lucid_cmd_that_is_not_ours_is_never_overwritten() {
    let f = fixture();
    fs::create_dir_all(f.local_app_data.join("Microsoft").join("WindowsApps")).unwrap();
    fs::write(&f.file, "@echo off\r\nrem my own lucid tool\r\n").unwrap();
    assert_eq!(install(&f), ForwarderOutcome::Foreign);
    assert_eq!(
        fs::read_to_string(&f.file).unwrap(),
        "@echo off\r\nrem my own lucid tool\r\n"
    );
}

#[test]
fn ts_cli_forwarder_ours_is_rewritten_when_the_install_moved() {
    let f = fixture();
    fs::create_dir_all(f.local_app_data.join("Microsoft").join("WindowsApps")).unwrap();
    fs::write(
        &f.file,
        format!("@echo off\r\n{FORWARDER_MARKER}: old\r\n\"C:\\old\\lucid.cmd\" %*\r\n"),
    )
    .unwrap();
    assert_eq!(install(&f), ForwarderOutcome::Written);
    assert!(!fs::read_to_string(&f.file).unwrap().contains("C:\\old"));
}

#[test]
fn ts_cli_forwarder_an_install_without_bin_lucid_exe_writes_nothing() {
    let local = mkdtemp();
    let resources = std::env::temp_dir().join("no-such-resources");
    assert_eq!(
        install_cli_forwarder(&local, &resources),
        ForwarderOutcome::NoTarget
    );
}
