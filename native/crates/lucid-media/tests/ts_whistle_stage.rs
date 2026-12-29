// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/whistle_stage.test.ts` on a real temporary folder with a fake fetch, and a differential run of
//! `stageWhistleAssets` (under `bun`, which must be on the PATH) and the Rust stage over the same folders and fetches.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::io::{self, Cursor, Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use lucid_media::whisper_manager::HttpResponse;
use lucid_media::whistle_assets::{
    WhistleAssetName, WhistleAssetSpec, WhistleDirIo, resolve_whistle_dir,
};
use lucid_media::whistle_stage::stage_whistle_assets;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

/// A new temporary folder, removed with everything in it when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("whistle-stage-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const NAMES: [WhistleAssetName; 3] = [
    WhistleAssetName::NeedleJs,
    WhistleAssetName::NeedleWasm,
    WhistleAssetName::WhistleCact,
];

fn glue() -> Vec<u8> {
    vec![1; 10]
}
fn wasm() -> Vec<u8> {
    vec![2; 20]
}
fn cact() -> Vec<u8> {
    vec![3; 30]
}

fn url(name: &str) -> String {
    format!("https://pins.test/{name}")
}

fn spec(name: WhistleAssetName, bytes: &[u8]) -> WhistleAssetSpec {
    WhistleAssetSpec {
        name,
        url: url(name.as_str()).leak(),
        sha256: format!("{:x}", Sha256::digest(bytes)).leak(),
        bytes: u64::try_from(bytes.len()).expect("small"),
    }
}

fn specs() -> Vec<WhistleAssetSpec> {
    NAMES
        .into_iter()
        .zip([glue(), wasm(), cact()])
        .map(|(name, bytes)| spec(name, &bytes))
        .collect()
}

/// What the fake fetch does for one URL. A URL without an entry answers 404.
#[derive(Clone)]
enum Served {
    Body(Vec<u8>),
    Status(u16),
    /// The request itself fails.
    Throw(String),
    /// The body breaks off while it is read.
    Cut(String),
}

struct CutBody(String);

impl Read for CutBody {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other(self.0.clone()))
    }
}

fn respond(served: Option<&Served>) -> Result<HttpResponse, String> {
    let (status, body): (u16, Box<dyn Read>) = match served {
        Some(Served::Body(bytes)) => (200, Box::new(Cursor::new(bytes.clone()))),
        Some(Served::Cut(why)) => (200, Box::new(CutBody(why.clone()))),
        Some(Served::Status(status)) => (*status, Box::new(Cursor::new(b"down"))),
        Some(Served::Throw(why)) => return Err(why.clone()),
        None => (404, Box::new(Cursor::new(b"missing"))),
    };
    Ok(HttpResponse {
        ok: (200..300).contains(&status),
        status,
        content_length: None,
        body: Some(body),
    })
}

fn all_good() -> HashMap<String, Served> {
    NAMES
        .into_iter()
        .zip([glue(), wasm(), cact()])
        .map(|(name, bytes)| (url(name.as_str()), Served::Body(bytes)))
        .collect()
}

fn with(name: &str, served: Served) -> HashMap<String, Served> {
    let mut all = all_good();
    all.insert(url(name), served);
    all
}

/// Stages into `dir` and returns the answer with the URLs that were fetched.
fn stage(
    dir: &Path,
    served: &HashMap<String, Served>,
) -> (Result<Vec<WhistleAssetName>, String>, Vec<String>) {
    let fetched = RefCell::new(Vec::new());
    let fetch = |u: &str| {
        fetched.borrow_mut().push(u.to_owned());
        respond(served.get(u))
    };
    let answer = stage_whistle_assets(&fetch, dir, &specs());
    (answer, fetched.into_inner())
}

/// Every file of `dir` with its bytes.
fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(dir)
        .expect("listed")
        .map(|e| {
            let e = e.expect("entry");
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read(e.path()).expect("read"),
            )
        })
        .collect()
}

fn names(dir: &Path) -> Vec<String> {
    tree(dir).into_keys().collect()
}

fn found(dir: &Path) -> bool {
    let env = HashMap::new();
    resolve_whistle_dir(&WhistleDirIo {
        env: &env,
        resources_path: None,
        staged_dir: dir.to_str(),
        exists: &|p| Path::new(p).exists(),
    })
    .is_some()
}

#[test]
fn ts_whistle_stage_downloads_all_three_writes_part_then_renames_nothing_else_left_behind() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("whistle");
    let (r, _) = stage(&dir, &all_good());
    assert_eq!(r, Ok(NAMES.to_vec()));
    assert_eq!(names(&dir), ["needle.js", "needle.wasm", "whistle.cact"]);
    assert_eq!(tree(&dir)["whistle.cact"], cact());
}

#[test]
fn ts_whistle_stage_a_present_and_verified_file_is_skipped_the_rest_are_fetched() {
    let dir = Scratch::new();
    std::fs::write(dir.0.join("needle.wasm"), wasm()).expect("seed");
    let (r, fetched) = stage(&dir.0, &all_good());
    assert_eq!(
        r,
        Ok(vec![
            WhistleAssetName::NeedleJs,
            WhistleAssetName::WhistleCact
        ])
    );
    assert_eq!(fetched, [url("needle.js"), url("whistle.cact")]);
}

#[test]
fn ts_whistle_stage_a_present_but_corrupt_file_is_replaced_not_trusted() {
    let scratch = Scratch::new();
    let dir = scratch.0.join("whistle");
    std::fs::create_dir(&dir).expect("dir");
    std::fs::write(dir.join("whistle.cact"), [9; 30]).expect("seed");
    // A second name for the old file: it keeps the old bytes when the new file is renamed over the old one.
    std::fs::hard_link(dir.join("whistle.cact"), scratch.0.join("old")).expect("link");
    let (r, _) = stage(&dir, &all_good());
    assert!(r.expect("staged").contains(&WhistleAssetName::WhistleCact));
    assert_eq!(tree(&dir)["whistle.cact"], cact());
    assert_eq!(std::fs::read(scratch.0.join("old")).expect("old"), [9; 30]);
}

#[test]
fn ts_whistle_stage_a_size_mismatch_is_refused_by_name_before_hashing_and_the_part_is_deleted() {
    let dir = Scratch::new();
    let (r, fetched) = stage(&dir.0, &with("needle.wasm", Served::Body(vec![2; 19])));
    let reason = r.expect_err("refused");
    assert!(reason.contains("needle.wasm"), "{reason}");
    assert!(reason.contains("size mismatch"), "{reason}");
    assert_eq!(names(&dir.0), ["needle.js"]);
    // Stops at the first failure: the model was never fetched.
    assert_eq!(fetched, [url("needle.js"), url("needle.wasm")]);
}

#[test]
fn ts_whistle_stage_a_right_sized_wrong_content_download_fails_the_hash_gate_and_keeps_no_part() {
    let dir = Scratch::new();
    let (r, _) = stage(&dir.0, &with("whistle.cact", Served::Body(vec![7; 30])));
    let reason = r.expect_err("refused");
    assert!(reason.contains("whistle.cact"), "{reason}");
    assert!(reason.contains("sha256 mismatch"), "{reason}");
    assert!(reason.contains(&specs()[2].sha256[..12]), "{reason}");
    assert_eq!(names(&dir.0), ["needle.js", "needle.wasm"]);
}

#[test]
fn ts_whistle_stage_an_http_failure_reports_the_status_by_name_and_writes_nothing_for_that_asset() {
    let dir = Scratch::new();
    let (r, _) = stage(&dir.0, &with("needle.js", Served::Status(503)));
    assert_eq!(r, Err("needle.js: download failed (HTTP 503)".to_owned()));
    assert_eq!(names(&dir.0), Vec::<String>::new());
}

#[test]
fn ts_whistle_stage_a_throwing_fetch_is_reported_not_thrown() {
    let dir = Scratch::new();
    let (r, _) = stage(
        &dir.0,
        &with("needle.js", Served::Throw("offline".to_owned())),
    );
    assert_eq!(r, Err("needle.js: download failed: offline".to_owned()));
}

#[test]
fn ts_whistle_stage_a_mkdir_failure_is_reported_with_the_dir() {
    let scratch = Scratch::new();
    std::fs::write(scratch.0.join("file"), b"").expect("seed");
    let dir = scratch.0.join("file").join("whistle");
    let (r, fetched) = stage(&dir, &all_good());
    let reason = r.expect_err("refused");
    assert!(
        reason.starts_with(&format!("whistle: cannot create {}: ", dir.display())),
        "{reason}"
    );
    assert!(fetched.is_empty(), "{fetched:?}");
}

#[test]
fn char_whistle_stage_a_folder_that_is_not_whole_is_never_found() {
    let dir = Scratch::new();
    let (r, _) = stage(
        &dir.0,
        &with("whistle.cact", Served::Cut("connection reset".to_owned())),
    );
    assert_eq!(
        r,
        Err("whistle.cact: download failed: connection reset".to_owned())
    );
    assert!(!found(&dir.0));
    let (r, _) = stage(&dir.0, &all_good());
    assert_eq!(r, Ok(vec![WhistleAssetName::WhistleCact]));
    assert!(found(&dir.0));
}

#[test]
fn char_whistle_stage_a_file_that_cannot_take_its_name_leaves_no_part() {
    let dir = Scratch::new();
    std::fs::create_dir_all(dir.0.join("needle.js").join("in-the-way")).expect("seed");
    let (r, _) = stage(&dir.0, &all_good());
    let reason = r.expect_err("refused");
    assert!(reason.starts_with("needle.js: write failed: "), "{reason}");
    let left: Vec<_> = std::fs::read_dir(&dir.0)
        .expect("listed")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(left, ["needle.js"]);
}

#[test]
fn char_whistle_stage_no_part_file_name_is_shared() {
    let dir = Scratch::new();
    std::fs::create_dir(dir.0.join("needle.js.part")).expect("seed");
    let (r, _) = stage(&dir.0, &all_good());
    assert_eq!(r, Ok(NAMES.to_vec()));
    assert_eq!(
        std::fs::read(dir.0.join("needle.js")).expect("staged"),
        glue()
    );
}

/// `stageWhistleAssets` over the cases on stdin. The calls of one case run at once: each fetch waits until every
/// call of the case has asked for that URL.
const TS_RUN: &str = r#"
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const { stageWhistleAssets } = await import(process.env.STAGE_TS);
const out = [];
for (const c of await Bun.stdin.json()) {
  mkdirSync(c.dir, { recursive: true });
  for (const [name, bytes] of Object.entries(c.seed)) writeFileSync(join(c.dir, name), new Uint8Array(bytes));
  const gates = new Map();
  const meet = (url) => {
    let g = gates.get(url);
    if (!g) gates.set(url, (g = { waiting: 0, ...Promise.withResolvers() }));
    if (++g.waiting === c.calls.length) g.resolve();
    return g.promise;
  };
  const fetchFor = (served) => async (url) => {
    await meet(url);
    const s = served[url];
    if (s === undefined) return new Response("missing", { status: 404 });
    if ("status" in s) return new Response("down", { status: s.status });
    if ("throw" in s) throw new Error(s.throw);
    if ("cut" in s) return new Response(new ReadableStream({ pull: (ctl) => ctl.error(new Error(s.cut)) }));
    return new Response(new Uint8Array(s.body));
  };
  const answers = await Promise.all(
    c.calls.map((served) => stageWhistleAssets({ fetchImpl: fetchFor(served) }, c.dir, c.specs)),
  );
  out.push({
    answers: answers.map(({ dir, ...answer }) => answer),
    tree: Object.fromEntries(readdirSync(c.dir).map((n) => [n, [...readFileSync(join(c.dir, n))]])),
  });
}
console.log(JSON.stringify(out));
"#;

struct Case {
    what: &'static str,
    /// Files in the folder before the run.
    seed: Vec<(&'static str, Vec<u8>)>,
    /// One fake fetch per stage that runs at once.
    calls: Vec<HashMap<String, Served>>,
}

fn case(
    what: &'static str,
    seed: Vec<(&'static str, Vec<u8>)>,
    calls: Vec<HashMap<String, Served>>,
) -> Case {
    Case { what, seed, calls }
}

fn cases() -> Vec<Case> {
    let body = |v: u8, n: usize| Served::Body(vec![v; n]);
    // A stage that fails in a run of two has to fail on the last file: the other one waits for it at each fetch.
    vec![
        case("an empty folder", vec![], vec![all_good()]),
        case(
            "a wrong hash on the first file",
            vec![],
            vec![with("needle.js", body(8, 10))],
        ),
        case(
            "a wrong hash on the last file",
            vec![],
            vec![with("whistle.cact", body(7, 30))],
        ),
        case(
            "a cut download",
            vec![],
            vec![with("needle.wasm", body(2, 12))],
        ),
        case(
            "a download that breaks off",
            vec![],
            vec![with(
                "needle.wasm",
                Served::Cut("connection reset".to_owned()),
            )],
        ),
        case(
            "one file there already",
            vec![("needle.wasm", wasm())],
            vec![all_good()],
        ),
        case(
            "a cut file there already, and a part file of a run that stopped",
            vec![("needle.wasm", vec![2; 7]), ("needle.js.part", vec![1; 4])],
            vec![all_good()],
        ),
        case(
            "a corrupt file that cannot be fetched again",
            vec![("needle.js", vec![9; 10])],
            vec![with("needle.js", Served::Status(503))],
        ),
        case(
            "a fetch that throws",
            vec![],
            vec![with("needle.js", Served::Throw("offline".to_owned()))],
        ),
        case("nothing served", vec![], vec![HashMap::new()]),
        case("two at once", vec![], vec![all_good(), all_good()]),
        case(
            "two at once, one with a wrong hash",
            vec![],
            vec![all_good(), with("whistle.cact", body(7, 30))],
        ),
        case(
            "two at once, one file there already",
            vec![("needle.js", glue())],
            vec![with("whistle.cact", body(3, 29)), all_good()],
        ),
    ]
}

fn served_json(served: &Served) -> Value {
    match served {
        Served::Body(bytes) => json!({ "body": bytes }),
        Served::Status(status) => json!({ "status": status }),
        Served::Throw(why) => json!({ "throw": why }),
        Served::Cut(why) => json!({ "cut": why }),
    }
}

fn run_ts(input: &Value) -> Vec<Value> {
    let mut child = Command::new("bun")
        .args(["-e", TS_RUN])
        .env(
            "STAGE_TS",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../desktop/whistle_stage.ts"
            ),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("bun is on PATH");
    child
        .stdin
        .take()
        .expect("piped")
        .write_all(input.to_string().as_bytes())
        .expect("bun reads its input");
    let out = child.wait_with_output().expect("bun exits");
    assert!(out.status.success(), "bun failed: {}", out.status);
    serde_json::from_slice(&out.stdout).expect("bun prints JSON")
}

/// A barrier with a time limit: when one of the stages fails before it fetches, the other one panics and does not wait
/// for ever.
struct Gate {
    parties: usize,
    arrived: Mutex<usize>,
    all: Condvar,
}

impl Gate {
    fn wait(&self, url: &str) {
        let mut arrived = self.arrived.lock().expect("lock");
        *arrived += 1;
        let full = arrived.div_ceil(self.parties) * self.parties;
        self.all.notify_all();
        let limit = Duration::from_secs(30);
        let (_arrived, waited) = self
            .all
            .wait_timeout_while(arrived, limit, |arrived| *arrived < full)
            .expect("lock");
        assert!(!waited.timed_out(), "another stage never fetched {url}");
    }
}

fn run_rust(dir: &Path, case: &Case) -> Value {
    std::fs::create_dir_all(dir).expect("dir");
    for (name, bytes) in &case.seed {
        std::fs::write(dir.join(name), bytes).expect("seed");
    }
    let specs = specs();
    let gates: HashMap<&str, Gate> = specs
        .iter()
        .map(|s| {
            let gate = Gate {
                parties: case.calls.len(),
                arrived: Mutex::default(),
                all: Condvar::new(),
            };
            (s.url, gate)
        })
        .collect();
    let answers: Vec<Value> = std::thread::scope(|scope| {
        let running: Vec<_> = case
            .calls
            .iter()
            .map(|served| {
                let (gates, specs) = (&gates, &specs);
                scope.spawn(move || {
                    let fetch = |u: &str| {
                        gates[u].wait(u);
                        respond(served.get(u))
                    };
                    match stage_whistle_assets(&fetch, dir, specs) {
                        Ok(staged) => json!({ "ok": true, "staged": staged }),
                        Err(reason) => json!({ "ok": false, "reason": reason }),
                    }
                })
            })
            .collect();
        running
            .into_iter()
            .map(|t| t.join().expect("stage returns"))
            .collect()
    });
    json!({ "answers": answers, "tree": tree(dir) })
}

#[test]
fn diff_whistle_stage_leaves_the_same_folder_and_gives_the_same_answers() {
    let scratch = Scratch::new();
    let cases = cases();
    let pins: Vec<Value> = specs().iter().map(|s| json!(s)).collect();
    let input: Vec<Value> = cases
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let seed: BTreeMap<_, _> = c.seed.iter().cloned().collect();
            let calls: Vec<BTreeMap<_, _>> = c
                .calls
                .iter()
                .map(|served| served.iter().map(|(u, s)| (u, served_json(s))).collect())
                .collect();
            json!({ "dir": scratch.0.join(format!("ts-{i}")), "specs": pins, "seed": seed, "calls": calls })
        })
        .collect();
    let ts = run_ts(&Value::Array(input));
    assert_eq!(ts.len(), cases.len());
    for (i, (case, ts)) in cases.iter().zip(ts).enumerate() {
        let rust = run_rust(&scratch.0.join(format!("rs-{i}")), case);
        assert_eq!(rust, ts, "{}", case.what);
    }
}
