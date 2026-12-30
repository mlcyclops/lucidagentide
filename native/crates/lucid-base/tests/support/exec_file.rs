// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Executable files that tests run at once. Included with `#[path]` by the tests that need it.

/// Writes `contents` to `path` and makes it executable, from another process that has ended when this returns. So no
/// thread here ever holds the file open for writing: a program that another test starts would carry that descriptor
/// until its own exec, and running the file would fail with "Text file busy".
pub(crate) fn executable(path: impl AsRef<std::path::Path>, contents: impl AsRef<[u8]>) {
    use std::io::Write as _;

    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", "/bin/cat > \"$0\" && /bin/chmod 755 \"$0\""])
        .arg(path.as_ref())
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("sh starts");
    let mut stdin = child.stdin.take().expect("piped");
    stdin.write_all(contents.as_ref()).expect("contents");
    drop(stdin);
    assert!(child.wait().expect("sh ends").success(), "file written");
}
