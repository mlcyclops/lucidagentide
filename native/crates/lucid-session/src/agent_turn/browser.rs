// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a call of omp's browser does (port of `desktop/browser_permission.ts`). omp sends one structured action per
//! request. The name of a tab is no destination.

use lucid_policy::egress_policy::is_local_file_target;
use lucid_policy::lockdown_route::http_host;
use serde_json::{Map, Value};

use crate::util::js_trim;

/// The browsers omp starts itself.
const MANAGED: [&str; 6] = ["auto", "own", "chromium", "webkit", "relay", "tern"];
const CAPTURE_OPTIONS: [&str; 8] = [
    "selector",
    "fullPage",
    "silent",
    "annotate",
    "format",
    "quality",
    "ifChanged",
    "threshold",
];
const TAB_READS: [&str; 5] = ["url", "title", "observe", "ariaSnapshot", "screenshot"];

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Browser<'a> {
    /// It visits a site. `confirm`: it does more, which leave to visit the site does not cover.
    Site { url: &'a str, confirm: bool },
    /// It looks at a tab.
    Inspect,
    /// It acts, or nobody can tell.
    Operation,
}

fn destination(value: Option<&Value>) -> Option<&str> {
    let text = value?.as_str()?;
    (http_host(Some(text)).is_some() || is_local_file_target(text)).then(|| js_trim(text))
}

pub(super) fn action(arguments: Option<&Value>) -> Browser<'_> {
    let Some(arguments) = arguments.and_then(Value::as_object) else {
        return Browser::Operation;
    };
    match arguments.get("action").and_then(Value::as_str) {
        Some("open") => {
            // Leave for a page is no leave to start a program, take over another tab or run a script first.
            let app = arguments.get("app");
            let foreign =
                app.is_some_and(|app| !app.as_str().is_some_and(|a| MANAGED.contains(&a)));
            let more = ["target", "argv", "init_scripts", "downloads"];
            let confirm = foreign
                || more.iter().any(|key| arguments.contains_key(*key))
                || arguments.get("insecure") == Some(&Value::Bool(true));
            destination(arguments.get("url"))
                .map_or(Browser::Operation, |url| Browser::Site { url, confirm })
        }
        Some("tabs") => Browser::Inspect,
        Some("call") => step(arguments).unwrap_or(Browser::Operation),
        _ => Browser::Operation,
    }
}

/// None: it acts, or nobody can tell.
fn step(arguments: &Map<String, Value>) -> Option<Browser<'_>> {
    let [step] = arguments.get("chain")?.as_array()?.as_slice() else {
        return None;
    };
    let method = step.get("method")?.as_str()?;
    let args = step.get("args")?.as_array()?;
    if method == "goto" {
        let url = destination(args.first())?;
        return Some(Browser::Site {
            url,
            confirm: false,
        });
    }
    if !TAB_READS.contains(&method) {
        return None;
    }
    let only_captures = |options: &Value| {
        let mut keys = options.as_object().into_iter().flat_map(Map::keys);
        options.is_object() && keys.all(|key| CAPTURE_OPTIONS.contains(&key.as_str()))
    };
    let looks = match args.as_slice() {
        [] => true,
        [options] => method == "screenshot" && only_captures(options),
        _ => false,
    };
    looks.then_some(Browser::Inspect)
}
