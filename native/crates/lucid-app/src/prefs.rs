// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The UI preferences file: what the renderer kept in `localStorage`, as one JSON object of
//! string values, rewritten atomically (a temp file in the same folder, then a rename) on
//! every change.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use lucid_ui::areas::{PrefsWriteError, UiPrefs};

/// File name under the data folder. `lucid-gui.json` (`settings_store.ts:44`) and the other
/// `lucid-*` files there belong to the engine; this name is new to the Rust app.
pub(crate) const FILE_NAME: &str = "lucid-native-ui-prefs.json";

/// The data folder: `LUCID_DATA_ROOT` when set, else `~/.omp`, as `discoveryDir` in
/// `desktop/engine_discovery.ts:57`.
pub(crate) fn data_dir() -> Option<PathBuf> {
    match std::env::var_os("LUCID_DATA_ROOT") {
        Some(d) if !d.is_empty() => Some(PathBuf::from(d)),
        _ => std::env::home_dir().map(|h| h.join(".omp")),
    }
}

/// [`UiPrefs`] kept in a JSON file.
#[derive(Debug)]
pub(crate) struct FilePrefs {
    path: PathBuf,
    map: RefCell<BTreeMap<String, String>>,
}

impl FilePrefs {
    /// Loads `path`. A missing or unreadable file starts empty, as an empty `localStorage`;
    /// the next write replaces it.
    pub(crate) fn load(path: PathBuf) -> Self {
        let map = fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Self {
            path,
            map: RefCell::new(map),
        }
    }

    fn save(&self) -> Result<(), PrefsWriteError> {
        let text = serde_json::to_string_pretty(&*self.map.borrow())
            .map_err(|e| PrefsWriteError::Io(e.to_string()))?;
        write_atomic(&self.path, text.as_bytes()).map_err(|e| PrefsWriteError::Io(e.to_string()))
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let written = (|| {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        // Owner-only, as the engine keeps its own files (settings_store.ts writes 0600).
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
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
        self.map
            .borrow_mut()
            .insert(key.to_owned(), value.to_owned());
        self.save()
    }

    fn remove(&self, key: &str) -> Result<(), PrefsWriteError> {
        self.map.borrow_mut().remove(key);
        self.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_survive_a_reload_and_bad_files_start_empty() {
        let dir = std::env::temp_dir().join(format!("lucid-prefs-test-{}", std::process::id()));
        let path = dir.join(FILE_NAME);
        let p = FilePrefs::load(path.clone());
        assert_eq!(p.get("lucid.model-favs"), None);
        p.set("lucid.model-favs", r#"["a","b"]"#).expect("set");
        p.set("lucid.settings.layout", "tabs").expect("set");
        p.remove("lucid.settings.layout").expect("remove");
        let again = FilePrefs::load(path.clone());
        assert_eq!(
            again.get("lucid.model-favs").as_deref(),
            Some(r#"["a","b"]"#)
        );
        assert_eq!(again.get("lucid.settings.layout"), None);
        fs::write(&path, "not json").expect("write");
        assert_eq!(FilePrefs::load(path).get("lucid.model-favs"), None);
        assert!(
            fs::read_dir(&dir).expect("dir").count() == 1,
            "no temp file left behind"
        );
        fs::remove_dir_all(dir).expect("cleanup");
    }
}
