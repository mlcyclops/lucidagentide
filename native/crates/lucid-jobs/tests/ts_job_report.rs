// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/job_report.ts` and `scheduled::report`, run on the same cases: the parsed report, the
//! page, the saved file and the open command must be the same.
//!
//! Needs bun (`LUCID_TEST_BUN`, or `bun` on PATH) and the repository's TypeScript.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use jiff::tz::TimeZone;
use lucid_jobs::scheduled::report::{
    ReportRun, new_report_in, open_command, open_report, parse_report, render_report,
    report_instructions, reports_root, save_report,
};
use serde_json::{Value, json};

const HARNESS: &str = r#"
import { readFileSync, writeFileSync } from "node:fs";
const [mod, input, output] = process.argv.slice(2);
const r = await import(mod);
const cases = JSON.parse(readFileSync(input, "utf8"));
const results = cases.map((c) => {
  const parsed = r.parseReport(c.answer);
  const page = r.renderReport(c.run, c.answer);
  const path = r.saveReport(c.run.agent, c.job, c.run.startedAt, page.html);
  return { parsed, page, path, file: readFileSync(path, "utf8") };
});
const opens = [
  r.openCommand("/a b.html", "linux", {}),
  r.openCommand("/a.html", "darwin", {}),
  r.openCommand("C:\\a.html", "win32", {}),
  r.openCommand("C:\\a.html", "win32", { SystemRoot: "", windir: "D:\\W" }),
  r.openCommand("C:\\a.html", "win32", { SystemRoot: "E:\\S" }),
];
const out = { results, opens, instructions: r.reportInstructions(), root: r.reportsRoot() };
writeFileSync(output, JSON.stringify(out, (_k, v) => (typeof v === "string" ? v.toWellFormed() : v)));
"#;

/// A small seeded generator for the random cases.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }

    fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
        let n = u64::try_from(of.len()).expect("a short list");
        of[usize::try_from(self.below(n)).expect("below the length")]
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

const WORDS: &[&str] = &[
    "",
    "Queue",
    "a much longer label that has to wrap over lines and then be cut somewhere",
    "Überprüfung",
    "日本語のとても長いラベルです日本語のとても長いラベルです日本語のとても長いラベルです",
    "<script>alert('x')</script> & \"q\"",
    "line one\nline two",
    "🎉🎉🎉 party",
    "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWW",
    "constructor",
    "  spaced \t out  ",
    "**bold** and `code`",
    "bidi\u{202e}zero\u{200b}width\u{1}ctl",
    "password: hunter2hunter2",
    "sk-abcdefghijklmnopqrstuvwxyz",
];

fn random_spec(rng: &mut Rng) -> Value {
    let count = if rng.one_in(25) { 60 } else { rng.below(12) };
    let shapes = [
        "rect", "ellipse", "diamond", "database", "note", "box", "blob", "",
    ];
    let colors = [
        "blue", "purple", "emerald", "cyan", "amber", "rose", "carbon", "red", "#abc", "#123456",
        "grey", "nonsense", "",
    ];
    let nodes: Vec<Value> = (0..count)
        .map(|i| {
            if rng.one_in(20) {
                return json!(rng.pick(WORDS));
            }
            let mut n = json!({ "id": format!("n{i}"), "title": rng.pick(WORDS), "shape": rng.pick(&shapes), "color": rng.pick(&colors) });
            if rng.one_in(2) {
                n["subtitle"] = json!(rng.pick(WORDS));
            }
            if rng.one_in(6) {
                n["step"] = json!(rng.below(120));
            }
            if rng.one_in(6) {
                n["fill"] = json!(rng.pick(&["hachure", "cross", "hatch", "soft"]));
            }
            if rng.one_in(5) {
                n["zone"] = json!(rng.pick(&["front", "back", "Data Zone"]));
            }
            if rng.one_in(30) {
                n["id"] = json!("n0");
            }
            n
        })
        .collect();
    let ends = count.max(1);
    let edges: Vec<Value> = (0..rng.below(count + count / 2 + 2))
        .map(|_| {
            let from = format!("n{}", rng.below(ends));
            let to = format!("n{}", rng.below(ends + 1));
            if rng.one_in(12) {
                return json!([from, to, rng.pick(WORDS)]);
            }
            let mut e = json!({ "from": from, "to": to });
            if rng.one_in(3) {
                e["label"] = json!(rng.pick(WORDS));
            }
            if rng.one_in(3) {
                e["style"] = json!(rng.pick(&["dashed", "dotted", "elbow", "straight", "curved"]));
            }
            if rng.one_in(4) {
                e["route"] = json!(rng.pick(&["elbow", "straight"]));
            }
            if rng.one_in(6) {
                e["arrow"] = json!(rng.pick(&["both", "none"]));
            }
            if rng.one_in(6) {
                e["color"] = json!(rng.pick(&colors));
            }
            if rng.one_in(8) {
                e["step"] = json!(format!(" {} ", rng.below(9)));
            }
            e
        })
        .collect();
    let mut spec = json!({ "nodes": nodes, "edges": edges, "seed": rng.below(1000) });
    if rng.one_in(3) {
        spec["direction"] = json!(rng.pick(&["LR", "top-down", "TB", "auto"]));
    }
    if rng.one_in(3) {
        spec["legend"] = if rng.one_in(2) {
            json!(true)
        } else {
            json!([{ "color": "blue", "label": rng.pick(WORDS) }, { "color": "rose", "label": "Risk" }])
        };
    }
    if rng.one_in(3) {
        spec["zones"] = json!([
            { "id": "front", "label": rng.pick(WORDS), "nodes": ["n0", "n1", "n2"], "color": rng.pick(&colors) },
            { "id": "back", "members": ["n3", "n1", "nope"] },
            { "id": "empty" },
        ]);
    }
    spec
}

fn random_chart(rng: &mut Rng) -> Value {
    let data: Vec<Value> = (0..rng.below(45))
        .map(|_| {
            let value = match rng.below(9) {
                0 => json!(0),
                1 => json!(-3.5),
                2 => json!(1.005),
                3 => json!("17"),
                4 => json!(null),
                5 => json!(f64::from(u32::try_from(rng.below(5_000_000)).expect("small")) / 7.0),
                6 => json!(2.675e-3),
                _ => json!(rng.below(100)),
            };
            json!({ "label": rng.pick(WORDS), "value": value })
        })
        .collect();
    json!({ "title": rng.pick(WORDS), "type": rng.pick(&["bar", "line", "donut", "pie"]), "unit": rng.pick(&["", "%", "°C", "ms", "<b>"]), "data": data })
}

fn fenced(report: &str) -> String {
    format!("Did the work.\n\n```lucid-report\n{report}\n```\nBye.")
}

fn answers() -> Vec<String> {
    let rich = json!({
        "headline": "3 fixes merged, 1 needs you",
        "summary": "Ran `make test` and **all** passed.\nSee <the> log.",
        "stats": [{ "label": "Fixes", "value": 3, "note": "low risk" }, { "label": "Rate", "value": true }, { "label": "", "value": "x" }],
        "attention": [
            { "title": "Low one", "severity": "low" },
            { "title": "Pick a plan", "detail": "A or B", "severity": "high", "action": "git push <x> & 'y'", "links": [
                { "label": "PR 12", "url": "https://Example.com:443/a b?q=\"<>#é" },
                { "url": "http://ünicode.example/päth" },
                { "url": "ftp://x" }, { "url": "https://u:p@h/" }, { "url": "https://:@h.example/" }, { "url": "not a url" },
                { "url": ["https://arr.example"] }, { "url": 5 }, { "url": "  HTTPS://[::1]:8080/^`{}|\\x  " }, { "url": "https://127.1/%zz" }
            ] },
            "plain string item", "", 7, null, { "detail": "no title" }
        ],
        "done": [{ "title": "Merged", "detail": "checked by **tests**", "links": [] }, "and this"],
        "tables": [{ "title": "Results", "columns": ["Item", "Status", 3], "rows": [["a", "ok"], "bad", ["b"], [null, {}, [1], 4]] }, { "columns": [], "rows": [["x"]] }],
        "charts": [
            { "title": "Bars", "type": "bar", "unit": "%", "data": [{ "label": "a", "value": 4 }, { "label": "b", "value": "1234567.891" }, { "label": "neg", "value": -1 }] },
            { "title": "Line", "type": "line", "data": [{ "label": "x", "value": -5 }, { "label": "y", "value": 5 }, { "label": "Wednesday the 🎉th", "value": [2] }] },
            { "type": "line", "data": [{ "label": "only", "value": -2.5 }] },
            { "title": "Ring", "type": "donut", "unit": "GB", "data": [{ "label": "a", "value": 1.005 }, { "label": "b", "value": 2 }, { "label": "c", "value": 3 }, { "label": "d", "value": 4 }, { "label": "e", "value": 5 }, { "label": "f", "value": 6 }, { "label": "g", "value": 7 }] },
            { "title": "All zero", "data": [{ "label": "z", "value": 0 }] }
        ],
        "diagrams": [
            { "heading": "Flow", "description": "How <it> works", "spec": { "title": "T", "nodes": [{ "id": "a", "title": "Queue", "subtitle": "what it does", "shape": "database", "color": "cyan" }, { "id": "b", "title": "Worker token: abcdefgh12345", "shape": "diamond" }, { "id": "c", "title": "Done", "shape": "ellipse", "hero": true }], "edges": [{ "from": "a", "to": "b", "label": "sends" }, { "from": "Done", "to": "A" }, { "from": "b", "to": "c" }, { "from": "c", "to": "a" }], "legend": true } },
            { "heading": "None", "spec": null }, { "heading": "Deep", "spec": { "nodes": [{ "title": { "a": { "b": { "c": { "d": { "e": { "f": { "g": 1 } } } } } } } }] } },
            { "heading": "Array edges", "spec": { "nodes": ["x\ny", "z"], "links": [["x", "z", "go"]] } }
        ],
        "next": ["Ship", "", 5, {}]
    });
    let many: Vec<Value> = (0..250).map(|i| json!(format!("row {i}"))).collect();
    let huge = json!({
        "headline": "h".repeat(400), "summary": "é".repeat(3000),
        "stats": many.iter().map(|m| json!({ "label": m, "value": "v".repeat(50) })).collect::<Vec<_>>(),
        "done": many, "next": many, "attention": many,
        "tables": vec![json!({ "columns": many, "rows": vec![json!(["c"]); 210] }); 2],
        "diagrams": vec![json!({ "spec": { "nodes": many, "edges": (0..450).map(|i| json!([format!("row {i}"), format!("row {}", (i * 7) % 200)])).collect::<Vec<_>>() } })],
    });
    let mut list = vec![
        fenced(&rich.to_string()),
        fenced(&huge.to_string()),
        String::new(),
        "   \n ".to_owned(),
        "Just words with <tags>, `code`, **bold** & a password: correcthorse".to_owned(),
        format!("{}🎉🎉🎉", "a".repeat(59_996)),
        fenced(&format!("{{\"headline\": \"{}🎉tail\"}}", "a".repeat(296))),
        fenced("{\"headline\": \"cut off"),
        fenced("[1, 2]"),
        fenced("{}"),
        fenced("{\"stats\": [{\"label\": \"a\", \"value\": \"b\"}]}"),
        fenced("{\"headline\": 12345678901234567890, \"summary\": 1e21}"),
        fenced("{\"headline\": \"lone \\ud800 and \\udc00, pair \\ud83c\\udf89, slash \\\\ud800\", \"summary\": -0}"),
        fenced("{\"headline\": \"big\", \"summary\": 1e999, \"next\": [-1E400, \"1e999\"]}"),
        fenced("{\"headline\": \"dup\", \"headline\": \"wins\"}"),
        "```lucid-report\n{\"headline\":\"first\"}\n```\nmid\n```lucid-report\n{\"headline\":\"last\"}\n  ```after".to_owned(),
        "```lucid-report{\"headline\":\"no closing fence\"}".to_owned(),
        "text ```lucid-report\r\n{\"headline\":\"crlf\"}\r\n```\r\n".to_owned(),
    ];
    let mut rng = Rng(7);
    for _ in 0..400 {
        let report = json!({
            "headline": rng.pick(WORDS),
            "charts": [random_chart(&mut rng), random_chart(&mut rng)],
            "diagrams": [{ "heading": rng.pick(WORDS), "spec": random_spec(&mut rng) }, { "spec": random_spec(&mut rng) }],
            "done": [rng.pick(WORDS)],
        });
        list.push(fenced(&report.to_string()));
    }
    list
}

struct Case {
    answer: String,
    agent: String,
    job_name: String,
    prompt: String,
    folder: String,
    model: Option<String>,
    started_at: f64,
    ended_at: f64,
    outcome: &'static str,
    error: Option<String>,
    job: String,
}

fn cases() -> Vec<Case> {
    let agents = [
        "Nightly",
        "Ops <Bot> & \"Co\"",
        "Ünï côde Agent 日本",
        "---",
        "x".repeat(70).leak(),
    ];
    let starts = [
        1_767_225_845_000.0,
        0.0,
        1_793_512_799_999.0,
        1_774_746_000_000.5,
        -3_000_000_000_000.0,
        1_751_371_200_000.0,
    ];
    let lengths = [
        -5_000.0,
        0.0,
        499.0,
        1_500.0,
        59_999.0,
        60_000.0,
        3_599_999.0,
        90_061_000.0,
    ];
    let outcomes = ["ok", "error", "timeout", "skipped"];
    answers()
        .into_iter()
        .enumerate()
        .map(|(i, answer)| Case {
            answer,
            agent: agents[i % agents.len()].to_owned(),
            job_name: format!("Job <{i}>"),
            prompt: if i % 7 == 0 {
                "p".repeat(9_000)
            } else {
                "Check the alerts. api_key=abcdef123456 🎉".to_owned()
            },
            folder: "/home/u/<agents>/a&b".to_owned(),
            model: [None, Some(String::new()), Some("claude \"x\"".to_owned())][i % 3].clone(),
            started_at: starts[i % starts.len()],
            ended_at: starts[i % starts.len()] + lengths[i % lengths.len()],
            outcome: outcomes[i % outcomes.len()],
            error: [
                None,
                Some("boom: <x>\nat y".to_owned()),
                Some("  \u{200b} ".to_owned()),
            ][i % 3]
                .clone(),
            job: format!("Job_{i} é!"),
        })
        .collect()
}

fn case_json(c: &Case) -> Value {
    let mut run = json!({
        "agent": c.agent, "jobName": c.job_name, "prompt": c.prompt, "folder": c.folder,
        "startedAt": c.started_at, "endedAt": c.ended_at, "outcome": c.outcome,
    });
    if let Some(m) = &c.model {
        run["model"] = json!(m);
    }
    if let Some(e) = &c.error {
        run["error"] = json!(e);
    }
    json!({ "answer": c.answer, "run": run, "job": c.job })
}

/// Numbers as `f64`, so `4` and `4.0` are equal; a diagram with no spec is one with a null spec.
fn same_form(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64().map(|x| x + 0.0)),
        Value::Array(a) => a.iter().map(same_form).collect(),
        Value::Object(o) => {
            let mut o: serde_json::Map<String, Value> =
                o.iter().map(|(k, x)| (k.clone(), same_form(x))).collect();
            if o.contains_key("heading") && o.contains_key("description") {
                o.entry("spec").or_insert(Value::Null);
            }
            Value::Object(o)
        }
        other => other.clone(),
    }
}

fn first_difference(ts: &str, rust: &str) -> String {
    let at = ts
        .bytes()
        .zip(rust.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let around = |s: &str| {
        String::from_utf8_lossy(&s.as_bytes()[at.saturating_sub(200)..s.len().min(at + 200)])
            .into_owned()
    };
    format!(
        "byte {at} (ts {} bytes, rust {})\nts:   {}\nrust: {}",
        ts.len(),
        rust.len(),
        around(ts),
        around(rust)
    )
}

fn bun(dir: &Path, zone: &str, cases: &[Value]) -> Value {
    let module = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../desktop/job_report.ts");
    let (script, input, output) = (
        dir.join("harness.ts"),
        dir.join("in.json"),
        dir.join("out.json"),
    );
    fs::write(&script, HARNESS).expect("a test file");
    fs::write(&input, serde_json::to_vec(cases).expect("JSON")).expect("a test file");
    let program = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let status = Command::new(program)
        .arg(&script)
        .arg(&module)
        .arg(&input)
        .arg(&output)
        .env("TZ", zone)
        .env("LUCID_DATA_ROOT", dir.join("data"))
        .env("LUCID_JOB_OS_TASKS", "0")
        .env("LUCID_JOB_REPORT_OPEN", "0")
        .status()
        .expect("bun runs (LUCID_TEST_BUN)");
    assert!(status.success(), "the TypeScript harness failed");
    serde_json::from_slice(&fs::read(&output).expect("the answers")).expect("JSON")
}

/// The page with the time of the run as Linux and Windows write it. Bun on macOS says "2026 at 12:04 AM" there.
fn with_comma(html: &str) -> String {
    const WHEN: &str = r#"<p class="when">"#;
    let Some((before, rest)) = html.split_once(WHEN) else {
        return html.to_owned();
    };
    let (when, after) = rest.split_once("</p>").expect("its end");
    format!("{before}{WHEN}{}</p>{after}", when.replace(" at ", ", "))
}

#[test]
fn reports_match_the_typescript() {
    let cases = cases();
    let inputs: Vec<Value> = cases.iter().map(case_json).collect();
    let temp = std::env::temp_dir().join(format!("lucid-job-report-{}", std::process::id()));
    let mut failed = String::new();
    for zone in ["UTC", "America/New_York", "Australia/Lord_Howe"] {
        let dir = temp.join(zone.replace('/', "_"));
        fs::create_dir_all(&dir).unwrap();
        let ts = bun(&dir, zone, &inputs);
        let tz = TimeZone::get(zone).unwrap();
        let data = dir.join("data");
        let root = reports_root(data.to_str(), Path::new("/nonexistent"));
        assert_eq!(ts["root"], json!(root.to_str().unwrap()));
        assert_eq!(ts["instructions"], json!(report_instructions()));
        for (i, (c, want)) in cases
            .iter()
            .zip(ts["results"].as_array().unwrap())
            .enumerate()
        {
            let parsed = parse_report(&c.answer);
            let got = json!({ "report": parsed.report, "rest": parsed.rest });
            let page = render_report(
                &ReportRun {
                    agent: &c.agent,
                    job_name: &c.job_name,
                    prompt: &c.prompt,
                    folder: &c.folder,
                    model: c.model.as_deref(),
                    started_at: c.started_at,
                    ended_at: c.ended_at,
                    outcome: c.outcome,
                    error: c.error.as_deref(),
                },
                &c.answer,
                &tz,
            );
            let html = with_comma(want["page"]["html"].as_str().unwrap());
            if same_form(&want["parsed"]) != same_form(&got) {
                let (a, b) = (
                    same_form(&want["parsed"]).to_string(),
                    same_form(&got).to_string(),
                );
                let _ = writeln!(
                    failed,
                    "{zone} case {i} parsed: {}",
                    first_difference(&a, &b)
                );
            } else if html != page.html {
                let _ = writeln!(
                    failed,
                    "{zone} case {i} html: {}",
                    first_difference(&html, &page.html)
                );
            }
            assert_eq!(
                want["page"]["headline"],
                json!(page.headline),
                "{zone} case {i}"
            );
            let path = save_report(&root, &c.agent, &c.job, c.started_at, &page.html, &tz).unwrap();
            assert_eq!(
                want["path"],
                json!(path.to_str().unwrap()),
                "{zone} case {i}"
            );
            if html == page.html {
                assert_eq!(
                    with_comma(want["file"].as_str().unwrap()),
                    fs::read_to_string(&path).unwrap(),
                    "{zone} case {i}"
                );
            }
            assert!(failed.len() < 6_000, "{failed}");
        }
        let env = |vars: &'static [(&str, &str)]| {
            move |k: &str| vars.iter().find(|v| v.0 == k).map(|v| v.1.to_owned())
        };
        let opens = [
            open_command("/a b.html", "linux", &env(&[])),
            open_command("/a.html", "darwin", &env(&[])),
            open_command("C:\\a.html", "win32", &env(&[])),
            open_command(
                "C:\\a.html",
                "win32",
                &env(&[("SystemRoot", ""), ("windir", "D:\\W")]),
            ),
            open_command("C:\\a.html", "win32", &env(&[("SystemRoot", "E:\\S")])),
        ];
        assert_eq!(ts["opens"], json!(opens));
    }
    assert!(failed.is_empty(), "{failed}");
    fs::remove_dir_all(&temp).unwrap();
}

#[test]
fn open_report_runs_the_program_unless_switched_off() {
    let mut ran: Vec<(String, Vec<String>)> = Vec::new();
    open_report("/r.html", "linux", &|_| None, |p, a| {
        ran.push((p.to_owned(), a.to_vec()));
        Ok(())
    })
    .unwrap();
    assert_eq!(
        ran,
        [("/usr/bin/xdg-open".to_owned(), vec!["/r.html".to_owned()])]
    );
    let off = |k: &str| (k == "LUCID_JOB_REPORT_OPEN").then(|| "0".to_owned());
    open_report("/r.html", "linux", &off, |_, _| panic!("switched off")).unwrap();
}

#[test]
fn new_report_in_finds_the_newest_html_file() {
    let dir = std::env::temp_dir().join(format!("lucid-new-report-{}", std::process::id()));
    let reports = dir.join("reports");
    fs::create_dir_all(reports.join("folder.html")).unwrap();
    assert_eq!(new_report_in(&dir.join("none"), 0.0), None);
    let write = |name: &str, secs: u64| -> PathBuf {
        let path = reports.join(name);
        fs::write(&path, "x").unwrap();
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(at)
            .unwrap();
        path
    };
    write("old.html", 100);
    let newest = write("new.HTM", 300);
    write("newer.txt", 400);
    write("mid.html", 200);
    assert_eq!(new_report_in(&dir, 150_000.0), Some(newest));
    assert_eq!(new_report_in(&dir, 300_001.0), None);
    fs::remove_dir_all(&dir).unwrap();
}
