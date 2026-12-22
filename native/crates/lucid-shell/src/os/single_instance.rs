// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Single instance (`app.requestSingleInstanceLock()` and `second-instance` in `desktop/main.ts`).
//!
//! Like Electron's lock it is keyed on the userData directory (which already carries the port suffix for side-by-side
//! instances, P-PORTGUARD.4), and the second launch hands its argv to the first, which focuses its window and reads
//! the deep link with [`super::deep_link::first_auth_url`]. How it differs from Electron:
//! - Unix (Linux tested, macOS untested): a Unix socket `<userData>/lucid-instance.sock` instead of Chromium's
//!   `SingletonLock` symlink + `SingletonSocket`. A socket that refuses connections is stale (a crashed run) and is
//!   replaced. Two launches racing on a stale socket can both win; Electron's symlink lock has no such window.
//! - Windows (untested): an exclusively opened `<userData>/lucid-instance.lock` plus a loopback TCP port recorded in
//!   `<userData>/lucid-instance.port`, instead of Chromium's named mutex and pipe.
//! - The second instance's working directory and additional data are not forwarded; only argv.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

/// The outcome of asking for the lock.
#[derive(Debug)]
#[non_exhaustive]
pub enum Instance {
    /// This process is the instance; keep the lock alive for the run.
    Primary(InstanceLock),
    /// Another instance holds it and has been handed this argv: quit.
    Secondary,
}

/// The held lock. Dropping it releases the lock.
pub struct InstanceLock {
    #[cfg(unix)]
    listener: std::os::unix::net::UnixListener,
    #[cfg(windows)]
    listener: std::net::TcpListener,
    #[cfg(windows)]
    _lock: std::fs::File,
    #[cfg(windows)]
    cookie: String,
    path: PathBuf,
}

/// Prints the lock path only: the Windows handshake cookie never reaches a log.
impl std::fmt::Debug for InstanceLock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InstanceLock")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// Port file contents and handshake on Windows: `<port>\n<cookie>`; a second instance sends `<cookie>\n<argv>`.
#[cfg_attr(
    not(any(windows, test)),
    expect(
        dead_code,
        reason = "Windows transport; the check is tested on every host"
    )
)]
fn encode_authenticated(cookie: &str, argv: &[String]) -> Vec<u8> {
    let mut out = format!("{cookie}\n").into_bytes();
    out.extend(encode(argv));
    out
}

/// The argv a connection carries, or `None` when its first line is not `expected` (constant-time compare). Drops
/// forged connections from other local users on the Windows loopback transport.
#[cfg_attr(
    not(any(windows, test)),
    expect(
        dead_code,
        reason = "Windows transport; the check is tested on every host"
    )
)]
fn authenticated(expected: &str, bytes: &[u8]) -> Option<Vec<String>> {
    let nl = bytes.iter().position(|&b| b == b'\n')?;
    let (got, rest) = (&bytes[..nl], &bytes[nl + 1..]);
    let want = expected.as_bytes();
    let diff = want
        .iter()
        .zip(got)
        .fold(u8::from(got.len() != want.len()), |acc, (a, b)| {
            acc | (a ^ b)
        });
    (diff == 0 && !want.is_empty()).then(|| decode(rest))
}

fn encode(argv: &[String]) -> Vec<u8> {
    argv.join("\0").into_bytes()
}

fn decode(bytes: &[u8]) -> Vec<String> {
    if bytes.is_empty() {
        return Vec::new();
    }
    String::from_utf8_lossy(bytes)
        .split('\0')
        .map(str::to_owned)
        .collect()
}

/// Socket or lock file path for `user_data`.
pub fn lock_path(user_data: &Path) -> PathBuf {
    user_data.join(if cfg!(windows) {
        "lucid-instance.lock"
    } else {
        "lucid-instance.sock"
    })
}

/// Take the lock, or hand `argv` to the instance that holds it.
///
/// # Errors
/// userData cannot be created, or the lock can be neither taken nor reached.
#[cfg(unix)]
pub fn acquire(user_data: &Path, argv: &[String]) -> io::Result<Instance> {
    use std::os::unix::net::{UnixListener, UnixStream};
    std::fs::create_dir_all(user_data)?;
    let path = lock_path(user_data);
    match UnixListener::bind(&path) {
        Ok(listener) => Ok(Instance::Primary(InstanceLock { listener, path })),
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
            if let Ok(mut s) = UnixStream::connect(&path) {
                // A holder exists: quit cleanly even if the handoff fails, as Electron does.
                let _ = s.write_all(&encode(argv));
                return Ok(Instance::Secondary);
            }
            std::fs::remove_file(&path)?;
            Ok(Instance::Primary(InstanceLock {
                listener: UnixListener::bind(&path)?,
                path,
            }))
        }
        Err(e) => Err(e),
    }
}

/// Take the lock, or hand `argv` to the instance that holds it. Untested.
///
/// # Errors
/// userData cannot be created, or the lock can be neither taken nor reached.
#[cfg(windows)]
pub fn acquire(user_data: &Path, argv: &[String]) -> io::Result<Instance> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::create_dir_all(user_data)?;
    let path = lock_path(user_data);
    let port_file = user_data.join("lucid-instance.port");
    if let Ok(lock) = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .share_mode(0)
        .open(&path)
    {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        let cookie = crate::engine::launch_keys::Token::generate()?
            .expose()
            .to_owned();
        std::fs::write(
            &port_file,
            format!("{}\n{cookie}", listener.local_addr()?.port()),
        )?;
        Ok(Instance::Primary(InstanceLock {
            listener,
            _lock: lock,
            cookie,
            path,
        }))
    } else {
        let text = std::fs::read_to_string(&port_file)?;
        let (port, cookie) = text
            .split_once('\n')
            .ok_or_else(|| io::Error::other("bad port file"))?;
        let port: u16 = port.trim().parse().map_err(io::Error::other)?;
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port))?;
        let _ = s.write_all(&encode_authenticated(cookie.trim(), argv));
        Ok(Instance::Secondary)
    }
}

impl InstanceLock {
    /// The `second-instance` event: run `on_second` with each later launch's argv, on a background thread, for as long
    /// as the process lives.
    ///
    /// # Errors
    /// The listener could not be cloned for the thread.
    pub fn listen<F: Fn(Vec<String>) + Send + 'static>(
        &self,
        on_second: F,
    ) -> io::Result<JoinHandle<()>> {
        let listener = self.listener.try_clone()?;
        #[cfg(windows)]
        let cookie = self.cookie.clone();
        Ok(std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buf = Vec::new();
                if stream.read_to_end(&mut buf).is_err() {
                    continue;
                }
                #[cfg(windows)]
                let argv = authenticated(&cookie, &buf);
                #[cfg(not(windows))]
                let argv = Some(decode(&buf));
                if let Some(argv) = argv {
                    on_second(argv);
                }
            }
        }))
    }
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        #[cfg(unix)]
        let _ = std::fs::remove_file(&self.path);
        #[cfg(windows)]
        let _ = &self.path;
    }
}

#[cfg(test)]
mod cookie_tests {
    use super::*;

    #[test]
    fn cookie_gates_the_argv() {
        let cookie = "ab".repeat(32);
        let argv = vec!["lucid.exe".to_owned(), "lucid://auth?token=t".to_owned()];
        assert_eq!(
            authenticated(&cookie, &encode_authenticated(&cookie, &argv)),
            Some(argv.clone())
        );
        assert_eq!(
            authenticated(&cookie, &encode_authenticated(&"ab".repeat(31), &argv)),
            None,
            "short cookie"
        );
        assert_eq!(
            authenticated(&cookie, &encode_authenticated(&"cd".repeat(32), &argv)),
            None,
            "wrong cookie"
        );
        assert_eq!(
            authenticated(&cookie, &encode(&argv)),
            None,
            "no cookie line"
        );
        assert_eq!(
            authenticated("", &encode_authenticated("", &argv)),
            None,
            "empty cookie never matches"
        );
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn second_launch_hands_argv_to_the_first() {
        let dir = crate::os::test_dir::TempDir::new();
        let Instance::Primary(lock) = acquire(&dir.0, &[]).expect("first") else {
            panic!("first must win")
        };
        let (tx, rx) = mpsc::channel();
        lock.listen(move |argv| {
            let _ = tx.send(argv);
        })
        .expect("listen");
        let argv = vec![
            "/usr/bin/lucid".to_owned(),
            "lucid://auth?token=t".to_owned(),
        ];
        assert!(matches!(
            acquire(&dir.0, &argv).expect("second"),
            Instance::Secondary
        ));
        let got = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("argv forwarded");
        assert_eq!(got, argv);
        assert_eq!(
            crate::os::deep_link::first_auth_url(&got, "lucid"),
            Some("lucid://auth?token=t")
        );
        drop(lock);
        assert!(matches!(
            acquire(&dir.0, &[]).expect("after release"),
            Instance::Primary(_)
        ));
    }

    #[test]
    fn stale_socket_is_replaced() {
        let dir = crate::os::test_dir::TempDir::new();
        let path = lock_path(&dir.0);
        drop(std::os::unix::net::UnixListener::bind(&path).expect("stale"));
        assert!(path.exists(), "a crashed run leaves the socket file");
        assert!(matches!(
            acquire(&dir.0, &[]).expect("acquire"),
            Instance::Primary(_)
        ));
    }
}
