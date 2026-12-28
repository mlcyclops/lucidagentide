// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A PATH with an entry that is not text is still a PATH: the system's bwrap is found behind such an entry, and
//! one inside it is not a reason to start without a sandbox. `/bin/bash` sets PATH, byte for byte, for a second
//! run of this test, which asks for the backend of the machine.
#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use lucid_cli::sandbox::live_resolution;

const NAME: &str = "a_path_that_is_not_text_does_not_lose_bwrap";
const SECOND: &str = "LUCID_SANDBOX_BYTES_SECOND_RUN";

/// What this test, run by `script` with `$SCRATCH` set, is answered.
fn answer(script: &str, scratch: &Path) -> String {
    let out = Command::new("/bin/bash")
        .args(["-c", script])
        .arg(std::env::current_exe().expect("this test"))
        .args(["--exact", NAME, "--nocapture"])
        .env(SECOND, "1")
        .env("SCRATCH", scratch)
        .output()
        .expect("/bin/bash");
    let said = String::from_utf8_lossy(&out.stdout);
    let line = said.lines().find_map(|l| l.split_once("answered: "));
    line.unwrap_or_else(|| panic!("no answer: {said}"))
        .1
        .to_owned()
}

#[test]
fn a_path_that_is_not_text_does_not_lose_bwrap() {
    if std::env::var_os(SECOND).is_some() {
        println!(
            "answered: {:?}",
            live_resolution("/nonexistent", "/nonexistent")
        );
        return;
    }
    let scratch =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("bytes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("scratch folder");

    let plain = answer(r#"PATH=/usr/bin exec "$0" "$@""#, &scratch);
    let behind = answer(r#"PATH=$'/nope\xff:/usr/bin' exec "$0" "$@""#, &scratch);
    assert_eq!(
        behind, plain,
        "the answer changed with an entry that is not text"
    );

    let inside = r#"odd="$SCRATCH/odd"$'\xff'
        printf '#!/bin/sh\n' > "$SCRATCH/bwrap" && /bin/mkdir "$odd" && /bin/cp "$SCRATCH/bwrap" "$odd/bwrap" &&
        /bin/chmod 755 "$odd/bwrap" && PATH="$odd" exec "$0" "$@""#;
    let only = answer(inside, &scratch);
    assert!(only.starts_with("Err("), "{only}");

    // The entry that is not text was really there for bwrap to be in.
    let odd = std::fs::read_dir(&scratch)
        .expect("scratch folder")
        .filter_map(Result::ok)
        .find(|e| e.file_name().to_str().is_none())
        .expect("the folder bash made");
    let mode = std::fs::metadata(odd.path().join("bwrap"))
        .expect("bwrap")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o755);
    let _ = std::fs::remove_dir_all(&scratch);
}
