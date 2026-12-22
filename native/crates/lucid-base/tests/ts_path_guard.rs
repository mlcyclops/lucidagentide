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
