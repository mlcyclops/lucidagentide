// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Whether a web view can start on this machine. The app asks once at its start, before it offers a page; nothing is
//! loaded for the answer.

/// `Err`: why no web view can start here, as a sentence for the user. Every reason joins here, so the app has one
/// question to ask.
///
/// # Errors
/// The first thing that is missing.
pub fn can_start() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    linux::check(&linux::Machine {
        linked: cfg!(web_host),
        library: library(),
        display: std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty()),
        webkitgtk: linux::installed,
    })?;
    #[cfg(windows)]
    wry::webview_version().map_err(|_| {
        "Showing web pages needs the Microsoft Edge WebView2 Runtime, which is not installed."
            .to_owned()
    })?;
    Ok(())
}

/// Whether the web view's library lies beside the app ([`crate::library`]).
#[cfg(target_os = "linux")]
fn library() -> bool {
    #[cfg(web_host)]
    return false;
    #[cfg(not(web_host))]
    crate::library::exists()
}

#[cfg(target_os = "linux")]
mod linux {
    use std::path::{Path, PathBuf};

    /// What the web view's library loads first.
    pub(super) const WEBKITGTK: &str = "libwebkit2gtk-4.1.so.0";

    /// What the answer depends on.
    pub(super) struct Machine<F> {
        /// The web view is part of this program.
        pub(super) linked: bool,
        /// The web view's library lies beside the app.
        pub(super) library: bool,
        /// `DISPLAY` names an X11 display.
        pub(super) display: bool,
        /// Whether `WebKitGTK` is installed. Asked last, and only for the library.
        pub(super) webkitgtk: F,
    }

    pub(super) fn check(m: &Machine<impl Fn() -> bool>) -> Result<(), String> {
        if !m.linked && !m.library {
            return Err("This build of LUCID has no web view.".to_owned());
        }
        if !m.display {
            return Err(
                "Showing web pages needs an X11 display (on Wayland, XWayland), and none is set."
                    .to_owned(),
            );
        }
        // A program with the web view in it would not have started without it.
        if !m.linked && !(m.webkitgtk)() {
            return Err(missing());
        }
        Ok(())
    }

    /// The same words the first page would get from the loader.
    fn missing() -> String {
        let why = format!("{WEBKITGTK}: cannot open shared object file");
        #[cfg(not(web_host))]
        return crate::library::missing(&why);
        #[cfg(web_host)]
        why
    }

    /// Whether the loader would find `WebKitGTK`: in `LD_LIBRARY_PATH`, in its cache, or in its usual folders.
    pub(super) fn installed() -> bool {
        let named = std::env::var_os("LD_LIBRARY_PATH").unwrap_or_default();
        let cache = std::fs::read("/etc/ld.so.cache").unwrap_or_default();
        let usual = [
            "/lib",
            "/usr/lib",
            "/lib64",
            "/usr/lib64",
            "/usr/local/lib",
            "/usr/lib/x86_64-linux-gnu",
            "/usr/lib/aarch64-linux-gnu",
        ];
        std::env::split_paths(&named)
            .chain(usual.iter().map(PathBuf::from))
            .map(|dir| dir.join(WEBKITGTK))
            .chain(cached(&cache, WEBKITGTK))
            .any(|file| file.is_file())
    }

    /// The paths in the loader's cache that end in `name`. The cache holds each as text that ends in a zero byte.
    pub(super) fn cached(cache: &[u8], name: &str) -> Vec<PathBuf> {
        cache
            .split(|b| *b == 0)
            .filter_map(|text| std::str::from_utf8(text).ok())
            .filter(|path| Path::new(path).is_absolute() && path.ends_with(&format!("/{name}")))
            .map(PathBuf::from)
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A package on a machine that has everything.
        fn full() -> Machine<fn() -> bool> {
            Machine {
                linked: false,
                library: true,
                display: true,
                webkitgtk: || true,
            }
        }

        #[test]
        fn a_web_view_can_start_only_with_its_library_a_display_and_webkitgtk() {
            let without: fn() -> bool = || false;
            let linked = Machine {
                linked: true,
                library: false,
                webkitgtk: without,
                ..full()
            };
            assert_eq!(check(&full()), Ok(()));
            assert_eq!(check(&linked), Ok(()), "it is part of the program");
            let why = |m: Machine<fn() -> bool>| check(&m).expect_err("cannot start");
            let m = Machine {
                library: false,
                ..full()
            };
            assert!(why(m).contains("no web view"));
            let m = Machine {
                display: false,
                ..full()
            };
            assert!(why(m).contains("X11 display"));
            let m = Machine {
                display: false,
                ..linked
            };
            assert!(why(m).contains("X11 display"));
            let m = Machine {
                webkitgtk: without,
                ..full()
            };
            assert!(why(m).contains(WEBKITGTK));
        }

        #[test]
        fn the_loaders_cache_names_the_library_by_its_full_path() {
            let cache = b"glibc-ld.so.cache1.1\0libwebkit2gtk-4.1.so.0\0/usr/lib/libwebkit2gtk-4.1.so.0\0/usr/lib/libwebkit2gtk-4.1.so.0.19\0/usr/lib/libz.so.1\0";
            assert_eq!(
                cached(cache, WEBKITGTK),
                [PathBuf::from("/usr/lib/libwebkit2gtk-4.1.so.0")]
            );
        }
    }
}
