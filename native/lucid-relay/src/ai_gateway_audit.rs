// Contract AI-1 section 6.8: the gateway's audit log. One JSON line per request, hash-chained like the archive's
// `archive-audit.jsonl` (each line carries `seq` and `prev`, the SHA-256 hex of the previous line's bytes; lines are
// canonical JSON). One file per UTC month (`ai-audit-YYYY-MM.jsonl`, the chain runs across files); files older than
// the retention (400 days by default) are deleted whole. The record type has no field for a question, snippet or
// answer, so none can be written.

use crate::codec::sha256_hex;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const ZERO: &str = "0000000000000000000000000000000000000000000000000000000000000000";
pub const KEEP_DAYS: i64 = 400;
const PREFIX: &str = "ai-audit-";
const SUFFIX: &str = ".jsonl";

/// The 6.8 fields, metadata only. Strings that do not apply are empty, numbers 0.
#[derive(Clone, Debug, Default)]
pub struct Record {
    pub rid: String,
    pub principal: String,
    pub device: String,
    pub activity: String,
    pub class: String,
    pub tier: String,
    pub card_id: String,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub usd_micro: u64,
    pub expected_ms: u64,
    pub took_ms: u64,
    /// `answered` or `refused` (or `failed` for a 500).
    pub outcome: String,
    /// The 6.7 code of a refusal, "" when answered.
    pub code: String,
    pub policy: String,
    /// API-1 r6 8.8: one `{server, tool, outcome, args_bytes, result_bytes, took_ms}` per MCP tool call of the ask
    /// (no arguments or results); the line has no `mcp` key when the ask made none.
    pub mcp: Vec<Value>,
}

use crate::connector_seal::{sync_dir, write_private};
use crate::meet_org_policy::canonical_json;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};

const HEAD: &str = "audit-head.json";
const PENDING: &str = "audit-pending";
const STOPPED: &str = "audit commit uncertain; stop the gateway and verify the audit folder offline";

#[derive(PartialEq, Eq)]
struct Tail {
    seq: u64,
    prev: String,
    month: String,
    len: u64,
}

impl Tail {
    fn matches(&self, tail: &Tail) -> bool {
        // A zero length is persisted just before removing the last month. A stopped
        // prune can leave that exact month in place, but not a different chain.
        self.seq == tail.seq && self.prev == tail.prev && self.month == tail.month && (self.len == 0 || self.len == tail.len)
    }

    fn save(&self, dir: &Path) -> io::Result<()> {
        let head = json!({"seq": self.seq, "hash": self.prev, "month": self.month, "bytes": self.len});
        write_private(&dir.join(HEAD), head.to_string().as_bytes())
    }
}

pub struct Audit {
    dir: PathBuf,
    keep_days: i64,
    // None after any uncertain commit. Neither appends nor retention may proceed.
    tail: Mutex<Option<Tail>>,
}

fn io_error(e: io::Error) -> String {
    format!("audit storage error: {e}")
}

fn month(ts: i64) -> String {
    let (y, m, _) = crate::meet_json::civil(ts.div_euclid(86_400));
    format!("{PREFIX}{y:04}-{m:02}{SUFFIX}")
}

fn valid_month(name: &str) -> bool {
    let Some(ym) = name.strip_prefix(PREFIX).and_then(|s| s.strip_suffix(SUFFIX)) else { return false };
    ym.len() == 7 && ym.as_bytes()[4] == b'-' && ym.as_bytes()[..4].iter().all(u8::is_ascii_digit)
        && ym.get(5..).and_then(|s| s.parse::<u32>().ok()).is_some_and(|m| (1..=12).contains(&m))
}

fn digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Enumerate strictly: an unreadable month is not a pruned month.
fn files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).map_err(io_error)? {
        let e = e.map_err(io_error)?;
        let name = e.file_name();
        let n = name.to_string_lossy();
        if n.starts_with(PREFIX) && n.ends_with(SUFFIX) {
            if !valid_month(&n) || !e.file_type().map_err(io_error)?.is_file() {
                return Err(format!("invalid audit month file: {n}"));
            }
            out.push(e.path());
        }
    }
    out.sort();
    Ok(out)
}

fn sidecar(dir: &Path, name: &str) -> Result<Option<Vec<u8>>, String> {
    let path = dir.join(name);
    match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() => fs::read(path).map(Some).map_err(io_error),
        Ok(_) => Err(format!("invalid audit file: {name}")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_error(e)),
    }
}

fn head(dir: &Path) -> Result<Option<Tail>, String> {
    let Some(data) = sidecar(dir, HEAD)? else { return Ok(None) };
    let bad = "invalid audit checkpoint";
    let v: Value = serde_json::from_slice(&data).map_err(|_| bad)?;
    Ok(Some(Tail {
        seq: v["seq"].as_u64().filter(|n| *n > 0).ok_or(bad)?,
        prev: v["hash"].as_str().filter(|s| digest(s)).ok_or(bad)?.into(),
        month: v["month"].as_str().filter(|s| valid_month(s)).ok_or(bad)?.into(),
        len: v["bytes"].as_u64().ok_or(bad)?,
    }))
}

/// Read-only, including on a broken chain. A legacy first retained row may follow a pruned month.
fn scan(dir: &Path, mut visit: impl FnMut(Value)) -> Result<Tail, String> {
    let mut tail = Tail { seq: 0, prev: ZERO.into(), month: String::new(), len: 0 };
    let mut buf = Vec::new();
    for path in files(dir)? {
        let mut file = BufReader::new(File::open(&path).map_err(io_error)?);
        tail.month = path.file_name().unwrap().to_string_lossy().into_owned();
        tail.len = 0;
        for n in 1u64.. {
            buf.clear();
            let len = file.read_until(b'\n', &mut buf).map_err(io_error)?;
            if len == 0 {
                if n == 1 { return Err(format!("{} is empty", path.display())) }
                break;
            }
            let bad = || format!("{} line {n} is incomplete, invalid or out of sequence", path.display());
            if buf.pop() != Some(b'\n') { return Err(bad()) }
            let v: Value = serde_json::from_slice(&buf).map_err(|_| bad())?;
            let seq = v["seq"].as_u64().filter(|s| *s != 0).ok_or_else(bad)?;
            let prev = v["prev"].as_str().filter(|s| digest(s)).ok_or_else(bad)?;
            if (seq == 1) != (prev == ZERO) || (tail.seq != 0 && (seq != tail.seq + 1 || prev != tail.prev))
                || canonical_json(&v).map_err(|_| bad())? != buf || month(v["ts"].as_i64().ok_or_else(bad)?) != tail.month {
                return Err(bad());
            }
            tail.seq = seq;
            tail.prev = sha256_hex(&buf);
            tail.len += len as u64;
            visit(v);
        }
    }
    Ok(tail)
}

fn checked(dir: &Path, visit: impl FnMut(Value)) -> Result<Tail, String> {
    let pending = sidecar(dir, PENDING)?;
    let chain = scan(dir, visit);
    if let Some(data) = pending {
        let why = chain.err().unwrap_or_else(|| "unconfirmed append".into());
        return Err(format!("{why}; {STOPPED}; pending SHA-256 {}", sha256_hex(&data)));
    }
    let tail = chain?;
    if let Some(saved) = head(dir)? {
        if tail.seq == 0 && saved.len == 0 { return Ok(saved) }
        if !saved.matches(&tail) {
            return Err("audit checkpoint does not match the retained chain".into());
        }
    }
    Ok(tail)
}

/// No gateway initialization, file creation, repair, credentials or network access.
pub fn verify_dir(dir: &Path) -> Result<(), String> {
    if checked(dir, |_| {})?.seq == 0 {
        return Err("the audit folder contains no chain or retention checkpoint".into());
    }
    Ok(())
}

/// Sign the canonical JSON of {action, org, pending_sha256} with a pinned admin certificate.
/// Stage only: preserve the original directory, including the exact torn bytes. The operator
/// verifies and promotes the new directory while stopped. No repair can discard an extra byte.
pub fn recover(dir: &Path, to: &Path, org: &str, admins: &[String], approval: &Value, now: i64) -> Result<(), String> {
    let pending = sidecar(dir, PENDING)?.ok_or("there is no pending audit commit")?;
    let request = json!({"action": "ai.audit.recover", "org": org, "pending_sha256": sha256_hex(&pending)});
    let denied = "audit recovery requires a pinned administrator's signature for this pending commit";
    let cert = crate::meet_x509::Cert::from_pem(approval["cert"].as_str().ok_or(denied)?).ok_or(denied)?;
    let sig = crate::meet_json::b64_strict(approval["sig"].as_str().ok_or(denied)?).ok_or(denied)?;
    if !admins.contains(&sha256_hex(&cert.spki)) || !(cert.not_before..=cert.not_after).contains(&now)
        || !crate::meet_x509::ecdsa_sha256_verified(&cert.spki, &canonical_json(&request)?, &sig) {
        return Err(denied.into());
    }
    let bad = "the pending audit commit does not match the retained bytes; restore a verified backup";
    let split = pending.iter().position(|b| *b == b'\n').ok_or(bad)?;
    let offset = std::str::from_utf8(&pending[..split]).ok().and_then(|s| s.parse::<u64>().ok()).ok_or(bad)?;
    let data = &pending[split + 1..];
    let line = data.strip_suffix(b"\n").ok_or(bad)?;
    let row: Value = serde_json::from_slice(line).map_err(|_| bad)?;
    if canonical_json(&row)? != line { return Err(bad.into()) }
    let name = month(row["ts"].as_i64().ok_or(bad)?);
    let seq = row["seq"].as_u64().filter(|n| *n > 0).ok_or(bad)?;
    let hash = sha256_hex(line);
    if let Some(h) = head(dir)? {
        let prior = h.seq == seq - 1 && row["prev"] == h.prev && name >= h.month && offset == if name == h.month { h.len } else { 0 };
        let committed = h.seq == seq && h.prev == hash && name == h.month && offset.checked_add(data.len() as u64) == Some(h.len);
        if !prior && !committed { return Err(bad.into()) }
    }
    let months = files(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(to).map_err(io_error)?;
    }
    #[cfg(not(unix))]
    fs::create_dir(to).map_err(io_error)?;
    write_private(&to.join(PENDING), &pending).map_err(io_error)?;
    for src in months {
        let mut dst = File::create_new(to.join(src.file_name().unwrap())).map_err(io_error)?;
        io::copy(&mut File::open(src).map_err(io_error)?, &mut dst).map_err(io_error)?;
        dst.sync_all().map_err(io_error)?;
    }
    let mut file = OpenOptions::new().read(true).append(true).create(true).open(to.join(&name)).map_err(io_error)?;
    let partial = file.metadata().map_err(io_error)?.len().checked_sub(offset).filter(|n| *n <= data.len() as u64).ok_or(bad)? as usize;
    file.seek(SeekFrom::Start(offset)).map_err(io_error)?;
    let mut bytes = vec![0; partial];
    file.read_exact(&mut bytes).map_err(io_error)?;
    if !data.starts_with(&bytes) { return Err(bad.into()) }
    file.write_all(&data[partial..]).and_then(|_| file.sync_all()).map_err(io_error)?;
    let tail = scan(to, |_| {})?;
    if tail.seq != seq || tail.prev != hash || tail.month != name { return Err(bad.into()) }
    tail.save(to).map_err(io_error)?;
    fs::remove_file(to.join(PENDING)).and_then(|_| sync_dir(to)).map_err(io_error)?;
    verify_dir(to)
}

impl Audit {
    pub fn open(dir: &Path, keep_days: i64) -> Result<Audit, String> {
        fs::create_dir_all(dir).map_err(io_error)?;
        let tail = checked(dir, |_| {})?;
        Ok(Audit { dir: dir.to_path_buf(), keep_days, tail: Mutex::new(Some(tail)) })
    }

    pub fn available(&self) -> bool {
        self.tail.lock().is_some()
    }

    /// Append one request line (fsynced) and return it.
    pub fn append(&self, r: &Record, now_ms: i64) -> Result<Value, String> {
        let mut fields = json!({
            "rid": r.rid, "principal": r.principal, "device": r.device, "activity": r.activity, "class": r.class,
            "tier": r.tier, "card_id": r.card_id, "tokens_in": r.tokens_in, "tokens_out": r.tokens_out,
            "usd_micro": r.usd_micro, "expected_ms": r.expected_ms, "took_ms": r.took_ms, "outcome": r.outcome,
            "code": r.code, "policy": r.policy,
        });
        if !r.mcp.is_empty() {
            fields["mcp"] = Value::Array(r.mcp.clone());
        }
        self.write(fields, now_ms)
    }

    /// Append one event line (API-1 r6 8.8: `ai.mcp.call` before each tool call is sent, `ai.admin.mcp` for the
    /// admin MCP routes), fsynced. An error can leave evidence on disk; never perform the side effect.
    pub fn event(&self, action: &str, mut fields: Value, now_ms: i64) -> Result<Value, String> {
        fields["action"] = Value::from(action);
        self.write(fields, now_ms)
    }

    fn write(&self, fields: Value, now_ms: i64) -> Result<Value, String> {
        self.write_with(fields, now_ms, |f, data| {
            f.write_all(data)?;
            f.sync_all()
        })
    }

    fn write_with(&self, mut row: Value, now_ms: i64, append: impl FnOnce(&mut File, &[u8]) -> io::Result<()>) -> Result<Value, String> {
        let mut state = self.tail.lock();
        let t = state.as_ref().ok_or(STOPPED)?;
        let ts = now_ms.div_euclid(1000);
        let name = month(ts);
        if !valid_month(&name) || name < t.month {
            return Err("cannot append to an earlier audit month".into());
        }
        let offset = if name == t.month { t.len } else { 0 };
        let seq = t.seq.checked_add(1).ok_or("audit sequence exhausted")?;
        row["seq"] = Value::from(seq);
        row["prev"] = Value::from(t.prev.clone());
        row["ts"] = Value::from(ts);
        let mut data = canonical_json(&row)?;
        let prev = sha256_hex(&data);
        data.push(b'\n');
        let len = offset.checked_add(data.len() as u64).ok_or("invalid audit checkpoint size")?;
        let next = Tail { seq, prev, month: name, len };
        // The intent must be durable before the first byte of the month file is touched.
        // Until both files are synced and it is retired, even a complete row is uncertain.
        let prior = state.take().unwrap();
        let pending = self.dir.join(PENDING);
        let mut intent = File::create_new(&pending).map_err(io_error)?;
        if head(&self.dir)?.is_some_and(|saved| !saved.matches(&prior)) {
            // No append was attempted. Retire only this writer's empty intent.
            drop(intent);
            fs::remove_file(pending).map_err(io_error)?;
            return Err("audit checkpoint changed; stop all writers".into());
        }
        writeln!(intent, "{offset}").and_then(|_| intent.write_all(&data)).and_then(|_| intent.sync_all()).map_err(io_error)?;
        drop(intent);
        sync_dir(&self.dir).map_err(io_error)?;
        let path = self.dir.join(&next.month);
        let mut f = OpenOptions::new().append(true).create_new(offset == 0).open(path).map_err(io_error)?;
        if f.metadata().map_err(io_error)?.len() != offset {
            return Err("the audit month changed; stop all writers".into());
        }
        append(&mut f, &data).map_err(io_error)?;
        next.save(&self.dir).map_err(io_error)?;
        fs::remove_file(pending).and_then(|_| sync_dir(&self.dir)).map_err(io_error)?;
        *state = Some(next);
        Ok(row)
    }

    /// Delete month files whose month ended more than `keep_days` ago.
    pub fn prune(&self, now_ms: i64) -> Result<(), String> {
        let mut state = self.tail.lock();
        let t = state.as_mut().ok_or(STOPPED)?;
        let cutoff_days = now_ms.div_euclid(86_400_000).saturating_sub(self.keep_days);
        let mut verified = false;
        for p in files(&self.dir)? {
            let name = p.file_name().unwrap().to_string_lossy();
            let ym = &name[PREFIX.len()..name.len() - SUFFIX.len()];
            let y = ym[..4].parse::<i64>().unwrap();
            let m = ym[5..].parse::<u32>().unwrap();
            let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            if crate::meet_json::days_from_civil(ny, nm, 1) > cutoff_days { break }
            if !verified {
                if checked(&self.dir, |_| {})? != *t { return Err(STOPPED.into()) }
                verified = true;
            }
            // When all months age out, retain only the sequence and digest, never the record.
            if name == t.month {
                let old_len = t.len;
                t.len = 0;
                if let Err(e) = t.save(&self.dir).and_then(|_| fs::remove_file(&p)) {
                    t.len = old_len;
                    return Err(io_error(e));
                }
            } else {
                fs::remove_file(&p).map_err(io_error)?;
            }
            sync_dir(&self.dir).map_err(io_error)?;
        }
        Ok(())
    }

    /// Every kept line with `ts >= since` (seconds), oldest first. Never return partial usage.
    pub fn since(&self, since: i64) -> Result<Vec<Value>, String> {
        let state = self.tail.lock();
        let t = state.as_ref().ok_or(STOPPED)?;
        let mut out = Vec::new();
        let found = checked(&self.dir, |v| {
            if v["ts"].as_i64().is_some_and(|ts| ts >= since) { out.push(v) }
        })?;
        if found != *t { return Err(STOPPED.into()) }
        Ok(out)
    }

    #[cfg(test)]
    pub fn verify(&self) -> Result<(), String> {
        let _state = self.tail.lock();
        verify_dir(&self.dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(rid: &str) -> Record {
        Record {
            rid: rid.into(),
            principal: "ann@acme.example".into(),
            device: "0123456789abcdef".into(),
            activity: "search".into(),
            class: "internal".into(),
            tier: "org".into(),
            card_id: "llama-70b-fp8".into(),
            tokens_in: 4012,
            tokens_out: 87,
            outcome: "answered".into(),
            policy: "ab".repeat(32),
            ..Record::default()
        }
    }

    #[test]
    fn lines_chain_across_months_and_restarts() {
        let dir = crate::meet_tls::testpki::dir("ai-audit");
        let jan = 1_798_761_600_000; // 2027-01-01
        let a = Audit::open(&dir, KEEP_DAYS).unwrap();
        let first = a.append(&record(&"1".repeat(32)), jan - 1000).unwrap();
        assert_eq!((first["seq"].as_u64(), first["prev"].as_str()), (Some(1), Some(ZERO)));
        a.append(&record(&"2".repeat(32)), jan + 1000).unwrap();
        let again = Audit::open(&dir, KEEP_DAYS).unwrap();
        let third = again.append(&record(&"3".repeat(32)), jan + 2000).unwrap();
        assert_eq!(third["seq"].as_u64(), Some(3));
        assert_eq!(files(&dir).unwrap().len(), 2);
        again.verify().unwrap();
        assert_eq!(again.since(jan / 1000).unwrap().len(), 2);
        // an edited line breaks the chain
        let path = files(&dir).unwrap()[1].clone();
        let text = std::fs::read_to_string(&path).unwrap().replace("\"tokens_out\":87", "\"tokens_out\":88");
        std::fs::write(&path, text).unwrap();
        assert!(again.verify().is_err());
        assert!(again.since(0).is_err());
        assert!(Audit::open(&dir, KEEP_DAYS).is_err());
    }

    #[test]
    fn offline_verification_never_creates_or_repairs_a_missing_or_torn_log() {
        let dir = crate::meet_tls::testpki::dir("ai-audit-offline").join("audit");
        assert!(verify_dir(&dir).is_err());
        assert!(!dir.exists());
        fs::create_dir(&dir).unwrap();
        assert!(verify_dir(&dir).is_err());
        let ts = 1_795_000_000;
        let path = dir.join(month(ts));
        let line = canonical_json(&json!({"seq": 1, "prev": ZERO, "ts": ts})).unwrap();
        for bytes in [line.clone(), [line.clone(), b"\n\n".to_vec()].concat(), b"{}\n".to_vec(), b"{\n".to_vec()] {
            fs::write(&path, &bytes).unwrap();
            assert!(verify_dir(&dir).is_err());
            assert!(Audit::open(&dir, KEEP_DAYS).is_err());
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(verify_dir(&dir).is_err());
    }

    #[test]
    fn a_valid_json_edit_to_the_last_line_does_not_become_a_new_anchor() {
        let dir = crate::meet_tls::testpki::dir("ai-audit-head");
        let a = Audit::open(&dir, KEEP_DAYS).unwrap();
        let mut row = a.append(&record("old"), 1_795_000_000_000).unwrap();
        row["rid"] = json!("new");
        let mut edited = canonical_json(&row).unwrap();
        edited.push(b'\n');
        let path = files(&dir).unwrap().remove(0);
        fs::write(&path, &edited).unwrap();
        assert!(verify_dir(&dir).is_err());
        assert!(Audit::open(&dir, KEEP_DAYS).is_err());
        assert_eq!(fs::read(&path).unwrap(), edited);
    }

    fn interrupted(sync_error: bool) {
        use crate::meet_tls::testpki::{dir, pem, Ca, Key};
        let root = dir(if sync_error { "ai-audit-sync" } else { "ai-audit-short" });
        let source = root.join("audit");
        let staged = root.join("staged");
        let now = crate::codec::now_ms();
        let audit = Audit::open(&source, KEEP_DAYS).unwrap();
        audit.append(&record("first"), now).unwrap();
        let failed = audit.write_with(json!({"action": "ai.mcp.call"}), now, |f, bytes| {
            f.write_all(if sync_error { bytes } else { &bytes[..bytes.len() / 2] })?;
            Err(io::Error::other(if sync_error { "injected sync failure" } else { "injected short write" }))
        });
        assert!(failed.is_err());
        let path = files(&source).unwrap().remove(0);
        let original = fs::read(&path).unwrap();
        let pending = fs::read(source.join(PENDING)).unwrap();
        assert!(!audit.available());
        assert!(audit.append(&record("next"), now).is_err());
        assert!(audit.event("ai.admin.mcp", json!({}), now).is_err());
        assert!(audit.since(0).is_err());
        assert!(audit.prune(now + 500 * 86_400_000).is_err());
        assert!(Audit::open(&source, KEEP_DAYS).is_err());
        assert!(verify_dir(&source).unwrap_err().contains(&sha256_hex(&pending)));
        let ca = Ca::new("Audit test");
        let key = Key::new();
        let cert = pem("CERTIFICATE", &ca.leaf(&[3], "admin", None, &[], &key, true));
        let admins = [sha256_hex(&key.spki)];
        let request = json!({"action": "ai.audit.recover", "org": "acme", "pending_sha256": sha256_hex(&pending)});
        let approval = json!({"cert": cert, "sig": crate::meet_json::b64(&key.sign(&canonical_json(&request).unwrap()))});
        assert!(recover(&source, &staged, "acme", &[], &approval, now / 1000).is_err());
        assert!(recover(&source, &staged, "other", &admins, &approval, now / 1000).is_err());
        assert!(!staged.exists());
        recover(&source, &staged, "acme", &admins, &approval, now / 1000).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read(source.join(PENDING)).unwrap(), pending);
        assert!(Audit::open(&source, KEEP_DAYS).is_err());
        let repaired = Audit::open(&staged, KEEP_DAYS).unwrap();
        let lines = repaired.since(0).unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1]["action"], "ai.mcp.call");
        assert_eq!(repaired.append(&record("resumed"), now).unwrap()["seq"], 3);
        repaired.verify().unwrap();
        OpenOptions::new().append(true).open(&path).unwrap().write_all(b"!").unwrap();
        assert!(recover(&source, &root.join("mismatch"), "acme", &admins, &approval, now / 1000).is_err());
    }

    #[test]
    fn torn_write_blocks_until_signed_offline_recovery() {
        interrupted(false);
    }

    #[test]
    fn sync_error_with_complete_bytes_never_retries_or_duplicates_the_row() {
        interrupted(true);
    }

    /// 6.8: no question, snippet or answer: the line holds exactly the metadata fields.
    #[test]
    fn audit_lines_hold_no_content() {
        let dir = crate::meet_tls::testpki::dir("ai-audit-content");
        let a = Audit::open(&dir, KEEP_DAYS).unwrap();
        let row = a.append(&record(&"4".repeat(32)), 1_795_000_000_000).unwrap();
        let mut keys: Vec<&str> = row.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["activity", "card_id", "class", "code", "device", "expected_ms", "outcome", "policy", "prev", "principal", "rid", "seq", "tier", "tokens_in", "tokens_out", "took_ms", "ts", "usd_micro"]);
    }

    /// API-1 r6 8.8: an ask with tool calls carries `mcp` sizes and outcomes; `ai.mcp.call` lines chain with the rest.
    #[test]
    fn mcp_calls_and_events_chain_with_the_request_lines() {
        let dir = crate::meet_tls::testpki::dir("ai-audit-mcp");
        let a = Audit::open(&dir, KEEP_DAYS).unwrap();
        let call = a.event("ai.mcp.call", json!({"rid": "5".repeat(32), "server": "m_3f2e1d0c9b8a7f6e", "tool": "search_issues", "args_bytes": 12}), 1_795_000_000_000).unwrap();
        assert_eq!((call["action"].as_str(), call["seq"].as_u64()), (Some("ai.mcp.call"), Some(1)));
        let mut r = record(&"5".repeat(32));
        r.mcp = vec![json!({"server": "m_3f2e1d0c9b8a7f6e", "tool": "search_issues", "outcome": "ok", "args_bytes": 12, "result_bytes": 900, "took_ms": 40})];
        let row = a.append(&r, 1_795_000_001_000).unwrap();
        assert_eq!(row["mcp"][0]["result_bytes"].as_u64(), Some(900));
        a.verify().unwrap();
    }

    #[test]
    fn months_past_the_retention_are_deleted() {
        let dir = crate::meet_tls::testpki::dir("ai-audit-prune");
        let a = Audit::open(&dir, KEEP_DAYS).unwrap();
        let day = 86_400_000i64;
        let old = 1_795_000_000_000;
        a.append(&record(&"5".repeat(32)), old).unwrap();
        a.append(&record(&"6".repeat(32)), old + 420 * day).unwrap();
        a.prune(old + 420 * day).unwrap();
        assert_eq!(files(&dir).unwrap().len(), 1);
        a.verify().unwrap();
        a.prune(old + 900 * day).unwrap();
        assert!(files(&dir).unwrap().is_empty());
        let a = Audit::open(&dir, KEEP_DAYS).unwrap();
        let next = a.append(&record("after-retention"), old + 901 * day).unwrap();
        assert_eq!(next["seq"], 3);
        assert_ne!(next["prev"], ZERO);
        a.verify().unwrap();
    }
}
