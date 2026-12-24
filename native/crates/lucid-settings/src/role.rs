// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which part a process has. Whoever starts an engine sets it each time; without one nothing changes.

use std::ffi::OsString;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};

/// `owner` or `sender`.
pub const ROLE_ENV: &str = "LUCID_SETTINGS_ROLE";
/// The whole address of the owner's route.
pub const OWNER_URL_ENV: &str = "LUCID_SETTINGS_OWNER_URL";
/// The `Host` header, for an owner that gives out another port than it listens on.
pub const OWNER_HOST_ENV: &str = "LUCID_SETTINGS_OWNER_HOST";
/// The settings file that has an owner, as an absolute path.
pub const OWNED_ENV: &str = "LUCID_SETTINGS_OWNED";
/// What an engine removes from its environment at the start, so that its children do not get it.
pub const NOT_FOR_CHILDREN: [&str; 3] = [ROLE_ENV, OWNER_URL_ENV, OWNER_HOST_ENV];

/// The part of a process.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Role {
    /// The file has no owner: the process reads and writes it as before.
    None,
    /// [`crate::owner::Owner`].
    Owner,
    /// [`crate::sender::Sender`].
    Sender(OwnerAddress),
    /// [`crate::sender::Reader`].
    Reader,
}

/// Why a process does not start.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RoleError {
    /// [`ROLE_ENV`] names neither part.
    #[error("{ROLE_ENV} has to be owner or sender")]
    UnknownRole,
    /// An owner or a sender got no token.
    #[error("{ROLE_ENV} is set, but there is no token")]
    NoToken,
    /// The address or the host is not allowed.
    #[error("{0}")]
    Address(&'static str),
    /// Whether two paths are the same file cannot be told.
    #[error("{OWNED_ENV} cannot be compared with the settings file: {0}")]
    Owned(#[source] io::Error),
}

/// Where the owner listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerAddress {
    /// A loopback address with its port. The connection goes there directly, through no proxy.
    pub socket: SocketAddr,
    /// The path of the route.
    pub path: String,
    /// The `Host` header.
    pub host: String,
}

impl OwnerAddress {
    /// Reads [`OWNER_URL_ENV`] and [`OWNER_HOST_ENV`].
    ///
    /// # Errors
    /// When the address is not `http`, a loopback address in numbers, a port and a path, and nothing else.
    pub fn parse(url: &str, host: Option<&str>) -> Result<Self, RoleError> {
        const BAD: RoleError = RoleError::Address(
            "LUCID_SETTINGS_OWNER_URL has to be http, a loopback address in numbers, a port and a path",
        );
        let rest = url.strip_prefix("http://").ok_or(BAD)?;
        let (authority, path) = rest.split_at(rest.find('/').ok_or(BAD)?);
        if !path.bytes().all(|b| b.is_ascii_graphic()) || path.contains(['?', '#', '\\']) {
            return Err(BAD);
        }
        let (address, port) = authority.rsplit_once(':').ok_or(BAD)?;
        let ip = if address == "[::1]" {
            IpAddr::V6(Ipv6Addr::LOCALHOST)
        } else {
            let ip: Ipv4Addr = address.parse().map_err(|_| BAD)?;
            if !ip.is_loopback() {
                return Err(BAD);
            }
            IpAddr::V4(ip)
        };
        if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return Err(BAD);
        }
        let port: u16 = port.parse().map_err(|_| BAD)?;
        if port == 0 {
            return Err(BAD);
        }
        let host = host.unwrap_or(authority);
        if host.is_empty() || !host.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(RoleError::Address(
                "LUCID_SETTINGS_OWNER_HOST is not a Host header",
            ));
        }
        Ok(Self {
            socket: SocketAddr::new(ip, port),
            path: path.to_owned(),
            host: host.to_owned(),
        })
    }
}

/// The part of this process. `env` reads its environment and `settings_file` is the file it uses. `has_token` says
/// whether the hand-over at the start brought the token; a Rust engine takes it from nowhere else.
///
/// After this, the engine removes [`NOT_FOR_CHILDREN`] from its environment and, with a part, sets [`OWNED_ENV`] for
/// its children to [`owned_by_children`].
///
/// # Errors
/// The process stops with this message.
pub fn role(
    env: impl Fn(&str) -> Option<OsString>,
    settings_file: &Path,
    token: Option<&str>,
) -> Result<Role, RoleError> {
    if let Some(role) = env(ROLE_ENV) {
        let role = role.to_str().ok_or(RoleError::UnknownRole)?;
        let sender = match role {
            "owner" => false,
            "sender" => true,
            _ => return Err(RoleError::UnknownRole),
        };
        if token.is_none_or(str::is_empty) {
            return Err(RoleError::NoToken);
        }
        if !sender {
            return Ok(Role::Owner);
        }
        let text = |name| match env(name).map(OsString::into_string) {
            None => Ok(None),
            Some(Ok(text)) => Ok(Some(text)),
            Some(Err(_)) => Err(RoleError::Address("the owner's address is not text")),
        };
        let url = text(OWNER_URL_ENV)?.ok_or(RoleError::Address(
            "a sender needs LUCID_SETTINGS_OWNER_URL",
        ))?;
        return OwnerAddress::parse(&url, text(OWNER_HOST_ENV)?.as_deref()).map(Role::Sender);
    }
    match env(OWNED_ENV) {
        Some(owned) if !owned.is_empty() => {
            if same_file(Path::new(&owned), settings_file).map_err(RoleError::Owned)? {
                Ok(Role::Reader)
            } else {
                Ok(Role::None)
            }
        }
        _ => Ok(Role::None),
    }
}

/// The value of [`OWNED_ENV`] for the children of an engine that uses `settings_file`.
///
/// # Errors
/// When the current folder cannot be read.
pub fn owned_by_children(settings_file: &Path) -> io::Result<PathBuf> {
    std::path::absolute(settings_file)
}

/// Whether both paths are the same file, which may not exist yet: links and relative parts resolved, and without
/// letter case on Windows and macOS.
fn same_file(a: &Path, b: &Path) -> io::Result<bool> {
    let (a, b) = (resolve(a)?, resolve(b)?);
    if cfg!(any(windows, target_os = "macos")) {
        Ok(a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase())
    } else {
        Ok(a == b)
    }
}

/// The path with the links of every part that exists resolved.
fn resolve(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    let mut existing = path.as_path();
    let mut rest = Vec::new();
    loop {
        match existing.canonicalize() {
            Ok(mut resolved) => {
                resolved.extend(rest.iter().rev());
                return Ok(resolved);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else {
                    return Err(e);
                };
                rest.push(name.to_owned());
                existing = parent;
            }
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(vars: &[(&str, &str)], file: &Path, token: Option<&str>) -> Result<Role, RoleError> {
        role(
            |name| {
                let (_, value) = vars.iter().find(|(n, _)| *n == name)?;
                Some(OsString::from(value))
            },
            file,
            token,
        )
    }

    #[test]
    fn only_a_loopback_address_in_numbers_is_an_owner() {
        let ok = OwnerAddress::parse("http://127.0.0.1:4317/internal/settings/change", None)
            .expect("allowed");
        assert_eq!(ok.socket, "127.0.0.1:4317".parse().expect("an address"));
        assert_eq!(
            (ok.path.as_str(), ok.host.as_str()),
            ("/internal/settings/change", "127.0.0.1:4317")
        );
        let six = OwnerAddress::parse("http://[::1]:1/x", Some("localhost:80")).expect("allowed");
        assert_eq!((six.socket.port(), six.host.as_str()), (1, "localhost:80"));
        assert!(OwnerAddress::parse("http://127.9.8.7:1/x", None).is_ok());
        for bad in [
            "https://127.0.0.1:1/x",
            "http://localhost:1/x",
            "http://127.0.0.1/x",
            "http://127.0.0.1:1",
            "http://u@127.0.0.1:1/x",
            "http://127.0.0.1:1/x?y",
            "http://127.0.0.1:1/x#y",
            "http://10.0.0.1:1/x",
            "http://127.1:1/x",
            "http://127.0.0.1.:1/x",
            "http://[::2]:1/x",
            "http://127.0.0.1:0/x",
            "http://127.0.0.1:+1/x",
            "http://127.0.0.1:70000/x",
            "http://127.0.0.1:1/x y",
            "http://127.0.0.1:1\\@h/x",
            "",
        ] {
            assert!(OwnerAddress::parse(bad, None).is_err(), "{bad}");
        }
        assert!(OwnerAddress::parse("http://127.0.0.1:1/x", Some("a\r\nb: c")).is_err());
    }

    #[test]
    fn a_part_that_is_not_complete_stops_the_process() {
        let file = Path::new("settings.json");
        let url = (OWNER_URL_ENV, "http://127.0.0.1:1/x");
        assert_eq!(ask(&[], file, None).expect("no part"), Role::None);
        assert_eq!(
            ask(&[(ROLE_ENV, "owner")], file, Some("t")).expect("owner"),
            Role::Owner
        );
        assert!(matches!(
            ask(&[(ROLE_ENV, "sender"), url], file, Some("t")),
            Ok(Role::Sender(_))
        ));
        assert!(matches!(
            ask(&[(ROLE_ENV, "Owner")], file, Some("t")),
            Err(RoleError::UnknownRole)
        ));
        assert!(matches!(
            ask(&[(ROLE_ENV, "")], file, Some("t")),
            Err(RoleError::UnknownRole)
        ));
        assert!(matches!(
            ask(&[(ROLE_ENV, "owner")], file, Some("")),
            Err(RoleError::NoToken)
        ));
        assert!(matches!(
            ask(&[(ROLE_ENV, "sender")], file, Some("t")),
            Err(RoleError::Address(_))
        ));
    }

    #[test]
    fn a_process_with_the_same_settings_file_is_a_reader() {
        let dir =
            std::env::temp_dir().join(format!("lucid-settings-role-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("sub")).expect("a folder");
        let file = dir.join("s.json");
        let owned = |path: &Path| {
            ask(&[(OWNED_ENV, path.to_str().expect("text"))], &file, None).expect("comparable")
        };
        // The file does not have to exist.
        assert_eq!(owned(&file), Role::Reader);
        assert_eq!(owned(&dir.join("sub/../s.json")), Role::Reader);
        assert_eq!(owned(&dir.join("other.json")), Role::None);
        std::fs::write(&file, "{}").expect("a file");
        assert_eq!(owned(&dir.join("sub/../s.json")), Role::Reader);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&dir, dir.join("sub/link")).expect("a link");
            assert_eq!(owned(&dir.join("sub/link/s.json")), Role::Reader);
        }
        let other_case = if cfg!(any(windows, target_os = "macos")) {
            Role::Reader
        } else {
            Role::None
        };
        assert_eq!(owned(&dir.join("S.JSON")), other_case);
        std::fs::remove_dir_all(&dir).expect("removed");
    }
}
