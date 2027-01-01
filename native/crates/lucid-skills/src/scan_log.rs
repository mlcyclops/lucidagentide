// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The recorded scan verdicts of the skill directory (port of `desktop/skills_scan_log.ts`, P-SKILL.4): an
//! append-only JSONL, `~/.omp/lucid-skill-scans.jsonl`, the latest verdict per skill winning. It records a
//! verdict and never releases trust: a `trusted` one stands only for the content it names.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use lucid_policy::json::Value;
use lucid_session::util::{js_number, js_trim};
use serde::Serialize;

use crate::gov::TrustLabel;
use crate::lock::Locks;
use crate::real_file;
use crate::skill_publish::{LOCK_WAIT, now_iso, sha256_hex};
use crate::values::text;

/// The most of the ledger's end that is read.
const MAX_LEDGER_BYTES: u64 = 16 * 1024 * 1024;

/// One verdict.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct ScanVerdict {
    /// The label.
    pub trust: TrustLabel,
    /// How many findings, a JS number.
    #[serde(serialize_with = "crate::values::number")]
    pub findings: f64,
    /// ISO time.
    pub at: String,
    /// The SHA-256 of the `SKILL.md` the gate read, hex. Kept in the ledger, not sent to the client.
    #[serde(skip)]
    pub sha256: Option<String>,
}

impl ScanVerdict {
    /// Whether the verdict stands for the `SKILL.md` that `content` reads. One that restricts stays with the
    /// name; `trusted` only holds for the bytes it was given to.
    pub(crate) fn holds_for(&self, content: impl FnOnce() -> Option<Vec<u8>>) -> bool {
        self.trust != TrustLabel::Trusted
            || self
                .sha256
                .as_deref()
                .is_some_and(|sha| content().is_some_and(|bytes| sha256_hex(&bytes) == sha))
    }
}

/// The latest verdict of each skill key in the lines of a ledger; a bad line or label is skipped.
#[must_use]
pub fn fold_verdicts(ledger: &str) -> HashMap<String, ScanVerdict> {
    let mut out = HashMap::new();
    for line in ledger.split('\n').filter(|l| !js_trim(l).is_empty()) {
        let Ok(o) = Value::parse(line) else {
            continue;
        };
        let key = o
            .get("key")
            .and_then(Value::as_str)
            .filter(|k| !k.is_empty());
        let trust = o
            .get("trust")
            .and_then(Value::as_str)
            .and_then(TrustLabel::parse);
        let (Some(key), Some(trust)) = (key, trust) else {
            continue;
        };
        let findings = o.get("findings").map_or(f64::NAN, number_of);
        let verdict = ScanVerdict {
            trust,
            findings: if findings.is_nan() {
                0.0
            } else {
                findings.max(0.0)
            },
            at: text(o.get("at")),
            sha256: o.get("sha256").and_then(Value::as_str).map(str::to_owned),
        };
        out.insert(key.to_owned(), verdict);
    }
    out
}

/// `Number(v)`.
fn number_of(v: &Value) -> f64 {
    match v {
        Value::Number(n) => *n,
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        other => js_number(&serde_json::Value::String(text(Some(other)))),
    }
}

/// The ledger of this engine.
#[derive(Debug)]
pub struct ScanLog {
    path: PathBuf,
    locks: Locks,
    /// What this engine recorded, which holds when the ledger cannot be written or read.
    session: Mutex<HashMap<String, ScanVerdict>>,
    /// Held by one record from its time stamp to its append, so the ledger takes verdicts in the order
    /// `session` does without readers of `session` waiting on the ledger's lock.
    recording: Mutex<()>,
}

impl ScanLog {
    /// The ledger at `path`.
    #[must_use]
    pub fn new(path: PathBuf, locks: Locks) -> Self {
        Self {
            path,
            locks,
            session: Mutex::default(),
            recording: Mutex::default(),
        }
    }

    /// The recorded verdicts. One of this engine holds only until the ledger has a later one of its skill, which
    /// another engine can write at any time. A restriction of this engine gives way only to a later one in the
    /// ledger or to a scan here: an agent writes where the ledger lies, and any time into a line. So a clean
    /// scan in a second LUCID shows here after a scan here or a restart.
    #[must_use]
    pub fn verdicts(&self) -> HashMap<String, ScanVerdict> {
        let mut verdicts = fold_verdicts(&tail(&self.path).unwrap_or_default());
        let session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        for (key, own) in session.iter() {
            let ledger_counts = verdicts.get(key).is_some_and(|theirs| {
                // Both times are ISO times of the same shape, which sort as text.
                theirs.at >= own.at && (own.trust.enableable() || !theirs.trust.enableable())
            });
            if !ledger_counts {
                verdicts.insert(key.clone(), own.clone());
            }
        }
        verdicts
    }

    /// Records a verdict for `key` on the `content` the gate read. The append is best effort; this engine holds
    /// the verdict either way.
    pub fn record(
        &self,
        key: &str,
        trust: TrustLabel,
        findings: u64,
        content: Option<&[u8]>,
    ) -> ScanVerdict {
        let _recording = self
            .recording
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "a count of findings"
        )]
        let verdict = ScanVerdict {
            trust,
            findings: findings as f64,
            at: now_iso(),
            sha256: content.map(sha256_hex),
        };
        self.session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.to_owned(), verdict.clone());
        let _ = self.append(key, &verdict); // the ledger is best effort
        verdict
    }

    fn append(&self, key: &str, verdict: &ScanVerdict) -> io::Result<()> {
        #[derive(Serialize)]
        struct Line<'a> {
            key: &'a str,
            #[serde(flatten)]
            verdict: &'a ScanVerdict,
            #[serde(skip_serializing_if = "Option::is_none")]
            sha256: Option<&'a str>,
        }
        let folder = self.path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        fs::create_dir_all(folder)?;
        let _lock = self.locks.writer(folder, LOCK_WAIT)?;
        let sha256 = verdict.sha256.as_deref();
        let mut line = serde_json::to_string(&Line {
            key,
            verdict,
            sha256,
        })?;
        line.push('\n');
        fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.path)?
            .write_all(line.as_bytes())
    }
}

/// The last [`MAX_LEDGER_BYTES`] of a regular file.
fn tail(path: &Path) -> io::Result<String> {
    let mut file = real_file::open(path)?;
    let len = file.metadata()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(MAX_LEDGER_BYTES)))?;
    let mut bytes = Vec::new();
    file.take(MAX_LEDGER_BYTES).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ledger_keeps_the_order_this_engine_holds() {
        let base = std::env::temp_dir().join(format!(
            "lucid-scanlog-{}",
            crate::skill_publish::tag().unwrap()
        ));
        let locks = Locks::of_home(&base);
        let log = ScanLog::new(base.join("scans.jsonl"), locks.clone());
        fs::create_dir_all(&base).unwrap();
        let pause = || std::thread::sleep(std::time::Duration::from_millis(100));
        for round in 0..10_u64 {
            // Another engine writes the ledger while two scans of one skill finish here.
            let held = locks.writer(&base, LOCK_WAIT).unwrap();
            std::thread::scope(|s| {
                let log = &log;
                s.spawn(move || log.record("k", TrustLabel::Trusted, round * 2, Some(b"x")));
                pause();
                s.spawn(move || log.record("k", TrustLabel::Quarantined, round * 2 + 1, None));
                pause();
                drop(held);
            });
            let on_disk = fold_verdicts(&tail(&log.path).unwrap());
            let session = log.session.lock().unwrap().get("k").cloned();
            assert_eq!(on_disk.get("k"), session.as_ref(), "round {round}");
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_later_verdict_of_another_engine_counts() {
        let base = std::env::temp_dir().join(format!(
            "lucid-scanlog-{}",
            crate::skill_publish::tag().unwrap()
        ));
        let path = base.join("scans.jsonl");
        let ours = ScanLog::new(path.clone(), Locks::of_home(&base));
        let theirs = ScanLog::new(path, Locks::of_home(&base));
        ours.record("k", TrustLabel::Trusted, 0, Some(b"clean"));
        std::thread::sleep(std::time::Duration::from_millis(5));
        theirs.record("k", TrustLabel::Quarantined, 2, Some(b"changed"));
        assert_eq!(ours.verdicts()["k"].trust, TrustLabel::Quarantined);
        // One that could not be written holds until the ledger has a later one.
        fs::create_dir_all(base.join("folder")).unwrap();
        let unwritten = ScanLog::new(base.join("folder"), Locks::of_home(&base));
        unwritten.record("k", TrustLabel::Suspicious, 1, None);
        assert_eq!(unwritten.verdicts()["k"].trust, TrustLabel::Suspicious);
        let _ = fs::remove_dir_all(&base);
    }

    /// An agent writes where the ledger lies, and any time into a line.
    #[test]
    fn only_a_scan_here_lifts_a_restriction_of_this_run() {
        let base = std::env::temp_dir().join(format!(
            "lucid-scanlog-{}",
            crate::skill_publish::tag().unwrap()
        ));
        let path = base.join("scans.jsonl");
        let log = ScanLog::new(path.clone(), Locks::of_home(&base));
        fs::create_dir_all(&base).unwrap();
        log.record("k", TrustLabel::Quarantined, 1, Some(b"flagged"));
        let flagged = sha256_hex(b"flagged");
        let plant = |trust: &str, sha: Option<&str>| {
            let sha = sha.map_or_else(String::new, |s| format!(",\"sha256\":\"{s}\""));
            fs::write(
                &path,
                format!("{{\"key\":\"k\",\"trust\":\"{trust}\",\"at\":\"9\"{sha}}}\n"),
            )
            .unwrap();
            log.verdicts()["k"].trust
        };
        for (trust, sha) in [
            ("trusted", Some(flagged.as_str())),
            ("trusted", None),
            ("untrusted", None),
        ] {
            assert_eq!(
                plant(trust, sha),
                TrustLabel::Quarantined,
                "{trust} {sha:?}"
            );
        }
        // A line that names other content.
        let clean = sha256_hex(b"clean");
        assert_eq!(plant("trusted", Some(&clean)), TrustLabel::Quarantined);
        // A restriction recorded without content.
        log.record("k", TrustLabel::Quarantined, 1, None);
        assert_eq!(plant("trusted", Some(&clean)), TrustLabel::Quarantined);
        log.record("k", TrustLabel::Trusted, 0, Some(b"clean"));
        assert_eq!(log.verdicts()["k"].trust, TrustLabel::Trusted);
        let _ = fs::remove_dir_all(&base);
    }
}
