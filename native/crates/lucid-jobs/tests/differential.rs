//! Differential test: replays tests/fixtures/differential.json (written by diff/gen.ts from the TS originals).
//! Fixture encodings: see diff/gen.ts. f64 results compare bit-for-bit (NaN equals NaN).

use chrono::{DateTime, TimeZone};
use chrono_tz::Tz;
use lucid_jobs::cron::*;
use lucid_jobs::goal_verdict::parse_goal_verdict;
use lucid_jobs::loop_budget::*;
use lucid_jobs::loop_estimate::*;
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

fn tz(c: &Value) -> Tz {
    c["tz"]
        .as_str()
        .expect("tz is a string")
        .parse()
        .expect("tz is an IANA name")
}

fn at(tz: Tz, ms: &Value) -> DateTime<Tz> {
    tz.timestamp_millis_opt(ms.as_i64().expect("ms is an i64"))
        .single()
        .expect("unambiguous instant")
}

fn ms_or_null<T: TimeZone>(d: Option<DateTime<T>>) -> Value {
    d.map_or(Value::Null, |d| Value::from(d.timestamp_millis()))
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
            ms_or_null(next_fire(c["expr"].as_str().unwrap(), &at(z, &c["after"]))),
            c["expected"].clone(),
        )
    });
}

#[test]
fn diff_cron_next_fire_from() {
    run("cron_next", |c| {
        let z = tz(c);
        let got = parse_cron(c["expr"].as_str().unwrap())
            .and_then(|f| next_fire_from(&f, &at(z, &c["after"])));
        eq(ms_or_null(got), c["expected"].clone())
    });
}

#[test]
fn diff_cron_fires_between() {
    run("cron_fires", |c| {
        let z = tz(c);
        let got = fires_between(
            c["expr"].as_str().unwrap(),
            &at(z, &c["from"]),
            &at(z, &c["to"]),
            usize::try_from(c["limit"].as_u64().expect("limit is u64")).expect("limit fits usize"),
        );
        eq(
            Value::from(
                got.iter()
                    .map(DateTime::timestamp_millis)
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
