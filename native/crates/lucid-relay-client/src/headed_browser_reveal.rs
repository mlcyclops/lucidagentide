//! The pure parts of the headed-browser window reveal. The Win32 FFI revealer is not ported.

use std::collections::HashSet;

/// The profile directory omp gives its shared headed Chromium.
pub const HEADED_PROFILE_MARK: &str = "omp.browser.headed.profile";
pub const REVEAL_INTERVAL_MS: u64 = 1500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TopWindow {
    pub hwnd: u64,
    pub pid: u32,
    pub visible: bool,
    pub titled: bool,
}

/// The root process of omp's headed Chromium (helpers carry `--type=`).
pub fn is_headed_omp_browser(command_line: &str) -> bool {
    if !command_line.contains(HEADED_PROFILE_MARK) {
        return false;
    }
    // /(^|\s)--type=/
    let has_type = command_line.match_indices("--type=").any(|(i, _)| {
        command_line[..i]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace)
    });
    !has_type
}

/// The hidden, titled browser frames of headed omp Chromiums that have not been shown before.
pub fn windows_to_reveal(
    windows: &[TopWindow],
    is_headed: &dyn Fn(u32) -> bool,
    shown: &HashSet<u64>,
) -> Vec<u64> {
    windows
        .iter()
        .filter(|w| !w.visible && w.titled && !shown.contains(&w.hwnd) && is_headed(w.pid))
        .map(|w| w.hwnd)
        .collect()
}
