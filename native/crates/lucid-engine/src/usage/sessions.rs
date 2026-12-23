// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Omp's session transcripts, `<root>/<folder>/*.jsonl`, newest first: `tools/session_files.ts` without its file
//! watcher. The tree is walked at most every [`REWALK`]; between walks only the recently written files and their
//! folders are looked at again. There is no thread of its own: the work happens when a request asks.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::js;

/// How long a walk of the whole tree stands.
const REWALK: Duration = Duration::from_secs(15);
/// A file written this recently is looked at again on every request, and its folder listed.
const HOT_MS: f64 = 30_000.0;
/// The longest line of a transcript that is read. A longer one is left out; no line omp writes comes near it.
const LONGEST_LINE: usize = 64 * 1024 * 1024;

/// One transcript.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Transcript {
    /// Its path, as both engines write it into their files.
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) mtime_ms: f64,
}

/// The index of one root.
#[derive(Debug)]
pub(crate) struct Index {
    root: PathBuf,
    files: HashMap<PathBuf, f64>,
    walked: Option<Instant>,
    sorted: Option<Arc<[Transcript]>>,
    rewalk: Duration,
}

impl Index {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            root,
            files: HashMap::new(),
            walked: None,
            sorted: None,
            rewalk: REWALK,
        }
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// Every transcript, newest first.
    pub(crate) fn list(&mut self) -> Arc<[Transcript]> {
        if self.walked.is_none_or(|at| at.elapsed() >= self.rewalk) {
            self.walk();
        } else {
            self.refresh();
        }
        Arc::clone(self.sorted.get_or_insert_with(|| {
            let mut all: Vec<Transcript> = self
                .files
                .iter()
                .map(|(path, &mtime_ms)| Transcript {
                    path: path.to_string_lossy().into_owned(),
                    name: path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    mtime_ms,
                })
                .collect();
            all.sort_by(|a, b| {
                b.mtime_ms
                    .total_cmp(&a.mtime_ms)
                    .then_with(|| a.path.cmp(&b.path))
            });
            all.into()
        }))
    }

    fn walk(&mut self) {
        self.walked = Some(Instant::now());
        let tops = match fs::read_dir(&self.root) {
            Ok(tops) => tops,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.replace(HashMap::new());
                return;
            }
            // Unreadable for now: keep what is known.
            Err(_) => return,
        };
        let mut fresh = HashMap::with_capacity(self.files.len());
        for top in tops.flatten() {
            if top.file_type().is_ok_and(|t| t.is_dir() || t.is_symlink()) {
                for path in transcripts_in(&top.path()).into_iter().flatten() {
                    if let Some(mtime) = file_mtime(&path) {
                        fresh.insert(path, mtime);
                    }
                }
            }
        }
        self.replace(fresh);
    }

    fn replace(&mut self, fresh: HashMap<PathBuf, f64>) {
        if fresh != self.files {
            self.files = fresh;
            self.sorted = None;
        }
    }

    /// Looks again at the recently written files and for new ones beside them.
    fn refresh(&mut self) {
        #[expect(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            reason = "a time in milliseconds"
        )]
        let hot_from = js::now_ms() as f64 - HOT_MS;
        let mut look: HashSet<PathBuf> = self
            .files
            .iter()
            .filter(|&(_, &mtime)| mtime >= hot_from)
            .map(|(path, _)| path.clone())
            .collect();
        let folders: HashSet<PathBuf> = look
            .iter()
            .filter_map(|p| p.parent().map(Path::to_path_buf))
            .collect();
        for folder in folders {
            if let Some(listed) = transcripts_in(&folder) {
                look.extend(listed);
            }
        }
        for path in look {
            let changed = match file_mtime(&path) {
                Some(mtime) => self.files.insert(path, mtime) != Some(mtime),
                None => self.files.remove(&path).is_some(),
            };
            if changed {
                self.sorted = None;
            }
        }
    }
}

/// `None` when the folder cannot be listed.
fn transcripts_in(folder: &Path) -> Option<Vec<PathBuf>> {
    let entries = fs::read_dir(folder).ok()?;
    Some(
        entries
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".jsonl"))
            .map(|e| e.path())
            .collect(),
    )
}

fn file_mtime(path: &Path) -> Option<f64> {
    let meta = fs::metadata(path).ok()?;
    meta.is_file().then(|| js::mtime_ms(&meta))
}

/// Calls `each` with every line of `path` as `text.split("\n")` gives them, without holding more than one line. A line
/// over [`LONGEST_LINE`] is left out. `each` returns false to stop.
///
/// # Errors
/// The file cannot be opened or read.
pub(crate) fn lines(path: &Path, mut each: impl FnMut(&str) -> bool) -> io::Result<()> {
    let mut file = BufReader::with_capacity(64 * 1024, File::open(path)?);
    let mut line = Vec::new();
    let limit = u64::try_from(LONGEST_LINE).unwrap_or(u64::MAX);
    loop {
        line.clear();
        if (&mut file).take(limit).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        } else if line.len() >= LONGEST_LINE {
            file.skip_until(b'\n')?;
            continue;
        }
        if !each(&String::from_utf8_lossy(&line)) {
            return Ok(());
        }
    }
}

/// The first `max` bytes of a file as text.
pub(crate) fn head(path: &Path, max: u64) -> Option<String> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(max)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;
    use crate::usage::testing::Folder;

    fn names(files: &[Transcript]) -> Vec<&str> {
        files.iter().map(|f| f.name.as_str()).collect()
    }

    fn write(path: &Path, age: Duration) {
        fs::create_dir_all(path.parent().expect("a folder")).expect("made");
        fs::write(path, "{}\n").expect("written");
        let file = File::options().write(true).open(path).expect("open");
        file.set_modified(SystemTime::now() - age).expect("dated");
    }

    #[test]
    fn newest_first_and_only_transcripts() {
        let dir = Folder::new();
        write(&dir.0.join("a/old.jsonl"), Duration::from_mins(15));
        write(&dir.0.join("b/new.jsonl"), Duration::from_secs(100));
        write(&dir.0.join("b/notes.txt"), Duration::ZERO);
        write(&dir.0.join("loose.jsonl"), Duration::ZERO);
        write(&dir.0.join("b/deep/er.jsonl"), Duration::ZERO);
        let mut index = Index::new(dir.0.clone());
        assert_eq!(names(&index.list()), ["new.jsonl", "old.jsonl"]);
    }

    #[test]
    fn a_new_file_beside_a_recent_one_is_seen_at_once_and_the_rest_after_the_next_walk() {
        let dir = Folder::new();
        write(&dir.0.join("hot/a.jsonl"), Duration::ZERO);
        write(&dir.0.join("cold/b.jsonl"), Duration::from_mins(15));
        let mut index = Index::new(dir.0.clone());
        assert_eq!(index.list().len(), 2);
        write(&dir.0.join("hot/c.jsonl"), Duration::ZERO);
        write(&dir.0.join("cold/d.jsonl"), Duration::ZERO);
        let mut seen: Vec<String> = index.list().iter().map(|f| f.name.clone()).collect();
        seen.sort();
        assert_eq!(seen, ["a.jsonl", "b.jsonl", "c.jsonl"]);
        index.rewalk = Duration::ZERO;
        assert_eq!(index.list().len(), 4);
    }

    #[test]
    fn a_recent_file_that_is_gone_leaves_the_list() {
        let dir = Folder::new();
        write(&dir.0.join("hot/a.jsonl"), Duration::ZERO);
        let mut index = Index::new(dir.0.clone());
        assert_eq!(index.list().len(), 1);
        fs::remove_file(dir.0.join("hot/a.jsonl")).expect("removed");
        assert!(index.list().is_empty());
    }

    #[test]
    fn lines_are_those_of_split() {
        let dir = Folder::new();
        let path = dir.0.join("t");
        fs::write(&path, b"a\n\nb\r\n\xffc").expect("written");
        let mut got = Vec::new();
        lines(&path, |l| {
            got.push(l.to_owned());
            true
        })
        .expect("read");
        assert_eq!(got, ["a", "", "b\r", "\u{fffd}c"]);
    }
}
