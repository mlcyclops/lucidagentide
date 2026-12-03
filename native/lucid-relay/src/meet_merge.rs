// IC-1a (docs/identity/contract-ic1.md 5.2, 5.6): the relay's part of the admin bulk merge. The relay carries and
// keeps; it signs and decides nothing.
//
// - `POST /v1/sso/c/merge-directory {page, sig}` (SSO service, body at most 256 KiB): one directory page D, checked
//   (5.2 page rules) and verified with the posting service's key, from the service the registry names for
//   `(org, provider)`. The newest snapshot per `(org, provider)` is kept in `merge-directory/<org>/<provider>.json`
//   (fsynced) for 7 days; a page of an older snapshot is not kept.
// - `GET /v1/admin/merge/directory?org=&provider=&page=` (an org admin's device, the console's in practice):
//   `{page: {page, sig, cert_pem, chain_pem}}`, 404 when none. The console verifies D itself.
// - `POST /v1/admin/merge/request {org, provider, snapshot, rows, requested_at}`: at most 500 rows, queued in
//   `merge-requests/<org>.jsonl` (fsynced), deduplicated by digest, and handed to the SSO service in its
//   `/v1/sso/c/hello` answer (`merges: [{request, request_sha256}]`), again every `RESEND_S` until a verified result
//   with that digest is stored.
// - `POST /v1/sso/c/merge-result {result, sig}` (body at most 128 KiB): R, verified with the posting service's key,
//   kept in `merge-results/<org>.json`; `GET /v1/admin/merge/results?org=` answers them.

use crate::meet::{log_info, Identity, Relay, E, R};
use crate::meet_json::{self as pj, obj, Obj};
use crate::meet_org_policy as op;
use parking_lot::Mutex;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// 5.2: the largest `POST /v1/sso/c/merge-directory` body.
pub const DIRECTORY_BODY_MAX: usize = 256 * 1024;
/// 5.6: the largest `POST /v1/sso/c/merge-result` body.
pub const RESULT_BODY_MAX: usize = 128 * 1024;
/// 5.6: the largest `POST /v1/admin/merge/request` body (500 rows with approvals).
pub const REQUEST_BODY_MAX: usize = 1024 * 1024;
/// 5.6: rows of one request.
pub const ROWS_MAX: usize = 500;
/// 5.2: a snapshot is kept this long.
pub const KEEP_S: i64 = 7 * 86400;
/// A queued request without a stored result goes to the SSO service again after this long.
pub const RESEND_S: i64 = 600;
/// Results one org file keeps (the newest).
const RESULTS_MAX: usize = 200;
/// Requests one org queue holds.
const QUEUE_MAX: usize = 100;
const DIRECTORY_DIR: &str = "merge-directory";
const REQUESTS_DIR: &str = "merge-requests";
const RESULTS_DIR: &str = "merge-results";
const REGISTERED: &str = "the sign-in service may only post the directory of providers registered to it";
const RESULT_REGISTERED: &str = "the sign-in service may only post merge results of providers registered to it";
const SIG_BAD: &str = "that signature does not verify with this sign-in service's key";
const NO_DIRECTORY: &str = "there is no directory snapshot for that provider";
const NO_STATE: &str = "this relay keeps no merge data (no state folder)";
const REQUEST_BAD: &str = "a merge request is {org, provider, snapshot, rows (1 to 500), requested_at}";
const ROW_BAD: &str = "each merge row is {principal, sub, match (email or explicit), approval?}";
const QUEUE_FULL: &str = "too many merge requests wait for the sign-in service; try again later";

/// Writes of the merge files, one at a time.
static FILES: LazyLock<Mutex<()>> = LazyLock::new(Mutex::default);

fn field(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn provider_ok(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn dir_of(relay: &Relay) -> R<PathBuf> {
    crate::api_scim::state_dir(&relay.settings.state_dir).ok_or_else(|| E::Unavailable(NO_STATE.into()))
}

fn read_json(path: &Path) -> Option<Value> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
}

fn write_json(path: &Path, v: &Value) -> R<()> {
    if let Some(folder) = path.parent() {
        crate::store::make_dir(folder).map_err(|e| E::Internal(format!("{}: {e}", folder.display())))?;
    }
    let text = serde_json::to_vec(v).map_err(|e| E::Internal(e.to_string()))?;
    crate::fleet_local::write_durable(path, &text).map_err(E::Internal)
}

/// `sig` (base64 DER ECDSA P-256 SHA-256) by the key of `cert_pem` over `data`.
fn signed_by(cert_pem: &str, sig: Option<&Value>, data: &[u8]) -> bool {
    let raw = sig.and_then(Value::as_str).and_then(pj::b64_strict);
    match (crate::meet_x509::Cert::from_pem(cert_pem), raw) {
        (Some(c), Some(s)) => crate::meet_x509::ecdsa_sha256_verified(&c.spki, data, &s),
        _ => false,
    }
}

fn directory_file(dir: &Path, org: &str, provider: &str) -> PathBuf {
    dir.join(DIRECTORY_DIR).join(org).join(format!("{provider}.json"))
}

/// Keep one checked page of a snapshot at `now`: Ok(false) when a newer snapshot is held.
pub fn keep_page(dir: &Path, page: &Value, sig: &str, cert_pem: &str, chain_pem: &str, now: i64) -> R<bool> {
    let (org, provider) = (page["org"].as_str().unwrap_or_default(), page["provider"].as_str().unwrap_or_default());
    let (snapshot, read_at) = (page["snapshot"].as_str().unwrap_or_default(), page["read_at"].as_i64().unwrap_or(0));
    let _one = FILES.lock();
    let path = directory_file(dir, org, provider);
    let mut held = read_json(&path).and_then(|v| v.as_object().cloned()).filter(|h| now - pj::as_int(h.get("kept_at")).unwrap_or(0) < KEEP_S).unwrap_or_default();
    if pj::text_of(&held, "snapshot") != snapshot {
        if pj::as_int(held.get("read_at")).unwrap_or(-1) > read_at {
            return Ok(false);
        }
        held = obj([("snapshot", Value::from(snapshot)), ("read_at", Value::from(read_at)), ("pages", Value::Object(Obj::new()))]);
    }
    held.insert("kept_at".into(), Value::from(now));
    held.insert("cert_pem".into(), Value::from(cert_pem));
    held.insert("chain_pem".into(), Value::from(chain_pem));
    let n = page["page"].as_i64().unwrap_or(0).to_string();
    if let Some(Value::Object(pages)) = held.get_mut("pages") {
        pages.insert(n, Value::Object(obj([("page", page.clone()), ("sig", Value::from(sig))])));
    }
    write_json(&path, &Value::Object(held))?;
    Ok(true)
}

/// The kept page `n` of (`org`, `provider`) at `now` as `{page, sig, cert_pem, chain_pem}`.
pub fn load_page(dir: &Path, org: &str, provider: &str, n: i64, now: i64) -> Option<Obj> {
    let held = read_json(&directory_file(dir, org, provider))?.as_object()?.clone();
    if now - pj::as_int(held.get("kept_at")).unwrap_or(0) >= KEEP_S {
        return None;
    }
    let row = held.get("pages")?.get(n.to_string())?.as_object()?.clone();
    Some(pj::with(&row, obj([("cert_pem", held.get("cert_pem").cloned().unwrap_or_default()), ("chain_pem", held.get("chain_pem").cloned().unwrap_or_default())])))
}

/// `POST /v1/sso/c/merge-directory {page, sig}`: `{ok, stored}`.
pub fn post_directory(relay: &Relay, who: &Identity, b: &Obj) -> R<Obj> {
    let page = b.get("page").cloned().unwrap_or(Value::Null);
    relay.hub.pc_check_registered(who, &field(&page, "org"), &field(&page, "provider"), REGISTERED)?;
    op::check_directory_page(&page).map_err(E::Bad)?;
    let data = op::merge_directory_bytes(&page).map_err(E::Bad)?;
    if !signed_by(&who.cert_pem, b.get("sig"), &data) {
        return Err(E::Forbidden(SIG_BAD.into()));
    }
    let dir = dir_of(relay)?;
    let stored = keep_page(&dir, &page, &pj::text_of(b, "sig"), &who.cert_pem, &relay.pc_chain_pem(who), pj::now() as i64)?;
    log_info(&format!("merge_directory org={} provider={} page={} stored={stored}", field(&page, "org"), field(&page, "provider"), page["page"]));
    Ok(obj([("ok", Value::Bool(true)), ("stored", Value::Bool(stored))]))
}

/// `GET /v1/admin/merge/directory?org=&provider=&page=`: `{page}` for an org admin's device.
pub fn get_directory(relay: &Relay, session: &str, who: &Identity, org: &str, provider: &str, page: &str) -> R<Obj> {
    relay.hub.pc_check_org_admin(session, who, org)?;
    let n = page.parse::<i64>().ok().filter(|n| (1..=op::DIRECTORY_PAGES_MAX).contains(n)).ok_or_else(|| E::Bad("page must be 1 to 40".into()))?;
    if !crate::api_audit::org_ok(org) || !provider_ok(provider) {
        return Err(E::NotFound(NO_DIRECTORY.into()));
    }
    let dir = dir_of(relay)?;
    let row = load_page(&dir, org, provider, n, pj::now() as i64).ok_or_else(|| E::NotFound(NO_DIRECTORY.into()))?;
    Ok(obj([("page", Value::Object(row))]))
}

/// 5.6: a merge request's shape: Ok((org, provider)).
pub fn check_request(r: &Obj) -> Result<(String, String), String> {
    const KEYS: [&str; 5] = ["org", "provider", "snapshot", "rows", "requested_at"];
    if r.len() != KEYS.len() || !KEYS.iter().all(|k| r.contains_key(*k)) {
        return Err(REQUEST_BAD.into());
    }
    let (org, provider, snapshot) = (pj::text_of(r, "org"), pj::text_of(r, "provider"), pj::text_of(r, "snapshot"));
    let hex32 = snapshot.len() == 32 && snapshot.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let at = r["requested_at"].as_i64().is_some_and(|t| (0..=(1i64 << 53) - 1).contains(&t));
    let rows = r["rows"].as_array().filter(|a| (1..=ROWS_MAX).contains(&a.len()));
    if !crate::api_audit::org_ok(&org) || !provider_ok(&provider) || !hex32 || !at || rows.is_none() {
        return Err(REQUEST_BAD.into());
    }
    for row in rows.into_iter().flatten() {
        let Some(o) = row.as_object() else { return Err(ROW_BAD.into()) };
        let known = o.keys().all(|k| ["principal", "sub", "match", "approval"].contains(&k.as_str()));
        let principal = o.get("principal").and_then(Value::as_str).is_some_and(|p| p.len() <= 254 && p.contains('@') && pj::printable(p));
        let sub = o.get("sub").and_then(Value::as_str).is_some_and(|s| (1..=256).contains(&s.len()) && pj::printable(s));
        let how = o.get("match").and_then(Value::as_str).is_some_and(|m| m == "email" || m == "explicit");
        let approval = o.get("approval").is_none_or(Value::is_object);
        if !(known && principal && sub && how && approval) {
            return Err(ROW_BAD.into());
        }
    }
    Ok((org, provider))
}

/// The SHA-256 (hex) of a request: its canonical JSON.
pub fn request_sha256(r: &Obj) -> Result<String, String> {
    Ok(crate::codec::sha256_hex(&op::canonical_json(&Value::Object(r.clone()))?))
}

fn queue_file(dir: &Path, org: &str) -> PathBuf {
    dir.join(REQUESTS_DIR).join(format!("{org}.jsonl"))
}

fn read_queue(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path).map(|t| t.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).collect()).unwrap_or_default()
}

fn write_queue(path: &Path, rows: &[Value]) -> R<()> {
    if let Some(folder) = path.parent() {
        crate::store::make_dir(folder).map_err(|e| E::Internal(format!("{}: {e}", folder.display())))?;
    }
    let text: String = rows.iter().map(|r| format!("{r}\n")).collect();
    crate::fleet_local::write_durable(path, text.as_bytes()).map_err(E::Internal)
}

/// `POST /v1/admin/merge/request {session, org, provider, snapshot, rows, requested_at}`: `{ok, request_sha256}`.
pub fn post_request(relay: &Relay, who: &Identity, b: &Obj) -> R<Obj> {
    let session = pj::text_of(b, "session");
    let request: Obj = b.iter().filter(|(k, _)| k.as_str() != "session").map(|(k, v)| (k.clone(), v.clone())).collect();
    relay.hub.pc_check_org_admin(&session, who, &pj::text_of(&request, "org"))?;
    let (org, provider) = check_request(&request).map_err(E::Bad)?;
    let sha = request_sha256(&request).map_err(E::Bad)?;
    let dir = dir_of(relay)?;
    let _one = FILES.lock();
    let path = queue_file(&dir, &org);
    let mut queue = read_queue(&path);
    let digest = |q: &Value| q.get("request_sha256").and_then(Value::as_str) == Some(sha.as_str());
    let answered = read_json(&results_file(&dir, &org)).and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().any(|r| r["result"]["request_sha256"].as_str() == Some(sha.as_str()));
    if !answered && !queue.iter().any(digest) {
        if queue.len() >= QUEUE_MAX {
            return Err(E::Conflict(QUEUE_FULL.into()));
        }
        queue.push(Value::Object(obj([("request", Value::Object(request.clone())), ("request_sha256", Value::from(sha.clone())), ("by", Value::from(who.principal.clone()))])));
        write_queue(&path, &queue)?;
    }
    log_info(&format!("merge_request org={org} provider={provider} rows={} sha={sha} by={}", request["rows"].as_array().map_or(0, Vec::len), who.principal));
    Ok(obj([("ok", Value::Bool(true)), ("request_sha256", Value::from(sha))]))
}

/// The queued requests of `org` due to go (again) to the SSO service at `now`: `{request, request_sha256}` of each
/// whose provider `registered` accepts and that was never handed or handed at least `RESEND_S` ago. A request stays
/// queued until a verified result with its digest is stored (`settle`), so a lost hello answer or a service restart
/// only delays it; the service processes each digest once.
pub fn take_due(dir: &Path, org: &str, now: i64, registered: impl Fn(&str) -> bool) -> R<Vec<Value>> {
    let path = queue_file(dir, org);
    let mut queue = read_queue(&path);
    let mut out = Vec::new();
    for q in queue.iter_mut() {
        let provider = q["request"]["provider"].as_str().unwrap_or_default().to_string();
        let due = q.get("handed_at").and_then(Value::as_i64).is_none_or(|at| now - at >= RESEND_S);
        if !due || !registered(&provider) {
            continue;
        }
        out.push(Value::Object(obj([("request", q["request"].clone()), ("request_sha256", q["request_sha256"].clone())])));
        if let Some(o) = q.as_object_mut() {
            o.insert("handed_at".into(), Value::from(now));
        }
    }
    if !out.is_empty() {
        write_queue(&path, &queue)?;
    }
    Ok(out)
}

/// Drop the queued request of `org` whose digest is `sha` (its result is stored).
pub fn settle(dir: &Path, org: &str, sha: &str) -> R<()> {
    let path = queue_file(dir, org);
    let queue = read_queue(&path);
    let rest: Vec<Value> = queue.iter().filter(|q| q.get("request_sha256").and_then(Value::as_str) != Some(sha)).cloned().collect();
    if rest.len() != queue.len() {
        write_queue(&path, &rest)?;
    }
    Ok(())
}

/// The hello answer's `merges`: `[{request, request_sha256}]`, the due queued requests of providers the registry
/// names this SSO service for (`take_due`).
pub fn hand_requests(relay: &Relay, who: &Identity) -> Value {
    let Ok(dir) = dir_of(relay) else { return Value::Array(Vec::new()) };
    let now = pj::now() as i64;
    let mut out = Vec::new();
    let _one = FILES.lock();
    for org in &who.orgs {
        if !crate::api_audit::org_ok(org) {
            continue;
        }
        match take_due(&dir, org, now, |provider| relay.hub.pc_check_registered(who, org, provider, REGISTERED).is_ok()) {
            Ok(due) => out.extend(due),
            Err(e) => log_info(&format!("merge_requests org={org} not handed: {}", e.message())),
        }
    }
    Value::Array(out)
}

fn results_file(dir: &Path, org: &str) -> PathBuf {
    dir.join(RESULTS_DIR).join(format!("{org}.json"))
}

/// `POST /v1/sso/c/merge-result {result, sig}`: `{ok}`.
pub fn post_result(relay: &Relay, who: &Identity, b: &Obj) -> R<Obj> {
    let result = b.get("result").cloned().unwrap_or(Value::Null);
    relay.hub.pc_check_registered(who, &field(&result, "org"), &field(&result, "provider"), RESULT_REGISTERED)?;
    op::check_merge_result(&result).map_err(E::Bad)?;
    let (org, provider) = (field(&result, "org"), field(&result, "provider"));
    let data = op::merge_result_bytes(&result).map_err(E::Bad)?;
    if !signed_by(&who.cert_pem, b.get("sig"), &data) {
        return Err(E::Forbidden(SIG_BAD.into()));
    }
    let dir = dir_of(relay)?;
    let _one = FILES.lock();
    keep_result(&dir, &result, &pj::text_of(b, "sig"), &who.cert_pem, &relay.pc_chain_pem(who))?;
    log_info(&format!("merge_result org={org} provider={provider} request={}", field(&result, "request_sha256")));
    Ok(obj([("ok", Value::Bool(true))]))
}

/// Keep one verified result `{result, sig, cert_pem, chain_pem}` (a repeat of a stored one, the SSO service posting
/// its stored result again, is kept once); its request leaves the queue only now.
pub fn keep_result(dir: &Path, result: &Value, sig: &str, cert_pem: &str, chain_pem: &str) -> R<()> {
    let org = field(result, "org");
    let path = results_file(dir, &org);
    let mut kept: Vec<Value> = read_json(&path).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let row = Value::Object(obj([("result", result.clone()), ("sig", Value::from(sig)), ("cert_pem", Value::from(cert_pem)), ("chain_pem", Value::from(chain_pem))]));
    if !kept.contains(&row) {
        kept.push(row);
        let over = kept.len().saturating_sub(RESULTS_MAX);
        kept.drain(..over);
        write_json(&path, &Value::Array(kept))?;
    }
    settle(dir, &org, &field(result, "request_sha256"))
}

/// The kept results of `org`, oldest first.
pub fn load_results(dir: &Path, org: &str) -> Value {
    if !crate::api_audit::org_ok(org) {
        return Value::Array(Vec::new());
    }
    read_json(&results_file(dir, org)).filter(Value::is_array).unwrap_or(Value::Array(Vec::new()))
}

/// `GET /v1/admin/merge/results?org=`: `{results: [{result, sig, cert_pem, chain_pem}]}` for an org admin's device.
pub fn get_results(relay: &Relay, session: &str, who: &Identity, org: &str) -> R<Obj> {
    relay.hub.pc_check_org_admin(session, who, org)?;
    let dir = dir_of(relay)?;
    Ok(obj([("results", load_results(&dir, org))]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page(snapshot: &str, read_at: i64, n: i64) -> Value {
        json!({"v": 1, "org": "acme", "provider": "authentik", "snapshot": snapshot, "read_at": read_at, "page": n, "pages": 2,
            "verified_domains": ["acme.com"], "users": [{"sub": "a", "email": "a@acme.com", "email_verified": true, "name": "A", "active": true}]})
    }

    fn temp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("lucid-merge-{}-{}", std::process::id(), pj::now()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_newer_snapshot_replaces_and_an_older_one_is_not_kept() {
        let dir = temp();
        let (a, b) = ("0".repeat(32), "1".repeat(32));
        assert!(op::check_directory_page(&page(&a, 10, 1)).is_ok());
        assert!(keep_page(&dir, &page(&a, 10, 1), "s1", "c", "", 100).unwrap());
        assert!(keep_page(&dir, &page(&a, 10, 2), "s2", "c", "", 100).unwrap());
        assert_eq!(load_page(&dir, "acme", "authentik", 2, 100).unwrap()["sig"], json!("s2"));
        assert!(keep_page(&dir, &page(&b, 20, 1), "s3", "c", "", 101).unwrap());
        assert!(load_page(&dir, "acme", "authentik", 2, 101).is_none(), "the new snapshot drops the old pages");
        assert!(!keep_page(&dir, &page(&a, 10, 1), "s4", "c", "", 102).unwrap(), "an older snapshot is not kept");
        assert!(load_page(&dir, "acme", "authentik", 1, 101 + KEEP_S).is_none(), "kept 7 days");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 5.6: a queued request goes to the SSO service as `{request, request_sha256}`, again after RESEND_S while no
    /// result is stored, only for registered providers, and leaves the queue once its result is stored.
    #[test]
    fn a_merge_request_stays_queued_until_its_result_is_stored() {
        let dir = temp();
        let request = json!({"org": "acme", "provider": "authentik", "snapshot": "0".repeat(32), "requested_at": 5,
            "rows": [{"principal": "a@acme.com", "sub": "s", "match": "email"}]});
        let sha = request_sha256(request.as_object().unwrap()).unwrap();
        write_queue(&queue_file(&dir, "acme"), &[json!({"request": request.clone(), "request_sha256": sha.clone(), "by": "ann@acme.com"})]).unwrap();
        let want = vec![json!({"request": request.clone(), "request_sha256": sha.clone()})];
        assert!(take_due(&dir, "acme", 100, |p| p == "okta").unwrap().is_empty(), "not this service's provider");
        assert_eq!(take_due(&dir, "acme", 100, |p| p == "authentik").unwrap(), want);
        assert!(take_due(&dir, "acme", 101, |_| true).unwrap().is_empty(), "handed, waiting for its result");
        assert_eq!(take_due(&dir, "acme", 100 + RESEND_S, |_| true).unwrap(), want, "no result: handed again");
        settle(&dir, "acme", &"f".repeat(64)).unwrap();
        assert_eq!(read_queue(&queue_file(&dir, "acme")).len(), 1, "another digest leaves it queued");
        settle(&dir, "acme", &sha).unwrap();
        assert!(read_queue(&queue_file(&dir, "acme")).is_empty());
        assert!(take_due(&dir, "acme", 100 + 2 * RESEND_S, |_| true).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 5.2 and 5.6 on the wire, shared with the Python relay (`merge_directory_v1.json` `wire`): the request digest,
    /// the hello's `merges`, and the relay's answers to the console built from the service's posts.
    #[test]
    fn the_merge_wire_vectors_match_the_python_relay() {
        let doc: Value = serde_json::from_str(include_str!("../tests/merge_directory_v1.json")).unwrap();
        let (w, cert) = (&doc["wire"], doc["sso_cert_pem"].as_str().unwrap());
        let request = w["request"].as_object().unwrap();
        assert!(check_request(request).is_ok());
        assert_eq!(Value::from(request_sha256(request).unwrap()), w["request_sha256"]);
        let dir = temp();
        let org = field(&w["request"], "org");
        write_queue(&queue_file(&dir, &org), &[json!({"request": w["request"].clone(), "request_sha256": w["request_sha256"].clone(), "by": "ann@acme.com"})]).unwrap();
        assert_eq!(Value::Array(take_due(&dir, &org, 100, |_| true).unwrap()), w["hello_merges"]);
        // the directory page: checked, verified with the posting service's certificate, answered with it
        let post = &w["directory_post"];
        op::check_directory_page(&post["page"]).unwrap();
        assert!(signed_by(cert, Some(&post["sig"]), &op::merge_directory_bytes(&post["page"]).unwrap()));
        assert!(keep_page(&dir, &post["page"], post["sig"].as_str().unwrap(), cert, "", 100).unwrap());
        let n = post["page"]["page"].as_i64().unwrap();
        let got = load_page(&dir, &field(&post["page"], "org"), &field(&post["page"], "provider"), n, 100).unwrap();
        assert_eq!(json!({"page": got}), w["directory_get"]);
        // the result: verified, kept once (a repost of the same signed result), and it settles the queued request
        let post = &w["result_post"];
        op::check_merge_result(&post["result"]).unwrap();
        assert!(signed_by(cert, Some(&post["sig"]), &op::merge_result_bytes(&post["result"]).unwrap()));
        for _ in 0..2 {
            keep_result(&dir, &post["result"], post["sig"].as_str().unwrap(), cert, "").unwrap();
        }
        assert_eq!(json!({"results": load_results(&dir, &org)}), w["results_get"]);
        assert!(read_queue(&queue_file(&dir, &org)).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // IC-1 5.7 shared vectors (copied byte for byte from the Meeting Hub's tests/vectors/)
    const MERGE_HOLD: &str = include_str!("../tests/merge_hold_v1.json");

    #[test]
    fn a_held_ask_grants_its_person_only_with_a_good_held_sig() {
        let doc: Value = serde_json::from_str(MERGE_HOLD).unwrap();
        let cases = doc["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let identity_providers = case["registry"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| op::IdentityProvider {
                    org: field(r, "org"),
                    id: field(r, "id"),
                    kind: field(r, "kind"),
                    iss: field(r, "iss"),
                    sso_serial: field(r, "sso_serial"),
                    cloud: String::new(),
                })
                .collect();
            let terms = op::SignerTerms { version: 3, identity_providers, ..op::SignerTerms::default() };
            let ask = case["ask"].as_object().unwrap();
            let got = crate::meet_hub::pc::held_stop_principal(ask, case["cert_pem"].as_str().unwrap(), case["serial"].as_str().unwrap(), &terms);
            assert_eq!(got.is_some(), case["expect"].as_bool().unwrap(), "{}", case["name"]);
        }
    }

    #[test]
    fn a_merge_request_is_checked_row_by_row() {
        let good = json!({"org": "acme", "provider": "authentik", "snapshot": "0".repeat(32), "requested_at": 5,
            "rows": [{"principal": "a@acme.com", "sub": "s", "match": "email"}]});
        assert!(check_request(good.as_object().unwrap()).is_ok());
        let mut bad_match = good.clone();
        bad_match["rows"][0]["match"] = json!("name");
        assert_eq!(check_request(bad_match.as_object().unwrap()), Err(ROW_BAD.into()));
        let mut many = good.clone();
        many["rows"] = Value::Array(vec![good["rows"][0].clone(); ROWS_MAX + 1]);
        assert_eq!(check_request(many.as_object().unwrap()), Err(REQUEST_BAD.into()));
        let a = request_sha256(good.as_object().unwrap()).unwrap();
        assert_eq!(a.len(), 64);
    }
}
