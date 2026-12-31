// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The transcripts under one root, `<root>/<folder>/*.jsonl`, each parsed once per change of its time or size: the
//! session index of `desktop/sessions.ts`. Every request looks at the whole tree, so what another program just moved,
//! wrote or removed is seen. Nothing outside the root is ever read: a link that leads out of it is passed over.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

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
    pub(super) parsed: Parsed,
}

/// What has been parsed, by root and path.
#[derive(Debug, Default)]
pub(super) struct Index {
    cache: Mutex<HashMap<PathBuf, HashMap<OsString, Arc<Transcript>>>>,
}

/// Whether `path`, with every link resolved, lies under `root`, itself resolved.
pub(super) fn within(root: &Path, path: &Path) -> bool {
    fs::canonicalize(path).is_ok_and(|real| real != root && real.starts_with(root))
}

/// What `dir` holds.
fn entries(dir: &Path) -> impl Iterator<Item = fs::DirEntry> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
}

/// A file the walk saw.
struct Found {
    path: PathBuf,
    name: String,
    folder: Arc<str>,
    mtime_ms: f64,
    size: u64,
}

/// What the walk asks of one directory entry: the state of the file, a link followed while it stays inside.
fn stat(
    real_root: &Path,
    (entry, name, folder): &(fs::DirEntry, String, Arc<str>),
) -> Option<Found> {
    let path = entry.path();
    // Asked of the open folder, which costs less than the whole path again.
    let meta = match entry.file_type() {
        Ok(kind) if !kind.is_symlink() => entry.metadata(),
        Ok(_) if within(real_root, &path) => fs::metadata(&path),
        _ => return None,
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
    let Ok(real_root) = fs::canonicalize(root) else {
        return Vec::new();
    };
    let mut named = Vec::new();
    for dir in entries(root) {
        let Ok(kind) = dir.file_type() else { continue };
        let leads_out = kind.is_symlink() && !within(&real_root, &dir.path());
        if !(kind.is_dir() || kind.is_symlink()) || leads_out {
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
    // A stat of every file is most of what a request costs, so many are shared out.
    on_threads(&named, 256, |entry| stat(&real_root, entry))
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

/// The transcript of a file that was just seen. One that cannot be read counts as damaged.
fn read(found: &Found) -> Arc<Transcript> {
    let parsed = match fs::read(&found.path) {
        Ok(bytes) => parse_session_text(&String::from_utf8_lossy(&bytes), &found.name),
        Err(_) => Parsed {
            record_id: found.name.clone(),
            damaged: true,
            ..Parsed::default()
        },
    };
    Arc::new(Transcript {
        path: found.path.clone(),
        name: found.name.clone(),
        folder: Arc::clone(&found.folder),
        mtime_ms: found.mtime_ms,
        size: found.size,
        cwd: norm(&parsed.scwd),
        parsed,
    })
}

impl Index {
    /// Every transcript under `root`, newest first.
    pub(super) fn scan(&self, root: &Path) -> Vec<Arc<Transcript>> {
        // Held over the whole scan: requests that come together parse a changed file once.
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let known = cache.get(root);
        let found = walk(root);
        let mut all = Vec::with_capacity(found.len());
        let mut changed = Vec::new();
        for file in &found {
            match known.and_then(|k| k.get(file.path.as_os_str())) {
                Some(t)
                    if t.mtime_ms.to_bits() == file.mtime_ms.to_bits() && t.size == file.size =>
                {
                    all.push(Arc::clone(t));
                }
                _ => changed.push(file),
            }
        }
        let moved = !changed.is_empty() || known.map_or(0, HashMap::len) != all.len();
        all.extend(on_threads(&changed, 2, |file| read(file)));
        if moved {
            let kept = all
                .iter()
                .map(|t| (t.path.clone().into_os_string(), Arc::clone(t)))
                .collect();
            cache.insert(root.to_path_buf(), kept);
        }
        all.sort_unstable_by(|a, b| {
            b.mtime_ms
                .total_cmp(&a.mtime_ms)
                .then_with(|| a.path.cmp(&b.path))
        });
        all
    }

    /// The file of session `id` under `root`. An id is only ever compared, never made into a path.
    pub(super) fn find(&self, id: &str, root: &Path) -> Option<PathBuf> {
        let all = self.scan(root);
        let by_id = |t: &&Arc<Transcript>| {
            let parsed = &t.parsed;
            parsed.meta.as_ref().is_some_and(|m| m.id == id)
                || t.name == id
                || parsed.record_id == id
        };
        all.iter().find(by_id).map(|t| t.path.clone())
    }
}

/// The sibling of the sessions folder that holds what was archived (`archiveRootFor`).
pub(super) fn archive_root(root: &Path) -> PathBuf {
    let mut name = root.as_os_str().to_owned();
    name.push("-archive");
    PathBuf::from(name)
}
