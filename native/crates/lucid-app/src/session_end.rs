// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The end of the session (`powerMonitor.on("shutdown")`, `main.ts`): a logout or shutdown is a
//! deliberate quit, so the window closes the usual way and the next start reports no crash.
//! Unix only: SIGTERM, SIGHUP and SIGINT. A second signal ends the program at once.
//! Windows: the window toolkit passes no `WM_QUERYENDSESSION` or `WM_ENDSESSION` on.

/// Calls `end` on the first signal, on a thread of its own. Without signals to listen for, the
/// system's default stays: the program ends at once.
#[cfg(unix)]
pub(crate) fn listen(end: impl FnOnce() + Send + 'static) {
    use tokio::signal::unix::{SignalKind, signal};

    std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_io()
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
            next().await;
            std::process::exit(1);
        });
    });
}

#[cfg(not(unix))]
pub(crate) fn listen(end: impl FnOnce() + Send + 'static) {
    drop(end);
}

#[cfg(all(test, unix))]
mod tests {
    use std::process::Command;
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_session_end_is_heard() {
        let (tx, rx) = mpsc::channel();
        listen(move || tx.send(()).expect("send"));
        // Until the handler is in place the signal would end the test program.
        std::thread::sleep(Duration::from_millis(500));
        let pid = std::process::id().to_string();
        let kill = Command::new("kill").args(["-HUP", &pid]).status();
        assert!(kill.expect("kill").success());
        rx.recv_timeout(Duration::from_secs(5)).expect("heard");
    }
}
