// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The transcripts under one root, `<root>/<folder>/*.jsonl`, each parsed once per change of its time or size: the
//! session index of `desktop/sessions.ts`. Every request looks at the whole tree, so what another program just moved,
//! wrote or removed is seen. Nothing outside the root is ever read: a link that leads out of it is passed over.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use super::text::{Parsed, parse_session_text};
use crate::usage::js;

/// One transcript's content and the state of the file it was read from.
#[derive(Debug)]
pub(super) struct Entry {
    pub(super) mtime_ms: f64,
    size: u64,
    pub(super) parsed: Parsed,
}

/// One transcript.
#[derive(Debug, Clone)]
pub(super) struct Transcript {
    pub(super) path: PathBuf,
    /// Its file name.
    pub(super) name: String,
    /// The name of its folder under the root.
    pub(super) folder: String,
    pub(super) entry: Arc<Entry>,
}

/// What has been parsed, by path.
#[derive(Debug, Default)]
pub(super) struct Index {
    cache: Mutex<HashMap<PathBuf, Arc<Entry>>>,
}

/// Whether `path`, with every link resolved, lies under `root`, itself resolved.
pub(super) fn within(root: &Path, path: &Path) -> bool {
    fs::canonicalize(path).is_ok_and(|real| real != root && real.starts_with(root))
}

/// The names in `dir` with what each is, links not followed.
fn entries(dir: &Path) -> impl Iterator<Item = (PathBuf, String, fs::FileType)> {
    fs::read_dir(dir).into_iter().flatten().filter_map(|e| {
        let e = e.ok()?;
        Some((
            e.path(),
            e.file_name().into_string().ok()?,
            e.file_type().ok()?,
        ))
    })
}

/// A file to parse, with what the walk saw of it.
struct Found {
    path: PathBuf,
    name: String,
    folder: String,
    mtime_ms: f64,
    size: u64,
}

/// Every transcript of `root`.
fn walk(root: &Path) -> Vec<Found> {
    let Ok(real_root) = fs::canonicalize(root) else {
        return Vec::new();
    };
    let inside = |path: &Path, kind: fs::FileType| !kind.is_symlink() || within(&real_root, path);
    let mut found = Vec::new();
    for (dir, folder, kind) in entries(root) {
        if !(kind.is_dir() || kind.is_symlink()) || !inside(&dir, kind) {
            continue;
        }
        for (path, name, kind) in entries(&dir) {
            if name.strip_suffix(".jsonl").is_none() || !inside(&path, kind) {
                continue;
            }
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if meta.is_file() {
                found.push(Found {
                    path,
                    name,
                    folder: folder.clone(),
                    mtime_ms: js::mtime_ms(&meta),
                    size: meta.len(),
                });
            }
        }
    }
    found
}

/// The entry of a file that was just seen. One that cannot be read counts as damaged.
fn read(found: &Found) -> Arc<Entry> {
    let parsed = match fs::read(&found.path) {
        Ok(bytes) => parse_session_text(&String::from_utf8_lossy(&bytes), &found.name),
        Err(_) => Parsed {
            record_id: found.name.clone(),
            damaged: true,
            ..Parsed::default()
        },
    };
    Arc::new(Entry {
        mtime_ms: found.mtime_ms,
        size: found.size,
        parsed,
    })
}

/// [`read`] for many files, on as many threads as the machine gives.
fn read_all(found: &[&Found]) -> Vec<Arc<Entry>> {
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(8);
    if found.len() < 2 || threads < 2 {
        return found.iter().map(|f| read(f)).collect();
    }
    std::thread::scope(|scope| {
        let parts: Vec<_> = found
            .chunks(found.len().div_ceil(threads))
            .map(|part| scope.spawn(move || part.iter().map(|f| read(f)).collect::<Vec<_>>()))
            .collect();
        parts
            .into_iter()
            .flat_map(|p| p.join().expect("parsing does not panic"))
            .collect()
    })
}

impl Index {
    /// Every transcript under `root`, newest first.
    pub(super) fn scan(&self, root: &Path) -> Vec<Transcript> {
        // Held over the whole scan: requests that come together parse a changed file once.
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let found = walk(root);
        let changed: Vec<&Found> = found
            .iter()
            .filter(|f| {
                cache.get(&f.path).is_none_or(|e| {
                    e.mtime_ms.to_bits() != f.mtime_ms.to_bits() || e.size != f.size
                })
            })
            .collect();
        let parsed = read_all(&changed);
        for (file, entry) in changed.iter().zip(parsed) {
            cache.insert(file.path.clone(), entry);
        }
        let seen: HashSet<&Path> = found.iter().map(|f| f.path.as_path()).collect();
        cache.retain(|path, _| !path.starts_with(root) || seen.contains(path.as_path()));
        let mut all: Vec<Transcript> = found
            .iter()
            .filter_map(|f| {
                Some(Transcript {
                    entry: Arc::clone(cache.get(&f.path)?),
                    path: f.path.clone(),
                    name: f.name.clone(),
                    folder: f.folder.clone(),
                })
            })
            .collect();
        all.sort_by(|a, b| {
            b.entry
                .mtime_ms
                .total_cmp(&a.entry.mtime_ms)
                .then_with(|| a.path.cmp(&b.path))
        });
        all
    }

    /// The file of session `id` under `root`. An id is only ever compared, never made into a path.
    pub(super) fn find(&self, id: &str, root: &Path) -> Option<PathBuf> {
        let all = self.scan(root);
        let by_id = |t: &&Transcript| {
            let parsed = &t.entry.parsed;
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
