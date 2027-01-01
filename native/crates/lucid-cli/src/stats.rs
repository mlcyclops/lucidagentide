// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid stats [--json] [--budgets] [--session <file>]`: the spend, cache and context numbers of an omp
//! session (the `stats` branch of `main` in `harness/launcher/lucid_acp.ts`), on
//! [`lucid_features::session_metrics`].

use std::path::Path;

use lucid_features::session_metrics::{format_stats, rate_limits, session_stats};
use serde_json::{Value, json};

/// What `lucid stats` prints on stdout for the arguments after `stats`.
///
/// `home` is the user's home folder (omp's sessions and its `agent.db` are under it) and `cwd` the working
/// folder, whose newest session is the one shown when `--session` names none. Without a home folder there
/// is no session and there are no rate limits.
pub fn render<S: AsRef<str>>(rest: &[S], home: Option<&Path>, cwd: &str) -> String {
    let has = |flag: &str| rest.iter().any(|a| a.as_ref() == flag);
    let session = rest
        .iter()
        .position(|a| a.as_ref() == "--session")
        .and_then(|i| rest.get(i + 1))
        .map(AsRef::as_ref)
        .filter(|s| !s.is_empty());
    let stats = home.and_then(|h| session_stats(h, &h.join(".omp/agent/sessions"), cwd, session));
    let budgets = has("--budgets").then(|| home.and_then(rate_limits));
    if !has("--json") {
        return format_stats(stats.as_ref(), budgets.as_ref().and_then(|b| b.as_deref()));
    }
    // A struct of numbers and strings always serializes; `null` is what the TypeScript prints for no session.
    let mut all = json!({ "session": serde_json::to_value(&stats).unwrap_or(Value::Null) });
    if let Some(b) = budgets {
        all["budgets"] = serde_json::to_value(b).unwrap_or(Value::Null);
    }
    let mut out = String::new();
    js_json(&all, &mut out);
    out.push('\n');
    out
}

/// `JSON.stringify(v)`: the same text as `serde_json` but for numbers, which print as JavaScript prints them.
fn js_json(v: &Value, out: &mut String) {
    match v {
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => out.push_str(&i.to_string()),
            (_, Some(u), _) => out.push_str(&u.to_string()),
            (_, _, Some(f)) => out.push_str(&js_number(f)),
            _ => out.push_str("null"),
        },
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                js_json(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            out.push('{');
            for (i, (k, item)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::from(k.as_str()).to_string());
                out.push(':');
                js_json(item, out);
            }
            out.push('}');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// `String(x)` of JavaScript for a finite number: the shortest digits that read back as `x`, plain from 1e-6
/// up to 1e21 and with an exponent outside of that.
fn js_number(x: f64) -> String {
    let size = x.abs();
    if x == 0.0 {
        "0".to_owned()
    } else if (1e-6..1e21).contains(&size) {
        format!("{x}")
    } else {
        let text = format!("{x:e}");
        match text.split_once('e') {
            Some((digits, exp)) if !exp.starts_with('-') => format!("{digits}e+{exp}"),
            _ => text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/lucid-cli");

    /// `render` with the fixture folder as the home folder, as the exporter runs the TypeScript.
    fn stats(args: &[&str], session: &str) -> String {
        let file = format!("{FIXTURES}/{session}");
        let mut rest = args.to_vec();
        rest.extend(["--session", &file]);
        render(&rest, Some(Path::new(FIXTURES)), "/elsewhere")
    }

    #[test]
    fn prints_what_the_typescript_prints_for_the_fixture_session() {
        assert_eq!(
            stats(&[], "session.jsonl"),
            include_str!("../../../fixtures/lucid-cli/stats.txt")
        );
        assert_eq!(
            stats(&["--json"], "session.jsonl"),
            include_str!("../../../fixtures/lucid-cli/stats.json")
        );
        assert_eq!(
            stats(&["--budgets", "--json"], "session.jsonl"),
            include_str!("../../../fixtures/lucid-cli/stats_budgets.json")
        );
    }

    #[test]
    fn a_session_that_is_not_there_is_null_and_a_hint() {
        assert_eq!(
            stats(&["--json"], "missing.jsonl"),
            include_str!("../../../fixtures/lucid-cli/stats_none.json")
        );
        assert_eq!(
            stats(&[], "missing.jsonl"),
            "lucid: no omp session found yet (start one with `lucid`).\n"
        );
        assert_eq!(render(&["--json"], None, "/"), "{\"session\":null}\n");
    }

    #[test]
    fn an_empty_session_argument_is_no_session_argument() {
        // A home folder with one session: an empty `--session` shows it, as no `--session` does.
        let home = std::env::temp_dir().join(format!("lucid-cli-stats-{}", std::process::id()));
        let sessions = home.join(".omp/agent/sessions/project");
        std::fs::create_dir_all(&sessions).expect("sessions folder");
        std::fs::copy(
            format!("{FIXTURES}/session.jsonl"),
            sessions.join("1_a.jsonl"),
        )
        .expect("session");
        let newest = render(&["--json"], Some(&home), "/");
        assert!(newest.starts_with("{\"session\":{"), "{newest}");
        assert_eq!(
            render(&["--json", "--session", ""], Some(&home), "/"),
            newest
        );
        assert_eq!(render(&["--json", "--session"], Some(&home), "/"), newest);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn numbers_print_as_javascript_prints_them() {
        for (x, text) in [
            (0.0, "0"),
            (-0.0, "0"),
            (121_984.0, "121984"),
            (0.609_92, "0.60992"),
            (0.080_000_4, "0.0800004"),
            (0.000_001, "0.000001"),
            (4e-7, "4e-7"),
            (1.5e-7, "1.5e-7"),
            (1e21, "1e+21"),
            (123_456_789_012_345_680_000.0, "123456789012345680000"),
            (-2.5, "-2.5"),
        ] {
            assert_eq!(js_number(x), text);
        }
        let mut out = String::new();
        js_json(
            &json!({"a": [1, 2.0, 0.5, null, true], "b\n": "x\"y"}),
            &mut out,
        );
        assert_eq!(out, r#"{"a":[1,2,0.5,null,true],"b\n":"x\"y"}"#);
    }
}
