// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One write is stopped with SIGKILL before each of its file-changing libc calls, and after every stop
//! the next start is asked what it sees. A preload library, compiled here with `cc`, does the stopping.

#![cfg(target_os = "linux")]
#![expect(
    clippy::unwrap_used,
    reason = "helpers of tests: a panic is the failed assertion"
)]

mod common;

use std::fs;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use common::*;
use lucid_vault::engine_vault::*;

/// Counts the calls that change files in the vault folder, every `write` to a file and every `fsync`,
/// and kills the process before call number `KILL_AT`, saying which call that was.
const PRELOAD: &str = r#"
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <sys/types.h>
static int n;
static void step(const char *op, const char *a) {
  const char *k = getenv("KILL_AT");
  if (!k || ++n != atoi(k)) return;
  char m[900];
  const char *x = a ? strrchr(a, '/') : 0;
  int l = snprintf(m, sizeof m, "STOP before %s %s\n", op, x ? x + 1 : "");
  ssize_t (*w)(int, const void *, size_t) = dlsym(RTLD_NEXT, "write");
  w(2, m, l);
  kill(getpid(), SIGKILL);
  for (;;) pause();
}
static int v(const char *p) { return p && strstr(p, "-vault/"); }
int rename(const char *a, const char *b) {
  if (v(a)) step("rename", a);
  int (*f)(const char *, const char *) = dlsym(RTLD_NEXT, "rename");
  return f(a, b);
}
int unlink(const char *a) {
  if (v(a)) step("unlink", a);
  int (*f)(const char *) = dlsym(RTLD_NEXT, "unlink");
  return f(a);
}
int link(const char *a, const char *b) {
  if (v(a)) step("link", a);
  int (*f)(const char *, const char *) = dlsym(RTLD_NEXT, "link");
  return f(a, b);
}
int linkat(int c, const char *a, int d, const char *b, int e) {
  if (v(a)) step("link", a);
  int (*f)(int, const char *, int, const char *, int) = dlsym(RTLD_NEXT, "linkat");
  return f(c, a, d, b, e);
}
int fsync(int fd) {
  step("fsync", 0);
  int (*f)(int) = dlsym(RTLD_NEXT, "fsync");
  return f(fd);
}
ssize_t write(int fd, const void *b, size_t l) {
  if (fd > 2) step("write", 0);
  ssize_t (*f)(int, const void *, size_t) = dlsym(RTLD_NEXT, "write");
  return f(fd, b, l);
}
int open64(const char *p, int fl, ...) {
  va_list q;
  va_start(q, fl);
  int m = va_arg(q, int);
  va_end(q);
  if (v(p) && (fl & O_CREAT)) step("create", p);
  int (*f)(const char *, int, ...) = dlsym(RTLD_NEXT, "open64");
  return f(p, fl, m);
}
"#;

const DIR: &str = "LUCID_CRASH_VAULT";
const KEY: &str = "LUCID_CRASH_KEY";

fn open(dir: &Path, key: &Path) -> EngineVault {
    EngineVault::with_store(dir, crypto(), Some(Box::new(FileStore::new(key))))
}

/// The process that gets killed. Does nothing unless the sweep below started it.
#[test]
fn crash_child() {
    let (Some(dir), Some(key)) = (std::env::var_os(DIR), std::env::var_os(KEY)) else {
        return;
    };
    open(Path::new(&dir), Path::new(&key))
        .update(delta(&[("new", "NEWVALUE")], &[]))
        .expect("stored");
}

fn preload(s: &Scratch) -> PathBuf {
    let (source, library) = (s.0.join("stop.c"), s.0.join("stop.so"));
    fs::write(&source, PRELOAD).unwrap();
    let built = Command::new("cc")
        .args(["-shared", "-fPIC", "-o"])
        .args([&library, &source])
        .arg("-ldl")
        .status()
        .expect("cc");
    assert!(built.success(), "cc failed to build the preload library");
    library
}

fn files(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect()
}

/// The dead writer's lock, made old enough to be taken over now.
fn age_lock(dir: &Path) {
    let lock = dir.join("secrets.lock");
    let Ok(body) = fs::read(&lock) else {
        return;
    };
    if !body.is_empty() {
        fs::write(&lock, br#"{"ts":1}"#).unwrap();
    }
    let file = fs::File::options().write(true).open(&lock).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(120))
        .unwrap();
}

/// Kills the write before call 1, 2, 3 and so on until it completes, and returns the stops.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the two cases of one sweep"
)]
fn sweep(unopenable: bool) -> Vec<String> {
    let mut stops = Vec::new();
    for k in 1..40 {
        let s = Scratch::new("crash");
        let library = preload(&s);
        let (dir, key) = (s.vault(), s.0.join("key"));
        open(&dir, &key)
            .update(delta(&[("old", "OLDVALUE")], &[]))
            .unwrap();
        if unopenable {
            fs::write(&key, random_key().expose()).unwrap();
        }
        let file = dir.join(SECRETS_FILE);
        let before = fs::read(&file).unwrap();
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["crash_child", "--exact", "--nocapture", "--test-threads=1"])
            .env("LD_PRELOAD", &library)
            .env("KILL_AT", k.to_string())
            .env(DIR, &dir)
            .env(KEY, &key)
            .output()
            .expect("child");
        if out.status.success() {
            return stops;
        }
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.signal(), Some(9), "#{k}: {said}");
        let stop = said.lines().find_map(|l| l.strip_prefix("STOP before "));
        let stop = format!("#{k} before {}", stop.expect("the stop").trim_end());

        for f in files(&dir) {
            let bytes = fs::read(&f).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            assert!(
                !text.contains("OLDVALUE") && !text.contains("NEWVALUE"),
                "{stop}: plaintext in {}",
                f.display()
            );
        }
        assert!(file.exists(), "{stop}: the vault reads as empty");
        let v = open(&dir, &key);
        let (status, read) = (v.status(), v.read());
        let listed = || {
            let held = |n: &String| fs::read(dir.join(n)).is_ok_and(|b| b == before);
            status.set_aside_files.iter().any(held)
        };
        if unopenable {
            // Either still under its name and said not to open, or named as set aside.
            let in_place = fs::read(&file).unwrap() == before;
            assert!(
                (in_place && status.state == VaultState::Unreadable) || listed(),
                "{stop}: {status:?}"
            );
        } else {
            assert_eq!(status.state, VaultState::Ok, "{stop}: {status:?}");
            assert_eq!(read.entries["old"].value.expose(), "OLDVALUE", "{stop}");
        }

        age_lock(&dir);
        v.update(delta(&[("next", "n")], &[]))
            .unwrap_or_else(|e| panic!("{stop}: the next write: {e}"));
        assert_eq!(v.read().entries["next"].value.expose(), "n", "{stop}");
        if unopenable {
            let after = v.status();
            let held = |n: &String| fs::read(dir.join(n)).is_ok_and(|b| b == before);
            assert!(after.set_aside_files.iter().any(held), "{stop}: {after:?}");
        }
        stops.push(stop);
    }
    panic!("the write never completed: {stops:?}");
}

#[test]
fn char_engine_vault_every_stop_of_a_write_leaves_a_vault_that_opens_or_is_reported() {
    for unopenable in [false, true] {
        let stops = sweep(unopenable);
        println!("unopenable={unopenable}: {stops:#?}");
        let names = |op: &str| stops.iter().any(|s| s.contains(op));
        assert!(names("before write") && names("before rename") && names("before fsync"));
        assert_eq!(names("before link"), unopenable, "{stops:#?}");
    }
}
