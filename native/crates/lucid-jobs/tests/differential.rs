//! Differential test: replays tests/fixtures/differential.json (written by diff/gen.ts from the TS originals).
//! Fixture encodings: see diff/gen.ts. f64 results compare bit-for-bit (NaN equals NaN).

use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};
use lucid_jobs::cron::*;
use lucid_jobs::goal_verdict::parse_goal_verdict;
use lucid_jobs::loop_budget::*;
use lucid_jobs::loop_estimate::*;
use lucid_jobs::report_store::{BriefStore, Shelf};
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

/// A brief store in a fresh temp home, removed on drop.
struct BriefHome(std::path::PathBuf);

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

impl Drop for BriefHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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
