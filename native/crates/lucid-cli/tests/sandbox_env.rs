// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The sandbox reads its variables as Bun reads them: of a variable that is there twice the last one counts, and a
//! policy file whose name is not text is a policy that cannot be used. The test starts itself again with an
//! environment block built byte for byte, which `Command` cannot do.
#![cfg(target_os = "linux")]

use std::ffi::{CString, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;

use lucid_cli::sandbox::{live_resolution, require_isolation};

const NAME: &str = "variables_of_the_sandbox_are_read_as_bun_reads_them";
/// Set in the two later runs: which one this is.
const STAGE: &str = "LUCID_SANDBOX_ENV_STAGE";
/// The environment of the last run, one entry per line of the file named here.
const BLOCK: &str = "LUCID_SANDBOX_ENV_BLOCK";

/// Replaces this process with the same test, with exactly these environment entries.
fn start_with(block: &[u8]) {
    let c = |bytes: &[u8]| CString::new(bytes).expect("no NUL");
    let exe = c(std::env::current_exe()
        .expect("this test")
        .as_os_str()
        .as_bytes());
    let args = [
        exe.clone(),
        c(b"--exact"),
        c(NAME.as_bytes()),
        c(b"--nocapture"),
    ];
    let mut env: Vec<CString> = block
        .split(|b| *b == b'\n')
        .filter(|e| !e.is_empty())
        .map(c)
        .collect();
    env.push(c(format!("{STAGE}=answer").as_bytes()));
    let pointers = |list: &[CString]| {
        list.iter()
            .map(|s| s.as_ptr())
            .chain([std::ptr::null()])
            .collect::<Vec<_>>()
    };
    let (argument_list, environment) = (pointers(&args), pointers(&env));
    // SAFETY: both arrays end in null and point into strings that live until the call returns, which it does only
    // when it failed.
    unsafe { libc::execve(exe.as_ptr(), argument_list.as_ptr(), environment.as_ptr()) };
    panic!("execve: {}", std::io::Error::last_os_error());
}

/// What a run of this test with exactly the entries `block` answers.
fn answer(scratch: &Path, block: &[&[u8]]) -> String {
    let file = scratch.join("block");
    std::fs::write(&file, block.join(&b'\n')).expect("the block");
    let out = Command::new(std::env::current_exe().expect("this test"))
        .args(["--exact", NAME, "--nocapture"])
        .env(STAGE, "exec")
        .env(BLOCK, &file)
        .output()
        .expect("the second run");
    let said = String::from_utf8_lossy(&out.stdout);
    let line = said.lines().find_map(|l| l.split_once("answered: "));
    line.unwrap_or_else(|| panic!("no answer: {said}"))
        .1
        .to_owned()
}

#[test]
fn variables_of_the_sandbox_are_read_as_bun_reads_them() {
    match std::env::var(STAGE).as_deref() {
        Ok("exec") => {
            let file = std::env::var_os(BLOCK).expect("the block");
            start_with(&std::fs::read(file).expect("the block"));
        }
        Ok(_) => {
            let backend = live_resolution("/nonexistent", "/nonexistent").map(|r| r.backend.name());
            println!("answered: {} {backend:?}", require_isolation());
            return;
        }
        Err(_) => {}
    }
    let scratch =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("twice-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("scratch folder");
    let policy = scratch.join("policy.json");
    std::fs::write(
        &policy,
        r#"{"security":{"exec":{"requireIsolation":true}}}"#,
    )
    .expect("policy");
    let named = [b"LUCID_MANAGED_CONFIG=", policy.as_os_str().as_bytes()].concat();
    let nothing: &[u8] = b"LUCID_MANAGED_CONFIG=/nonexistent/policy.json";
    let system: &[u8] = b"PATH=/usr/bin";
    let nowhere: &[u8] = b"PATH=/nonexistent";

    let with_system = answer(&scratch, &[system]);
    let with_nowhere = answer(&scratch, &[nowhere]);
    if with_system == with_nowhere {
        assert!(
            std::env::var_os("CI").is_none(),
            "no bwrap in /usr/bin that can build a sandbox on this CI machine"
        );
        println!("skipped, the PATH half: no bwrap in /usr/bin that can build a sandbox here");
    }
    assert_eq!(answer(&scratch, &[nowhere, system]), with_system);
    assert_eq!(answer(&scratch, &[system, nowhere]), with_nowhere);

    let required = answer(&scratch, &[nowhere, &named]);
    assert!(required.starts_with("true Err("), "{required}");
    assert_eq!(answer(&scratch, &[nowhere, nothing, &named]), required);
    assert_eq!(answer(&scratch, &[nowhere, &named, nothing]), with_nowhere);
    assert_eq!(
        answer(&scratch, &[nowhere, &named, b"LUCID_MANAGED_CONFIG="]),
        with_nowhere
    );

    // A name that is not text, with the policy where its text reading leads.
    let shown = scratch.join("d\u{FFFD}");
    std::fs::create_dir_all(&shown).expect("folder");
    std::fs::copy(&policy, shown.join("p.json")).expect("policy");
    let odd = scratch.join(OsStr::from_bytes(b"d\xff")).join("p.json");
    let odd = [b"LUCID_MANAGED_CONFIG=", odd.as_os_str().as_bytes()].concat();
    let answered = answer(&scratch, &[nowhere, &odd]);
    assert!(answered.starts_with("true Err("), "{answered}");
    let _ = std::fs::remove_dir_all(&scratch);
}
