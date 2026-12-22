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
    fs::create_dir_all(&root).expect("create temp root");
    root
}

fn scenario(s: &Value) -> Value {
    let root = temp_root();
    let root_str = root.to_str().expect("temp dir path is UTF-8").to_string();
    let resources = root.join("resources");
    let exe = resources.join("repo").join("bin").join("lucid.exe");
    let local = root.join("local");
    if s["exe"].as_bool().expect("scenario.exe is a bool") {
        fs::create_dir_all(resources.join("repo").join("bin")).expect("create bin dir");
        fs::write(resources.join("repo").join("bin").join("lucid.exe"), "MZ")
            .expect("write lucid.exe");
    }
    let dir = local.join("Microsoft").join("WindowsApps");
    let file = dir.join("lucid.cmd");
    match s["setup"].as_str().expect("scenario.setup is a string") {
        "none" => {}
        "file" => {
            fs::create_dir_all(&dir).expect("create WindowsApps dir");
            // Same separator mapping as below, in reverse: on Windows the port joins with `\`.
            fs::write(
                &file,
                s["existing"]
                    .as_str()
                    .expect("scenario.existing is a string")
                    .replace(
                        "<ROOT>/resources/repo/bin/lucid.exe",
                        exe.to_str().expect("exe path is UTF-8"),
                    )
                    .replace("<ROOT>", &root_str),
            )
            .expect("write existing lucid.cmd");
        }
        "msAsFile" => {
            fs::create_dir_all(&local).expect("create local dir");
            fs::write(local.join("Microsoft"), "not a dir").expect("write Microsoft file");
        }
        "cmdAsDir" => fs::create_dir_all(&file).expect("create lucid.cmd dir"),
        other => panic!("unknown setup {other}"),
    }
    let outcome = install_cli_forwarder(&local, &resources);
    let content = fs::read_to_string(&file)
        .ok()
        // The fixture was recorded with POSIX separators; Path::join writes `\` on Windows.
        .map(|t| {
            t.replace(
                exe.to_str().expect("exe path is UTF-8"),
                "<ROOT>/resources/repo/bin/lucid.exe",
            )
            .replace(&root_str, "<ROOT>")
        });
    let _ = fs::remove_dir_all(&root);
    json!({ "outcome": outcome.as_str(), "content": content })
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().expect("case.fn is a string");
        let input = &c["input"];
        let got = match f {
            "FORWARDER_MARKER" => json!(FORWARDER_MARKER),
            "forwarderScript" => json!(forwarder_script(
                input.as_str().expect("forwarderScript input is a string")
            )),
            "forwarderAction" => {
                let a = forwarder_action(
                    input["existing"].as_str(),
                    input["wanted"]
                        .as_str()
                        .expect("forwarderAction wanted is a string"),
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
