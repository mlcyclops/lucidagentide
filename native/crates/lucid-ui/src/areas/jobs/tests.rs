// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure functions against the TS goldens (`native/fixtures/lucid-ui/jobs/view.json`, written
//! by `export_view.ts` from `jobs_view.ts` itself). HTML builders are checked by the text their
//! view model carries, escaped as the TS writes it.

use super::cron::{describe_cron, parse_cron};
use super::report::run_line;
use super::view::{
    self, CadenceKind, ExternalWake, Job, JobFormValues, JobTarget, JobsData, Missed, OsTask,
    Running, Target,
};
use crate::areas::fleet::sched::cron::FixedZone;
use lucid_ui_kit::widgets::format::esc;
use serde_json::Value as Json;
use std::fmt::Write as _;

const VIEW: &str = include_str!("../../../../../fixtures/lucid-ui/jobs/view.json");

/// Every case of `name`: `(args, tz, output)`.
fn cases(name: &str) -> Vec<(Vec<Json>, i32, Json)> {
    let all = serde_json::from_str::<Json>(VIEW).expect("view.json parses");
    let list = all
        .get(name)
        .and_then(Json::as_array)
        .unwrap_or_else(|| panic!("no cases for {name}"));
    assert!(!list.is_empty(), "{name} has cases");
    list.iter()
        .map(|c| {
            let input = c.get("input").expect("input");
            let args = input
                .get("args")
                .and_then(Json::as_array)
                .cloned()
                .expect("args");
            let tz = input
                .get("tz_offset_min")
                .and_then(Json::as_i64)
                .and_then(|t| i32::try_from(t).ok())
                .expect("tz");
            (args, tz, c.get("output").cloned().unwrap_or(Json::Null))
        })
        .collect()
}

fn arg(a: &[Json], i: usize) -> &Json {
    a.get(i).unwrap_or(&Json::Null)
}
fn txt(j: &Json) -> &str {
    j.as_str().unwrap_or_default()
}
fn i(j: &Json) -> i64 {
    j.as_i64().unwrap_or_default()
}
fn opt_i(j: &Json) -> Option<i64> {
    j.as_i64()
}
fn data(j: &Json) -> Option<JobsData> {
    j.is_object().then(|| JobsData::from_json(j))
}
fn job(j: &Json) -> Option<Job> {
    j.is_object().then(|| Job::from_json(j))
}
fn targets(j: &Json) -> Vec<JobTarget> {
    j.as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(JobTarget::from_json)
        .collect()
}
fn jobs(j: &Json) -> Vec<Job> {
    j.as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(Job::from_json)
        .collect()
}
fn strs(v: &[String]) -> Json {
    Json::Array(v.iter().map(|s| Json::from(s.as_str())).collect())
}
fn ints(v: &[i64]) -> Json {
    Json::Array(v.iter().map(|n| Json::from(*n)).collect())
}

fn values_json(v: &JobFormValues) -> Json {
    obj(vec![
        ("name", Json::from(v.name.as_str())),
        ("targetLaneId", Json::from(v.target_lane_id.as_str())),
        ("prompt", Json::from(v.prompt.as_str())),
        ("kind", Json::from(v.kind.as_str())),
        ("hhmm", Json::from(v.hhmm.as_str())),
        ("days", ints(&v.days)),
        ("cron", Json::from(v.cron.as_str())),
        ("autoApprove", Json::Bool(v.auto_approve)),
        ("armed", Json::Bool(v.armed)),
        ("maxMinutes", Json::from(v.max_minutes)),
        ("missed", Json::from(v.missed.as_str())),
        ("model", Json::from(v.model.as_str())),
        ("report", Json::Bool(v.report)),
    ])
}

fn values(j: &Json) -> JobFormValues {
    let b = |k: &str| j.get(k).and_then(Json::as_bool).unwrap_or(false);
    let s = |k: &str| j.get(k).map(txt).unwrap_or_default().to_owned();
    JobFormValues {
        name: s("name"),
        target_lane_id: s("targetLaneId"),
        prompt: s("prompt"),
        kind: CadenceKind::parse(&s("kind")),
        hhmm: s("hhmm"),
        days: j
            .get("days")
            .and_then(Json::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(i)
            .collect(),
        cron: s("cron"),
        auto_approve: b("autoApprove"),
        armed: b("armed"),
        max_minutes: j.get("maxMinutes").map(i).unwrap_or_default(),
        missed: Missed::parse(&s("missed")),
        model: s("model"),
        report: b("report"),
    }
}

#[test]
fn text_helpers_match_ts() {
    for (a, tz, out) in cases("fmt_clock") {
        assert_eq!(view::fmt_clock(i(arg(&a, 0)), tz), txt(&out));
    }
    for (a, tz, out) in cases("fmt_next") {
        assert_eq!(
            view::fmt_next(opt_i(arg(&a, 0)), i(arg(&a, 1)), tz),
            txt(&out),
            "{a:?}"
        );
    }
    for (a, _, out) in cases("repo_label") {
        let t = arg(&a, 0);
        let got = view::repo_label(
            t.get("repo").and_then(Json::as_str),
            t.get("cwd").map(txt).unwrap_or_default(),
        );
        assert_eq!(got, txt(&out), "{a:?}");
    }
    for (a, _, out) in cases("wakes_machine") {
        assert_eq!(Json::Bool(view::wakes_machine(arg(&a, 0).as_str())), out);
    }
    for (a, _, out) in cases("stay_open_note") {
        assert_eq!(view::stay_open_note(&jobs(arg(&a, 0))), txt(&out), "{a:?}");
    }
    for (a, _, out) in cases("jobs_sub_text") {
        assert_eq!(view::jobs_sub_text(&jobs(arg(&a, 0))), txt(&out));
    }
    for (a, _, out) in cases("os_task_toast") {
        let o = arg(&a, 0);
        let os = o.is_object().then(|| OsTask {
            platform: o.get("platform").map(txt).unwrap_or_default().into(),
            registered: o.get("registered").and_then(Json::as_bool).unwrap_or(false),
            reason: o.get("reason").and_then(Json::as_str).map(str::to_owned),
        });
        assert_eq!(view::os_task_toast(os.as_ref()), txt(&out), "{a:?}");
    }
    for (a, _, out) in cases("describe_cron") {
        assert_eq!(describe_cron(txt(arg(&a, 0))), txt(&out), "{a:?}");
    }
}

#[test]
fn tile_matches_ts() {
    for (a, tz, out) in cases("jobs_tile") {
        let got = view::jobs_tile(data(arg(&a, 0)).as_ref(), i(arg(&a, 1)), tz).map(|t| {
            obj(vec![
                ("n", Json::from(t.n)),
                ("label", Json::from(t.label)),
                ("attn", Json::Bool(t.attn)),
                ("tip", Json::from(t.tip)),
            ])
        });
        assert_eq!(got.unwrap_or(Json::Null), out, "{a:?} tz {tz}");
    }
}

/// The `jg-c` cell classes of the hover HTML, in DOM order (hour-major).
fn cell_classes(html: &str) -> Vec<&str> {
    html.split("<div class=\"jg-c ")
        .skip(1)
        .map(|s| s.split('"').next().unwrap_or_default())
        .collect()
}

#[test]
fn hover_matches_ts() {
    for (a, tz, out) in cases("jobs_hover_html") {
        let html = txt(&out);
        let h = view::jobs_hover(&data(arg(&a, 0)).expect("data"), i(arg(&a, 1)), tz);
        let want = cell_classes(html);
        assert_eq!(want.len(), 7 * 24);
        for hour in 0..24 {
            for day in 0..7 {
                let got = match h.cells[day][hour].fill {
                    view::Fill::One => "one",
                    view::Fill::Many => "many",
                    _ => "",
                };
                assert_eq!(got, want[hour * 7 + day], "day {day} hour {hour} tz {tz}");
                let tip = &h.cells[day][hour].tip;
                if !tip.is_empty() {
                    assert!(
                        html.contains(&format!("data-tip=\"{}\"", esc(tip))),
                        "{tip}"
                    );
                }
            }
        }
        for head in &h.head {
            assert!(
                html.contains(&format!("<div class=\"jg-h\">{head}</div>")),
                "{head}"
            );
        }
        assert_eq!(html.matches("jn-row").count(), h.next.len());
        for r in &h.next {
            assert!(
                html.contains(&format!("<span class=\"jn-when\">{}</span>", esc(&r.when))),
                "{}",
                r.when
            );
        }
        if h.next.is_empty() {
            assert!(html.contains(&h.empty), "{}", h.empty);
        }
        assert!(html.contains(&esc(&h.foot)), "{}", h.foot);
    }
}

#[test]
fn cadence_matches_ts() {
    for (a, _, out) in cases("cadence_to_cron") {
        let days: Vec<i64> = arg(&a, 2)
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(i)
            .collect();
        let got = view::cadence_to_cron(
            CadenceKind::parse(txt(arg(&a, 0))),
            txt(arg(&a, 1)),
            &days,
            txt(arg(&a, 3)),
        );
        assert_eq!(got.map_or(Json::Null, Json::from), out, "{a:?}");
    }
    for (a, tz, out) in cases("next_three") {
        assert_eq!(
            strs(&view::next_three(txt(arg(&a, 0)), i(arg(&a, 1)), tz)),
            out,
            "{a:?} tz {tz}"
        );
    }
    for (a, _, out) in cases("cron_to_cadence") {
        let c = view::cron_to_cadence(txt(arg(&a, 0)));
        let got = obj(vec![
            ("kind", Json::from(c.kind.as_str())),
            ("hhmm", Json::from(c.hhmm)),
            ("days", ints(&c.days)),
            ("cron", Json::from(c.cron)),
        ]);
        assert_eq!(got, out, "{a:?}");
    }
}

#[test]
fn rows_match_ts() {
    for (a, _, out) in cases("outcome_pill") {
        let p = view::outcome_pill(
            &job(arg(&a, 0)).expect("job"),
            (arg(&a, 1).as_bool() == Some(true)).into(),
        );
        let got = obj(vec![
            ("text", Json::from(p.text)),
            ("class", Json::from(p.class)),
        ]);
        assert_eq!(got, out);
    }
    for (a, _, out) in cases("os_task_line") {
        let got = view::os_task_line(&job(arg(&a, 0)).expect("job")).map(|o| {
            obj(vec![
                ("registered", Json::Bool(o.registered)),
                ("text", Json::from(o.text)),
            ])
        });
        assert_eq!(got.unwrap_or(Json::Null), out);
    }
    for (a, tz, out) in cases("job_row_html") {
        let html = txt(&out);
        let j = job(arg(&a, 0)).expect("job");
        let r = view::job_row(
            &j,
            i(arg(&a, 1)),
            (arg(&a, 2).as_bool() == Some(true)).into(),
            tz,
        );
        let has = |s: &str| assert!(html.contains(s), "{s} not in {html}");
        let class = format!("pill {}", r.pill.class);
        has(&format!(
            "<b class=\"job-name\">{}</b><span class=\"{}\">{}</span>",
            esc(&j.name),
            class.trim_end(),
            esc(&r.pill.text)
        ));
        has(&format!("<span class=\"job-meta\">{}</span>", esc(&r.meta)));
        has(&format!("<span>{}</span>", esc(&r.target)));
        has(&format!(
            "<div class=\"job-prompt\">{}</div>",
            esc(&r.prompt)
        ));
        if let Some(os) = &r.os {
            has(&format!(">{}</span>", esc(&os.text)));
        } else {
            assert!(!html.contains("data-job-os"), "no OS line");
        }
        has(&format!("data-arm-to=\"{}\"", u8::from(!r.disarm)));
        has(if r.disarm {
            " Disarm</button>"
        } else {
            " Arm</button>"
        });
        assert_eq!(html.contains("\" disabled>"), r.run_disabled);
        history_matches(html, &j, (arg(&a, 2).as_bool() == Some(true)).into(), tz);
    }
}

/// The run list under History (`runListHtml`): each run's time, state, length, note and report.
fn history_matches(html: &str, j: &Job, running: Running, tz: i32) {
    if j.history.is_empty() {
        assert!(html.contains("<div class=\"job-run\">No runs yet.</div>"));
        return;
    }
    let zone = FixedZone(i64::from(tz));
    let mut want = html;
    for (i, run) in j.history.iter().enumerate() {
        let line = run_line(run, if i == 0 { running } else { Running::No }, &zone);
        let tone = match line.tone {
            "green" => "ok",
            "red" => "bad",
            _ => "off",
        };
        let mut row = format!(
            "<span class=\"job-run-when\">{}</span><b class=\"{tone}\">{}</b><span class=\"job-run-took\">{}</span></div>",
            esc(&line.when),
            esc(line.word),
            line.took
        );
        if let Some(n) = line.note {
            let n = esc(n);
            let _ = write!(row, "<div class=\"job-run-note\" title=\"{n}\">{n}</div>");
        }
        if let Some(path) = run.report.as_deref() {
            let path = esc(path);
            let _ = write!(
                row,
                "<div class=\"job-run-file\"><span title=\"{path}\"><bdi>{path}</bdi></span>"
            );
        }
        let at = want
            .find(&row)
            .unwrap_or_else(|| panic!("run {i}: {row} not in {want}"));
        // Newest first, and nothing between one run and the next but its buttons.
        want = &want[at + row.len()..];
    }
    assert_eq!(html.matches("class=\"job-run-h\"").count(), j.history.len());
}

#[test]
fn wake_and_sheet_match_ts() {
    for (a, _, out) in cases("external_wake_html") {
        let html = txt(&out);
        let w = arg(&a, 0);
        let w = w.is_object().then(|| ExternalWake::from_json(w));
        let Some(v) = view::external_wake(w.as_ref()) else {
            assert_eq!(html, "");
            continue;
        };
        assert_eq!(html.contains(" checked"), v.checked, "{html}");
        assert_eq!(html.contains(" disabled"), v.disabled, "{html}");
        assert_eq!(html.contains("job-os off"), !v.on, "{html}");
        assert!(
            html.contains(&format!(">{}</span>", esc(&v.note))),
            "{} in {html}",
            v.note
        );
    }
    for (a, _, out) in cases("jobs_sheet_html") {
        let html = txt(&out);
        let d = data(arg(&a, 0)).expect("data");
        assert!(html.contains(&esc(&view::jobs_sub_text(&d.jobs))), "sub");
        assert_eq!(html.contains(view::EMPTY_LIST), d.jobs.is_empty());
        assert_eq!(html.matches("class=\"job-row\"").count(), d.jobs.len());
    }
}

#[test]
fn form_matches_ts() {
    for (a, _, out) in cases("job_form_html") {
        let html = txt(&out);
        let t = targets(arg(&a, 0));
        let v = match arg(&a, 1) {
            Json::Null => JobFormValues::default(),
            j => values(j),
        };
        let e = job(arg(&a, 2));
        for (id, label) in view::form_options(&t, &v, e.as_ref()) {
            assert!(
                html.contains(&format!("<option value=\"{}\"", esc(&id))),
                "{id}"
            );
            assert!(
                html.contains(&format!(">{}</option>", esc(&label))),
                "{label}"
            );
        }
        assert_eq!(html.contains("Save changes"), e.is_some());
    }
    for (a, _, out) in cases("job_form_values") {
        assert_eq!(
            values_json(&view::job_form_values(&job(arg(&a, 0)).expect("job"))),
            out
        );
    }
    for (a, _, out) in cases("job_form_read") {
        let Json::Object(m) = arg(&a, 0) else {
            panic!("form map")
        };
        let mut fd: Vec<(&str, &str)> = Vec::new();
        for (k, v) in m {
            match v {
                Json::Array(xs) => fd.extend(xs.iter().map(|x| (k.as_str(), txt(x)))),
                x => fd.push((k.as_str(), txt(x))),
            }
        }
        // `Number("abc")` is NaN in the TS (JSON null); the port keeps the default (PORTING.md).
        if out.get("maxMinutes") == Some(&Json::Null) {
            continue;
        }
        assert_eq!(values_json(&view::job_form_read(&fd)), out, "{fd:?}");
    }
    for (a, _, out) in cases("job_spec_from") {
        let e = job(arg(&a, 2));
        let got = match view::job_spec_from(&values(arg(&a, 0)), &targets(arg(&a, 1)), e.as_ref()) {
            Ok(s) => obj(vec![("ok", Json::Bool(true)), ("spec", s.to_json())]),
            Err(err) => obj(vec![("ok", Json::Bool(false)), ("error", Json::from(err))]),
        };
        assert_eq!(got, out, "{a:?}");
    }
    for (a, _, out) in cases("job_patch") {
        let s = arg(&a, 1);
        let spec = view::JobSpec {
            name: s.get("name").map(txt).unwrap_or_default().into(),
            prompt: s.get("prompt").map(txt).unwrap_or_default().into(),
            cron: s.get("cron").map(txt).unwrap_or_default().into(),
            target: s.get("target").map(Target::from_json).unwrap_or_default(),
            auto_approve: s
                .get("autoApprove")
                .and_then(Json::as_bool)
                .unwrap_or(false),
            armed: s.get("armed").and_then(Json::as_bool).unwrap_or(false),
            max_minutes: s.get("maxMinutes").map(i).unwrap_or_default(),
            missed: Missed::parse(s.get("missed").map(txt).unwrap_or_default()),
            model: s.get("model").map(txt).unwrap_or_default().into(),
            report: s.get("report").and_then(Json::as_bool).unwrap_or(false),
        };
        assert_eq!(
            view::job_patch(&job(arg(&a, 0)).expect("job"), &spec),
            out,
            "{a:?}"
        );
    }
}

fn obj(pairs: Vec<(&str, Json)>) -> Json {
    Json::Object(pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

#[test]
fn huge_wire_times_do_not_panic() {
    let j = serde_json::json!({
        "jobs": [{"id": "j1", "name": "far", "prompt": "p", "cron": "0 2 * * *", "armed": true,
                  "autoApprove": false, "maxMinutes": 60, "missed": "skip", "nextFireAt": i64::MAX,
                  "history": [{"startedAt": i64::MIN, "endedAt": i64::MAX, "outcome": "ok"}],
                  "target": {"name": "a", "cwd": "/a"}}],
        "running": [],
        "upcoming": [{"at": i64::MAX, "jobId": "j1", "name": "far", "lane": "a", "repo": "r"},
                     {"at": i64::MIN, "jobId": "j1", "name": "past", "lane": "a", "repo": "r"}],
    });
    let d = JobsData::from_json(&j);
    for now in [0, i64::MAX / 2, -i64::MAX / 2] {
        let now = now.clamp(-1_000_000_000_000_000, 1_000_000_000_000_000);
        let _ = view::jobs_tile(Some(&d), now, 330);
        let _ = view::jobs_hover(&d, now, -300);
        let _ = view::job_row(&d.jobs[0], now, view::Running::No, 0);
    }
}

/// The offset agrees with the system's own `date +%z` (both read `TZ` and `/etc/localtime`).
#[test]
#[cfg(unix)]
fn local_offset_matches_date() {
    let ms = super::wall_ms();
    let out = std::process::Command::new("date")
        .arg("+%z")
        .output()
        .expect("date runs");
    let z = String::from_utf8(out.stdout).expect("utf8");
    let z = z.trim();
    let sign = if z.starts_with('-') { -1 } else { 1 };
    let hh: i32 = z[1..3].parse().expect("hours");
    let mm: i32 = z[3..5].parse().expect("minutes");
    assert_eq!(super::local_offset_min(ms), Some(sign * (hh * 60 + mm)));
}

/// Whitespace follows JavaScript's `\s`, the engine's rule: U+FEFF separates, U+0085 does not.
#[test]
fn cron_whitespace_matches_js() {
    assert!(parse_cron("\u{feff}0 9 * * 1\u{feff}").is_some());
    assert!(parse_cron("0\u{feff}9 * * 1").is_some());
    assert!(parse_cron("0\u{85}9 * * * 1").is_none());
    assert!(parse_cron("\u{85}0 9 * * 1").is_none());
}
