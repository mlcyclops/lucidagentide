// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! OS notifications (Electron `Notification`), used by the "Needs you" inbox ([`super::attention`]).

use std::io;

use super::attention::AttentionNotice;

/// Called when the user clicks a notification.
pub type OnClick = Box<dyn FnOnce() + Send + 'static>;

/// Shows OS notifications. A shown notification stays alive until clicked or closed, so its click is never lost.
pub trait Notifier {
    /// Electron `Notification.isSupported()`.
    fn is_supported(&self) -> bool;
    /// Show it; `on_click` runs on a click (restore and focus the window, then send the lane to the renderer).
    ///
    /// # Errors
    /// The OS refused to show it.
    fn show(&self, notice: &AttentionNotice, on_click: OnClick) -> io::Result<()>;
}

/// [`Notifier`] on the platform's tools: `notify-send` (libnotify, waits for the click on a thread) on Linux,
/// `osascript` on macOS (no click), none on Windows.
#[derive(Debug, Clone)]
pub struct SystemNotifier {
    /// App name shown with the notification.
    pub app_name: String,
}

#[cfg(not(any(windows, target_os = "macos")))]
impl Notifier for SystemNotifier {
    fn is_supported(&self) -> bool {
        std::env::var_os("PATH")
            .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("notify-send").is_file()))
    }

    fn show(&self, notice: &AttentionNotice, on_click: OnClick) -> io::Result<()> {
        let mut cmd = std::process::Command::new("notify-send");
        cmd.arg(format!("--app-name={}", self.app_name))
            .args(["--wait", "--action=default=Open"]);
        if notice.silent {
            cmd.args(["--hint=boolean:suppress-sound:true"]);
        }
        cmd.arg("--")
            .arg(&notice.title)
            .arg(&notice.body)
            .stdout(std::process::Stdio::piped());
        let child = cmd.spawn()?;
        std::thread::spawn(move || {
            if child
                .wait_with_output()
                .is_ok_and(|o| o.stdout.trim_ascii() == b"default")
            {
                on_click();
            }
        });
        Ok(())
    }
}

#[cfg(target_os = "macos")]
impl Notifier for SystemNotifier {
    fn is_supported(&self) -> bool {
        true
    }

    fn show(&self, notice: &AttentionNotice, _on_click: OnClick) -> io::Result<()> {
        let q = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
        let sound = if notice.silent {
            ""
        } else {
            " sound name \"default\""
        };
        let script = format!(
            "display notification {} with title {}{sound}",
            q(&notice.body),
            q(&notice.title)
        );
        std::process::Command::new("osascript")
            .args(["-e", &script])
            .spawn()
            .map(|_| ())
    }
}

#[cfg(windows)]
impl Notifier for SystemNotifier {
    fn is_supported(&self) -> bool {
        false
    }

    fn show(&self, _notice: &AttentionNotice, _on_click: OnClick) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}
