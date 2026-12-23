// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_openfilm (see tests/differential.rs).
use std::collections::BTreeMap;
use std::ffi::OsString;

use lucid_media::creator_openfilm::*;
use serde_json::{Value, json};

use super::creator_hyperframes::strings;

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["creator_openfilm"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key} is text in {v}"))
}

fn answer<T>(result: Result<T, String>, key: &str, ok: impl FnOnce(T) -> Value) -> Value {
    match result {
        Ok(value) => json!({"ok": true, key: ok(value)}),
        Err(error) => json!({"ok": false, "error": error}),
    }
}

fn look(input: &Value) -> Result<OpenfilmLookPlan, String> {
    let prefix = strings(&input["prefixArgs"]);
    let roots = strings(&input["roots"]);
    plan_openfilm_look(&OpenfilmLookPlanInput {
        declared: OpenfilmDeclared {
            exe: text(input, "exe"),
            prefix_args: &prefix,
        },
        project_dir: text(input, "projectDir"),
        at: input["at"].as_f64(),
        range: input["range"]
            .as_array()
            .map(|r| (r[0].as_f64().expect("a"), r[1].as_f64().expect("b"))),
        count: input["count"].as_f64(),
        roots: &roots,
    })
}

fn render(input: &Value) -> Result<OpenfilmRenderPlan, String> {
    let prefix = strings(&input["prefixArgs"]);
    plan_openfilm_render(&OpenfilmRenderPlanInput {
        declared: OpenfilmDeclared {
            exe: text(input, "exe"),
            prefix_args: &prefix,
        },
        project_dir: text(input, "projectDir"),
        out_path: text(input, "outPath"),
        format: input["format"].as_str(),
        fps: input["fps"].as_f64(),
        four_k: input["fourK"] == true,
        blur: input["blur"] == true,
        roots: &[],
    })
}

pub(super) fn run(f: &Value) {
    for case in cases(f, "look") {
        let got = answer(
            look(&case["input"]),
            "plan",
            |p| json!({"kind": "look", "argv": p.argv, "projectDir": p.project_dir}),
        );
        assert_eq!(got, case["output"], "look {}", case["input"]);
    }
    for case in cases(f, "render") {
        let got = answer(render(&case["input"]), "plan", |p| {
            json!({"kind": "render", "argv": p.argv, "projectDir": p.project_dir,
                "outPath": p.out_path, "format": p.format, "mime": p.mime()})
        });
        assert_eq!(got, case["output"], "render {}", case["input"]);
    }
    for case in cases(f, "version") {
        let input = &case["input"];
        let prefix = strings(&input["prefixArgs"]);
        let declared = OpenfilmDeclared {
            exe: text(input, "exe"),
            prefix_args: &prefix,
        };
        let got = answer(openfilm_version_argv(&declared), "argv", |a| json!(a));
        assert_eq!(got, case["output"], "version {input}");
    }
    for case in cases(f, "look_out") {
        let input = &case["input"];
        let got = parse_openfilm_look(text(input, "stdout"), input["code"].as_i64(), "/p/film");
        assert_eq!(json!(got), case["output"], "parse {input}");
    }
    for case in cases(f, "refs") {
        let (name, body) = (text(&case["input"], "name"), text(&case["input"], "text"));
        let got = json!({"refs": find_openfilm_external_refs(name, body), "literals": find_url_literals(body)});
        assert_eq!(got, case["output"], "refs {name} {body}");
    }
    for case in cases(f, "sheet") {
        let path = case["input"].as_str().expect("a path");
        assert_eq!(
            json!(is_look_sheet_path("/p/film", path)),
            case["output"],
            "sheet {path}"
        );
    }
    for case in cases(f, "env") {
        let base: Vec<(OsString, OsString)> = case["input"]["base"]
            .as_object()
            .expect("an env")
            .iter()
            .map(|(k, v)| (k.into(), v.as_str().expect("a string").into()))
            .collect();
        let got: BTreeMap<&str, String> =
            openfilm_env(&base, "/l/home", case["input"]["locked"] == true)
                .into_iter()
                .map(|(k, v)| (k, v.into_string().expect("utf-8")))
                .collect();
        assert_eq!(json!(got), case["output"], "env");
    }
}
