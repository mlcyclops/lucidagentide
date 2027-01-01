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
/// `osascript` on macOS (no click), a `WinRT` toast on Windows.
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
        send(
            "notify-send".as_ref(),
            &self.app_name,
            notice.clone(),
            on_click,
        )
    }
}

/// Runs `program` as `notify-send`. libnotify before 0.7.10 knows neither `--wait` nor `--action`
/// and fails on them: the notice is then sent without them, and has no click.
#[cfg(not(any(windows, target_os = "macos")))]
fn send(
    program: &std::path::Path,
    app: &str,
    notice: AttentionNotice,
    on_click: OnClick,
) -> io::Result<()> {
    let app = app.to_owned();
    let program = program.to_owned();
    let command = move |click: &[&str]| {
        let mut cmd = std::process::Command::new(&program);
        cmd.arg(format!("--app-name={app}")).args(click);
        // Without a named sound most notification servers play none, whatever the setting says.
        cmd.arg(if notice.silent {
            "--hint=boolean:suppress-sound:true"
        } else {
            "--hint=string:sound-name:message-new-instant"
        });
        cmd.arg("--")
            .arg(&notice.title)
            .arg(&notice.body)
            .stdout(std::process::Stdio::piped())
            // With no notification server it says so there; that is not an error of this app.
            .stderr(std::process::Stdio::null());
        cmd
    };
    let child = command(&["--wait", "--action=default=Open"]).spawn()?;
    std::thread::spawn(move || {
        let Ok(out) = child.wait_with_output() else {
            return;
        };
        if out.stdout.trim_ascii() == b"default" {
            on_click();
        } else if !out.status.success() {
            // Nobody is left to tell when this fails too.
            let _ = command(&[]).output();
        }
    });
    Ok(())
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
        let mut child = std::process::Command::new("osascript")
            .args(["-e", &script])
            .spawn()?;
        // Waited for, or each notification leaves a dead process behind.
        std::thread::spawn(move || child.wait());
        Ok(())
    }
}

/// Toasts through `WinRT`. Untested on Windows from this tree.
#[cfg(windows)]
impl Notifier for SystemNotifier {
    fn is_supported(&self) -> bool {
        true
    }

    fn show(&self, notice: &AttentionNotice, on_click: OnClick) -> io::Result<()> {
        windows_toast::show(&self.app_name, notice, on_click).map_err(io::Error::other)
    }
}

/// The toast's XML; every text is escaped.
#[cfg(any(windows, test))]
fn toast_xml(notice: &AttentionNotice) -> String {
    let escape = |s: &str| {
        s.chars()
            // What XML 1.0 cannot hold at all would fail the whole toast.
            .filter(|&c| {
                (c >= ' ' || matches!(c, '\t' | '\n' | '\r'))
                    && !matches!(c, '\u{fffe}' | '\u{ffff}')
            })
            .collect::<String>()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let audio = if notice.silent {
        r#"<audio silent="true"/>"#
    } else {
        ""
    };
    format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual>{audio}</toast>"#,
        escape(&notice.title),
        escape(&notice.body)
    )
}

#[cfg(windows)]
mod windows_toast {
    use std::os::windows::process::CommandExt as _;
    use std::sync::{Mutex, Once, PoisonError};

    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::core::{HSTRING, IInspectable, Result};

    use super::{AttentionNotice, OnClick, toast_xml};

    /// Toasts kept so that their click is not lost; the oldest go first.
    const HELD: usize = 32;
    static SHOWN: Mutex<Vec<ToastNotification>> = Mutex::new(Vec::new());
    static NAMED: Once = Once::new();

    /// Windows shows a toast of a program without a package only for a registered app id.
    fn register(app: &str) {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let key = format!(r"HKCU\Software\Classes\AppUserModelId\{app}");
        // Best effort: without it the toast call itself fails or shows nothing.
        let _ = std::process::Command::new("reg")
            .args(["add", &key, "/v", "DisplayName", "/d", app, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }

    pub(super) fn show(app: &str, notice: &AttentionNotice, on_click: OnClick) -> Result<()> {
        NAMED.call_once(|| register(app));
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(toast_xml(notice)))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        let click = Mutex::new(Some(on_click));
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
            move |_, _| {
                let taken = click.lock().unwrap_or_else(PoisonError::into_inner).take();
                if let Some(click) = taken {
                    click();
                }
                Ok(())
            },
        ))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app))?.Show(&toast)?;
        let mut shown = SHOWN.lock().unwrap_or_else(PoisonError::into_inner);
        if shown.len() == HELD {
            shown.remove(0);
        }
        shown.push(toast);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_toast_escapes_the_agents_name_and_says_when_it_is_silent() {
        let mut notice = AttentionNotice {
            lane_id: "l".into(),
            title: "Agent \"<a & b>\u{1}\u{fffe}\u{ffff}\" finished its turn".into(),
            body: "Open it.".into(),
            silent: true,
        };
        let xml = toast_xml(&notice);
        assert!(
            xml.contains("<text>Agent \"&lt;a &amp; b&gt;\" finished its turn</text>"),
            "{xml}"
        );
        assert!(xml.contains(r#"<audio silent="true"/>"#), "{xml}");
        notice.silent = false;
        assert!(!toast_xml(&notice).contains("<audio"));
    }

    /// A stand-in for a `notify-send` that refuses `--wait`: the notice goes out all the same.
    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn an_old_notify_send_still_shows_the_notice() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = crate::os::test_dir::TempDir::new();
        let (program, log) = (dir.0.join("notify-send"), dir.0.join("shown"));
        let script = format!(
            "#!/bin/sh\ncase \"$*\" in *--wait*) exit 1;; esac\necho \"$*\" > '{}'\n",
            log.display()
        );
        std::fs::write(&program, script).expect("script");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let notice = AttentionNotice {
            lane_id: "l".into(),
            title: "An agent is waiting on you".into(),
            body: "Open it.".into(),
            silent: true,
        };
        send(&program, "LUCID", notice, Box::new(|| {})).expect("sent");
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !std::fs::read_to_string(&log).is_ok_and(|s| s.contains("waiting on you")) {
            assert!(std::time::Instant::now() < until, "never shown");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}
