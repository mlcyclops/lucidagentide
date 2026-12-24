// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The functions of Electron's preload (`desktop/preload.ts`) that the old window may call here, and nothing else. A
//! name that is not in [`NAMES`] does not exist for the page, which then does what it does in a browser.

use lucid_shell::os::dialogs::{
    Dialogs as _, FilePick, FolderPick, RfdDialogs, SaveOutcome, save_text_file,
};
use lucid_shell::os::opener::{self, SystemOpener};
use lucid_ui::old_window::Reply;
use serde_json::{Value, json};

/// Every function the page gets, by its name in `window.lucid`.
pub(crate) const NAMES: [&str; 6] = [
    "openExternal",
    "pickFile",
    "pickFolder",
    "revealPath",
    "saveTextFile",
    "showInFolder",
];

/// Answers `name` with `arg`. A dialog and the system's programs run on a thread of their own, as the window keeps
/// drawing.
pub(crate) fn answer(name: &str, arg: Value, reply: Reply) {
    let Some(name) = NAMES.into_iter().find(|n| *n == name) else {
        return reply(Value::Null);
    };
    std::thread::spawn(move || reply(run(name, &arg)));
}

fn run(name: &str, arg: &Value) -> Value {
    let text = arg.as_str().unwrap_or_default();
    let path =
        |p: Option<std::path::PathBuf>| p.map_or(Value::Null, |p| p.display().to_string().into());
    match name {
        "openExternal" => opener::open_external_http(text, &SystemOpener).into(),
        "revealPath" => opener::reveal_path(text, &SystemOpener).into(),
        "showInFolder" => opener::show_in_folder(text, &SystemOpener).into(),
        "pickFile" => path(RfdDialogs.pick_file(&FilePick::from_renderer(arg))),
        "pickFolder" => path(RfdDialogs.pick_folder(&FolderPick::from_renderer(arg))),
        "saveTextFile" => match save_text_file(&RfdDialogs, arg) {
            SaveOutcome::Saved(p) => path(Some(p)),
            SaveOutcome::Error(e) => json!({ "error": e }),
            _ => Value::Null,
        },
        _ => Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    fn asked(name: &str, arg: Value) -> Value {
        let (tx, rx) = mpsc::channel();
        answer(name, arg, Box::new(move |v| tx.send(v).expect("heard")));
        rx.recv_timeout(Duration::from_secs(5)).expect("an answer")
    }

    #[test]
    fn a_name_that_is_not_listed_does_nothing() {
        for name in ["credList", "kgDeviceUnlock", "relaunch", "openexternal", ""] {
            assert_eq!(asked(name, "x".into()), Value::Null, "{name}");
        }
    }

    #[test]
    fn only_web_addresses_leave_the_app() {
        for url in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://user@x/",
            "",
        ] {
            assert_eq!(
                asked("openExternal", url.into()),
                Value::Bool(false),
                "{url}"
            );
        }
        assert_eq!(asked("openExternal", Value::Null), Value::Bool(false));
        assert_eq!(asked("revealPath", json!({ "a": 1 })), Value::Bool(false));
    }
}
