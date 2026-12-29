//! Differential test: replays tests/fixtures/differential.json (written by diff/gen.ts from the TS originals).
//! Fixture encodings: see diff/gen.ts. f64 results compare bit-for-bit (NaN equals NaN).

use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};
use lucid_jobs::cron::*;
use lucid_jobs::goal_memory::*;
#[cfg(unix)]
use lucid_jobs::goal_verdict::GoalVerdict;
use lucid_jobs::goal_verdict::parse_goal_verdict;
use lucid_jobs::loop_budget::*;
use lucid_jobs::loop_estimate::*;
use lucid_jobs::loop_preflight::*;
use lucid_jobs::loop_report::*;
use lucid_jobs::loop_runlog::*;
#[cfg(unix)]
use lucid_jobs::report_store::BriefStore;
#[cfg(unix)]
use lucid_jobs::report_store::Shelf;
use lucid_policy::exec_policy::{DialType, LoopDial};
use lucid_policy::managed_config::RiskTier;
use serde_json::Value;

fn fixture(section: &str) -> Vec<Value> {
    let all: Value = serde_json::from_str(include_str!("fixtures/differential.json"))
        .expect("fixture is valid JSON");
    let cases = all[section]
        .as_array()
        .unwrap_or_else(|| panic!("missing section {section}"))
        .clone();
    assert!(
        cases.len() >= 10,
        "{section}: need at least 10 cases, have {}",
        cases.len()
    );
    cases
}

fn num(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().expect("number fits f64"),
        Value::Object(o) => match o["$"].as_str().expect("tag is a string") {
            "NaN" => f64::NAN,
            "Infinity" => f64::INFINITY,
            "-Infinity" => f64::NEG_INFINITY,
            "-0" => -0.0,
            other => panic!("bad f64 tag {other}"),
        },
        other => panic!("not a number: {other}"),
    }
}

fn same(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

fn tz(c: &Value) -> TimeZone {
    TimeZone::get(c["tz"].as_str().expect("tz is a string")).expect("tz is an IANA name")
}

fn at(tz: &TimeZone, ms: &Value) -> Zoned {
    Timestamp::from_millisecond(ms.as_i64().expect("ms is an i64"))
        .expect("ms is in range")
        .to_zoned(tz.clone())
}

fn ms_or_null(d: Option<Zoned>) -> Value {
    d.map_or(Value::Null, |d| Value::from(d.timestamp().as_millisecond()))
}

fn run(section: &str, f: impl Fn(&Value) -> Result<(), String>) {
    let fails: Vec<String> = fixture(section)
        .iter()
        .filter_map(|c| f(c).err().map(|e| format!("{e}\n  case: {c}")))
        .collect();
    assert!(
        fails.is_empty(),
        "{section}: {} mismatches\n{}",
        fails.len(),
        fails.join("\n")
    );
}

#[expect(clippy::needless_pass_by_value, reason = "call sites pass temporaries")]
fn eq<T: PartialEq + std::fmt::Debug>(got: T, want: T) -> Result<(), String> {
    if got == want {
        Ok(())
    } else {
        Err(format!("got {got:?}, want {want:?}"))
    }
}

fn eqf(got: f64, want: &Value) -> Result<(), String> {
    let w = num(want);
    if same(got, w) {
        Ok(())
    } else {
        Err(format!("got {got:?}, want {w:?}"))
    }
}

fn set_json(s: &std::collections::BTreeSet<u32>) -> Value {
    Value::from(s.iter().copied().collect::<Vec<_>>())
}

#[test]
fn diff_cron_parse() {
    run("cron_parse", |c| {
        let got = parse_cron(c["expr"].as_str().unwrap()).map_or(Value::Null, |f| {
            serde_json::json!({"minute": set_json(&f.minute), "hour": set_json(&f.hour), "dom": set_json(&f.dom), "month": set_json(&f.month),
                "dow": set_json(&f.dow), "dom_any": f.dom_any, "dow_any": f.dow_any})
        });
        eq(got, c["expected"].clone())
    });
}

#[test]
fn diff_cron_next_fire() {
    run("cron_next", |c| {
        let z = tz(c);
        eq(
            ms_or_null(next_fire(c["expr"].as_str().unwrap(), &at(&z, &c["after"]))),
            c["expected"].clone(),
        )
    });
}

#[test]
fn diff_cron_next_fire_from() {
    run("cron_next", |c| {
        let z = tz(c);
        let got = parse_cron(c["expr"].as_str().unwrap())
            .and_then(|f| next_fire_from(&f, &at(&z, &c["after"])));
        eq(ms_or_null(got), c["expected"].clone())
    });
}

#[test]
fn diff_cron_fires_between() {
    run("cron_fires", |c| {
        let z = tz(c);
        let got = fires_between(
            c["expr"].as_str().unwrap(),
            &at(&z, &c["from"]),
            &at(&z, &c["to"]),
            usize::try_from(c["limit"].as_u64().expect("limit is u64")).expect("limit fits usize"),
        );
        eq(
            Value::from(
                got.iter()
                    .map(|d| d.timestamp().as_millisecond())
                    .collect::<Vec<_>>(),
            ),
            c["expected"].clone(),
        )
    });
}

#[test]
fn diff_cron_describe() {
    run("cron_describe", |c| {
        eq(
            describe_cron(c["expr"].as_str().unwrap()),
            c["expected"].as_str().unwrap().to_string(),
        )
    });
}

#[test]
fn diff_goal_verdict() {
    run("goal_verdict", |c| {
        let v = parse_goal_verdict(c["out"].as_str().unwrap());
        eq(
            (v.done, v.reason),
            (
                c["expected"]["done"].as_bool().unwrap(),
                c["expected"]["reason"].as_str().unwrap().to_string(),
            ),
        )
    });
}

#[test]
fn diff_add_turn_spend() {
    run("budget_add_turn", |c| {
        let s = &c["spend"];
        let spend = LoopSpend {
            usd: num(&s["usd"]),
            peak_context_tokens: num(&s["peak"]),
            turns: u32::try_from(s["turns"].as_u64().expect("turns is u64"))
                .expect("turns fits u32"),
        };
        let r = add_turn_spend(&spend, num(&c["usd"]), num(&c["ctx"]));
        let e = &c["expected"];
        eqf(r.usd, &e["usd"])?;
        eqf(r.peak_context_tokens, &e["peak"])?;
        eq(u64::from(r.turns), e["turns"].as_u64().unwrap())
    });
}

#[test]
fn diff_over_budget() {
    run("budget_over", |c| {
        eq(
            over_budget(num(&c["spent"]), num(&c["cap"])),
            c["expected"].as_bool().unwrap(),
        )
    });
}

#[test]
fn diff_normalize_budget() {
    run("budget_normalize", |c| {
        eqf(normalize_budget(num(&c["cap"])), &c["expected"])
    });
}

#[test]
fn diff_normalize_budget_str() {
    run("budget_normalize_str", |c| {
        eqf(
            normalize_budget_str(c["s"].as_str().unwrap()),
            &c["expected"],
        )
    });
}

#[test]
fn diff_estimate_goal_tokens() {
    run("estimate_tokens", |c| {
        let e = estimate_goal_tokens(num(&c["max_iters"]));
        let w = &c["expected"];
        eq(
            (u64::from(e.iters), e.maker, e.checker, e.total),
            (
                w["iters"].as_u64().unwrap(),
                w["maker"].as_u64().unwrap(),
                w["checker"].as_u64().unwrap(),
                w["total"].as_u64().unwrap(),
            ),
        )
    });
}

#[test]
fn diff_estimate_goal_cost() {
    run("estimate_cost", |c| {
        let price = |p: &Value| Price {
            in_per_m: num(&p["in_per_m"]),
            out_per_m: num(&p["out_per_m"]),
        };
        let r = estimate_goal_cost(
            num(&c["max_iters"]),
            price(&c["maker"]),
            price(&c["checker"]),
            num(&c["cache"]),
        );
        let e = &c["expected"];
        eq(u64::from(r.iters), e["iters"].as_u64().unwrap())?;
        eqf(r.net, &e["net"])?;
        eqf(r.full, &e["full"])?;
        eqf(r.savings, &e["savings"])?;
        eqf(r.cache_rate, &e["cache_rate"])
    });
}

#[test]
fn diff_format_usd() {
    run("format_usd", |c| {
        eq(
            format_usd(num(&c["n"])),
            c["expected"].as_str().unwrap().to_string(),
        )
    });
}

#[test]
fn diff_format_tokens() {
    run("format_tokens", |c| {
        eq(
            format_tokens(num(&c["n"])),
            c["expected"].as_str().unwrap().to_string(),
        )
    });
}

#[cfg(unix)]
/// A brief store in a fresh temp home, removed on drop.
struct BriefHome(std::path::PathBuf);

#[cfg(unix)]
impl BriefHome {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("lucid-jobs-diff-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp home");
        Self(dir)
    }

    fn shelf_dir(&self, which: Shelf) -> std::path::PathBuf {
        let root = self.0.join(".omp").join("lucid-briefs");
        match which {
            Shelf::Archived => root.join("archived"),
            _ => root,
        }
    }

    fn put(&self, name: &str, text: &str, secs: u64, which: Shelf) {
        let dir = self.shelf_dir(which);
        std::fs::create_dir_all(&dir).expect("brief dir");
        std::fs::write(dir.join(name), text).expect("write");
        std::fs::File::options()
            .write(true)
            .open(dir.join(name))
            .expect("open")
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
            .expect("mtime");
    }
}

#[cfg(unix)]
impl Drop for BriefHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
/// The fixture's `archived` flag.
fn shelf(archived: &Value) -> Shelf {
    if archived.as_bool() == Some(true) {
        Shelf::Archived
    } else {
        Shelf::Active
    }
}

#[cfg(unix)]
#[test]
fn diff_brief_save() {
    run("brief_save", |c| {
        let home = BriefHome::new("save");
        let store = BriefStore::under_home(&home.0);
        let got = store
            .save(
                c["id"].as_str().expect("id"),
                c["role"].as_str().expect("role"),
                "# T",
            )
            .ok();
        let want = c["expected"].as_str();
        (got.as_deref() == want)
            .then_some(())
            .ok_or_else(|| format!("{c}: got {got:?}"))
    });
}

#[cfg(unix)]
#[test]
fn diff_brief_list() {
    run("brief_list", |c| {
        let home = BriefHome::new("list");
        for f in c["files"].as_array().expect("files") {
            home.put(
                f["name"].as_str().expect("name"),
                f["text"].as_str().expect("text"),
                f["secs"].as_u64().expect("secs"),
                shelf(&f["archived"]),
            );
        }
        let limit = usize::try_from(c["limit"].as_u64().expect("limit")).expect("fits");
        let which = shelf(&c["archived"]);
        let got = BriefStore::under_home(&home.0).list(limit, which);
        let want = c["expected"].as_array().expect("expected");
        let equal = got.len() == want.len()
            && got.iter().zip(want).all(|(g, w)| {
                w["id"] == g.id.as_str()
                    && w["role"] == g.role.as_str()
                    && w["title"] == g.title.as_str()
                    && w["rel"] == g.rel.as_str()
                    && same(num(&w["updatedAt"]), g.updated_at_ms)
            });
        equal
            .then_some(())
            .ok_or_else(|| format!("{c}: got {got:?}"))
    });
}

#[cfg(unix)]
#[test]
fn diff_brief_ops() {
    run("brief_ops", |c| {
        let home = BriefHome::new("ops");
        home.put("1-a.md", "# t", 7, Shelf::Active);
        std::fs::write(home.0.join("outside.md"), "secret").expect("outside");
        let store = BriefStore::under_home(&home.0);
        let got: Vec<Value> = c["ops"]
            .as_array()
            .expect("ops")
            .iter()
            .map(|o| {
                let rel = o[1].as_str().expect("rel");
                match o[0].as_str().expect("op") {
                    "read" => store
                        .read(rel, shelf(&o[2]))
                        .map_or(Value::Null, Value::from),
                    "archive" => Value::from(store.archive(rel).is_ok()),
                    "restore" => Value::from(store.restore(rel).is_ok()),
                    _ => Value::from(store.delete(rel).is_ok()),
                }
            })
            .collect();
        let tree: Vec<Value> = [Shelf::Active, Shelf::Archived]
            .into_iter()
            .map(|which| {
                let dir = home.shelf_dir(which);
                let mut names: Vec<String> = std::fs::read_dir(&dir).map_or_else(
                    |_| Vec::new(),
                    |entries| {
                        entries
                            .map(|e| e.expect("entry").file_name().into_string().expect("utf8"))
                            .filter(|n| n != "archived")
                            .collect()
                    },
                );
                names.sort_unstable();
                names
                    .into_iter()
                    .map(|n| {
                        let text = std::fs::read_to_string(dir.join(&n)).expect("text");
                        serde_json::json!([n, text])
                    })
                    .collect()
            })
            .collect();
        let got_all = serde_json::json!({"results": got, "tree": tree});
        let want = serde_json::json!({"results": c["expected"], "tree": c["tree"]});
        (got_all == want)
            .then_some(())
            .ok_or_else(|| format!("{}: got {got_all} want {want}", c["ops"]))
    });
}

// ---- loop_report ---------------------------------------------------------------------------------

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))
}

fn small(v: &Value) -> u32 {
    u32::try_from(v.as_u64().unwrap_or_else(|| panic!("not a count: {v}"))).expect("fits u32")
}

fn items(v: &Value) -> &[Value] {
    v.as_array().unwrap_or_else(|| panic!("not an array: {v}"))
}

fn tallies(v: &Value) -> Vec<(String, u32)> {
    items(v)
        .iter()
        .map(|p| (text(&p[0]).to_owned(), small(&p[1])))
        .collect()
}

fn tier(v: &Value) -> RiskTier {
    RiskTier::parse(text(v)).expect("tier")
}

fn blocks(v: &Value) -> Vec<LoopBlock> {
    items(v)
        .iter()
        .map(|b| LoopBlock {
            iter: small(&b["iter"]),
            tool: text(&b["tool"]).to_owned(),
            tier: tier(&b["tier"]),
            reason: match text(&b["reason"]) {
                "risk-dial" => BlockReason::RiskDial,
                "catastrophic" => BlockReason::Catastrophic,
                "managed-deny" => BlockReason::ManagedDeny,
                "security-gate" => BlockReason::SecurityGate,
                "call-budget" => BlockReason::CallBudget,
                other => panic!("bad reason {other}"),
            },
        })
        .collect()
}

fn dial(v: &Value) -> Option<LoopDial> {
    let rows = v.as_object()?;
    Some(
        rows.iter()
            .map(|(k, v)| {
                let row = DialType::ALL.into_iter().find(|t| t.as_str() == k);
                (row.expect("dial type"), tier(v))
            })
            .collect(),
    )
}

fn loop_metrics(m: &Value) -> LoopMetrics {
    let opt = |k: &str| m[k].as_f64();
    LoopMetrics {
        goal: text(&m["goal"]).to_owned(),
        condition: text(&m["condition"]).to_owned(),
        command: m["command"].as_str().map(str::to_owned),
        outcome: match text(&m["outcome"]) {
            "met" => LoopOutcome::Met,
            "stopped" => LoopOutcome::Stopped,
            "cancelled" => LoopOutcome::Cancelled,
            "error" => LoopOutcome::Error,
            other => panic!("bad outcome {other}"),
        },
        outcome_reason: text(&m["outcomeReason"]).to_owned(),
        iterations: small(&m["iterations"]),
        max_iters: small(&m["maxIters"]),
        duration_ms: num(&m["durationMs"]),
        tool_calls: tallies(&m["toolCalls"]),
        loc: m["loc"].as_object().map(|_| LocStat {
            added: small(&m["loc"]["added"]),
            removed: small(&m["loc"]["removed"]),
            files: small(&m["loc"]["files"]),
        }),
        errors: items(&m["errors"])
            .iter()
            .map(|e| LoopError {
                iter: small(&e["iter"]),
                detail: text(&e["detail"]).to_owned(),
            })
            .collect(),
        blocks: blocks(&m["blocks"]),
        dial: dial(&m["dial"]),
        websites: items(&m["websites"])
            .iter()
            .map(|u| text(u).to_owned())
            .collect(),
        per_iteration: items(&m["perIteration"])
            .iter()
            .map(|it| IterStat {
                n: small(&it["n"]),
                tools: small(&it["tools"]),
                errors: small(&it["errors"]),
                done: it["done"].as_bool().expect("done"),
                reason: text(&it["reason"]).to_owned(),
            })
            .collect(),
        spend_usd: opt("spendUsd"),
        peak_context_tokens: opt("peakContextTokens"),
        budget_usd: opt("budgetUsd"),
    }
}

/// `run` for a function of one case that returns a string.
fn run_text(section: &str, f: impl Fn(&Value) -> String) {
    run(section, |c| eq(f(c), text(&c["expected"]).to_owned()));
}

#[test]
fn diff_report_text_helpers() {
    run_text("report_normalize", |c| normalize_tool_name(text(&c["raw"])));
    run_text("report_stall", |c| stall_signature(text(&c["reason"])));
    run_text("report_spend", |c| format_spend(num(&c["n"])));
    run_text("report_duration", |c| format_duration(num(&c["n"])));
    run_text("report_bar", |c| {
        bar(small(&c["value"]), small(&c["max"]), small(&c["width"]))
    });
    run_text("report_pie", |c| {
        mermaid_pie(text(&c["title"]), &tallies(&c["data"]))
    });
    run_text("report_xy", |c| {
        let x: Vec<&str> = items(&c["x"]).iter().map(text).collect();
        let values: Vec<u32> = items(&c["values"]).iter().map(small).collect();
        mermaid_bar(text(&c["title"]), &x, &values, text(&c["y"]))
    });
    run_text("report_blocks", |c| {
        render_blocks(&blocks(&c["blocks"]), dial(&c["dial"]).as_ref())
    });
}

#[test]
fn diff_report_collectors() {
    run("report_urls", |c| {
        let cap = usize::try_from(small(&c["cap"])).expect("cap fits usize");
        eq(
            Value::from(extract_urls(text(&c["text"]), cap)),
            c["expected"].clone(),
        )
    });
    run("report_numstat", |c| {
        let l = parse_numstat(text(&c["out"]));
        eq(
            serde_json::json!({"added": l.added, "removed": l.removed, "files": l.files}),
            c["expected"].clone(),
        )
    });
}

#[test]
fn diff_report_full() {
    run("report_full", |c| {
        let m = loop_metrics(&c["metrics"]);
        eq(render_loop_report(&m), text(&c["expected"]).to_owned())?;
        eq(summarize_loop(&m), text(&c["summary"]).to_owned())
    });
}

// ---- loop_runlog ---------------------------------------------------------------------------------

/// A JS number: `JSON.stringify` writes a non-finite one as null.
fn js_number(x: f64) -> Value {
    if !x.is_finite() {
        return Value::Null;
    }
    // Whole values as integers, as `JSON.stringify` writes them.
    if x.fract() == 0.0 && x.abs() < 1e15 {
        format!("{x:.0}")
            .parse::<i64>()
            .map_or(Value::Null, Value::from)
    } else {
        Value::from(x)
    }
}

fn pairs(rows: &[(String, f64)]) -> Value {
    Value::from(
        rows.iter()
            .map(|(k, v)| Value::from(vec![Value::from(k.as_str()), js_number(*v)]))
            .collect::<Vec<_>>(),
    )
}

#[test]
fn diff_runlog_parse_and_aggregate() {
    run("runlog_parse", |c| {
        let got = parse_run_log(text(&c["content"]));
        let lines: Vec<Value> = got
            .iter()
            .map(|r| Value::from(run_record_line(r)))
            .collect();
        eq(Value::from(lines), c["lines"].clone())?;
        let s = aggregate_runs(&got);
        eq(summarize_run_stats(&s), text(&c["summary"]).to_owned())?;
        let blockers: Vec<Value> = s
            .top_blockers
            .iter()
            .map(|b| serde_json::json!({"reason": b.reason, "count": b.count}))
            .collect();
        eq(
            serde_json::json!({
                "runs": s.runs, "succeeded": s.succeeded,
                "successRate": js_number(s.success_rate),
                "avgItersToSucceed": js_number(s.avg_iters_to_succeed),
                "avgDurationMs": js_number(s.avg_duration_ms),
                "totalTools": js_number(s.total_tools),
                "toolsByType": pairs(&s.tools_by_type),
                "totalAdded": js_number(s.total_added),
                "totalRemoved": js_number(s.total_removed),
                "totalErrors": js_number(s.total_errors),
                "totalSpendUsd": js_number(s.total_spend_usd),
                "topBlockers": blockers,
            }),
            c["stats"].clone(),
        )
    });
}

#[test]
fn diff_runlog_to_record() {
    run("runlog_record", |c| {
        let r = to_run_record(&loop_metrics(&c["metrics"]), text(&c["id"]), num(&c["ts"]));
        eq(run_record_line(&r), text(&c["expected"]).to_owned())
    });
}

// ---- goal_memory ---------------------------------------------------------------------------------

#[test]
fn diff_goal_parsers() {
    run("goal_parse", |c| {
        let got = parse_goal_memory(text(&c["content"])).map_or(Value::Null, |p| {
            let mut o = serde_json::json!({"goal": p.goal, "condition": p.condition, "iterations": p.iterations, "succeeded": p.succeeded});
            // `JSON.stringify` leaves out undefined fields.
            for (key, value) in [("command", p.command), ("result", p.result)] {
                if let Some(value) = value {
                    o[key] = Value::from(value);
                }
            }
            o
        });
        eq(got, c["expected"].clone())
    });
    run("goal_summary", |c| {
        let s = summarize_report(text(&c["markdown"]));
        eq(
            serde_json::json!({"goal": s.goal, "outcome": s.outcome}),
            c["expected"].clone(),
        )
    });
}

/// A workspace in a fresh temp folder, removed on drop.
#[cfg(unix)]
struct Workspace(std::path::PathBuf);

#[cfg(unix)]
impl Workspace {
    fn new(tag: &str) -> Self {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("lucid-jobs-diff-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp workspace");
        Self(dir)
    }

    /// Every file under `.omp/loops`, sorted by path, with its text.
    fn tree(&self) -> Value {
        let root = self.0.join(".omp").join("loops");
        let mut rows = Vec::new();
        for dir in ["", "archived"] {
            let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
                continue;
            };
            let mut names: Vec<String> = entries
                .map(|e| e.expect("entry"))
                .filter(|e| e.path().is_file())
                .map(|e| e.file_name().into_string().expect("name"))
                .collect();
            names.sort_unstable();
            for name in names {
                let body = std::fs::read_to_string(root.join(dir).join(&name)).expect("read");
                let shown = if dir.is_empty() {
                    name
                } else {
                    format!("{dir}/{name}")
                };
                rows.push(Value::from(vec![shown, body]));
            }
        }
        Value::from(rows)
    }
}

#[cfg(unix)]
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
#[test]
fn diff_goal_files() {
    run("goal_files", |c| {
        let ws = Workspace::new("files");
        let store = GoalStore::new(&ws.0);
        let (id, goal) = (text(&c["id"]), text(&c["goal"]));
        let memory = store
            .start_memory(id, goal, text(&c["condition"]), c["command"].as_str())
            .ok();
        for it in items(&c["iterations"]) {
            let verdict = GoalVerdict {
                done: it["done"].as_bool().expect("done"),
                reason: text(&it["reason"]).to_owned(),
            };
            append_goal_iteration(
                memory.as_ref(),
                small(&it["n"]),
                text(&it["summary"]),
                &verdict,
            );
        }
        finish_goal_memory(memory.as_ref(), text(&c["result"]));
        eq(Value::from(memory.map(|m| m.rel)), c["rel"].clone())?;
        eq(
            Value::from(store.save_report(id, goal, "R").ok()),
            c["report"].clone(),
        )?;
        eq(
            Value::from(store.save_preflight_report(id, goal, "P").ok()),
            c["preflight"].clone(),
        )?;
        eq(ws.tree(), c["tree"].clone())
    });
}

#[cfg(unix)]
#[test]
fn diff_goal_ops() {
    run("goal_ops", |c| {
        let ws = Workspace::new("ops");
        let loops = ws.0.join(".omp").join("loops");
        std::fs::create_dir_all(&loops).expect("loops");
        std::fs::write(loops.join("a-g.report.md"), "report").expect("write");
        std::fs::write(loops.join("a-g.md"), "# Goal loop: g\n").expect("write");
        std::fs::write(ws.0.join("outside.txt"), "secret").expect("write");
        let store = GoalStore::new(&ws.0);
        let results: Vec<Value> = items(&c["ops"])
            .iter()
            .map(|op| {
                let rel = text(&op[1]);
                match text(&op[0]) {
                    "read" => Value::from(store.read_report(rel).ok()),
                    "archive" => Value::from(store.archive_report(rel).is_ok()),
                    "restore" => Value::from(store.restore_report(rel).is_ok()),
                    "delete" => Value::from(store.delete_report(rel).is_ok()),
                    "resume" => Value::from(store.resume(rel).ok().map(|(_, prior)| prior)),
                    "list" => {
                        let shelf = if rel == "archived" {
                            Shelf::Archived
                        } else {
                            Shelf::Active
                        };
                        Value::from(
                            store
                                .list_reports(50, shelf)
                                .into_iter()
                                .map(|r| vec![r.rel, r.id])
                                .collect::<Vec<_>>(),
                        )
                    }
                    other => panic!("bad op {other}"),
                }
            })
            .collect();
        eq(Value::from(results), c["expected"].clone())?;
        eq(ws.tree(), c["tree"].clone())
    });
}

// ---- loop_preflight ------------------------------------------------------------------------------

fn preflight_spec(v: &Value) -> PreflightSpec {
    let answer = |k: &str| v[k].as_str().map(str::to_owned);
    let number = |k: &str| v.get(k).map(num);
    PreflightSpec {
        goal: text(&v["goal"]).to_owned(),
        command: answer("command"),
        scope: answer("scope"),
        budget_usd: number("budgetUsd"),
        max_iters: number("maxIters"),
        checker_is_cheap: v["checkerIsCheap"].as_bool() == Some(true),
        done_definition: answer("doneDefinition"),
        non_goals: answer("nonGoals"),
        risks: answer("risks"),
        feedback: answer("feedback"),
        engineer_notes: answer("engineerNotes"),
    }
}

/// An object of the set fields only, as `JSON.stringify` leaves out undefined ones.
fn set_fields(fields: &[(&str, &Option<String>)]) -> Value {
    Value::Object(
        fields
            .iter()
            .filter_map(|(k, v)| Some(((*k).to_owned(), Value::from(v.as_deref()?))))
            .collect(),
    )
}

#[test]
fn diff_preflight_spec() {
    run("preflight_spec", |c| {
        let s = preflight_spec(&c["spec"]);
        let r = assess_readiness(&s);
        eq(r.summary.as_str(), text(&c["readiness"]["summary"]))?;
        eq(
            u64::from(r.score),
            c["readiness"]["score"].as_u64().unwrap(),
        )?;
        let checks: Vec<Value> = r
            .checks
            .iter()
            .map(|k| serde_json::json!([k.key, k.label, k.ok, k.weight, k.nudge]))
            .collect();
        eq(Value::from(checks), c["checks"].clone())?;
        let goal = matured_goal_from(&s);
        eq(goal.as_str(), text(&c["goal"]))?;
        eq(success_criteria(&s).as_str(), text(&c["criteria"]))?;
        eq(
            preflight_user_prompt(&s, text(&c["digest"])).as_str(),
            text(&c["prompt"]),
        )?;
        eq(
            render_loop_design(&s, &r, &goal, None).as_str(),
            text(&c["design"]),
        )
    });
}

#[test]
fn diff_preflight_system_prompt() {
    // One value, so not through `fixture`, which wants ten cases.
    let all: Value = serde_json::from_str(include_str!("fixtures/differential.json"))
        .expect("fixture is valid JSON");
    assert_eq!(
        preflight_system_prompt(),
        text(&all["preflight_system"][0]["expected"])
    );
}

#[test]
fn diff_preflight_history() {
    run("preflight_history", |c| {
        let records = parse_run_log(text(&c["log"]));
        let limit = usize::try_from(small(&c["limit"])).expect("limit fits usize");
        let relevant = relevant_prior_runs(&records, text(&c["goal"]), limit);
        let ids: Vec<&str> = relevant.iter().map(|r| r.id.as_str()).collect();
        eq(Value::from(ids), c["ids"].clone())?;
        eq(summarize_prior_runs(&relevant).as_str(), text(&c["digest"]))?;
        let total = usize::try_from(small(&c["total"])).expect("total fits usize");
        eq(
            render_prior_runs(total, &relevant).as_str(),
            text(&c["section"]),
        )?;
        let spec = PreflightSpec {
            goal: text(&c["goal"]).to_owned(),
            ..PreflightSpec::default()
        };
        let history = PriorHistory {
            total,
            relevant: &relevant,
        };
        eq(
            render_loop_design(&spec, &assess_readiness(&spec), "a\nb", Some(history)).as_str(),
            text(&c["design"]),
        )
    });
}

#[test]
fn diff_preflight_reply() {
    run("preflight_reply", |c| {
        let m = parse_preflight_json(text(&c["out"]));
        eq(
            set_fields(&[
                ("maturedGoal", &m.matured_goal),
                ("definitionOfDone", &m.definition_of_done),
                ("suggestedCommand", &m.suggested_command),
                ("nonGoals", &m.non_goals),
                ("risks", &m.risks),
            ]),
            c["expected"].clone(),
        )?;
        let merged = merge_matured(&preflight_spec(&c["spec"]), &m);
        eq(
            set_fields(&[
                ("doneDefinition", &merged.done_definition),
                ("command", &merged.command),
                ("nonGoals", &merged.non_goals),
                ("risks", &merged.risks),
            ]),
            c["merged"].clone(),
        )
    });
}
