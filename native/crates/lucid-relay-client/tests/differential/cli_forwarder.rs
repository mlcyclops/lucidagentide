//! Differential check for `cli_forwarder`: runs the Rust port on every fixture input.
//! `installCliForwarder` cases replay the TS scenario in a fresh temp dir; `<ROOT>` stands for that dir.
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use lucid_relay_client::cli_forwarder::{
    FORWARDER_MARKER, ForwarderAction, forwarder_action, forwarder_script, install_cli_forwarder,
};
use serde_json::{Value, json};

static SEQ: AtomicUsize = AtomicUsize::new(0);

fn temp_root() -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let root = std::env::temp_dir().join(format!("lucid-fwd-rs-diff-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn scenario(s: &Value) -> Value {
    let root = temp_root();
    let root_str = root.to_str().unwrap().to_string();
    let resources = root.join("resources");
    let local = root.join("local");
    if s["exe"].as_bool().unwrap() {
        fs::create_dir_all(resources.join("repo").join("bin")).unwrap();
        fs::write(resources.join("repo").join("bin").join("lucid.exe"), "MZ").unwrap();
    }
    let dir = local.join("Microsoft").join("WindowsApps");
    let file = dir.join("lucid.cmd");
    match s["setup"].as_str().unwrap() {
        "none" => {}
        "file" => {
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                &file,
                s["existing"].as_str().unwrap().replace("<ROOT>", &root_str),
            )
            .unwrap();
        }
        "msAsFile" => {
            fs::create_dir_all(&local).unwrap();
            fs::write(local.join("Microsoft"), "not a dir").unwrap();
        }
        "cmdAsDir" => fs::create_dir_all(&file).unwrap(),
        other => panic!("unknown setup {other}"),
    }
    let outcome = install_cli_forwarder(&local, &resources);
    let content = fs::read_to_string(&file)
        .ok()
        .map(|t| t.replace(&root_str, "<ROOT>"));
    let _ = fs::remove_dir_all(&root);
    json!({ "outcome": outcome.as_str(), "content": content })
}

pub fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().unwrap();
        let input = &c["input"];
        let got = match f {
            "FORWARDER_MARKER" => json!(FORWARDER_MARKER),
            "forwarderScript" => json!(forwarder_script(input.as_str().unwrap())),
            "forwarderAction" => {
                let a = forwarder_action(
                    input["existing"].as_str(),
                    input["wanted"].as_str().unwrap(),
                );
                json!(match a {
                    ForwarderAction::Write => "write",
                    ForwarderAction::Current => "current",
                    ForwarderAction::Foreign => "foreign",
                })
            }
            "installCliForwarder" => scenario(input),
            other => panic!("cli_forwarder case {i}: unknown fn {other}"),
        };
        assert_eq!(got, c["output"], "cli_forwarder {f} case {i} input {input}");
    }
}
