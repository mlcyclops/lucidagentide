// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A library, compiled here with `cc`, that kills a program before one of its file-changing libc calls.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use crate::common::Scratch;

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

/// The library, for `LD_PRELOAD`.
pub(crate) fn preload(s: &Scratch) -> PathBuf {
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
