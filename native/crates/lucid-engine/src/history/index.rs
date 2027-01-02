// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The transcripts under one root, `<root>/<folder>/*.jsonl`, each parsed once per change of its time or size: the
//! session index of `desktop/sessions.ts`. A list looks at the whole tree, so what another program just moved, wrote
//! or removed is seen; one session is looked up without that. Links are followed, for reading. What changes files
//! asks [`within`] first.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::list::norm;
use super::text::{Parsed, parse_session_text};
use crate::usage::js;

/// One transcript and the state of the file it was read from.
#[derive(Debug)]
pub(super) struct Transcript {
    pub(super) path: PathBuf,
    /// Its file name.
    pub(super) name: String,
    /// The name of its folder under the root.
    pub(super) folder: Arc<str>,
    pub(super) mtime_ms: f64,
    size: u64,
    /// Where it ran, as folders are compared ([`super::list::norm`]).
    pub(super) cwd: String,
    /// The last read of the file failed. `parsed` is what an earlier one gave, if there was one, and the next
    /// request reads the file again.
    pub(super) unreadable: bool,
    pub(super) parsed: Parsed,
}

impl Transcript {
    /// Whether `id` names this transcript.
    fn is(&self, id: &str) -> bool {
        let parsed = &self.parsed;
        parsed.meta.as_ref().is_some_and(|m| m.id == id)
            || self.name == id
            || parsed.record_id == id
    }
}

/// The transcripts of one root by path.
type Known = HashMap<OsString, Arc<Transcript>>;

/// What has been parsed, by root.
#[derive(Debug, Default)]
pub(super) struct Index {
    cache: Mutex<HashMap<PathBuf, Known>>,
}

/// Whether `path`, with every link resolved, lies under `root`, itself resolved.
pub(super) fn within(root: &Path, path: &Path) -> bool {
    let Ok(root) = fs::canonicalize(root) else {
        return false;
    };
    fs::canonicalize(path).is_ok_and(|real| real != root && real.starts_with(&root))
}

/// What `dir` holds.
fn entries(dir: &Path) -> impl Iterator<Item = fs::DirEntry> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
}

/// A directory entry that is a transcript by its name, with that name and its folder's.
type Named = (fs::DirEntry, String, Arc<str>);

/// Every transcript name of `root`. No file is asked about.
fn names(root: &Path) -> Vec<Named> {
    let mut named = Vec::new();
    for dir in entries(root) {
        // A link may lead to a folder; what leads elsewhere has no entries to read.
        if !dir.file_type().is_ok_and(|k| k.is_dir() || k.is_symlink()) {
            continue;
        }
        let Ok(folder) = dir.file_name().into_string() else {
            continue;
        };
        let folder: Arc<str> = folder.into();
        named.extend(entries(&dir.path()).filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            name.strip_suffix(".jsonl")?;
            Some((entry, name, Arc::clone(&folder)))
        }));
    }
    named
}

/// A file the walk saw.
struct Found {
    path: PathBuf,
    name: String,
    folder: Arc<str>,
    mtime_ms: f64,
    size: u64,
}

/// What the walk asks of one directory entry: the state of the file.
fn stat((entry, name, folder): &Named) -> Option<Found> {
    let path = entry.path();
    // Asked of the open folder, which costs less than the whole path again.
    let meta = match entry.file_type() {
        Ok(kind) if !kind.is_symlink() => entry.metadata(),
        _ => fs::metadata(&path),
    };
    let meta = meta.ok().filter(fs::Metadata::is_file)?;
    Some(Found {
        path,
        name: name.clone(),
        folder: Arc::clone(folder),
        mtime_ms: js::mtime_ms(&meta),
        size: meta.len(),
    })
}

/// Every transcript of `root`.
fn walk(root: &Path) -> Vec<Found> {
    // A stat of every file is most of what a request costs, so many are shared out.
    on_threads(&names(root), 256, stat)
        .into_iter()
        .flatten()
        .collect()
}

/// `work` for every item, in order, on as many threads as the machine gives when there are at least `least`.
fn on_threads<T: Sync, R: Send>(
    items: &[T],
    least: usize,
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(8);
    if items.len() < least || threads < 2 {
        return items.iter().map(work).collect();
    }
    let work = &work;
    std::thread::scope(|scope| {
        let parts: Vec<_> = items
            .chunks(items.len().div_ceil(threads))
            .map(|part| scope.spawn(move || part.iter().map(work).collect::<Vec<_>>()))
            .collect();
        parts
            .into_iter()
            .flat_map(|p| p.join().expect("the work does not panic"))
            .collect()
    })
}

/// The transcript of a file that was just seen; `None` when it is gone since. A read that fails says nothing about
/// what the file holds: what was read `before` stays.
fn read(found: &Found, before: Option<&Transcript>) -> Option<Arc<Transcript>> {
    let (parsed, unreadable) = match fs::read(&found.path) {
        Ok(bytes) => (
            parse_session_text(&String::from_utf8_lossy(&bytes), &found.name),
            false,
        ),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(_) => {
            let earlier = before.map_or_else(
                || Parsed {
                    record_id: found.name.clone(),
                    ..Parsed::default()
                },
                |t| t.parsed.clone(),
            );
            (earlier, true)
        }
    };
    Some(Arc::new(Transcript {
        path: found.path.clone(),
        name: found.name.clone(),
        folder: Arc::clone(&found.folder),
        mtime_ms: found.mtime_ms,
        size: found.size,
        cwd: norm(&parsed.scwd),
        unreadable,
        parsed,
    }))
}

impl Index {
    fn cache(&self) -> MutexGuard<'_, HashMap<PathBuf, Known>> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every transcript under `root`, newest first.
    pub(super) fn scan(&self, root: &Path) -> Vec<Arc<Transcript>> {
        // Not under the lock: a lookup does not wait for a walk.
        let found = walk(root);
        // Held over the parsing: requests that come together parse a changed file once.
        let mut cache = self.cache();
        let known = cache.get(root);
        let mut all = Vec::with_capacity(found.len());
        let mut changed = Vec::new();
        for file in &found {
            let before = known.and_then(|k| k.get(file.path.as_os_str()));
            match before {
                Some(t)
                    if !t.unreadable
                        && t.mtime_ms.to_bits() == file.mtime_ms.to_bits()
                        && t.size == file.size =>
                {
                    all.push(Arc::clone(t));
                }
                _ => changed.push((file, before)),
            }
        }
        let moved = !changed.is_empty() || known.map_or(0, HashMap::len) != all.len();
        all.extend(
            on_threads(&changed, 2, |(file, before)| {
                read(file, before.map(|t| &**t))
            })
            .into_iter()
            .flatten(),
        );
        if moved {
            let kept = all
                .iter()
                .map(|t| (t.path.clone().into_os_string(), Arc::clone(t)))
                .collect();
            cache.insert(root.to_path_buf(), kept);
        }
        drop(cache);
        all.sort_unstable_by(|a, b| {
            b.mtime_ms
                .total_cmp(&a.mtime_ms)
                .then_with(|| a.path.cmp(&b.path))
        });
        all
    }

    /// The file of session `id` under `root`, found without looking at every file: in what is already parsed, else
    /// among the files named for it (`<time>_<id>.jsonl`). An id is only ever compared, never made into a path.
    pub(super) fn quick(&self, id: &str, root: &Path) -> Option<PathBuf> {
        if id.is_empty() {
            return None;
        }
        let known = self.cache().get(root).and_then(|known| {
            known
                .values()
                .filter(|t| t.is(id))
                .max_by(|a, b| a.mtime_ms.total_cmp(&b.mtime_ms))
                .map(|t| t.path.clone())
        });
        if let Some(path) = known.filter(|p| p.is_file()) {
            return Some(path);
        }
        names(root)
            .iter()
            .filter(|(_, name, _)| {
                name == id
                    || name
                        .strip_suffix(".jsonl")
                        .is_some_and(|stem| stem.ends_with(id))
            })
            .filter_map(stat)
            .filter_map(|file| read(&file, None))
            .filter(|t| t.is(id))
            .max_by(|a, b| a.mtime_ms.total_cmp(&b.mtime_ms))
            .map(|t| t.path.clone())
    }

    /// The file of session `id` under `root`, wherever its name is.
    pub(super) fn search_all(&self, id: &str, root: &Path) -> Option<PathBuf> {
        self.scan(root)
            .iter()
            .find(|t| t.is(id))
            .map(|t| t.path.clone())
    }

    /// The file of session `id` under `root`.
    pub(super) fn find(&self, id: &str, root: &Path) -> Option<PathBuf> {
        self.quick(id, root).or_else(|| self.search_all(id, root))
    }
}

/// The sibling of the sessions folder that holds what was archived (`archiveRootFor`).
pub(super) fn archive_root(root: &Path) -> PathBuf {
    let mut name = root.as_os_str().to_owned();
    name.push("-archive");
    PathBuf::from(name)
}
