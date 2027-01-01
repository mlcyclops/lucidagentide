//! Port of `desktop/headed_browser_reveal.test.ts` (pure helpers only; the Windows FFI revealer is not ported).
use std::cell::RefCell;
use std::collections::HashSet;

use lucid_relay_client::headed_browser_reveal::{
    TopWindow, is_headed_omp_browser, windows_to_reveal,
};

const PROFILE: &str = "--user-data-dir=C:\\Users\\u\\.omp\\run\\daemons\\3ceb7907897e7b63\\omp.browser.headed.profile";

#[test]
fn ts_headed_browser_reveal_only_the_root_process_of_omp_s_headed_chromium_matches_not_its_helpers_not_the_headless_one()
 {
    assert!(is_headed_omp_browser(&format!(
        "\"C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe\" --no-first-run {PROFILE} about:blank --no-startup-window --remote-debugging-port=0"
    )));
    assert!(!is_headed_omp_browser(&format!(
        "chrome.exe --type=renderer {PROFILE}"
    )));
    assert!(!is_headed_omp_browser(
        "chrome.exe --user-data-dir=C:\\Users\\u\\.omp\\run\\daemons\\x\\omp.browser.headless.profile --headless=new"
    ));
    assert!(!is_headed_omp_browser(
        "\"C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe\" --restore-last-session"
    ));
    assert!(!is_headed_omp_browser(""));
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "test builder mirrors the TS fixture helper w(hwnd, pid, visible, titled)"
)]
fn w(hwnd: u64, pid: u32, visible: bool, titled: bool) -> TopWindow {
    TopWindow {
        hwnd,
        pid,
        visible,
        titled,
    }
}

#[test]
fn ts_headed_browser_reveal_reveal_a_hidden_titled_frame_of_a_headed_omp_browser_once_visible_untitled_or_foreign_frames_never()
 {
    let headed = |pid: u32| pid == 7;
    let windows = [
        w(1, 7, false, true),
        w(2, 7, true, true),
        w(3, 7, false, false),
        w(4, 9, false, true),
    ];
    assert_eq!(
        windows_to_reveal(&windows, &headed, &HashSet::new()),
        vec![1]
    );
    // shown once: a window Chrome hides later stays hidden
    assert_eq!(
        windows_to_reveal(&windows, &headed, &HashSet::from([1])),
        Vec::<u64>::new()
    );
}

#[test]
fn ts_headed_browser_reveal_command_lines_are_read_only_for_candidate_windows_hidden_and_titled() {
    let asked = RefCell::new(Vec::new());
    let headed = |pid: u32| {
        asked.borrow_mut().push(pid);
        false
    };
    windows_to_reveal(
        &[
            w(1, 1, true, true),
            w(2, 2, false, false),
            w(3, 3, false, true),
        ],
        &headed,
        &HashSet::new(),
    );
    assert_eq!(asked.into_inner(), vec![3]);
}
