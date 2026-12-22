//! Differential check for `headed_browser_reveal`: runs the Rust port on every fixture input.
use std::cell::RefCell;
use std::collections::HashSet;

use lucid_relay_client::headed_browser_reveal::{
    HEADED_PROFILE_MARK, REVEAL_INTERVAL_MS, TopWindow, is_headed_omp_browser, windows_to_reveal,
};
use serde_json::{Value, json};

pub fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().unwrap();
        let input = &c["input"];
        let got = match f {
            "constants" => {
                json!({ "HEADED_PROFILE_MARK": HEADED_PROFILE_MARK, "REVEAL_INTERVAL_MS": REVEAL_INTERVAL_MS })
            }
            "isHeadedOmpBrowser" => json!(is_headed_omp_browser(input.as_str().unwrap())),
            "windowsToReveal" => {
                let windows: Vec<TopWindow> = input["windows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|w| TopWindow {
                        hwnd: w["hwnd"].as_u64().unwrap(),
                        pid: w["pid"].as_u64().unwrap() as u32,
                        visible: w["visible"].as_bool().unwrap(),
                        titled: w["titled"].as_bool().unwrap(),
                    })
                    .collect();
                let headed: Vec<u32> = input["headed"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| p.as_u64().unwrap() as u32)
                    .collect();
                let shown: HashSet<u64> = input["shown"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|h| h.as_u64().unwrap())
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
