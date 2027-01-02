// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The end of the session (`powerMonitor.on("shutdown")`, `main.ts`): a logout or shutdown is a
//! deliberate quit, so the window closes the usual way and the next start reports no crash.
//! Unix: SIGTERM, SIGHUP and SIGINT. A signal that comes later than the quit budget after the
//! first ends the program at once. Windows: the window toolkit passes no `WM_ENDSESSION` on, so
//! the window is subclassed (`heed_windows`, never run).

#[cfg(windows)]
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
#[cfg(windows)]
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::WM_ENDSESSION;
#[cfg(windows)]
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// Calls `end` on the first signal, on a thread of its own. Without signals to listen for, the
/// system's default stays: the program ends at once.
#[cfg(unix)]
pub(crate) fn listen(end: impl FnOnce() + Send + 'static) {
    use tokio::signal::unix::{SignalKind, signal};

    use lucid_shell::engine::supervisor::QUIT_BUDGET;

    std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
        else {
            return;
        };
        rt.block_on(async {
            let listen = |kind| signal(kind).ok();
            let (Some(mut term), Some(mut hup), Some(mut int)) = (
                listen(SignalKind::terminate()),
                listen(SignalKind::hangup()),
                listen(SignalKind::interrupt()),
            ) else {
                return;
            };
            let mut next = async || {
                std::future::poll_fn(|cx| {
                    let got = [&mut term, &mut hup, &mut int]
                        .into_iter()
                        .any(|s| s.poll_recv(cx).is_ready());
                    if got {
                        std::task::Poll::Ready(())
                    } else {
                        std::task::Poll::Pending
                    }
                })
                .await;
            };
            next().await;
            end();
            // Signals that come with the first (logind sends SIGHUP right after SIGTERM), or while
            // the engine is still being stopped, change nothing. One after that means the end has
            // hung, and forces it.
            let patience = tokio::time::Instant::now() + QUIT_BUDGET;
            while {
                next().await;
                tokio::time::Instant::now() < patience
            } {}
            std::process::exit(1);
        });
    });
}

#[cfg(not(unix))]
pub(crate) fn listen(end: impl FnOnce() + Send + 'static) {
    drop(end);
}

/// Calls `end` inside `WM_ENDSESSION` (`win.on("session-end")`, `main.ts`), before Windows ends
/// the program. Call it on the window's thread, once. Never run.
#[cfg(windows)]
pub(crate) fn heed_windows(window: &impl HasWindowHandle, end: impl Fn() + 'static) {
    let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|h| h.as_raw()) else {
        return;
    };
    // `HWND` is a pointer-sized integer the system owns.
    let window = std::ptr::with_exposed_provenance_mut(handle.hwnd.get().cast_unsigned());
    // Lives as long as the window, which lives as long as the program.
    let end: &'static mut Ask = Box::leak(Box::new(Box::new(end)));
    let data = std::ptr::from_mut(end).expose_provenance();
    // SAFETY: `window` is this thread's live window, and `data` outlives it.
    unsafe {
        SetWindowSubclass(window, Some(procedure), 1, data);
    }
}

#[cfg(windows)]
type Ask = Box<dyn Fn()>;

#[cfg(windows)]
unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    // `wParam` is false when the end of the session was called off.
    if message == WM_ENDSESSION && wparam != 0 {
        // SAFETY: `data` is the leaked `Ask` this procedure was set with.
        let end = unsafe { &*std::ptr::with_exposed_provenance::<Ask>(data) };
        end();
    }
    // SAFETY: the arguments are the ones this procedure was called with.
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

#[cfg(all(test, unix))]
mod tests {
    use std::process::Command;
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    /// logind stops a session's scope with SIGTERM and SIGHUP at once: the second must not end
    /// the program before the first has been acted on.
    #[test]
    fn a_session_end_is_heard_and_its_second_signal_does_not_force() {
        let (tx, rx) = mpsc::channel();
        listen(move || tx.send(()).expect("send"));
        // Until the handler is in place the signal would end the test program.
        std::thread::sleep(Duration::from_millis(500));
        let pid = std::process::id().to_string();
        let send = |signal: &str| {
            let sent = Command::new("kill").args([signal, pid.as_str()]).status();
            assert!(sent.expect("kill").success());
        };
        send("-TERM");
        send("-HUP");
        rx.recv_timeout(Duration::from_secs(5)).expect("heard");
        // A forced exit would end this test program here.
        std::thread::sleep(Duration::from_millis(500));
        assert!(rx.try_recv().is_err(), "told once");
    }
}
