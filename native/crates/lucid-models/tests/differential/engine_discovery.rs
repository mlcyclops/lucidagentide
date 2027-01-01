// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential cases from `diff/cases_engine_discovery.ts`. The recorded paths are POSIX.
use std::path::Path;

use lucid_models::engine_discovery::*;
use serde_json::{Value, json};

fn each<'a>(fx: &'a Value, f: &str) -> impl Iterator<Item = &'a Value> {
    fx[f].as_array().expect("cases").iter()
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().expect("text").to_owned()
}

fn record(v: &Value) -> EngineNonceRecord {
    let number = |k: &str| v[k].as_f64().expect("number");
    EngineNonceRecord {
        pid: format!("{:.0}", number("pid")).parse().expect("pid"),
        port: format!("{:.0}", number("port")).parse().expect("port"),
        nonce: text(v, "nonce"),
        version: text(v, "version"),
        flavor: text(v, "flavor"),
        started_at: text(v, "startedAt"),
    }
}

fn record_json(r: &EngineNonceRecord) -> Value {
    json!({
        "v": 1, "pid": r.pid, "port": r.port, "nonce": r.nonce, "version": r.version,
        "flavor": r.flavor, "startedAt": r.started_at,
    })
}

fn discovery_json(d: &EngineDiscovery) -> Value {
    let mut v = record_json(&d.record);
    v["token"] = json!(d.token);
    v
}

pub(crate) fn run(fx: &Value) {
    for c in each(fx, "parse_discovery") {
        let got = parse_discovery(c["in"].as_str().expect("raw"));
        assert_eq!(
            json!(got.map(|d| discovery_json(&d))),
            c["out"],
            "parse_discovery {}",
            c["in"]
        );
    }
    for c in each(fx, "parse_nonce_record") {
        let got = parse_nonce_record(c["in"].as_str().expect("raw"));
        assert_eq!(
            json!(got.map(|r| record_json(&r))),
            c["out"],
            "parse_nonce_record {}",
            c["in"]
        );
    }
    let dir = std::env::temp_dir().join(format!("lucid-diff-disc-{}", std::process::id()));
    std::fs::create_dir(&dir).expect("temp dir");
    for c in each(fx, "resolve_nonce_group") {
        let file = dir.join("group");
        std::fs::write(&file, text(&c["in"], "groups")).expect("write");
        let got = match resolve_nonce_group(c["in"]["spec"].as_str(), &file) {
            Ok(gid) => json!({ "gid": gid }),
            Err(e) => json!({
                "error": e.to_string().replace(&file.display().to_string(), "<groupFile>"),
            }),
        };
        assert_eq!(got, c["out"], "resolve_nonce_group {}", c["in"]["spec"]);
    }
    for c in each(fx, "dirs") {
        let env = |k: &str| c["in"]["env"].get(k).and_then(Value::as_str);
        let home = Path::new(c["in"]["home"].as_str().expect("home"));
        let token_dir = discovery_dir(env("LUCID_DATA_ROOT"), home);
        let nonce = nonce_dir(
            env("LUCID_DISCOVERY_NONCE_DIR"),
            env("LUCID_DATA_ROOT"),
            home,
        );
        let got = json!({
            "dataDir": data_dir(env("LUCID_DATA_ROOT"), home),
            "filesDir": engine_files_dir(home),
            "discoveryDir": token_dir,
            "nonceDir": nonce,
            "discoveryPath": discovery_path(&token_dir, 5319),
            "noncePath": nonce_path(&nonce, 5320),
        });
        assert_eq!(got, c["out"], "dirs {}", c["in"]);
    }
    for c in each(fx, "data_dir_key") {
        let got = data_dir_key(&text(&c["in"], "realDir"), &text(&c["in"], "platform"));
        assert_eq!(json!(got), c["out"], "data_dir_key {}", c["in"]);
    }
    #[cfg(unix)]
    for c in each(fx, "through_a_link") {
        let (real, link) = (dir.join("data"), dir.join("link"));
        std::fs::create_dir(&real).expect("folder");
        std::os::unix::fs::symlink(&real, &link).expect("link");
        let home = Path::new("/nowhere/home");
        let of = |p: &Path| discovery_dir(p.to_str(), home);
        let real_path = std::fs::canonicalize(&real).expect("real path");
        let platform = if cfg!(target_os = "macos") {
            "darwin"
        } else {
            "linux"
        };
        let key = data_dir_key(real_path.to_str().expect("UTF-8"), platform);
        let got = json!({
            "asTheFolderItself": of(&link) == of(&real),
            "namedByTheRealPath": of(&link) == engine_files_dir(home).join(key),
        });
        assert_eq!(got, c["out"], "through_a_link");
    }
    for c in each(fx, "written") {
        let d = EngineDiscovery {
            record: record(&c["in"]),
            token: text(&c["in"], "token"),
        };
        let (token, nonce) = (dir.join("t.json"), dir.join("n.json"));
        write_discovery(&token, &d).expect("write");
        write_nonce_record(&nonce, &d.record, None).expect("write");
        let read = |p: &Path| std::fs::read_to_string(p).expect("read");
        let got = json!({ "token": read(&token), "nonce": read(&nonce) });
        assert_eq!(got, c["out"], "written {}", c["in"]);
    }
    std::fs::remove_dir_all(dir).expect("cleanup");
}
