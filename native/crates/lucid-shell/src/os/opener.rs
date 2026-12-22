// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Open and reveal: `lucid:openExternal`, `lucid:revealPath`, `lucid:showInFolder` and every link the navigation
//! policy hands out (`desktop/main.ts`, `openExternalHttp` in `desktop/navigation_policy.ts`). The URL policy check
//! always runs before the OS is asked.

use std::io;
use std::path::Path;
use std::process::Command;

use lucid_base::url_policy::external_http_url;

/// The OS opener (Electron `shell.openExternal`, `shell.openPath`, `shell.showItemInFolder`).
pub trait Opener {
    /// Open a URL in the default browser. Callers go through [`open_external_http`].
    ///
    /// # Errors
    /// The OS could not open it.
    fn open_external(&self, url: &str) -> io::Result<()>;
    /// Open a file or folder with its default application.
    ///
    /// # Errors
    /// The OS could not open it.
    fn open_path(&self, path: &Path) -> io::Result<()>;
    /// Open the containing folder with the item selected.
    ///
    /// # Errors
    /// The OS could not open it.
    fn show_item_in_folder(&self, path: &Path) -> io::Result<()>;
}

/// One fail-closed boundary for IPC, links and `window.open`: only [`external_http_url`] passes, and an OS failure is
/// `false`, never an error.
pub fn open_external_http(value: &str, opener: &dyn Opener) -> bool {
    external_http_url(value).is_some_and(|url| opener.open_external(&url).is_ok())
}

/// `lucid:revealPath`: only an existing path is opened (a forged request cannot probe the filesystem).
pub fn reveal_path(path: &str, opener: &dyn Opener) -> bool {
    !path.is_empty() && Path::new(path).exists() && opener.open_path(Path::new(path)).is_ok()
}

/// `lucid:showInFolder`: only an existing path. Electron's `showItemInFolder` reports nothing, so `true` once asked.
pub fn show_in_folder(path: &str, opener: &dyn Opener) -> bool {
    if path.is_empty() || !Path::new(path).exists() {
        return false;
    }
    let _ = opener.show_item_in_folder(Path::new(path));
    true
}

/// [`Opener`] with the platform's own tools: `xdg-open` and the `FileManager1` D-Bus interface on Linux, `open` on
/// macOS, `explorer` and `url.dll` on Windows.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemOpener;

fn run(cmd: &mut Command) -> io::Result<()> {
    let status = cmd.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{} exited with {status}",
            cmd.get_program().display()
        )))
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
impl Opener for SystemOpener {
    fn open_external(&self, url: &str) -> io::Result<()> {
        run(Command::new("xdg-open").arg(url))
    }
    fn open_path(&self, path: &Path) -> io::Result<()> {
        run(Command::new("xdg-open").arg(path))
    }
    fn show_item_in_folder(&self, path: &Path) -> io::Result<()> {
        let abs = std::path::absolute(path)?;
        let uri =
            url::Url::from_file_path(&abs).map_err(|()| io::Error::other("not a file path"))?;
        let shown = run(Command::new("dbus-send").args([
            "--session",
            "--dest=org.freedesktop.FileManager1",
            "--type=method_call",
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1.ShowItems",
            &format!("array:string:{uri}"),
            "string:",
        ]));
        // No file manager on the bus: open the parent folder, as Electron does.
        shown.or_else(|_| run(Command::new("xdg-open").arg(abs.parent().unwrap_or(&abs))))
    }
}

#[cfg(target_os = "macos")]
impl Opener for SystemOpener {
    fn open_external(&self, url: &str) -> io::Result<()> {
        run(Command::new("open").arg(url))
    }
    fn open_path(&self, path: &Path) -> io::Result<()> {
        run(Command::new("open").arg(path))
    }
    fn show_item_in_folder(&self, path: &Path) -> io::Result<()> {
        run(Command::new("open").arg("-R").arg(path))
    }
}

#[cfg(windows)]
impl Opener for SystemOpener {
    fn open_external(&self, url: &str) -> io::Result<()> {
        run(Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]))
    }
    fn open_path(&self, path: &Path) -> io::Result<()> {
        // explorer exits 1 even on success.
        Command::new("explorer").arg(path).status().map(|_| ())
    }
    fn show_item_in_folder(&self, path: &Path) -> io::Result<()> {
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path);
        Command::new("explorer").arg(arg).status().map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        fail: bool,
        calls: RefCell<Vec<String>>,
    }
    impl Opener for Fake {
        fn open_external(&self, url: &str) -> io::Result<()> {
            self.calls.borrow_mut().push(format!("ext {url}"));
            if self.fail {
                Err(io::Error::other("no browser"))
            } else {
                Ok(())
            }
        }
        fn open_path(&self, p: &Path) -> io::Result<()> {
            self.calls
                .borrow_mut()
                .push(format!("open {}", p.display()));
            if self.fail {
                Err(io::Error::other("x"))
            } else {
                Ok(())
            }
        }
        fn show_item_in_folder(&self, p: &Path) -> io::Result<()> {
            self.calls
                .borrow_mut()
                .push(format!("show {}", p.display()));
            Err(io::Error::other("ignored"))
        }
    }

    // navigation_policy.test.ts openExternalHttp: hands over, never reaches the opener when rejected, reports OS failure
    #[test]
    fn open_external_http_cases() {
        let f = Fake::default();
        assert!(open_external_http("https://example.com/docs", &f));
        assert!(!open_external_http("javascript:alert(1)", &f));
        assert_eq!(*f.calls.borrow(), ["ext https://example.com/docs"]);
        assert!(!open_external_http(
            "https://example.com",
            &Fake {
                fail: true,
                ..Fake::default()
            }
        ));
    }

    #[test]
    fn reveal_only_existing() {
        let dir = crate::os::test_dir::TempDir::new();
        let p = dir.0.to_string_lossy().into_owned();
        let f = Fake::default();
        assert!(!reveal_path("", &f));
        assert!(!reveal_path("/nonexistent-lucid", &f));
        assert!(reveal_path(&p, &f));
        assert!(!reveal_path(
            &p,
            &Fake {
                fail: true,
                ..Fake::default()
            }
        ));
        assert!(!show_in_folder("/nonexistent-lucid", &f));
        assert!(show_in_folder(&p, &f), "showItemInFolder reports nothing");
        assert_eq!(f.calls.borrow().len(), 2);
    }
}
