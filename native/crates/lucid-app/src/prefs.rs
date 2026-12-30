// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The UI preferences file: what the renderer kept in `localStorage`, as one JSON object of
//! string values.
//!
//! Every change locks the file, reads it again, changes only its own key and replaces the file
//! atomically (a fresh temp file in the same folder, then a rename), so two windows never drop
//! each other's keys and a failed read never overwrites what is on disk.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::hash::{BuildHasher as _, Hasher as _};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};

use lucid_ui::areas::{PrefsWriteError, UiPrefs};
use serde_json::{Map, Value};

/// File name under the app's own data folder.
pub(crate) const FILE_NAME: &str = "lucid-native-ui-prefs.json";

/// [`UiPrefs`] kept in a JSON file.
#[derive(Debug)]
pub(crate) struct FilePrefs {
    path: PathBuf,
    /// The string values as last read or written.
    map: RefCell<BTreeMap<String, String>>,
    /// Loading found a file that was no JSON object and set it aside.
    set_aside: bool,
}

/// The file's object. A missing file is empty; an unreadable one is an error, so nothing is
/// written over it. A file that is not a JSON object is set aside as `<name>.bad` and starts
/// empty, as an empty `localStorage`; the second value says so.
fn read_object(path: &Path) -> std::io::Result<(Map<String, Value>, bool)> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok((Map::new(), false)),
        Err(e) => return Err(e),
    };
    if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&text) {
        Ok((m, false))
    } else {
        fs::rename(path, path.with_extension("json.bad"))?;
        Ok((Map::new(), true))
    }
}

/// The string values of `obj`; other values are kept on disk but not offered.
fn strings(obj: &Map<String, Value>) -> BTreeMap<String, String> {
    obj.iter()
        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
        .collect()
}

/// What the file in `user_data` has under `key`, before there is a window.
pub(crate) fn read(user_data: &Path, key: &str) -> Option<String> {
    let text = fs::read_to_string(user_data.join(FILE_NAME)).ok()?;
    let all: Value = serde_json::from_str(&text).ok()?;
    all[key].as_str().map(str::to_owned)
}

impl FilePrefs {
    /// Loads `path`. A missing file starts empty; an unreadable one starts empty in memory and
    /// stays untouched on disk until a write can read it.
    pub(crate) fn load(path: PathBuf) -> Self {
        let (map, set_aside) = read_object(&path)
            .map(|(o, aside)| (strings(&o), aside))
            .unwrap_or_default();
        Self {
            path,
            map: RefCell::new(map),
            set_aside,
        }
    }

    /// Whether loading set a damaged file aside, so every choice starts from its default.
    pub(crate) fn set_aside(&self) -> bool {
        self.set_aside
    }

    /// Under the file lock: reads the file again, sets (`Some`) or drops (`None`) `key` only,
    /// and replaces the file.
    fn update(&self, key: &str, value: Option<&str>) -> Result<(), PrefsWriteError> {
        let io = |e: std::io::Error| PrefsWriteError::Io(e.to_string());
        let dir = self.path.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(dir).map_err(io)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.path.with_extension("json.lock"))
            .map_err(io)?;
        lock.lock().map_err(io)?;
        let (mut obj, _) = read_object(&self.path).map_err(io)?;
        match value {
            Some(v) => obj.insert(key.to_owned(), Value::String(v.to_owned())),
            None => obj.remove(key),
        };
        let text =
            serde_json::to_string_pretty(&obj).map_err(|e| PrefsWriteError::Io(e.to_string()))?;
        write_atomic(&self.path, text.as_bytes()).map_err(io)?;
        *self.map.borrow_mut() = strings(&obj);
        Ok(())
    }
}

/// A temp name no other process can guess: 64 bits from a randomly keyed hasher.
fn temp_name(path: &Path) -> PathBuf {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u32(std::process::id());
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
    );
    path.with_extension(format!("json.{:016x}.tmp", h.finish()))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = temp_name(path);
    let mut opts = fs::OpenOptions::new();
    // create_new: never follows or reuses a file someone placed at the temp name.
    opts.write(true).create_new(true);
    // Owner-only, as the engine keeps its own files (settings_store.ts writes 0600).
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(&tmp)?;
    let written = f
        .write_all(bytes)
        .and_then(|()| f.sync_all())
        .and_then(|()| {
            drop(f);
            fs::rename(&tmp, path)
        });
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

impl UiPrefs for FilePrefs {
    fn get(&self, key: &str) -> Option<String> {
        self.map.borrow().get(key).cloned()
    }

    fn set(&self, key: &str, value: &str) -> Result<(), PrefsWriteError> {
        let r = self.update(key, Some(value));
        if r.is_err() {
            // The trait's contract: a failed write keeps the new value in memory.
            self.map
                .borrow_mut()
                .insert(key.to_owned(), value.to_owned());
        }
        r
    }

    fn remove(&self, key: &str) -> Result<(), PrefsWriteError> {
        let r = self.update(key, None);
        if r.is_err() {
            self.map.borrow_mut().remove(key);
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lucid-prefs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn values_survive_a_reload() {
        let dir = scratch("reload");
        let path = dir.join(FILE_NAME);
        let p = FilePrefs::load(path.clone());
        assert_eq!(p.get("lucid.model-favs"), None);
        p.set("lucid.model-favs", r#"["a","b"]"#).expect("set");
        p.set("lucid.settings.layout", "tabs").expect("set");
        p.remove("lucid.settings.layout").expect("remove");
        let again = FilePrefs::load(path);
        assert_eq!(
            again.get("lucid.model-favs").as_deref(),
            Some(r#"["a","b"]"#)
        );
        assert_eq!(again.get("lucid.settings.layout"), None);
        let left: Vec<_> = fs::read_dir(&dir)
            .expect("dir")
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| Path::new(n).extension().is_some_and(|x| x == "tmp"))
            .collect();
        assert!(left.is_empty(), "no temp file left behind: {left:?}");
        fs::remove_dir_all(dir).expect("cleanup");
    }

    /// Two windows: each change keeps the other's keys.
    #[test]
    fn two_stores_keep_each_others_keys() {
        let dir = scratch("two");
        let path = dir.join(FILE_NAME);
        let a = FilePrefs::load(path.clone());
        let b = FilePrefs::load(path.clone());
        a.set("fav", "x").expect("a");
        b.set("layout", "tabs").expect("b");
        let again = FilePrefs::load(path);
        assert_eq!(again.get("fav").as_deref(), Some("x"));
        assert_eq!(again.get("layout").as_deref(), Some("tabs"));
        fs::remove_dir_all(dir).expect("cleanup");
    }

    /// A non-text value drops only itself, and stays on disk; a file that is not JSON is set
    /// aside, not overwritten.
    #[test]
    fn bad_values_and_files_are_kept() {
        let dir = scratch("bad");
        let path = dir.join(FILE_NAME);
        fs::create_dir_all(&dir).expect("dir");
        fs::write(&path, r#"{"fav":"x","n":3}"#).expect("write");
        let p = FilePrefs::load(path.clone());
        assert_eq!(p.get("fav").as_deref(), Some("x"));
        p.set("layout", "tabs").expect("set");
        let on_disk: Value =
            serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("json");
        assert_eq!(on_disk["fav"], "x");
        assert_eq!(on_disk["n"], 3);
        fs::write(&path, "not json").expect("write");
        let p = FilePrefs::load(path.clone());
        p.set("layout", "rail").expect("set");
        assert_eq!(
            fs::read_to_string(path.with_extension("json.bad")).expect("kept"),
            "not json"
        );
        fs::remove_dir_all(dir).expect("cleanup");
    }

    /// A file cut short is set aside and said so once: the next load finds no file.
    #[test]
    fn a_damaged_file_is_reported_by_the_load_that_set_it_aside() {
        let dir = scratch("cut");
        let path = dir.join(FILE_NAME);
        fs::create_dir_all(&dir).expect("dir");
        let whole = FilePrefs::load(path.clone());
        whole.set("lucid.settings.layout", "panel").expect("set");
        assert!(!FilePrefs::load(path.clone()).set_aside(), "a whole file");
        fs::write(&path, "{\"lucid.settings.layout\":\"panel\"").expect("cut short");
        let cut = FilePrefs::load(path.clone());
        assert_eq!(cut.get("lucid.settings.layout"), None);
        assert!(cut.set_aside(), "the cut file");
        assert!(path.with_extension("json.bad").exists());
        assert!(!FilePrefs::load(path).set_aside(), "the load after");
        fs::remove_dir_all(dir).expect("cleanup");
    }

    /// The temp file is created fresh: a link planted at a predictable name is never followed.
    #[test]
    fn temp_names_differ() {
        let p = Path::new("/x/prefs.json");
        assert_ne!(temp_name(p), temp_name(p));
    }
}
