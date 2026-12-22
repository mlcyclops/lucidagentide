// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid://auth?token=...` deep links for hosted marketplace sign-in (P-KGMARKET.4, ADR-0206), from
//! `desktop/main.ts`. On Linux and Windows the URL arrives as an argv entry of a cold or second launch; on macOS as
//! an `open-url` event. A URL that lands before the window is ready is queued and flushed when the renderer loads.

use std::io;
use std::path::Path;
#[cfg(not(target_os = "macos"))]
use std::process::Command;

/// The standard build's scheme. Creator claims `lucid-creator`, never this one.
pub const AUTH_PROTOCOL: &str = "lucid";
/// The Creator build's scheme.
pub const CREATOR_AUTH_PROTOCOL: &str = "lucid-creator";
/// main -> renderer channel carrying the deep link.
pub const AUTH_CALLBACK_CHANNEL: &str = "lucid:authCallback";

/// The first argv entry that is a `<protocol>://` URL (`firstAuthUrl`). Prefix match only, case-sensitive.
pub fn first_auth_url<'a, S: AsRef<str>>(argv: &'a [S], protocol: &str) -> Option<&'a str> {
    argv.iter().map(AsRef::as_ref).find(|a| {
        a.strip_prefix(protocol)
            .is_some_and(|rest| rest.starts_with("://"))
    })
}

/// Only the default-port instance claims the scheme: a side-by-side test instance would steal the OAuth callback.
/// `identity_port` is `Number(process.env.LUCID_PORT ?? DEFAULT_PORT)`, so NaN (an unparsable `LUCID_PORT`) never
/// claims.
#[expect(clippy::float_cmp, reason = "JS `===` on numbers, NaN included")]
pub fn claims_protocol(identity_port: f64, default_port: u16) -> bool {
    identity_port == f64::from(default_port)
}

/// Whether the main window's renderer can take a message (a window exists and is not loading).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Renderer {
    /// Loaded: send now.
    Ready,
    /// No window, or still loading: queue.
    NotReady,
}

/// The deep link waiting for the renderer (`pendingAuthUrl`).
#[derive(Debug, Default, Clone)]
pub struct AuthUrlInbox {
    pending: Option<String>,
}

impl AuthUrlInbox {
    /// A new inbox seeded with the cold launch's argv.
    pub fn from_argv<S: AsRef<str>>(argv: &[S], protocol: &str) -> Self {
        Self {
            pending: first_auth_url(argv, protocol).map(str::to_owned),
        }
    }

    /// `forwardAuthUrl`: the URL to send on [`AUTH_CALLBACK_CHANNEL`] now when the renderer is ready, else queued
    /// (a later URL replaces a queued one).
    pub fn forward(&mut self, url: Option<&str>, renderer: Renderer) -> Option<String> {
        let url = url?;
        if renderer == Renderer::Ready {
            return Some(url.to_owned());
        }
        self.pending = Some(url.to_owned());
        None
    }

    /// `did-finish-load`: the queued URL to send now, if any.
    pub fn take_on_load(&mut self) -> Option<String> {
        self.pending.take()
    }
}

/// `app.setAsDefaultProtocolClient(protocol)`. Linux: `xdg-settings set default-url-scheme-handler <protocol>
/// <desktop_file>`, as Electron does with the app's `.desktop` name. Windows: `HKCU\Software\Classes\<protocol>`
/// pointing at the running executable (untested); a dev run passes `dev_script` (`resolve(process.argv[1])`, main.ts
/// dev branch) so the handler relaunches the same script. macOS: the bundle's `Info.plist` declares the scheme, nothing
/// runs.
///
/// # Errors
/// The helper could not run or exited non-zero.
pub fn register_protocol_client(
    protocol: &str,
    desktop_file: &str,
    dev_script: Option<&Path>,
) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let _ = (protocol, desktop_file, dev_script);
        Ok(())
    }
    #[cfg(windows)]
    {
        let _ = desktop_file;
        let exe = std::env::current_exe()?;
        let script = dev_script.map(std::path::absolute).transpose()?;
        let key = format!("HKCU\\Software\\Classes\\{protocol}");
        let command = windows_open_command(&exe, script.as_deref());
        run(Command::new("reg").args([
            "add",
            &key,
            "/ve",
            "/d",
            &format!("URL:{protocol}"),
            "/f",
        ]))?;
        run(Command::new("reg").args(["add", &key, "/v", "URL Protocol", "/d", "", "/f"]))?;
        run(Command::new("reg").args([
            "add",
            &format!("{key}\\shell\\open\\command"),
            "/ve",
            "/d",
            &command,
            "/f",
        ]))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = dev_script;
        run(Command::new("xdg-settings").args([
            "set",
            "default-url-scheme-handler",
            protocol,
            desktop_file,
        ]))
    }
}

/// The Windows `shell\open\command` value: `"<exe>" ["<script>"] "%1"`.
#[cfg_attr(
    not(any(windows, test)),
    expect(dead_code, reason = "Windows registration; tested on every host")
)]
fn windows_open_command(exe: &Path, dev_script: Option<&Path>) -> String {
    match dev_script {
        Some(s) => format!("\"{}\" \"{}\" \"%1\"", exe.display(), s.display()),
        None => format!("\"{}\" \"%1\"", exe.display()),
    }
}

#[cfg(not(target_os = "macos"))]
fn run(cmd: &mut Command) -> io::Result<()> {
    let status = cmd.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("{cmd:?} exited with {status}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_auth_url_picks_the_first_scheme_entry() {
        let argv = [
            "/usr/bin/lucid",
            "--flag",
            "lucid://auth?token=a",
            "lucid://auth?token=b",
        ];
        assert_eq!(
            first_auth_url(&argv, AUTH_PROTOCOL),
            Some("lucid://auth?token=a")
        );
        assert_eq!(
            first_auth_url(&["lucid-creator://auth"], AUTH_PROTOCOL),
            None,
            "the other flavor's scheme"
        );
        assert_eq!(
            first_auth_url(&["LUCID://auth"], AUTH_PROTOCOL),
            None,
            "case-sensitive, as startsWith"
        );
        assert_eq!(
            first_auth_url(&["x", "lucid-creator://auth"], CREATOR_AUTH_PROTOCOL),
            Some("lucid-creator://auth")
        );
        assert_eq!(first_auth_url::<&str>(&[], AUTH_PROTOCOL), None);
    }

    #[test]
    fn inbox_queues_until_load() {
        let mut inbox = AuthUrlInbox::from_argv(&["app", "lucid://auth?t=1"], AUTH_PROTOCOL);
        assert_eq!(
            inbox.forward(Some("lucid://auth?t=2"), Renderer::NotReady),
            None
        );
        assert_eq!(inbox.take_on_load().as_deref(), Some("lucid://auth?t=2"));
        assert_eq!(inbox.take_on_load(), None);
        assert_eq!(
            inbox
                .forward(Some("lucid://auth?t=3"), Renderer::Ready)
                .as_deref(),
            Some("lucid://auth?t=3")
        );
        assert_eq!(inbox.forward(None, Renderer::Ready), None);
    }

    #[test]
    fn windows_command_dev_and_packaged() {
        assert_eq!(
            windows_open_command(Path::new("C:/L/lucid.exe"), None),
            r#""C:/L/lucid.exe" "%1""#
        );
        assert_eq!(
            windows_open_command(
                Path::new("C:/e/electron.exe"),
                Some(Path::new("C:/repo/dist/main.js"))
            ),
            r#""C:/e/electron.exe" "C:/repo/dist/main.js" "%1""#
        );
    }

    #[test]
    fn only_default_port_claims() {
        assert!(claims_protocol(5319.0, 5319));
        assert!(!claims_protocol(5320.0, 5319));
        assert!(!claims_protocol(f64::NAN, 5319));
        assert!(!claims_protocol(0.0, 5319));
    }
}
