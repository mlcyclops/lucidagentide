// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/path_guard.test.ts` (3 tests, describe "pathWithin").
//! POSIX paths: the TS test compares against node `resolve`, which is platform specific.
#![cfg(unix)]

use lucid_base::path_guard::path_within;

const ROOT: &str = "/home/user";

#[test]
fn ts_path_guard_accepts_the_root_itself_and_descendants() {
    assert_eq!(path_within(ROOT, ROOT).as_deref(), Some(ROOT));
    assert_eq!(
        path_within(ROOT, &format!("{ROOT}/projects")).as_deref(),
        Some("/home/user/projects")
    );
    assert_eq!(
        path_within(ROOT, "projects/app").as_deref(),
        Some("/home/user/projects/app")
    );
}

#[test]
fn ts_path_guard_rejects_traversal_that_escapes_the_root() {
    assert_eq!(path_within(ROOT, "../../etc/passwd"), None);
    assert_eq!(path_within(ROOT, &format!("{ROOT}/../secret")), None);
    assert_eq!(path_within(ROOT, "/etc/passwd"), None);
}

#[test]
fn ts_path_guard_rejects_the_sibling_prefix_bypass() {
    // /home/user-evil shares the /home/user prefix but is NOT inside it.
    assert_eq!(path_within(ROOT, "/home/user-evil"), None);
}

/// The current folder is asked for only when it is needed. The check runs in a child of this test,
/// whose current folder has been removed.
#[test]
fn char_path_guard_absolute_paths_need_no_current_folder() {
    const INSIDE: &str = "LUCID_TEST_PATH_GUARD_NO_CWD";
    if std::env::var_os(INSIDE).is_some() {
        assert!(std::env::current_dir().is_err(), "the folder still exists");
        assert_eq!(
            path_within(ROOT, "projects").as_deref(),
            Some("/home/user/projects")
        );
        assert_eq!(path_within(ROOT, "/etc/passwd"), None);
        assert_eq!(path_within("relative", "/etc/passwd"), None);
        return;
    }
    let dir = std::env::temp_dir().join(format!("lucid-path-guard-{}", std::process::id()));
    std::fs::create_dir(&dir).expect("mkdir");
    let out = std::process::Command::new("sh")
        .args(["-c", r#"rmdir "$PWD" && exec "$0" --exact "$1""#])
        .arg(std::env::current_exe().expect("exe"))
        .arg("char_path_guard_absolute_paths_need_no_current_folder")
        .current_dir(&dir)
        .env(INSIDE, "1")
        .output()
        .expect("child test");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("1 passed"), "{said}");
}
