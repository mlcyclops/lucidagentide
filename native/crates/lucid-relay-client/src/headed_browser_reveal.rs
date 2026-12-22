//! The pure parts of the headed-browser window reveal. The Win32 FFI revealer is not ported.

use std::collections::HashSet;

/// The profile directory omp gives its shared headed Chromium.
pub const HEADED_PROFILE_MARK: &str = "omp.browser.headed.profile";
/// How often, in milliseconds, the revealer scans for hidden headed-browser windows.
pub const REVEAL_INTERVAL_MS: u64 = 1500;

/// One top-level window as the Win32 enumeration reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TopWindow {
    /// The window handle, widened to `u64`.
    pub hwnd: u64,
    /// The id of the process that owns the window.
    pub pid: u32,
    /// Whether `IsWindowVisible` reports the window as shown.
    pub visible: bool,
    /// Whether the window has a non-empty title (browser frames do, helper windows do not).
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
///
/// `is_headed` is only asked about candidate windows (hidden and titled), since it reads a command line.
#[expect(
    clippy::implicit_hasher,
    reason = "signature fixed by tests/API.md: shown is a plain HashSet<u64>"
)]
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
