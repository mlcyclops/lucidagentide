// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/console_host.ts` (P-BROWSER.4, ADR-0415): on Windows the engine owns a HIDDEN console
//! so the omp children it spawns can share it, because omp decides how it spawns its own children from
//! whether it has a console window. Without one, omp's shared headed Chromium inherited `SW_HIDE` and came
//! up as a white rectangle with no frame or close button.
//!
//! At boot the engine gives itself a console window when it has none (`FreeConsole` drops the windowless
//! one `CREATE_NO_WINDOW` attached; `AllocConsole` makes one that honours the engine's `SW_HIDE`, and it
//! is hidden again if it shows anyway), and each omp spawn leaves `CREATE_NO_WINDOW` off while that window
//! exists. Only Windows does anything here; a run whose stdio is a terminal is never detached from it.

/// The engine's console after [`ensure_hidden_console`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleHostState {
    /// A console window exists, inherited or allocated, so children can inherit one.
    pub window: bool,
    /// This call allocated it.
    pub allocated: bool,
    /// It is hidden; false only if hiding failed.
    pub hidden: bool,
    /// Why no window exists, when `window` is false.
    pub reason: Option<String>,
}

/// What the decisions need to know about this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConsoleEvidence {
    /// The platform is Windows.
    pub windows: bool,
    /// A console window exists.
    pub console_window: bool,
    /// Stdin, stdout or stderr is a terminal. Only [`should_allocate_console`] reads it.
    pub stdio_is_terminal: bool,
}

/// TS `windowsHide` for an omp child. On Windows, hide (`CREATE_NO_WINDOW`) only when there is no console
/// window to share, omp's own rule for its children. Elsewhere the flag does nothing and stays true.
pub fn agent_spawn_windows_hide(e: ConsoleEvidence) -> bool {
    !(e.windows && e.console_window)
}

/// Whether the engine should allocate a console: on Windows, when it has none, and never when its stdio is
/// a terminal (`FreeConsole` would cut it off from the terminal it prints to).
pub fn should_allocate_console(e: ConsoleEvidence) -> bool {
    e.windows && !e.console_window && !e.stdio_is_terminal
}

/// The console calls [`ensure_with`] makes.
#[cfg(any(windows, test))]
trait Console {
    type Window: Copy;
    fn window(&self) -> Option<Self::Window>;
    fn free(&self);
    /// # Errors
    /// The Windows error code.
    fn alloc(&self) -> Result<(), i32>;
    fn visible(&self, window: Self::Window) -> bool;
    fn hide(&self, window: Self::Window);
}

/// Hides `window` if it shows. True when it is hidden afterwards.
#[cfg(any(windows, test))]
fn hide_if_shown<C: Console>(console: &C, window: C::Window) -> bool {
    if !console.visible(window) {
        return true;
    }
    console.hide(window);
    !console.visible(window)
}

#[cfg(any(windows, test))]
fn ensure_with<C: Console>(console: &C, evidence: ConsoleEvidence) -> ConsoleHostState {
    let none = |allocated, reason: &str| ConsoleHostState {
        window: false,
        allocated,
        hidden: true,
        reason: Some(reason.to_owned()),
    };
    let have = |allocated, window| ConsoleHostState {
        window: true,
        allocated,
        hidden: hide_if_shown(console, window),
        reason: None,
    };
    if let Some(window) = console.window() {
        return have(false, window);
    }
    if !should_allocate_console(evidence) {
        return none(false, "stdio is a terminal");
    }
    // CREATE_NO_WINDOW leaves a windowless console attached, and AllocConsole refuses while any console is
    // attached: detach it first. Stdio are pipes to the parent and stay.
    console.free();
    if let Err(code) = console.alloc() {
        return none(false, &format!("AllocConsole failed (err={code})"));
    }
    match console.window() {
        Some(window) => have(true, window),
        None => none(true, "AllocConsole made no window"),
    }
}

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;

    /// An `HWND`; only compared with null and handed back to user32.
    type Hwnd = *mut c_void;

    const SW_HIDE: i32 = 0;

    // None of these takes memory from the caller: a stale window handle only makes user32 answer no.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        safe fn GetConsoleWindow() -> Hwnd;
        safe fn AllocConsole() -> i32;
        safe fn FreeConsole() -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        safe fn IsWindowVisible(window: Hwnd) -> i32;
        safe fn ShowWindow(window: Hwnd, show: i32) -> i32;
    }

    pub(super) struct Win32;

    impl super::Console for Win32 {
        type Window = Hwnd;

        fn window(&self) -> Option<Hwnd> {
            let window = GetConsoleWindow();
            (!window.is_null()).then_some(window)
        }

        fn free(&self) {
            // No console attached is the state wanted, so a failure changes nothing.
            let _ = FreeConsole();
        }

        fn alloc(&self) -> Result<(), i32> {
            if AllocConsole() != 0 {
                return Ok(());
            }
            Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
        }

        fn visible(&self, window: Hwnd) -> bool {
            IsWindowVisible(window) != 0
        }

        fn hide(&self, window: Hwnd) {
            // The return value is the previous visibility; `visible` is asked again.
            let _ = ShowWindow(window, SW_HIDE);
        }
    }
}

/// True when this process has a console window; false off Windows.
pub fn has_console_window() -> bool {
    #[cfg(windows)]
    {
        Console::window(&win32::Win32).is_some()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// The `windowsHide` of every omp child spawn, from this process's console as it is now.
pub fn omp_windows_hide() -> bool {
    agent_spawn_windows_hide(ConsoleEvidence {
        windows: cfg!(windows),
        console_window: has_console_window(),
        stdio_is_terminal: false,
    })
}

/// Gives this process a hidden console window when it has none. Idempotent; every failure is in the
/// returned state, for the boot log.
pub fn ensure_hidden_console() -> ConsoleHostState {
    #[cfg(windows)]
    {
        use std::io::IsTerminal as _;
        let evidence = ConsoleEvidence {
            windows: true,
            console_window: false,
            stdio_is_terminal: std::io::stdin().is_terminal()
                || std::io::stdout().is_terminal()
                || std::io::stderr().is_terminal(),
        };
        ensure_with(&win32::Win32, evidence)
    }
    #[cfg(not(windows))]
    {
        ConsoleHostState {
            window: false,
            allocated: false,
            hidden: true,
            reason: Some("not windows".to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    /// A console whose window appears on `alloc` when `makes_window`.
    #[derive(Default)]
    struct Fake {
        window: Cell<bool>,
        shown: Cell<bool>,
        stuck_shown: bool,
        alloc_error: Option<i32>,
        makes_window: bool,
        calls: RefCell<Vec<&'static str>>,
    }

    impl Console for Fake {
        type Window = ();

        fn window(&self) -> Option<()> {
            self.window.get().then_some(())
        }

        fn free(&self) {
            self.calls.borrow_mut().push("free");
        }

        fn alloc(&self) -> Result<(), i32> {
            self.calls.borrow_mut().push("alloc");
            if let Some(code) = self.alloc_error {
                return Err(code);
            }
            self.window.set(self.makes_window);
            Ok(())
        }

        fn visible(&self, (): ()) -> bool {
            self.shown.get()
        }

        fn hide(&self, (): ()) {
            self.calls.borrow_mut().push("hide");
            self.shown.set(self.stuck_shown);
        }
    }

    const PIPED: ConsoleEvidence = ConsoleEvidence {
        windows: true,
        console_window: false,
        stdio_is_terminal: false,
    };

    /// A state from its `[window, allocated, hidden]` flags.
    fn state([window, allocated, hidden]: [bool; 3], reason: Option<&str>) -> ConsoleHostState {
        ConsoleHostState {
            window,
            allocated,
            hidden,
            reason: reason.map(str::to_owned),
        }
    }

    #[test]
    fn an_existing_window_is_kept_and_hidden() {
        let fake = Fake {
            window: Cell::new(true),
            shown: Cell::new(true),
            ..Fake::default()
        };
        assert_eq!(ensure_with(&fake, PIPED), state([true, false, true], None));
        assert_eq!(*fake.calls.borrow(), ["hide"]);
        let stuck = Fake {
            window: Cell::new(true),
            shown: Cell::new(true),
            stuck_shown: true,
            ..Fake::default()
        };
        assert_eq!(
            ensure_with(&stuck, PIPED),
            state([true, false, false], None)
        );
    }

    #[test]
    fn a_terminal_run_is_left_alone() {
        let fake = Fake::default();
        let terminal = ConsoleEvidence {
            stdio_is_terminal: true,
            ..PIPED
        };
        let got = ensure_with(&fake, terminal);
        assert_eq!(
            got,
            state([false, false, true], Some("stdio is a terminal"))
        );
        assert_eq!(fake.calls.borrow().len(), 0);
    }

    #[test]
    fn a_windowless_console_is_detached_before_a_new_one_is_made() {
        let fake = Fake {
            makes_window: true,
            ..Fake::default()
        };
        assert_eq!(ensure_with(&fake, PIPED), state([true, true, true], None));
        assert_eq!(*fake.calls.borrow(), ["free", "alloc"]);
    }

    #[test]
    fn a_failed_or_windowless_allocation_says_why() {
        let refused = Fake {
            alloc_error: Some(5),
            ..Fake::default()
        };
        assert_eq!(
            ensure_with(&refused, PIPED),
            state([false, false, true], Some("AllocConsole failed (err=5)"))
        );
        assert_eq!(
            ensure_with(&Fake::default(), PIPED),
            state([false, true, true], Some("AllocConsole made no window"))
        );
    }
}
