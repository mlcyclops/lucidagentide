// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/os_schedule.ts` and `desktop/job_os_task.ts` run by Bun (`LUCID_TEST_BUN`, else `bun` on
//! PATH) and the Rust port on the same cases: the same commands, file bytes, paths, refusals and
//! decisions for darwin, linux and win32.
//!
//! No OS command is ever run: both sides get a recording runner and a temporary home.

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use lucid_jobs::scheduled::os_schedule::{
    ApplyResult, CloudProvider, PlanRequest, Platform, TaskPlan, WakeTaskAction,
    cloud_wake_template, sd, sh, wake_task_plan, wake_task_removal_plan, xml,
};
use lucid_jobs::scheduled::os_task::{
    ExternalWakeState, InstallFacts, JobOsTasks, Launcher, LauncherCheck, OsTaskDeps, ReconcileAsk,
    WakeArg, WakeSwitches, change_refusal, ephemeral_install_reason, external_wake_state,
    launcher_key, startup_wake, sync_job_os_task,
};
use lucid_jobs::scheduled::store::Job;
use serde_json::{Map, Value, json};

const NOW: i64 = 1_767_268_245_123;

const SCRIPT: &str = r#"
import { chmodSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, readlinkSync, symlinkSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
const [root, input, output] = process.argv.slice(2);
const os = await import(join(root, "desktop/os_schedule.ts"));
const jt = await import(join(root, "desktop/job_os_task.ts"));
const esc = await import(join(root, "harness/maintainer/os_schedule.ts"));
const cases = JSON.parse(readFileSync(input, "utf8"));
const attempt = (f) => { try { return { ok: f() }; } catch (e) { if (!e.reason) throw e; return { err: { reason: e.reason, message: e.message } }; } };

const snapshot = (dir, prefix = "", out = {}) => {
  for (const name of readdirSync(dir).sort()) {
    const path = join(dir, name), rel = prefix + name, st = lstatSync(path);
    if (st.isSymbolicLink()) out[rel] = { link: readlinkSync(path) };
    else if (st.isDirectory()) { out[rel + "/"] = {}; snapshot(path, rel + "/", out); }
    else out[rel] = { mode: st.mode & 0o777, hex: readFileSync(path).toString("hex") };
  }
  return out;
};

function apply(c) {
  const home = c.home;
  for (const [rel, what] of c.prefill) {
    const path = join(home, rel);
    mkdirSync(dirname(path), { recursive: true });
    if (what === "dir") mkdirSync(path);
    else if (what === "link") symlinkSync(c.outside, path);
    else writeFileSync(path, what);
  }
  const calls = [];
  const xmlFiles = [];
  const run = (cmd, args) => {
    const argv = [cmd, ...args].map((a) => {
      if (!/lucid-task-[^/\\]*[/\\]task\.xml$/.test(a)) return a;
      xmlFiles.push(a);
      calls.push({ xml: readFileSync(a).toString("hex"), mode: lstatSync(a).mode & 0o777 });
      return "{file}";
    });
    calls.push({ argv, home: snapshot(home) });
    const r = c.results.shift() ?? { status: 0 };
    return { status: r.status, stdout: r.stdout, stderr: r.stderr, error: r.error ? new Error(r.error) : undefined };
  };
  const plan = c.full ? os.wakeTaskPlan(c.req) : os.wakeTaskRemovalPlan({ platform: c.req.platform, jobId: c.req.job.id, systemRoot: c.req.systemRoot ?? undefined });
  const result = os.applyWakeTask(plan, c.action, c.env, { run, home });
  return { result, calls, home: snapshot(home), left: xmlFiles.filter((f) => existsSync(f) || existsSync(dirname(f))).length };
}

const results = (queue) => queue.shift() ?? { ok: true, output: "" };

function deps(c, log) {
  Date.now = () => c.now;
  if (c.systemRoot === null) delete process.env.SystemRoot; else process.env.SystemRoot = c.systemRoot;
  const queue = [...c.results];
  return {
    platform: c.platform,
    policy: () => c.policy,
    launcher: () => { if (c.launcherError) throw new Error(c.launcherError); return c.launcher; },
    apply: (plan, action) => { log.push({ apply: action, plan }); return results(queue); },
    ...(c.owner === null ? {} : { owner: c.owner }),
    onFailure: (job, action, reason) => log.push({ failed: [job.id, action, reason] }),
  };
}

const run = {
  plan: (c) => attempt(() => os.wakeTaskPlan(c)),
  removal: (c) => attempt(() => os.wakeTaskRemovalPlan({ platform: c.platform, jobId: c.jobId, systemRoot: c.systemRoot ?? undefined })),
  cloud: (c) => attempt(() => os.cloudWakeTemplate(c.provider, { jobId: c.jobId, ...(c.exe === null ? {} : { exe: c.exe }) })),
  escape: (c) => ({ sh: esc.sh(c.s), sd: esc.sd(c.s), xml: esc.xml(c.s) }),
  wake: (c) => jt.externalWakeState(c),
  install: (c) => jt.ephemeralInstallReason(c),
  key: (c) => jt.launcherKey(c),
  apply,
  sync: (c) => {
    const log = [];
    const d = deps(c, log);
    const tasks = jt.jobOsTasks(d);
    const job = JSON.parse(c.job);
    const state = c.bound ? tasks.sync(job, c.action) : jt.syncJobOsTask(job, c.action, d);
    return { state: JSON.stringify(state), refusal: jt.changeRefusal(job, c.owner ?? undefined), log };
  },
  reconcile: (c) => {
    const log = [];
    const tasks = jt.jobOsTasks(deps(c, log));
    const o = { register: c.register };
    if (c.wake !== "policy") o.wake = c.wake ?? undefined;
    if (c.check !== "absent") o.launcher = c.check;
    const r = tasks.reconcile(JSON.parse(c.jobs), o);
    return { jobs: JSON.stringify(r.jobs), changed: r.changed, log };
  },
};
writeFileSync(output, JSON.stringify(cases.map((c) => run[c.kind](c))));
"#;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("lucid-os-tasks-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch");
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The TypeScript's answers to `cases`.
fn typescript(scratch: &Scratch, cases: &[Value]) -> Vec<Value> {
    let script = scratch.0.join("cases.ts");
    let input = scratch.0.join("in.json");
    let output = scratch.0.join("out.json");
    fs::write(&script, SCRIPT).expect("script");
    fs::write(&input, serde_json::to_vec(cases).expect("cases")).expect("cases file");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let run = Command::new(bun)
        .arg(&script)
        .arg(root)
        .arg(&input)
        .arg(&output)
        .env("HOME", &scratch.0)
        .env("LUCID_JOB_OS_TASKS", "0")
        .env_remove("SystemRoot")
        .output()
        .expect("bun runs");
    assert!(
        run.status.success(),
        "bun failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    serde_json::from_slice(&fs::read(output).expect("output")).expect("JSON")
}

#[track_caller]
fn same(cases: &[Value], ts: &[Value], rust: &[Value]) {
    assert_eq!(ts.len(), cases.len(), "one answer per case");
    assert_eq!(rust.len(), cases.len(), "one answer per case");
    for ((case, ts), rust) in cases.iter().zip(ts).zip(rust) {
        assert_eq!(rust, ts, "case {case}");
    }
}

fn platform(name: &str) -> Platform {
    match name {
        "darwin" => Platform::Darwin,
        "linux" => Platform::Linux,
        "win32" => Platform::Win32,
        _ => Platform::Other("freebsd"),
    }
}

fn action(name: &str) -> WakeTaskAction {
    match name {
        "register" => WakeTaskAction::Register,
        "disable" => WakeTaskAction::Disable,
        _ => WakeTaskAction::Remove,
    }
}

fn text(v: &Value) -> &str {
    v.as_str().expect("a string")
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("an array")
        .iter()
        .map(|s| text(s).to_owned())
        .collect()
}

fn object(v: &Value) -> Map<String, Value> {
    v.as_object().expect("an object").clone()
}

fn refusal_or<T: serde::Serialize>(
    r: Result<T, lucid_jobs::scheduled::os_schedule::ScheduleRefused>,
) -> Value {
    match r {
        Ok(ok) => json!({ "ok": ok }),
        Err(e) => json!({ "err": { "reason": e.reason.code(), "message": e.message } }),
    }
}

// ── plans ───────────────────────────────────────────────────────────────────────────────────────

fn job(id: &str, cron: &str, nonce: Value) -> Value {
    let mut job = json!({ "id": id, "cron": cron });
    if !nonce.is_null() {
        job["wakeNonce"] = nonce;
    }
    job
}

fn plan_case(platform: &str, job: Value, exe: &str, exe_args: &[&str], now: i64) -> Value {
    let mut case = json!({ "kind": "plan", "platform": platform, "exe": exe, "exeArgs": exe_args, "now": now, "systemRoot": null });
    case["job"] = job;
    case
}

fn rust_plan(
    c: &Value,
) -> Result<
    lucid_jobs::scheduled::os_schedule::WakeTaskPlan,
    lucid_jobs::scheduled::os_schedule::ScheduleRefused,
> {
    let job = Job(object(&c["job"]));
    let exe_args = strings(&c["exeArgs"]);
    wake_task_plan(&PlanRequest {
        platform: platform(text(&c["platform"])),
        job: &job,
        exe: text(&c["exe"]),
        exe_args: &exe_args,
        now: c["now"].as_i64().expect("now"),
        system_root: c["systemRoot"].as_str(),
    })
}

const PLATFORMS: [&str; 4] = ["darwin", "linux", "win32", "freebsd"];

const CRONS: &[&str] = &[
    "0 9 * * *",
    "*/15 * * * *",
    "*/30 * * * *",
    "0 * * * *",
    "*/30 9-17 * * 1-5",
    "1 0 * * *",
    "0 0 * * *",
    "2 0 * * 1",
    "1 0 * * 1",
    "0 0 1 * *",
    "0 0 * 3 *",
    "5,0 0 * * 1",
    "* 5,0 * * 1",
    "* 0,5 * * 1",
    "*/1 1,0 1 * *",
    "0 9 1,15 * 1",
    "0 9 * 1,6 1",
    "0 9 1 * *",
    "30 8 * 2 *",
    "0 9 31 2 *",
    "0 * * * 1-5",
    "0 * 1 * 1",
    "*/30 * 1 * 1",
    "0 */1 * 6 *",
    "0 9 */1 * *",
    "0 9 1-31 * *",
    "0 9 * */1 *",
    "0 9 * 1-12 *",
    "0 9 * * */1",
    "0 9 * * 0-7",
    "0 9 * * 7",
    "0 9 * * 5,1",
    "59 23 * * *",
    "1-59/2 1 * * *",
    "@daily",
    "@hourly",
    "@weekly",
    "  @daily ",
    "  0   9 * * *  ",
    "0\t9\n*\u{a0}* *",
    "@yearly",
    "bad",
    "",
    "60 * * * *",
    "0 24 * * *",
    "0 9 * * * *",
    "0 9 \"x\" * *",
    "5/10 9 * * *",
    "0/2/3 9 * * *",
    "0 9 */99999999999 * *",
    "0 */99999999999999999999 * * *",
    "00005 009 * * *",
];

const EXES: &[&str] = &[
    "/usr/bin/lucid",
    "/Applications/My App/LUCID.app/Contents/Resources/bin/lucid",
    "C:\\Program Files\\LUCID\\bin\\lucid.exe",
    "/tmp/a b/it's",
    "/x/100%/$HOME/a&b<c>d",
    "/x/say \"hi\"/lucid",
    "/h\u{f6}me/\u{fc}n\u{ef}/\u{65e5}\u{672c}/lucid",
    "C:\\path\\end\\",
    "/a\\b",
    "C:\\Tools&(x)\\a^b|c\\lucid.exe",
    "/with\u{a0}space",
    "/with\u{2028}sep",
    "/del\u{7f}",
    "/with\nnewline",
    "/with\ttab",
    "",
    "   ",
    "lucid",
    "/$$/%%/#;*?~`!{}[]=:+@,",
];

const EXE_ARGS: &[&[&str]] = &[
    &[],
    &["/opt/lucid/harness/launcher/lucid_acp.ts"],
    &["C:\\Program Files\\LUCID\\harness\\launcher\\lucid_acp.ts"],
    &["a b", "c'd"],
    &["e\"f"],
    &[""],
    &["x\\"],
    &["%PATH%"],
    &["$X & <y>"],
    &["bell\u{7}"],
];

struct Random(u64);

impl Random {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).expect("31 bits") % below
    }

    fn pick<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.next(list.len())]
    }
}

fn random_cron(r: &mut Random) -> String {
    let minute = r.pick(&[
        "*",
        "0",
        "1",
        "2",
        "3",
        "30",
        "59",
        "*/5",
        "*/15",
        "*/30",
        "0,30",
        "30,0",
        "1,0",
        "0,1",
        "1-3",
        "10-50/20",
        "5/10",
        "0,15,30,45",
    ]);
    let hour = r.pick(&[
        "*", "0", "1", "9", "23", "5,0", "0,5", "1,0", "9-17", "*/2", "*/6", "*/12", "8,12,18",
    ]);
    let dom = r.pick(&["*", "*", "*", "1", "15", "15,1", "31", "*/2", "*/1", "1-31"]);
    let month = r.pick(&["*", "*", "*", "1", "2", "12,6", "*/3", "1-12"]);
    let dow = r.pick(&[
        "*", "*", "*", "0", "7", "1", "1-5", "6,0", "*/1", "*/2", "0-7",
    ]);
    format!("{minute} {hour} {dom} {month} {dow}")
}

#[test]
fn plans_are_the_typescripts() {
    let scratch = Scratch::new("plans");
    let mut cases = Vec::new();
    let mut random = Random(0x5eed);
    let mut crons: Vec<String> = CRONS.iter().map(|&c| c.to_owned()).collect();
    crons.extend((0..500).map(|_| random_cron(&mut random)));
    for cron in &crons {
        for p in &PLATFORMS[..3] {
            cases.push(plan_case(
                p,
                job("job-1", cron, json!("n")),
                "/usr/bin/lucid",
                &[],
                NOW,
            ));
        }
    }
    for p in PLATFORMS {
        for exe in EXES {
            for args in EXE_ARGS {
                cases.push(plan_case(
                    p,
                    job("Ab_-9", "5 9 * * 1", json!("n")),
                    exe,
                    args,
                    NOW,
                ));
            }
        }
        let long = "a".repeat(64);
        let longer = "a".repeat(65);
        for id in [
            "abc123",
            &long,
            &longer,
            "bad id",
            "a/b",
            "",
            "\u{e9}",
            "a\nb",
            "q\"\\\u{1}\u{7f}\u{2028}",
        ] {
            cases.push(plan_case(
                p,
                job(id, "0 9 * * *", json!("n")),
                "/usr/bin/lucid",
                &[],
                NOW,
            ));
        }
        for nonce in [json!(""), Value::Null, json!(0), json!(false), json!(5)] {
            cases.push(plan_case(
                p,
                job("j", "0 9 * * *", nonce),
                "/usr/bin/lucid",
                &[],
                NOW,
            ));
        }
        let mut case = plan_case(p, job("j", "0 9 * * *", json!("n")), "C:\\l.exe", &[], NOW);
        for root in ["D:\\Win & dows", "", "E:\\Windows"] {
            case["systemRoot"] = json!(root);
            cases.push(case.clone());
        }
    }
    let ts = typescript(&scratch, &cases);
    let rust: Vec<Value> = cases.iter().map(|c| refusal_or(rust_plan(c))).collect();
    // Both outcomes of every platform are in the set.
    for p in &PLATFORMS[..3] {
        for key in ["ok", "err"] {
            assert!(
                cases
                    .iter()
                    .zip(&ts)
                    .any(|(c, t)| c["platform"] == *p && t.get(key).is_some()),
                "{p} {key}"
            );
        }
    }
    same(&cases, &ts, &rust);
}

/// The Windows `StartBoundary` around clock changes, in zones that have them. Runs this test again
/// with `TZ` set, as the system time zone is the process's.
#[test]
fn start_boundaries_across_clock_changes() {
    const ZONE: &str = "LUCID_OS_TASKS_ZONE";
    let Ok(zone) = std::env::var(ZONE) else {
        for zone in [
            "Europe/Berlin",
            "America/New_York",
            "Australia/Lord_Howe",
            "Atlantic/Azores",
            "Asia/Beirut",
            "Africa/Cairo",
            "America/Santiago",
            "Asia/Kolkata",
        ] {
            let run = Command::new(std::env::current_exe().expect("this test"))
                .args([
                    "--exact",
                    "start_boundaries_across_clock_changes",
                    "--nocapture",
                ])
                .env(ZONE, zone)
                .env("TZ", zone)
                .output()
                .expect("child test");
            assert!(
                run.status.success(),
                "{zone}: {}{}",
                String::from_utf8_lossy(&run.stdout),
                String::from_utf8_lossy(&run.stderr)
            );
        }
        return;
    };
    let scratch = Scratch::new(&zone.replace('/', "-"));
    let mut cases = Vec::new();
    // The instants of 2026 around which these zones change their clocks, and an ordinary day.
    let changes: [i64; 13] = [
        1_772_953_200, // 2026-03-08 07:00Z
        1_774_746_000, // 2026-03-29 01:00Z
        1_775_358_000, // 2026-04-05 03:00Z
        1_777_000_000,
        1_788_667_200, // 2026-09-06 04:00Z
        1_791_043_200, // 2026-10-03 16:00Z
        1_792_890_000, // 2026-10-25 01:00Z
        1_793_509_200, // 2026-11-01 05:00Z
        1_793_512_800,
        1_774_735_200, // 2026-03-28 22:00Z
        1_776_981_600, // 2026-04-23 22:00Z
        1_792_875_600, // 2026-10-24 21:00Z
        1_793_307_600, // 2026-10-29 21:00Z
    ];
    for change in changes {
        for step in -16..16 {
            let now = (change + step * 5400) * 1000 + 30_500;
            for cron in ["2,32 0,1,2,3,23 * * *", "17 2 * * *"] {
                cases.push(plan_case(
                    "win32",
                    job("j", cron, json!("n")),
                    "C:\\l.exe",
                    &[],
                    now,
                ));
            }
        }
    }
    let ts = typescript(&scratch, &cases);
    let rust: Vec<Value> = cases.iter().map(|c| refusal_or(rust_plan(c))).collect();
    same(&cases, &ts, &rust);
}

#[test]
fn removal_cloud_and_escaping_are_the_typescripts() {
    let scratch = Scratch::new("removal");
    let mut cases = Vec::new();
    let long = "a".repeat(65);
    let ids = ["j", "Ab_-9", "bad id", "a;b", "", &long, "x\"y\n"];
    for p in PLATFORMS {
        for id in ids {
            for root in [Value::Null, json!(""), json!("D:\\My Windows")] {
                cases.push(
                    json!({ "kind": "removal", "platform": p, "jobId": id, "systemRoot": root }),
                );
            }
        }
    }
    for provider in ["azure", "aws", "gcp"] {
        for id in ids {
            for exe in [
                Value::Null,
                json!(""),
                json!("/opt/My LUCID/lucid"),
                json!("C:\\a b\\\"q\"\\lucid.exe"),
                json!("/\u{e9}/\u{1}\u{2028}\u{7f}&<$x>"),
            ] {
                cases.push(
                    json!({ "kind": "cloud", "provider": provider, "jobId": id, "exe": exe }),
                );
            }
        }
    }
    for s in EXES
        .iter()
        .chain(EXE_ARGS.iter().copied().flatten())
        .chain(&["'", "''", "a'b\"c", "-x=1,2:3+4@5._/"])
    {
        cases.push(json!({ "kind": "escape", "s": s }));
    }
    let ts = typescript(&scratch, &cases);
    let rust: Vec<Value> = cases
        .iter()
        .map(|c| match text(&c["kind"]) {
            "removal" => refusal_or(wake_task_removal_plan(
                platform(text(&c["platform"])),
                text(&c["jobId"]),
                c["systemRoot"].as_str(),
            )),
            "cloud" => {
                let provider = match text(&c["provider"]) {
                    "azure" => CloudProvider::Azure,
                    "aws" => CloudProvider::Aws,
                    _ => CloudProvider::Gcp,
                };
                refusal_or(cloud_wake_template(
                    provider,
                    text(&c["jobId"]),
                    c["exe"].as_str(),
                ))
            }
            _ => {
                let s = text(&c["s"]);
                json!({ "sh": sh(s), "sd": sd(s), "xml": xml(s) })
            }
        })
        .collect();
    same(&cases, &ts, &rust);
}

// ── applying ────────────────────────────────────────────────────────────────────────────────────

/// A plan is applied to a home of files with modes and links, which Windows does not have.
#[cfg(unix)]
mod applying {
    use std::fmt::Write as _;

    use lucid_jobs::scheduled::os_schedule::{
        ApplyDeps, CommandRunner, RunOutput, apply_wake_task,
    };

    use super::*;

    fn snapshot(dir: &Path, prefix: &str, out: &mut Map<String, Value>) {
        let mut names: Vec<_> = fs::read_dir(dir)
            .expect("dir")
            .map(|e| e.expect("entry").file_name().into_string().expect("name"))
            .collect();
        names.sort();
        for name in names {
            let path = dir.join(&name);
            let rel = format!("{prefix}{name}");
            let meta = fs::symlink_metadata(&path).expect("meta");
            if meta.is_symlink() {
                let to = fs::read_link(&path).expect("link");
                out.insert(rel, json!({ "link": to.to_str().expect("utf-8") }));
            } else if meta.is_dir() {
                out.insert(format!("{rel}/"), json!({}));
                snapshot(&path, &format!("{rel}/"), out);
            } else {
                out.insert(
                    rel,
                    json!({ "mode": mode(&meta), "hex": hex(&fs::read(&path).expect("file")) }),
                );
            }
        }
    }

    fn home_of(dir: &Path) -> Value {
        let mut out = Map::new();
        snapshot(dir, "", &mut out);
        Value::Object(out)
    }

    fn mode(meta: &fs::Metadata) -> u32 {
        std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o777
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
    }

    /// `x.tmp-4711` as `x.tmp-PID`. The prefilled `.tmp-1` stays.
    fn without_pid(v: &mut Value) {
        match v {
            Value::Array(items) => items.iter_mut().for_each(without_pid),
            Value::Object(o) => {
                *o = std::mem::take(o)
                    .into_iter()
                    .map(|(key, mut value)| {
                        without_pid(&mut value);
                        let key = match key.rsplit_once(".tmp-") {
                            Some((name, pid)) if pid.len() > 1 => format!("{name}.tmp-PID"),
                            _ => key,
                        };
                        (key, value)
                    })
                    .collect();
            }
            _ => {}
        }
    }

    struct Recorder<'a> {
        home: &'a Path,
        results: RefCell<Vec<Value>>,
        calls: RefCell<Vec<Value>>,
        xml_files: RefCell<Vec<PathBuf>>,
    }

    impl CommandRunner for Recorder<'_> {
        fn run(&self, argv: &[String]) -> RunOutput {
            let argv: Vec<String> = argv
                .iter()
                .map(|a| {
                    if !(a.contains("lucid-task-") && a.ends_with("task.xml")) {
                        return a.clone();
                    }
                    let meta = fs::metadata(a).expect("the task XML");
                    self.calls.borrow_mut().push(
                    json!({ "xml": hex(&fs::read(a).expect("the task XML")), "mode": mode(&meta) }),
                );
                    self.xml_files.borrow_mut().push(PathBuf::from(a));
                    "{file}".to_owned()
                })
                .collect();
            self.calls
                .borrow_mut()
                .push(json!({ "argv": argv, "home": home_of(self.home) }));
            let mut results = self.results.borrow_mut();
            let r = if results.is_empty() {
                json!({ "status": 0 })
            } else {
                results.remove(0)
            };
            RunOutput {
                status: r["status"]
                    .as_i64()
                    .map(|s| i32::try_from(s).expect("status")),
                stdout: r["stdout"].as_str().unwrap_or("").to_owned(),
                stderr: r["stderr"].as_str().unwrap_or("").to_owned(),
                error: r["error"].as_str().map(str::to_owned),
            }
        }
    }

    fn rust_apply(c: &Value) -> Value {
        let home = PathBuf::from(text(&c["home"]));
        let outside = text(&c["outside"]);
        for item in c["prefill"].as_array().expect("prefill") {
            let path = home.join(text(&item[0]));
            fs::create_dir_all(path.parent().expect("parent")).expect("dir");
            match text(&item[1]) {
                "dir" => fs::create_dir(&path).expect("dir"),
                "link" => std::os::unix::fs::symlink(outside, &path).expect("link"),
                content => fs::write(&path, content).expect("file"),
            }
        }
        let req = &c["req"];
        let plan = if c["full"] == true {
            TaskPlan::Full(rust_plan(req).expect("a plan"))
        } else {
            TaskPlan::Control(
                wake_task_removal_plan(
                    platform(text(&req["platform"])),
                    text(&req["job"]["id"]),
                    req["systemRoot"].as_str(),
                )
                .expect("a removal plan"),
            )
        };
        let recorder = Recorder {
            home: &home,
            results: RefCell::new(c["results"].as_array().expect("results").clone()),
            calls: RefCell::default(),
            xml_files: RefCell::default(),
        };
        let result = apply_wake_task(
            &plan,
            action(text(&c["action"])),
            &ApplyDeps {
                home: &home,
                runner: &recorder,
                os_tasks: c["env"]["LUCID_JOB_OS_TASKS"].as_str(),
            },
        );
        let left = recorder
            .xml_files
            .borrow()
            .iter()
            .filter(|f| f.exists() || f.parent().is_some_and(Path::exists))
            .count();
        json!({ "result": result, "calls": recorder.calls.into_inner(), "home": home_of(&home), "left": left })
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one table of cases and its comparison"
    )]
    #[test]
    fn applying_a_plan_writes_and_runs_what_the_typescript_does() {
        let scratch = Scratch::new("apply");
        let outside = scratch.0.join("outside");
        fs::write(&outside, "kept").expect("outside");
        let mut cases: Vec<Value> = Vec::new();
        let mut add = |platform: &str,
                       full: bool,
                       act: &str,
                       results: Value,
                       prefill: Value,
                       env: Value| {
            let req = plan_case(
                platform,
                job("j1", "0 9 1 * 1", json!("n")),
                "/opt/a b/\u{e9}&/lucid",
                &["<x>"],
                NOW,
            );
            cases.push(json!({ "kind": "apply", "req": req, "full": full, "action": act, "results": results, "prefill": prefill, "env": env, "outside": outside.to_str().expect("utf-8") }));
        };
        let long = "\u{1f600}".repeat(300);
        for (p, files) in [
            (
                "darwin",
                vec!["Library/LaunchAgents/com.techlead187.lucid.job.j1.plist"],
            ),
            (
                "linux",
                vec![
                    ".config/systemd/user/lucid-job-j1.service",
                    ".config/systemd/user/lucid-job-j1.timer",
                ],
            ),
            ("win32", vec![]),
        ] {
            let present: Vec<Value> = files.iter().map(|f| json!([f, "old"])).collect();
            let linked: Vec<Value> = files.iter().map(|f| json!([f, "link"])).collect();
            let stale: Vec<Value> = files
                .iter()
                .map(|f| json!([format!("{f}.tmp-1"), "old"]))
                .collect();
            for (results, prefill) in [
                (json!([]), json!([])),
                (
                    json!([{ "status": 0, "stdout": " out ", "stderr": "err\n" }]),
                    json!(present),
                ),
                (json!([{ "status": 1, "stderr": "  no \n" }]), json!([])),
                (
                    json!([{ "status": null, "error": "spawnSync x ETIMEDOUT" }, { "status": 1 }]),
                    json!(present),
                ),
                (
                    json!([{ "status": 5, "stdout": "a".repeat(500) }]),
                    json!([]),
                ),
                (json!([{ "status": 2 }]), json!(stale)),
                (
                    json!([{ "status": 0, "stdout": long.chars().take(200).collect::<String>() }]),
                    json!(linked),
                ),
            ] {
                add(
                    p,
                    true,
                    "register",
                    results.clone(),
                    prefill.clone(),
                    json!({}),
                );
                for act in ["disable", "remove"] {
                    add(p, false, act, results.clone(), prefill.clone(), json!({}));
                    add(p, true, act, results.clone(), prefill.clone(), json!({}));
                }
            }
            add(p, false, "register", json!([]), json!([]), json!({}));
            for act in ["register", "disable", "remove"] {
                add(
                    p,
                    true,
                    act,
                    json!([]),
                    json!(present),
                    json!({ "LUCID_JOB_OS_TASKS": "0" }),
                );
            }
            add(
                p,
                true,
                "register",
                json!([]),
                json!([]),
                json!({ "LUCID_JOB_OS_TASKS": "1" }),
            );
            // A write that fails is rolled back; the system's words for it differ.
            if let Some(last) = files.last() {
                add(
                    p,
                    true,
                    "register",
                    json!([]),
                    json!([[format!("{last}/x"), "old"]]),
                    json!({}),
                );
                add(
                    p,
                    false,
                    "remove",
                    json!([]),
                    json!([[format!("{last}/x"), "old"]]),
                    json!({}),
                );
            }
        }
        // Each side gets its own home for each case.
        let with_home = |side: &str| -> Vec<Value> {
            cases
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let home = scratch.0.join(format!("{side}-{i}"));
                    fs::create_dir_all(&home).expect("home");
                    let mut c = c.clone();
                    c["home"] = json!(home.to_str().expect("utf-8"));
                    c
                })
                .collect()
        };
        let ts_cases = with_home("ts");
        let mut ts = typescript(&scratch, &ts_cases);
        let mut rust: Vec<Value> = with_home("rs").iter().map(rust_apply).collect();
        // A temporary file a failed rename leaves is named after the process.
        for answer in ts.iter_mut().chain(&mut rust) {
            without_pid(answer);
        }
        let mut io_failures = 0;
        for (t, r) in ts.iter_mut().zip(&mut rust) {
            if text(&t["result"]["output"]).contains("EISDIR") {
                io_failures += 1;
                assert_ne!(text(&r["result"]["output"]), "", "a reason");
                t["result"]["output"] = Value::Null;
                r["result"]["output"] = Value::Null;
            }
        }
        assert_eq!(io_failures, 4, "the failing writes and removes");
        same(&cases, &ts, &rust);
    }
}

// ── decisions ───────────────────────────────────────────────────────────────────────────────────

struct Deps<'a> {
    case: &'a Value,
    owner: Option<String>,
    results: RefCell<Vec<Value>>,
    log: RefCell<Vec<Value>>,
    asked: Cell<u32>,
}

impl<'a> Deps<'a> {
    fn new(case: &'a Value) -> Self {
        Self {
            case,
            owner: case["owner"].as_str().map(str::to_owned),
            results: RefCell::new(case["results"].as_array().expect("results").clone()),
            log: RefCell::default(),
            asked: Cell::new(0),
        }
    }
}

fn wake_state(v: &Value) -> ExternalWakeState {
    ExternalWakeState {
        enabled: v["enabled"] == true,
        allow_external_wake: v["allowExternalWake"] == true,
        off_reason: v["offReason"].as_str().map(str::to_owned),
    }
}

impl OsTaskDeps for Deps<'_> {
    fn platform(&self) -> Platform {
        platform(text(&self.case["platform"]))
    }
    fn policy(&self) -> ExternalWakeState {
        self.asked.set(self.asked.get() + 1);
        wake_state(&self.case["policy"])
    }
    fn launcher(&self) -> Result<Launcher, String> {
        if let Some(e) = self.case["launcherError"].as_str() {
            return Err(e.to_owned());
        }
        Ok(Launcher {
            exe: text(&self.case["launcher"]["exe"]).to_owned(),
            exe_args: strings(&self.case["launcher"]["exeArgs"]),
        })
    }
    fn apply(&self, plan: &TaskPlan, act: WakeTaskAction) -> ApplyResult {
        self.log
            .borrow_mut()
            .push(json!({ "apply": act.as_str(), "plan": plan }));
        let mut results = self.results.borrow_mut();
        if results.is_empty() {
            return ApplyResult {
                ok: true,
                output: String::new(),
            };
        }
        let r = results.remove(0);
        ApplyResult {
            ok: r["ok"] == true,
            output: text(&r["output"]).to_owned(),
        }
    }
    fn now(&self) -> i64 {
        self.case["now"].as_i64().expect("now")
    }
    fn owner(&self) -> Option<&str> {
        self.owner.as_deref()
    }
    fn system_root(&self) -> Option<String> {
        self.case["systemRoot"].as_str().map(str::to_owned)
    }
    fn on_failure(&self, job: &Job, act: WakeTaskAction, reason: &str) {
        self.log
            .borrow_mut()
            .push(json!({ "failed": [job.id(), act.as_str(), reason] }));
    }
}

fn policies() -> Vec<Value> {
    vec![
        json!({ "enabled": true, "allowExternalWake": true }),
        json!({ "enabled": false, "allowExternalWake": false, "offReason": "off by policy" }),
        json!({ "enabled": true, "allowExternalWake": false, "offReason": "switched off" }),
        json!({ "enabled": true, "allowExternalWake": false }),
        json!({ "enabled": true, "allowExternalWake": false, "offReason": "" }),
    ]
}

fn launchers() -> Vec<Value> {
    vec![
        json!({ "launcher": { "exe": "/usr/bin/lucid", "exeArgs": [] } }),
        json!({ "launcher": { "exe": "/opt/bun", "exeArgs": ["/opt/x y/lucid_acp.ts"] } }),
        json!({ "launcherError": "LUCID is running from a temporary folder" }),
        json!({ "launcherError": "it says LUCID Must Stay Open already" }),
        json!({ "launcher": { "exe": "  ", "exeArgs": [] } }),
        json!({ "launcher": { "exe": "/100%/l\"ucid\\", "exeArgs": [] } }),
    ]
}

fn apply_results(r: &mut Random) -> Value {
    let one = |r: &mut Random| match r.next(5) {
        0 => json!({ "ok": false, "output": "" }),
        1 => json!({ "ok": false, "output": "Access is denied." }),
        2 => json!({ "ok": false, "output": "you must stay open" }),
        _ => json!({ "ok": true, "output": "" }),
    };
    (0..6).map(|_| one(r)).collect()
}

fn random_deps(r: &mut Random) -> Map<String, Value> {
    let policies = policies();
    let launchers = launchers();
    // Most cases get as far as the plan.
    let policy = if r.next(2) == 0 {
        0
    } else {
        r.next(policies.len())
    };
    let mut c = object(
        &launchers[if r.next(2) == 0 {
            0
        } else {
            r.next(launchers.len())
        }],
    );
    c.insert(
        "platform".to_owned(),
        r.pick(&["darwin", "linux", "win32", "win32", "freebsd"])
            .into(),
    );
    c.insert("policy".to_owned(), policies[policy].clone());
    c.insert(
        "owner".to_owned(),
        [Value::Null, Value::Null, json!("rust"), json!("")][r.next(4)].clone(),
    );
    c.insert("results".to_owned(), apply_results(r));
    c.insert("now".to_owned(), NOW.into());
    c.insert(
        "systemRoot".to_owned(),
        [Value::Null, json!("D:\\W")][r.next(2)].clone(),
    );
    c
}

/// A job with some of what a stored one can hold.
fn random_job(r: &mut Random, n: usize) -> Value {
    let mut job = Map::new();
    let id = if r.next(12) == 0 {
        format!("bad id {n}")
    } else {
        format!("job{n}")
    };
    job.insert("id".to_owned(), id.into());
    job.insert("name".to_owned(), "a job".into());
    let cron = r.pick(&[
        "0 9 * * *",
        "0 9 * * *",
        "*/30 8-9 * * 1-5",
        "* * * * *",
        "1 0 * * 1",
        "0 9 * 2 1",
        "no",
    ]);
    job.insert("cron".to_owned(), cron.into());
    job.insert("armed".to_owned(), (r.next(4) != 0).into());
    let mut some = |key: &str, values: &[Value], job: &mut Map<String, Value>| {
        let at = r.next(values.len() + 1);
        if let Some(v) = values.get(at) {
            job.insert(key.to_owned(), v.clone());
        }
    };
    some(
        "suspended",
        &[json!("stopped: too many failures"), json!("")],
        &mut job,
    );
    some(
        "wakeNonce",
        &[
            json!("n"),
            json!("n"),
            json!("n"),
            json!("n"),
            json!("n"),
            json!(""),
        ],
        &mut job,
    );
    some("armKeyId", &[json!("k1")], &mut job);
    some(
        "armedSnapshot",
        &[
            json!("s"),
            json!({ "v": 1 }),
            json!("s"),
            json!("s"),
            json!("s"),
            Value::Null,
        ],
        &mut job,
    );
    let launcher = [
        Value::Null,
        json!("/usr/bin/lucid"),
        json!("/usr/bin/lucid"),
        json!("/old/lucid"),
        json!("/opt/bun /opt/x y/lucid_acp.ts"),
    ];
    if r.next(4) != 0 {
        let mut task = Map::new();
        task.insert("platform".to_owned(), "linux".into());
        task.insert("registered".to_owned(), (r.next(3) != 0).into());
        let mut some = |key: &str, values: &[Value], task: &mut Map<String, Value>| {
            let at = r.next(values.len() + 1);
            if let Some(v) = values.get(at) {
                task.insert(key.to_owned(), v.clone());
            }
        };
        some("reason", &[json!("why")], &mut task);
        some("launcher", &launcher, &mut task);
        some(
            "owner",
            &[json!("rust"), json!("other"), json!("")],
            &mut task,
        );
        job.insert("osTask".to_owned(), task.into());
    }
    job.insert("history".to_owned(), json!([]));
    job.insert("somethingNew".to_owned(), json!({ "z": 1, "a": 2 }));
    Value::Object(job)
}

#[expect(
    clippy::too_many_lines,
    reason = "one table of cases and its comparison"
)]
#[test]
fn syncing_and_reconciling_decide_as_the_typescript_does() {
    let scratch = Scratch::new("decide");
    let mut random = Random(42);
    let mut cases = Vec::new();
    for i in 0..600 {
        let mut c = random_deps(&mut random);
        c.insert("kind".to_owned(), "sync".into());
        c.insert(
            "job".to_owned(),
            random_job(&mut random, i).to_string().into(),
        );
        c.insert(
            "action".to_owned(),
            random
                .pick(&["register", "register", "disable", "remove"])
                .into(),
        );
        c.insert("bound".to_owned(), (random.next(2) == 0).into());
        cases.push(Value::Object(c));
    }
    for _ in 0..600 {
        let mut c = random_deps(&mut random);
        c.insert("kind".to_owned(), "reconcile".into());
        let jobs: Vec<Value> = (0..=random.next(6))
            .map(|n| random_job(&mut random, n))
            .collect();
        c.insert("jobs".to_owned(), Value::Array(jobs).to_string().into());
        let policies = policies();
        let wake = match random.next(4) {
            0 => json!("policy"),
            1 => Value::Null,
            2 => policies[0].clone(),
            _ => policies[random.next(policies.len())].clone(),
        };
        c.insert("wake".to_owned(), wake);
        c.insert("register".to_owned(), (random.next(2) == 0).into());
        let check = [
            json!("absent"),
            Value::Null,
            json!("/usr/bin/lucid"),
            json!("/opt/bun /opt/x y/lucid_acp.ts"),
        ];
        c.insert("check".to_owned(), check[random.next(check.len())].clone());
        cases.push(Value::Object(c));
    }
    let ts = typescript(&scratch, &cases);
    let rust: Vec<Value> = cases
        .iter()
        .map(|c| {
            let deps = Deps::new(c);
            let tasks = JobOsTasks { deps: &deps };
            if c["kind"] == "sync" {
                let job = Job(serde_json::from_str(text(&c["job"])).expect("job"));
                let act = action(text(&c["action"]));
                let state = if c["bound"] == true {
                    tasks.sync(&job, act)
                } else {
                    sync_job_os_task(&job, act, &deps)
                };
                let state = serde_json::to_string(&state).expect("state");
                let refusal = change_refusal(&job, c["owner"].as_str());
                json!({ "state": state, "refusal": refusal, "log": deps.log.into_inner() })
            } else {
                let mut jobs: Vec<Job> =
                    serde_json::from_str::<Vec<Map<String, Value>>>(text(&c["jobs"]))
                        .expect("jobs")
                        .into_iter()
                        .map(Job)
                        .collect();
                let given = (c["wake"].is_object()).then(|| wake_state(&c["wake"]));
                let wake = if c["wake"] == "policy" {
                    WakeArg::Policy
                } else {
                    WakeArg::Given(given.as_ref())
                };
                let check = match &c["check"] {
                    Value::Null => LauncherCheck::Missing,
                    Value::String(s) if s != "absent" => LauncherCheck::Key(s),
                    _ => LauncherCheck::Unchecked,
                };
                let ask = ReconcileAsk {
                    wake,
                    register: c["register"] == true,
                    launcher: check,
                };
                let changed = tasks.reconcile(&mut jobs, ask);
                let jobs = serde_json::to_string(&jobs).expect("jobs");
                json!({ "jobs": jobs, "changed": changed, "log": deps.log.into_inner() })
            }
        })
        .collect();
    // Every branch is in the set.
    let all = serde_json::to_string(&ts).expect("answers");
    for want in [
        "\\\"registered\\\":true",
        "\\\"owner\\\":\\\"rust\\\"",
        "re-arm to keep this job running",
        "switched off; LUCID must stay open",
        "the OS refused to disable the task",
        "the OS refused the task; LUCID must stay open",
        "This job is run by the installed LUCID",
        "you must stay open\\\"",
    ] {
        assert!(all.contains(want), "no case gives {want}");
    }
    same(&cases, &ts, &rust);
}

#[test]
fn wake_state_and_install_reasons_are_the_typescripts() {
    let scratch = Scratch::new("facts");
    let mut cases = Vec::new();
    for bits in 0..32u32 {
        let on = |n: u32| bits & (1 << n) != 0;
        cases.push(json!({ "kind": "wake", "enabled": on(0), "managedOn": on(1), "managedOff": on(2), "userOn": on(3), "keySealed": on(4) }));
    }
    let repos = [
        "/opt/LUCID/resources/app",
        "/tmp/x/app",
        "/tmp",
        "/tmpfoo/app",
        "/TMP/x",
        "C:\\Users\\a\\AppData\\Local\\Temp\\lucid\\app",
        "c:/users/A/appdata/local/temp",
        "/Volumes/LUCID/LUCID.app",
        "/private/var/folders/x/AppTranslocation/y/d/LUCID.app",
        "/tmp/.mount_LUCID/resources/app///",
        "/home/\u{c9}COLE/app",
    ];
    let envs = [
        json!({}),
        json!({ "APPIMAGE": "/x.AppImage" }),
        json!({ "APPIMAGE": "" }),
        json!({ "APPDIR": "/tmp/.mount_LUCID" }),
        json!({ "APPDIR": "/tmp/.mount_LUCID/" }),
        json!({ "PORTABLE_EXECUTABLE_DIR": "C:\\x" }),
        json!({ "PORTABLE_EXECUTABLE_FILE": "C:\\x\\a.exe" }),
    ];
    let temps = [
        "/tmp",
        "/tmp/",
        "C:\\Users\\A\\AppData\\Local\\Temp",
        "/",
        "",
        "/home/\u{e9}cole",
    ];
    for p in PLATFORMS {
        for repo in repos {
            for env in &envs {
                for tmp in temps {
                    for bits in 0..8u32 {
                        let on = |n: u32| bits & (1 << n) != 0;
                        cases.push(json!({ "kind": "install", "platform": p, "repoDir": repo, "env": env, "tmpDir": tmp, "packaged": on(0), "hasUninstaller": on(1), "leavesTasks": on(2) }));
                    }
                }
            }
        }
    }
    for (exe, args) in [
        ("/a b", vec![]),
        ("", vec!["", "x"]),
        ("/bun", vec!["a b", "c"]),
    ] {
        cases.push(json!({ "kind": "key", "exe": exe, "exeArgs": args }));
    }
    let ts = typescript(&scratch, &cases);
    let rust: Vec<Value> = cases
        .iter()
        .map(|c| match text(&c["kind"]) {
            "wake" => json!(external_wake_state(WakeSwitches {
                enabled: c["enabled"] == true,
                managed_on: c["managedOn"] == true,
                managed_off: c["managedOff"] == true,
                user_on: c["userOn"] == true,
                key_sealed: c["keySealed"] == true,
            })),
            "install" => {
                let env = |key: &str| c["env"][key].as_str().map(str::to_owned);
                json!(ephemeral_install_reason(&InstallFacts {
                    platform: platform(text(&c["platform"])),
                    repo_dir: text(&c["repoDir"]),
                    env: &env,
                    tmp_dir: text(&c["tmpDir"]),
                    packaged: c["packaged"] == true,
                    has_uninstaller: c["hasUninstaller"] == true,
                    leaves_tasks: c["leavesTasks"] == true,
                }))
            }
            _ => json!(launcher_key(text(&c["exe"]), &strings(&c["exeArgs"]))),
        })
        .collect();
    same(&cases, &ts, &rust);
}

#[test]
fn an_unreadable_arm_key_leaves_the_tasks_alone() {
    let mut said = None;
    let on = || {
        external_wake_state(WakeSwitches {
            enabled: true,
            managed_on: true,
            managed_off: false,
            user_on: false,
            key_sealed: true,
        })
    };
    assert_eq!(startup_wake(|| Err("locked"), on, |e| said = Some(e)), None);
    assert_eq!(said, Some("locked"));
    assert_eq!(startup_wake(|| Ok::<(), &str>(()), on, |_| {}), Some(on()));
}
