// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![allow(dead_code, reason = "shared helpers: each test crate uses a subset")]
#![expect(clippy::unwrap_used, unreachable_pub, reason = "test helpers")]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::Value;

static N: AtomicU32 = AtomicU32::new(0);

/// A unique temp dir, removed on drop.
pub struct Tmp(pub PathBuf);

impl Tmp {
    pub fn new(tag: &str) -> Tmp {
        let p = std::env::temp_dir().join(format!(
            "lw-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&p).unwrap();
        Tmp(p)
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
    /// Write a file (parents created).
    pub fn write(&self, rel: &str, content: &str) {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, content).unwrap();
    }
    pub fn mkdir(&self, rel: &str) {
        fs::create_dir_all(self.0.join(rel)).unwrap();
    }
    pub fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join(rel)).unwrap()
    }
    pub fn exists(&self, rel: &str) -> bool {
        self.0.join(rel).exists()
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Numbers compare numerically (1 == 1.0).
pub fn jeq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| jeq(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| jeq(v, w)))
        }
        _ => a == b,
    }
}

/// Runs `f` over every {in, out} record of `fixture[key]`; needs at least `min` records.
pub fn replay(fixture: &str, key: &str, min: usize, f: impl Fn(&Value) -> Value) {
    let v: Value = serde_json::from_str(fixture).expect("fixture parses");
    let recs = v[key].as_array().unwrap_or_else(|| panic!("{key} missing"));
    assert!(recs.len() >= min, "{key}: only {} cases", recs.len());
    for r in recs {
        let got = f(&r["in"]);
        assert!(
            jeq(&got, &r["out"]),
            "{key}\nin:   {}\nwant: {}\ngot:  {got}",
            r["in"],
            r["out"]
        );
    }
}
