//! Differential check for `headed_browser_reveal`: runs the Rust port on every fixture input.
use std::cell::RefCell;
use std::collections::HashSet;

use lucid_relay_client::headed_browser_reveal::{
    HEADED_PROFILE_MARK, REVEAL_INTERVAL_MS, TopWindow, is_headed_omp_browser, windows_to_reveal,
};
use serde_json::{Value, json};

/// A fixture pid; every fixture pid fits `u32` (Win32 process ids are `DWORD`).
fn pid(v: &Value) -> u32 {
    let n = v.as_u64().expect("pid is a u64");
    u32::try_from(n).unwrap_or_else(|_| panic!("pid {n} exceeds u32"))
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().expect("case.fn is a string");
        let input = &c["input"];
        let got = match f {
            "constants" => {
                json!({ "HEADED_PROFILE_MARK": HEADED_PROFILE_MARK, "REVEAL_INTERVAL_MS": REVEAL_INTERVAL_MS })
            }
            "isHeadedOmpBrowser" => json!(is_headed_omp_browser(
                input
                    .as_str()
                    .expect("isHeadedOmpBrowser input is a string")
            )),
            "windowsToReveal" => {
                let windows: Vec<TopWindow> = input["windows"]
                    .as_array()
                    .expect("windows is an array")
                    .iter()
                    .map(|w| TopWindow {
                        hwnd: w["hwnd"].as_u64().expect("hwnd is a u64"),
                        pid: pid(&w["pid"]),
                        visible: w["visible"].as_bool().expect("visible is a bool"),
                        titled: w["titled"].as_bool().expect("titled is a bool"),
                    })
                    .collect();
                let headed: Vec<u32> = input["headed"]
                    .as_array()
                    .expect("headed is an array")
                    .iter()
                    .map(pid)
                    .collect();
                let shown: HashSet<u64> = input["shown"]
                    .as_array()
                    .expect("shown is an array")
                    .iter()
                    .map(|h| h.as_u64().expect("shown hwnd is a u64"))
                    .collect();
                let asked = RefCell::new(Vec::new());
                let is_headed = |pid: u32| {
                    asked.borrow_mut().push(pid);
                    headed.contains(&pid)
                };
                let hwnds = windows_to_reveal(&windows, &is_headed, &shown);
                json!({ "hwnds": hwnds, "asked": asked.into_inner() })
            }
            other => panic!("headed_browser_reveal case {i}: unknown fn {other}"),
        };
        assert_eq!(
            got, c["output"],
            "headed_browser_reveal {f} case {i} input {input}"
        );
    }
}
