// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The check and the download against a feed server on this computer.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use lucid_updater::{Downloaded, Error, InstallKind, Source, Updates, remove_others};
use sha2::{Digest as _, Sha512};

/// What the server does with a request for the installer.
#[derive(Clone)]
enum File {
    /// Sends the bytes, from the asked byte on.
    Ranged(Vec<u8>),
    /// Sends the bytes whole, whatever was asked.
    Whole(Vec<u8>),
    /// Says the whole size, sends this many bytes and closes.
    Cut(Vec<u8>, usize),
    Redirect(String),
}

struct Server {
    url: String,
    file: Arc<Mutex<File>>,
    /// The `Range` header of each installer request, empty without one.
    ranges: Arc<Mutex<Vec<String>>>,
}

fn feed(version: &str, bytes: &[u8]) -> String {
    format!(
        "version: {version}\nfiles:\n  - url: L-x86_64.AppImage\n    sha512: {}\n    size: {}\n",
        STANDARD.encode(Sha512::digest(bytes)),
        bytes.len()
    )
}

fn answer(stream: &mut TcpStream, head: &str, body: &[u8], said: usize) {
    let _ = write!(
        stream,
        "HTTP/1.1 {head}\r\nContent-Length: {said}\r\nConnection: close\r\n\r\n"
    );
    let _ = stream.write_all(body);
}

fn serve(text: String, file: File) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}/feed/", listener.local_addr().expect("address"));
    let server = Server {
        url,
        file: Arc::new(Mutex::new(file)),
        ranges: Arc::default(),
    };
    let (file, ranges) = (Arc::clone(&server.file), Arc::clone(&server.ranges));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.expect("connection");
            let mut lines = BufReader::new(stream.try_clone().expect("clone")).lines();
            let first = lines.next().and_then(Result::ok).unwrap_or_default();
            let range = lines
                .map_while(Result::ok)
                .take_while(|l| !l.is_empty())
                .find_map(|l| l.to_lowercase().strip_prefix("range: ").map(str::to_owned))
                .unwrap_or_default();
            if first.contains("/feed/latest-linux.yml") {
                answer(&mut stream, "200 OK", text.as_bytes(), text.len());
                continue;
            }
            ranges.lock().expect("lock").push(range.clone());
            let file = file.lock().expect("lock").clone();
            match file {
                File::Ranged(bytes) => {
                    let from: usize = range
                        .strip_prefix("bytes=")
                        .and_then(|r| r.trim_end_matches('-').parse().ok())
                        .unwrap_or(0);
                    let head = if from == 0 {
                        "200 OK".to_owned()
                    } else {
                        format!(
                            "206 Partial Content\r\nContent-Range: bytes {from}-{}/{}",
                            bytes.len() - 1,
                            bytes.len()
                        )
                    };
                    answer(&mut stream, &head, &bytes[from..], bytes.len() - from);
                }
                File::Whole(bytes) => answer(&mut stream, "200 OK", &bytes, bytes.len()),
                File::Cut(bytes, sent) => {
                    answer(&mut stream, "200 OK", &bytes[..sent], bytes.len());
                }
                File::Redirect(to) => {
                    answer(&mut stream, &format!("302 Found\r\nLocation: {to}"), b"", 0);
                }
            }
        }
    });
    server
}

fn bytes() -> Vec<u8> {
    (0..200_000_u32).flat_map(u32::to_le_bytes).collect()
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lucid-updates-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn fetch(server: &Server, updates: &Path) -> Result<Downloaded, Error> {
    let client = Updates::new(Source::mirror(&server.url).expect("mirror"))?;
    let release = client.latest("linux", "1.0.0")?;
    let asset = release.asset(InstallKind::Appimage)?;
    client.download(&asset, updates, &mut |_, _| {})
}

#[test]
fn the_file_of_the_feed_arrives_with_progress_and_older_downloads_go() {
    let dir = temp("whole");
    let server = serve(feed("1.1.0", &bytes()), File::Ranged(bytes()));
    for name in ["0.9.0-0011223344556677", "1.0.0-0011223344556677"] {
        std::fs::create_dir_all(dir.join(name)).expect("old");
    }
    let client = Updates::new(Source::mirror(&server.url).expect("mirror")).expect("client");
    let release = client.latest("linux", "1.0.0").expect("feed");
    assert_eq!(release.version, "1.1.0");
    let asset = release.asset(InstallKind::Appimage).expect("asset");
    let mut seen = Vec::new();
    let got = client
        .download(&asset, &dir, &mut |done, total| {
            seen.push((done, total));
        })
        .expect("downloaded");
    assert_eq!(std::fs::read(&got.path).expect("file"), bytes());
    assert!(
        seen.is_sorted() && seen.last() == Some(&(800_000, 800_000)),
        "{seen:?}"
    );
    // Another process downloads: its file stays.
    let held = std::fs::File::create(dir.join("lock")).expect("lock");
    held.lock().expect("held");
    remove_others(&dir, &["1.1.0", "1.0.0"]);
    assert!(dir.join("0.9.0-0011223344556677").exists());
    drop(held);
    remove_others(&dir, &["1.1.0", "1.0.0"]);
    assert!(
        !dir.join("0.9.0-0011223344556677").exists(),
        "an older download stayed"
    );
    assert!(
        dir.join("1.0.0-0011223344556677").exists(),
        "the way back was removed"
    );
    // Asked again, the file that is there is taken.
    fetch(&server, &dir).expect("again");
    assert_eq!(server.ranges.lock().expect("lock").len(), 1);
    // A file changed on disk after the download is not run.
    std::fs::write(&got.path, b"other").expect("tamper");
    assert!(matches!(got.open_checked(), Err(Error::Mismatch)));
    assert!(matches!(got.open_checked(), Err(Error::Gone)));
    std::fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn a_wrong_hash_is_deleted_and_never_opened() {
    let dir = temp("hash");
    let mut other = bytes();
    other[5] ^= 1;
    let server = serve(feed("1.1.0", &bytes()), File::Ranged(other));
    assert!(matches!(fetch(&server, &dir), Err(Error::Mismatch)));
    let left: Vec<_> = walk(&dir)
        .into_iter()
        .filter(|p| !p.ends_with("lock"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    std::fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn more_bytes_than_the_feed_says_are_not_taken() {
    let dir = temp("long");
    let mut long = bytes();
    long.extend_from_slice(b"more");
    let server = serve(feed("1.1.0", &bytes()), File::Whole(long));
    assert!(matches!(fetch(&server, &dir), Err(Error::Mismatch)));
    std::fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn a_cut_download_is_continued_where_it_stopped() {
    let dir = temp("cut");
    let server = serve(feed("1.1.0", &bytes()), File::Cut(bytes(), 123_456));
    let cut = fetch(&server, &dir);
    assert!(matches!(cut, Err(Error::Offline(_))), "{cut:?}");
    *server.file.lock().expect("lock") = File::Ranged(bytes());
    let got = fetch(&server, &dir).expect("continued");
    assert_eq!(std::fs::read(got.path).expect("file"), bytes());
    assert_eq!(server.ranges.lock().expect("lock")[1], "bytes=123456-");
    std::fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn a_server_without_ranges_sends_it_all_again() {
    let dir = temp("no-range");
    let server = serve(feed("1.1.0", &bytes()), File::Cut(bytes(), 1000));
    assert!(fetch(&server, &dir).is_err());
    *server.file.lock().expect("lock") = File::Whole(bytes());
    let got = fetch(&server, &dir).expect("again");
    assert_eq!(std::fs::read(got.path).expect("file"), bytes());
    std::fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn a_damaged_part_is_started_again_once() {
    let dir = temp("damaged");
    let server = serve(feed("1.1.0", &bytes()), File::Cut(bytes(), 1000));
    assert!(fetch(&server, &dir).is_err());
    let part = walk(&dir)
        .into_iter()
        .find(|p| p.extension().is_some_and(|e| e == "part"))
        .expect("part");
    std::fs::write(part, vec![7; 1000]).expect("damage");
    *server.file.lock().expect("lock") = File::Ranged(bytes());
    let got = fetch(&server, &dir).expect("from zero");
    assert_eq!(std::fs::read(got.path).expect("file"), bytes());
    std::fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn a_redirect_to_another_host_is_not_followed() {
    let dir = temp("redirect");
    let other = serve(String::new(), File::Ranged(bytes()));
    // The same port would be the same host: `localhost` is another name, so another origin.
    let elsewhere = format!("{}L-x86_64.AppImage", other.url).replace("127.0.0.1", "localhost");
    let server = serve(feed("1.1.0", &bytes()), File::Redirect(elsewhere));
    let got = fetch(&server, &dir);
    assert!(
        matches!(&got, Err(Error::Refused(h)) if h == "localhost"),
        "{got:?}"
    );
    assert!(
        other.ranges.lock().expect("lock").is_empty(),
        "it was asked"
    );
    std::fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn an_unreachable_feed_says_so() {
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .expect("port")
        .port();
    let client = Updates::new(Source::mirror(&format!("http://127.0.0.1:{port}/")).expect("url"))
        .expect("client");
    let got = client.latest("linux", "1.0.0");
    assert!(matches!(got, Err(Error::Offline(_))), "{got:?}");
}

#[test]
fn a_second_process_waits_for_the_first() {
    let dir = temp("busy");
    let server = serve(feed("1.1.0", &bytes()), File::Ranged(bytes()));
    std::fs::create_dir_all(&dir).expect("dir");
    let held = std::fs::File::create(dir.join("lock")).expect("lock");
    held.lock().expect("held");
    assert!(matches!(fetch(&server, &dir), Err(Error::Busy)));
    drop(held);
    fetch(&server, &dir).expect("free again");
    std::fs::remove_dir_all(dir).expect("cleanup");
}

/// A symlink to `/dev/full` stands for a disk without room.
#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_says_so_and_leaves_nothing_behind() {
    let dir = temp("full");
    let server = serve(feed("1.1.0", &bytes()), File::Cut(bytes(), 1000));
    assert!(fetch(&server, &dir).is_err());
    let part = walk(&dir)
        .into_iter()
        .find(|p| p.extension().is_some_and(|e| e == "part"))
        .expect("part");
    std::fs::remove_file(&part).expect("remove");
    std::os::unix::fs::symlink("/dev/full", &part).expect("link");
    *server.file.lock().expect("lock") = File::Ranged(bytes());
    let got = fetch(&server, &dir).expect_err("no room");
    assert!(got.to_string().starts_with("The disk is full"), "{got}");
    assert!(!part.is_symlink(), "what was written stayed");
    std::fs::remove_dir_all(dir).expect("cleanup");
}

#[cfg(unix)]
#[test]
fn a_read_only_data_folder_says_which() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let dir = temp("read-only");
    let server = serve(feed("1.1.0", &bytes()), File::Ranged(bytes()));
    std::fs::create_dir_all(&dir).expect("dir");
    // Root writes anywhere.
    if std::fs::metadata(&dir).expect("meta").uid() == 0 {
        return;
    }
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    let got = fetch(&server, &dir).expect_err("read-only");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    assert!(matches!(got, Error::Disk { .. }), "{got:?}");
    assert!(
        got.to_string().contains(&dir.display().to_string()),
        "{got}"
    );
    std::fs::remove_dir_all(dir).expect("cleanup");
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files
}
