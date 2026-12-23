// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-holder stage`, the real program: killed while it copies, then run again. Only processes started here.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

const HOLDER: &str = env!("CARGO_BIN_EXE_lucid-holder");

fn names(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    all.sort();
    all
}

#[test]
fn a_stage_killed_in_the_middle_is_made_again_in_full() {
    let t: PathBuf = std::env::temp_dir().join(format!("lucid-stage-kill-{}", std::process::id()));
    let _ = fs::remove_dir_all(&t);
    let from = t.join("resources");
    for d in 0..40 {
        fs::create_dir_all(from.join("repo").join(format!("d{d}"))).unwrap();
    }
    for i in 0..4000 {
        fs::write(from.join("repo").join(format!("d{}", i % 40)).join(format!("f{i}")), [7u8; 512]).unwrap();
    }
    let mut killed_midway = 0;
    for round in 0..8u64 {
        let root = t.join(format!("root{round}"));
        let to = root.join("k");
        let run = || {
            let mut c = Command::new(HOLDER);
            c.arg("stage").arg("--from").arg(&from).arg("--to").arg(&to).args(["--dir", "repo"]);
            c.stdout(std::process::Stdio::null());
            c
        };
        let mut child = run().spawn().unwrap();
        let started = Instant::now();
        while !root.join(format!("k.partial-{}", child.id())).exists() && !to.exists() && started.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        std::thread::sleep(std::time::Duration::from_millis(round * 3));
        let _ = child.kill();
        let _ = child.wait();
        if !to.exists() {
            killed_midway += 1;
        }
        assert!(
            !to.exists() || to.join(".complete").is_file(),
            "round {round}: an unfinished copy took the name"
        );
        assert!(
            run().status().unwrap().success(),
            "round {round}: the lock of the killed one is free"
        );
        assert_eq!(names(&root), [".stage.lock", "k"], "round {round}");
        let files: usize = (0..40)
            .map(|d| fs::read_dir(to.join("repo").join(format!("d{d}"))).unwrap().count())
            .sum();
        assert_eq!(files, 4000, "round {round}");
    }
    assert!(killed_midway > 0, "no round was killed in the middle");
    fs::remove_dir_all(&t).unwrap();
}
