// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_design::doc::{Actor, apply_ops, create_doc, validate_doc, validate_ops};
use lucid_design::types::DesignOp;
use serde_json::{Value, json};

fn text(v: &impl serde::Serialize) -> String {
    serde_json::to_string(v).unwrap()
}

/// `raw` with the field at `path` set to `value`, or removed.
fn mutate(raw: &Value, path: &[Value], value: Option<&Value>) -> Value {
    let mut copy = raw.clone();
    let (last, parents) = path.split_last().unwrap();
    let mut o = &mut copy;
    for k in parents {
        o = match k.as_str() {
            Some(k) => &mut o[k],
            None => &mut o[usize::try_from(k.as_u64().unwrap()).unwrap()],
        };
    }
    match (o, last.as_str(), value) {
        (Value::Object(o), Some(k), Some(v)) => {
            o.insert(k.to_owned(), v.clone());
        }
        (Value::Object(o), Some(k), None) => {
            o.shift_remove(k);
        }
        (Value::Array(a), None, v) => {
            let i = usize::try_from(last.as_u64().unwrap()).unwrap();
            match v {
                Some(v) => a[i] = v.clone(),
                None => {
                    a.remove(i);
                }
            }
        }
        _ => panic!("bad path {path:?}"),
    }
    copy
}

/// The fixture's `{error}`, `{same}` or `{json}` for `raw`.
fn check(raw: &Value, want: &Value, label: &str) {
    match validate_doc(raw) {
        Err(e) => assert_eq!(want["error"], e.to_string(), "{label}"),
        Ok(doc) => {
            let got = serde_json::to_value(&doc).unwrap();
            if want["same"] == true {
                assert_eq!(&got, raw, "{label}");
            } else {
                let want = want["json"].as_str().unwrap_or_else(|| {
                    panic!("{label}: TypeScript refused with {}", want["error"])
                });
                assert_eq!(got, serde_json::from_str::<Value>(want).unwrap(), "{label}");
            }
        }
    }
}

pub(crate) fn run(f: &Value) {
    let rich = &f["rich"];
    // Byte for byte: the same keys in the same order with the same number spellings.
    assert_eq!(
        text(&validate_doc(rich).unwrap()),
        f["base"]["json"].as_str().unwrap(),
        "the document JSON"
    );

    let mutations = f["mutations"].as_array().unwrap();
    assert!(mutations.len() > 600, "{}", mutations.len());
    for case in mutations {
        let path = case["path"].as_array().unwrap();
        let raw = mutate(rich, path, case.get("value"));
        check(&raw, case, &format!("{path:?} = {:?}", case.get("value")));
    }

    for case in f["ops"].as_array().unwrap() {
        let input = &case["input"];
        match validate_ops(input) {
            Err(e) => assert_eq!(case["output"]["error"], e.to_string(), "{input}"),
            Ok(ops) => assert_eq!(case["output"]["json"], text(&ops), "{input}"),
        }
    }

    for case in f["apply"].as_array().unwrap() {
        let doc = validate_doc(&case["raw"]).unwrap();
        let actor = if case["actor"] == "agent" {
            Actor::Agent
        } else {
            Actor::User
        };
        let r = apply_ops(&doc, case["ops"].as_array().unwrap(), actor);
        let requests: Vec<_> = r.requests.into_iter().map(DesignOp::Request).collect();
        let mut got = text(
            &json!({"doc": r.doc, "applied": r.applied, "errors": r.errors, "requests": requests}),
        );
        // New group ids are random: each becomes "@<name>", as in the script.
        for (id, l) in r
            .doc
            .layers
            .iter()
            .filter(|(id, _)| id.starts_with("group_"))
        {
            got = got.replace(id.as_str(), &format!("@{}", l.name));
        }
        let want: Value = serde_json::from_str(case["output"].as_str().unwrap()).unwrap();
        let got: Value = serde_json::from_str(&got).unwrap();
        assert_eq!(got, want, "{actor:?} {}", case["ops"]);
    }

    for case in f["create"].as_array().unwrap() {
        let size = |k: &str| u32::try_from(case[k].as_u64().unwrap()).unwrap();
        let made = create_doc(
            case["name"].as_str().unwrap(),
            size("width"),
            size("height"),
            case["background"].as_str(),
        );
        match made {
            Err(e) => assert_eq!(case["error"], e.to_string(), "{case}"),
            Ok(mut doc) => {
                "@".clone_into(&mut doc.id);
                assert_eq!(case["json"], text(&doc), "{case}");
            }
        }
    }
}
