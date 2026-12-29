// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The way to the engine: the socket file it listens on, and connecting to it.
//!
//! Linux, macOS and Windows all have socket files, and all tell a client which process listens on one. A connection to
//! another process than the engine that was started is sent nothing (`docs/parity/engine-start-line.md`).

use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;

use crate::proof::random_hex;

/// Where an engine takes connections.
#[derive(Debug, Clone)]
pub(crate) enum Place {
    /// One that somebody else started.
    Port(SocketAddr),
    Socket(Arc<Path>),
}

/// Both kinds of connection.
pub(crate) trait Io: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Io for T {}
pub(crate) type Stream = Box<dyn Io>;

/// Connects, and says which process listens there. A port does not tell.
pub(crate) async fn connect(place: &Place) -> io::Result<(Stream, Option<u32>)> {
    match place {
        Place::Port(addr) => {
            let stream = TcpStream::connect(addr).await?;
            // Only a delay is lost without it.
            let _ = stream.set_nodelay(true);
            Ok((Box::new(stream), None))
        }
        Place::Socket(path) => connect_to_file(path).await,
    }
}

#[cfg(unix)]
async fn connect_to_file(path: &Path) -> io::Result<(Stream, Option<u32>)> {
    let stream = loop {
        match tokio::net::UnixStream::connect(path).await {
            // The engine's queue is full. A socket file cannot be waited on for that.
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            done => break done?,
        }
    };
    let listener = stream.peer_cred()?.pid();
    let listener = listener.and_then(|pid| u32::try_from(pid).ok());
    #[cfg(target_os = "linux")]
    let listener = listener.filter(|_| listener_runs(&stream));
    Ok((Box::new(stream), listener))
}

/// Whether the process that listens at the other end runs, which Linux tells from 6.5 on.
#[cfg(target_os = "linux")]
fn listener_runs(stream: &tokio::net::UnixStream) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

    let mut fd: libc::c_int = -1;
    let mut len: libc::socklen_t = 4;
    // SAFETY: the socket is open while `stream` lives, `fd` has the four bytes that `len` says, and both outlive the call.
    let failed = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERPIDFD,
            (&raw mut fd).cast(),
            &raw mut len,
        )
    };
    if failed != 0 {
        return io::Error::last_os_error().raw_os_error() == Some(libc::ENOPROTOOPT);
    }
    // SAFETY: the call has just made this file for us, and nobody else knows of it.
    let process = unsafe { OwnedFd::from_raw_fd(fd) };
    // It can be read once the process has ended.
    let mut asked = [PollFd::new(&process, PollFlags::IN)];
    matches!(poll(&mut asked, Some(&Timespec::default())), Ok(0))
}

/// tokio has no socket files on Windows. To everything a connection is used for here they are like any other socket.
#[cfg(windows)]
async fn connect_to_file(path: &Path) -> io::Result<(Stream, Option<u32>)> {
    use socket2::{Domain, SockAddr, Socket, Type};
    use windows_sys::Win32::Networking::WinSock::WSAENOBUFS;
    let (socket, listener) = loop {
        let path = path.to_owned();
        // On a thread for calls that may wait.
        let connect = move || {
            let socket = Socket::new(Domain::UNIX, Type::STREAM, None)?;
            socket.connect(&SockAddr::unix(path)?)?;
            let listener = listener(&socket)?;
            socket.set_nonblocking(true)?;
            Ok::<_, io::Error>((socket, listener))
        };
        let connected = tokio::task::spawn_blocking(connect).await;
        match connected.map_err(io::Error::other)? {
            // The engine's queue is full.
            Err(e) if e.raw_os_error() == Some(WSAENOBUFS) => {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            done => break done?,
        }
    };
    Ok((
        Box::new(TcpStream::from_std(socket.into())?),
        Some(listener),
    ))
}

/// The process at the other end.
#[cfg(windows)]
fn listener(socket: &socket2::Socket) -> io::Result<u32> {
    use std::os::windows::io::AsRawSocket as _;
    use windows_sys::Win32::Networking::WinSock::{SOCKET, WSAIoctl};

    /// `SIO_AF_UNIX_GETPEERPID` in `afunix.h`.
    const GET_PEER_PID: u32 = 0x5800_0100;
    let handle = SOCKET::try_from(socket.as_raw_socket()).map_err(io::Error::other)?;
    let (mut pid, mut written) = (0_u32, 0_u32);
    // SAFETY: the socket is open while `socket` lives, `pid` has the four bytes the call is told of, and `written` and
    // `pid` outlive the call, which ends before it returns because it gets no OVERLAPPED.
    let failed = unsafe {
        WSAIoctl(
            handle,
            GET_PEER_PID,
            std::ptr::null(),
            0,
            (&raw mut pid).cast(),
            4,
            &raw mut written,
            std::ptr::null_mut(),
            None,
        )
    };
    if failed != 0 {
        return Err(io::Error::last_os_error());
    }
    // `written` stays 0 here, on success too. No program has the number 0.
    if pid == 0 {
        return Err(io::Error::other(
            "the system does not say which process listens",
        ));
    }
    Ok(pid)
}

/// The longest path of a socket file. The systems take 103 to 107 bytes.
const LONGEST: usize = 100;
/// `/01234567.sock`
const NAME: usize = 14;

/// The folder for the engine's socket files, open to this user only.
#[derive(Debug)]
pub struct SocketFolder {
    folder: PathBuf,
    /// Made for this run of the program.
    temporary: bool,
}

impl SocketFolder {
    /// In the data folder, one for each public port, or, when that path is too long for a socket file, a new one among
    /// the temporary files.
    ///
    /// # Errors
    /// The system gives no random name.
    pub fn new(data: &Path, public_port: u16) -> io::Result<Self> {
        let folder = data.join(format!("engine-socket-{public_port}"));
        let fits = folder
            .to_str()
            .is_some_and(|f| f.len() + NAME <= LONGEST && folder.is_absolute());
        Ok(Self {
            folder: if fits {
                folder
            } else {
                std::env::temp_dir().join(format!("lucid-{}", random_hex::<4>()?))
            },
            temporary: !fits,
        })
    }

    /// A path for the next engine. The files of earlier ones go: none of those runs any more.
    pub(crate) fn next(&self) -> io::Result<PathBuf> {
        make_private(&self.folder)?;
        for old in std::fs::read_dir(&self.folder)?.flatten() {
            let old = old.path();
            if old.extension().is_some_and(|e| e == "sock") {
                let _ = std::fs::remove_file(old);
            }
        }
        let path = self.folder.join(format!("{}.sock", random_hex::<4>()?));
        if path.to_str().is_none_or(|p| p.len() > LONGEST) {
            return Err(io::Error::other(format!(
                "the path of its socket file is too long: {}",
                path.display()
            )));
        }
        Ok(path)
    }
}

impl Drop for SocketFolder {
    fn drop(&mut self) {
        if self.temporary {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }
}

#[cfg(unix)]
fn make_private(folder: &Path) -> io::Result<()> {
    use std::fs::{DirBuilder, Permissions, create_dir_all, set_permissions, symlink_metadata};
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, PermissionsExt as _};

    if let Some(data) = folder.parent() {
        create_dir_all(data)?;
    }
    match DirBuilder::new().mode(0o700).create(folder) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        done => return done,
    }
    let there = symlink_metadata(folder)?;
    if !there.is_dir() || there.uid() != rustix::process::geteuid().as_raw() {
        return Err(io::Error::other(format!(
            "{} is not a folder of this user",
            folder.display()
        )));
    }
    set_permissions(folder, Permissions::from_mode(0o700))
}

/// It takes its rights from the folder it is in.
#[cfg(windows)]
fn make_private(folder: &Path) -> io::Result<()> {
    std::fs::create_dir_all(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The listener of the next test, in a process of its own.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "started by a_listener_that_has_ended_is_not_named"]
    fn listens_on_standard_input() {
        rustix::net::listen(std::io::stdin(), 8).expect("a socket");
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_listener_that_has_ended_is_not_named() {
        use socket2::{Domain, SockAddr, Socket, Type};
        let folder = lucid_base::short_folder::ShortFolder::new().expect("a folder");
        let file = folder.path().join("e.sock");
        let socket = Socket::new(Domain::UNIX, Type::STREAM, None).expect("a socket");
        socket
            .bind(&SockAddr::unix(&file).expect("a path"))
            .expect("binds");
        // The socket stays open here, so it takes connections after the end of the process that listens.
        let input = std::os::fd::OwnedFd::from(socket.try_clone().expect("a second one"));
        let ended = std::process::Command::new(std::env::current_exe().expect("a path"))
            .args(["--exact", "link::tests::listens_on_standard_input"])
            .args(["--ignored"])
            .stdin(input)
            .status();
        assert!(ended.expect("it runs").success());
        let (_, listener) = connect_to_file(&file).await.expect("connects");
        assert_eq!(listener, None);
        socket.listen(8).expect("listens");
        let (_, listener) = connect_to_file(&file).await.expect("connects");
        assert_eq!(listener, Some(std::process::id()), "one that runs is");
    }

    #[test]
    fn each_engine_gets_a_new_path_in_a_folder_of_the_user_and_old_files_go() {
        let short = lucid_base::short_folder::ShortFolder::new().expect("a folder");
        let data = short.path().join("data");
        let sockets = SocketFolder::new(&data, 5319).expect("a name");
        let first = sockets.next().expect("a path");
        let own = data.join("engine-socket-5319");
        assert_eq!(first.parent(), Some(own.as_path()));
        let beside = SocketFolder::new(&data, 5320).expect("a name");
        let beside = beside.next().expect("a path");
        std::fs::write(&beside, "").expect("written");
        let other = own.join("other.txt");
        for file in [&first, &other] {
            std::fs::write(file, "").expect("written");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let open = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&own, open).expect("it is ours");
        }
        assert_ne!(sockets.next().expect("a path"), first);
        assert!(!first.exists(), "the file of an engine that is gone");
        assert!(other.exists(), "nothing else is removed");
        assert!(beside.exists(), "nor the file of an engine on another port");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |p: &Path| p.metadata().expect("there").permissions().mode() & 0o777;
            assert_eq!(mode(&own), 0o700, "closed again");
            // A link in its place is not followed.
            std::fs::remove_dir_all(&own).expect("it is ours");
            std::fs::create_dir(data.join("elsewhere")).expect("a folder");
            std::os::unix::fs::symlink(data.join("elsewhere"), &own).expect("a link");
            let refused = sockets.next().expect_err("a link");
            assert!(
                refused.to_string().contains("not a folder of this user"),
                "{refused}"
            );
        }
        std::fs::remove_dir_all(&data).expect("it is ours");
    }

    #[test]
    fn a_long_data_folder_is_replaced_by_a_temporary_one() {
        let data = std::env::temp_dir().join("d".repeat(LONGEST));
        let sockets = SocketFolder::new(&data, 5319).expect("a name");
        let path = sockets.next().expect("a path");
        assert!(
            path.to_str().is_some_and(|p| p.len() <= LONGEST),
            "{path:?}"
        );
        assert!(!data.exists(), "nothing is made there");
        let folder = path.parent().expect("a folder").to_owned();
        assert!(folder.is_dir(), "it is there");
        drop(sockets);
        assert!(!folder.exists(), "it goes with the program");
    }
}
