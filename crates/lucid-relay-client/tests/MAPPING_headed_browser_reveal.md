# headed_browser_reveal mapping

Source: desktop/headed_browser_reveal.test.ts (3 tests) -> tests/ts_headed_browser_reveal.rs (3 tests). The third
test records `is_headed` calls through a `RefCell` closure.

Differential (diff/headed_browser_reveal.ts): constants 1, isHeadedOmpBrowser 16 (tab/newline/NBSP before
`--type=`, case, unicode), windowsToReveal 11 (output plus the pids asked, in order; u32-max-ish pid, hwnd > 2^32).
Not ported: HeadedBrowserRevealer (Windows FFI, timers).
Note: JS `\s` matches NBSP, Rust `char::is_whitespace` also does; the differential pins it.
