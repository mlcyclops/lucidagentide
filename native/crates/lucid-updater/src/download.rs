// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The check and the download. A download lies in `updates/<version>-<hash>/`, as `<name>.part` until its
//! size and sha512 are the feed's; a part left by a closed app or a cut line is continued.

use std::fmt::Write as _;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Read as _, Seek as _, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest as _, Sha512};
use url::Url;

use crate::feed::{self, FeedFile};
use crate::net::{self, Net};
use crate::{Error, InstallKind, Source};

/// A feed larger than this is no feed.
const FEED_LIMIT: usize = 1 << 20;
/// How long the whole feed may take. A server that only trickles would keep a check from ending.
const FEED_TIME: Duration = Duration::from_secs(120);

/// The client of one feed. Blocks the calling thread; run it on a thread of its own.
#[derive(Debug)]
pub struct Updates {
    source: Source,
    net: Net,
    runtime: tokio::runtime::Runtime,
}

/// What the feed offers.
#[derive(Debug)]
pub struct Release {
    /// Its version.
    pub version: String,
    /// Where the feed's files are named from.
    base: Url,
    files: Vec<FeedFile>,
}

/// The file of a release that this install takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    version: String,
    url: Url,
    name: String,
    sha512: [u8; 64],
    size: u64,
}

/// A downloaded file whose size and hash were the feed's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Downloaded {
    /// Where it is.
    pub path: PathBuf,
    sha512: [u8; 64],
    size: u64,
}

impl Release {
    /// The file `kind` installs.
    ///
    /// # Errors
    ///
    /// [`Error::Feed`] when the release has none, or names it in a way that is no file name.
    pub fn asset(&self, kind: InstallKind) -> Result<Asset, Error> {
        let suffix = match kind {
            InstallKind::Nsis => "Setup.exe",
            InstallKind::Appimage => ".AppImage",
            _ => return Err(Error::Feed("this install takes no file".to_owned())),
        };
        let none = || Error::Feed(format!("it has no file ending in {suffix}"));
        let (file, url) = self
            .files
            .iter()
            // Another processor's build of the same kind is not for this one.
            .filter(|f| f.url.ends_with(suffix) && !f.url.contains("arm64"))
            .find_map(|f| Some((f, self.base.join(&f.url).ok()?)))
            .ok_or_else(none)?;
        let name = url
            .path_segments()
            .and_then(Iterator::last)
            .filter(|n| {
                !n.starts_with('.')
                    && n.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            })
            .ok_or_else(none)?
            .to_owned();
        Ok(Asset {
            version: self.version.clone(),
            url,
            name,
            sha512: file.sha512,
            size: file.size,
        })
    }
}

impl Asset {
    /// The folder of this file under `updates`.
    fn folder(&self, updates: &Path) -> PathBuf {
        let mut name = format!("{}-", self.version);
        for byte in &self.sha512[..8] {
            // Writing into a String cannot fail.
            let _ = write!(name, "{byte:02x}");
        }
        updates.join(name)
    }
}

impl Downloaded {
    /// Opens the file for running or copying it, after comparing its size and sha512 once more. On Windows
    /// nobody can write it while the handle lives.
    ///
    /// # Errors
    ///
    /// [`Error::Mismatch`] when it is no longer what was downloaded; it is deleted then. [`Error::Gone`] when it is
    /// not there, [`Error::Disk`] when it cannot be read.
    pub fn open_checked(&self) -> Result<File, Error> {
        self.read_checked(&mut io::sink(), &self.path)
    }

    /// Copies the file into `to` at `at`, comparing the size and sha512 of what is copied. The errors are those of
    /// [`Self::open_checked`].
    pub(crate) fn copy_checked(&self, to: &mut File, at: &Path) -> Result<(), Error> {
        self.read_checked(to, at).map(drop)
    }

    /// Passes the file to `to`, which writes at `at`, and compares what was read.
    fn read_checked(&self, to: &mut dyn Write, at: &Path) -> Result<File, Error> {
        let disk = |path: &Path, source| Error::Disk {
            path: path.to_owned(),
            source,
        };
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            // FILE_SHARE_READ alone: others may read and start it, not change, rename or delete it.
            options.share_mode(1);
        }
        let mut file = options.open(&self.path).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => Error::Gone,
            _ => disk(&self.path, e),
        })?;
        let mut hash = Sha512::new();
        let size = hash_into(&mut file, &mut hash, to).map_err(|e| disk(at, e))?;
        if size != self.size || hash.finalize()[..] != self.sha512 {
            drop(file);
            let _ = std::fs::remove_file(&self.path);
            return Err(Error::Mismatch);
        }
        Ok(file)
    }
}

/// A length in memory as a file offset.
fn length(n: usize) -> u64 {
    u64::try_from(n).expect("a buffer is far smaller than 2^64 bytes")
}

/// Reads `file` to its end into `hash` and `to`; returns how many bytes that were.
fn hash_into(file: &mut File, hash: &mut Sha512, to: &mut dyn Write) -> io::Result<u64> {
    let mut buffer = vec![0; 1 << 16];
    let mut size = 0;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            return Ok(size);
        }
        hash.update(&buffer[..n]);
        to.write_all(&buffer[..n])?;
        size += length(n);
    }
}

impl Updates {
    /// A client of `source`.
    ///
    /// # Errors
    ///
    /// [`Error::Client`] when the system's certificate store or the runtime cannot be set up.
    pub fn new(source: Source) -> Result<Self, Error> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| Error::Client(e.to_string()))?;
        Ok(Self {
            source,
            net: Net::new()?,
            runtime,
        })
    }

    /// The newest release of the feed, for a build of `running` on `platform` (Node's name).
    ///
    /// # Errors
    ///
    /// When the feed cannot be reached or read.
    pub fn latest(&self, platform: &str, running: &str) -> Result<Release, Error> {
        self.latest_within(FEED_TIME, platform, running)
    }

    fn latest_within(
        &self,
        limit: Duration,
        platform: &str,
        running: &str,
    ) -> Result<Release, Error> {
        let ask = async {
            let base = match &self.source {
                Source::Mirror(url) => url.clone(),
                Source::Github => {
                    let folder = if feed::channel(running).is_some() {
                        let atom = url_of(&format!("{}/releases.atom", feed::REPOSITORY))?;
                        let atom = self.text(atom).await?.1;
                        let tag = feed::pick_tag(&atom, running)
                            .ok_or_else(|| Error::Feed("it lists no release".to_owned()))?;
                        format!("download/{tag}")
                    } else {
                        "latest/download".to_owned()
                    };
                    url_of(&format!("{}/releases/{folder}/", feed::REPOSITORY))?
                }
            };
            let url = base
                .join(feed::feed_name(platform))
                .map_err(|e| Error::Feed(e.to_string()))?;
            let (_, text) = self.text(url).await?;
            let found = feed::parse(&text).map_err(|why| Error::Feed(why.to_owned()))?;
            Ok(Release {
                version: found.version,
                base,
                files: found.files,
            })
        };
        self.runtime
            // Inside: a timer needs the runtime it is made in.
            .block_on(async { tokio::time::timeout(limit, ask).await })
            .map_err(|_| Error::Offline("it took too long".to_owned()))?
    }

    /// A small text file, and where it was found.
    async fn text(&self, url: Url) -> Result<(Url, String), Error> {
        let (at, answer) = self.net.get(&self.source, url, 0).await?;
        let mut body = answer.into_body();
        let mut text = Vec::new();
        while let Some(part) = net::next(&mut body).await? {
            if text.len() + part.len() > FEED_LIMIT {
                return Err(Error::Feed("it is too large".to_owned()));
            }
            text.extend_from_slice(&part);
        }
        String::from_utf8(text)
            .map(|t| (at, t))
            .map_err(|_| Error::Feed("it is no text".to_owned()))
    }

    /// Brings `asset` into `updates`, continuing what is there. `progress` gets the bytes present and the
    /// file's size. Downloads of other versions stay, for one may still be on offer: [`remove_others`].
    ///
    /// # Errors
    ///
    /// [`Error::Busy`] while another process downloads into `updates`; else why the file did not arrive. A cut
    /// transfer keeps what came, for the next try.
    pub fn download(
        &self,
        asset: &Asset,
        updates: &Path,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Downloaded, Error> {
        let folder = asset.folder(updates);
        let disk = |source| Error::Disk {
            path: folder.join(&asset.name),
            source,
        };
        std::fs::create_dir_all(&folder).map_err(disk)?;
        // Held until this function returns; the system frees it when the process ends.
        let lock = File::create(updates.join("lock")).map_err(disk)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(Error::Busy),
            Err(TryLockError::Error(e)) => return Err(disk(e)),
        }
        let done = Downloaded {
            path: folder.join(&asset.name),
            sha512: asset.sha512,
            size: asset.size,
        };
        if done.open_checked().is_err() {
            let part = folder.join(format!("{}.part", asset.name));
            self.runtime
                .block_on(self.fetch(asset, &part, progress))
                .inspect_err(|e| {
                    // What a full disk holds of it only keeps the disk full.
                    if matches!(e, Error::Disk { source, .. } if source.kind() == io::ErrorKind::StorageFull)
                    {
                        let _ = std::fs::remove_file(&part);
                    }
                })?;
            std::fs::rename(&part, &done.path).map_err(disk)?;
        }
        progress(asset.size, asset.size);
        Ok(done)
    }

    /// Writes the whole of `asset` to `part`, from where `part` ends.
    async fn fetch(
        &self,
        asset: &Asset,
        part: &Path,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), Error> {
        let disk = |source| Error::Disk {
            path: part.to_owned(),
            source,
        };
        // A part that does not end in the right hash may be an older attempt's damage: once more from zero.
        for _ in 0..2 {
            // Not `append`: Windows refuses to shorten a file opened so.
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(part)
                .map_err(disk)?;
            let mut hash = Sha512::new();
            let mut have = file.metadata().map_err(disk)?.len();
            if have > asset.size {
                file.set_len(0).map_err(disk)?;
                have = 0;
            } else if have > 0 {
                have = hash_into(&mut file, &mut hash, &mut io::sink()).map_err(disk)?;
            }
            let continued = have > 0;
            if have < asset.size {
                let (_, answer) = self.net.get(&self.source, asset.url.clone(), have).await?;
                let status = answer.status().as_u16();
                let starts = answer
                    .headers()
                    .get(hyper::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|v| v.starts_with(&format!("bytes {have}-")));
                if status == 416 || (status == 206 && !starts) {
                    file.set_len(0).map_err(disk)?;
                    continue;
                }
                if status != 206 && have > 0 {
                    // The server sends it all again.
                    file.set_len(0).map_err(disk)?;
                    file.rewind().map_err(disk)?;
                    hash = Sha512::new();
                    have = 0;
                }
                progress(have, asset.size);
                let mut body = answer.into_body();
                while let Some(chunk) = net::next(&mut body).await? {
                    have += length(chunk.len());
                    if have > asset.size {
                        drop(file);
                        let _ = std::fs::remove_file(part);
                        return Err(Error::Mismatch);
                    }
                    file.write_all(&chunk).map_err(disk)?;
                    hash.update(&chunk);
                    progress(have, asset.size);
                }
                if have < asset.size {
                    return Err(Error::Offline(format!(
                        "the transfer ended after {have} of {} bytes",
                        asset.size
                    )));
                }
                file.sync_all().map_err(disk)?;
            }
            if hash.finalize()[..] == asset.sha512 {
                return Ok(());
            }
            drop(file);
            std::fs::remove_file(part).map_err(disk)?;
            if !continued {
                break;
            }
        }
        Err(Error::Mismatch)
    }
}

fn url_of(text: &str) -> Result<Url, Error> {
    Url::parse(text).map_err(|e| Error::Feed(e.to_string()))
}

/// The downloaded Setup of `version` that is still under `updates`: the way back from the one after it.
pub fn kept_file(updates: &Path, version: &str) -> Option<PathBuf> {
    let folders = std::fs::read_dir(updates).ok()?.flatten();
    folders
        .filter(|f| {
            f.file_name()
                .to_str()
                .and_then(|n| n.rsplit_once('-'))
                .is_some_and(|(v, _)| v == version)
        })
        .find_map(|f| {
            std::fs::read_dir(f.path())
                .ok()?
                .flatten()
                .map(|e| e.path())
                .find(|p| p.to_str().is_some_and(|p| p.ends_with("Setup.exe")))
        })
}

/// Removes the download folders of every version but `keep`. What cannot be removed stays, and everything does
/// while another process downloads.
pub fn remove_others(updates: &Path, keep: &[&str]) {
    let lock = File::create(updates.join("lock"));
    if !lock.as_ref().is_ok_and(|l| l.try_lock().is_ok()) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(updates) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let kept = name.to_str().is_some_and(|n| {
            // `<version>-<16 hex>`; a version has dashes of its own.
            n.rsplit_once('-')
                .is_some_and(|(version, _)| keep.contains(&version))
        });
        if !kept && entry.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The file at `path` as a download that was checked.
    pub(crate) fn downloaded(path: &Path) -> Downloaded {
        let bytes = std::fs::read(path).expect("read");
        Downloaded {
            path: path.to_owned(),
            sha512: Sha512::digest(&bytes).into(),
            size: length(bytes.len()),
        }
    }

    /// Each byte comes well within the silence a server is allowed.
    #[test]
    fn a_feed_that_only_trickles_ends_the_check() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}/", listener.local_addr().expect("address"));
        std::thread::spawn(move || {
            let mut stream = listener.accept().expect("connection").0;
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n");
            while stream.write_all(b"#").is_ok() {
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let client = Updates::new(Source::mirror(&url).expect("mirror")).expect("client");
        let begun = std::time::Instant::now();
        let got = client.latest_within(Duration::from_millis(300), "linux", "1.0.0");
        assert!(matches!(got, Err(Error::Offline(_))), "{got:?}");
        assert!(begun.elapsed() < Duration::from_secs(10));
    }

    /// The Setup is started while its handle is held: Windows must let it start and nobody change it.
    #[cfg(windows)]
    #[test]
    fn a_held_download_can_be_started_and_not_be_changed() {
        let dir = std::env::temp_dir().join(format!("lucid-held-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("held.exe");
        let system = std::env::var_os("SystemRoot").expect("SystemRoot");
        std::fs::copy(Path::new(&system).join("System32/cmd.exe"), &path).expect("copy");
        let file = downloaded(&path);
        let held = file.open_checked().expect("checked");
        assert!(std::fs::write(&path, b"other").is_err(), "it was changed");
        assert!(std::fs::remove_file(&path).is_err(), "it was removed");
        let started = std::process::Command::new(&path)
            .args(["/c", "exit", "7"])
            .status();
        assert_eq!(started.expect("started").code(), Some(7));
        drop(held);
        std::fs::remove_dir_all(dir).expect("cleanup");
    }
}
