// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The current workspace, the folder the agent works in: `currentWorkspace()` of `desktop/workspace.ts`, from the
//! settings file that `desktop/settings_store.ts` uses.
//!
//! The settings are only read, their owner repairs a damaged file. Until then the copy read last counts, at the first
//! read the file's `.bak`, and without one the read is refused. Nor is the file copied out of `~/.omp` here
//! (`migrateLegacySettings`), which the app and the owner of the settings do when they start.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use lucid_policy::incident_store::engine_data_root;
use lucid_settings::FileError;
use lucid_settings::change::Object;
use lucid_settings::sender::Reader;
use lucid_settings::settings::Settings;
use lucid_vault::env_name_policy::provider_config_envs;
use lucid_workspace::agent_folder::real_path;
use serde_json::Value;

use crate::log::log;
use crate::settings_link::NoVault;

/// The variable that names the settings file.
const SETTINGS_FILE: &str = "LUCID_GUI_SETTINGS_FILE";
/// The variable that names the engine data root.
const DATA_ROOT: &str = "LUCID_DATA_ROOT";

/// `settingsFile()`: the file `LUCID_GUI_SETTINGS_FILE` names, else `lucid-gui.json` in the engine data root
/// (`LUCID_DATA_ROOT`, when it is absolute and outside `~/.omp`), else `~/.omp/lucid-gui.json`. `folder` is the
/// TypeScript engine's, its working folder, from which a relative name is read. A variable is read as the TypeScript
/// reads it: bytes that are not UTF-8 become U+FFFD.
pub fn settings_file(
    home: &Path,
    folder: &Path,
    env: impl Fn(&str) -> Option<OsString>,
) -> PathBuf {
    let text = |name| env(name).map(|v| v.to_string_lossy().into_owned());
    if let Some(file) = text(SETTINGS_FILE).filter(|f| !f.is_empty()) {
        return folder.join(file);
    }
    let root = text(DATA_ROOT).unwrap_or_default();
    engine_data_root(Some(&root), home.to_str())
        .unwrap_or_else(|| home.join(".omp"))
        .join("lucid-gui.json")
}

/// Where the current workspace is read from.
#[derive(Debug)]
pub struct Workspace {
    home: PathBuf,
    folder: PathBuf,
    settings: PathBuf,
    /// Opened at the first look, and again after one that failed.
    reader: Mutex<Option<Reader>>,
}

impl Workspace {
    /// `folder` is the checkout or install folder of the TypeScript engine, `settings` what [`settings_file`] gives.
    /// Reads no file yet.
    pub fn new(home: PathBuf, folder: PathBuf, settings: PathBuf) -> Self {
        // With its links resolved, as the TypeScript engine knows its own folder; as given when that cannot be told.
        let folder = folder
            .to_str()
            .and_then(|f| real_path(f).ok())
            .map_or(folder, PathBuf::from);
        Self {
            home,
            folder,
            settings,
            reader: Mutex::default(),
        }
    }

    /// The current workspace when nothing has to be made for it. `None` when the settings cannot be read, or the
    /// default folder does not exist yet. Blocks.
    pub fn existing(&self) -> Option<PathBuf> {
        let named = self
            .named()
            .inspect_err(|e| log(format_args!("workspace: the settings cannot be read: {e}")))
            .ok()?;
        named.or_else(|| Some(self.default_folder()).filter(|d| d.exists()))
    }

    /// `currentWorkspace()`: the workspace in the settings when it exists, else the default one, which is made when it
    /// is not there. Blocks.
    ///
    /// # Errors
    /// When the settings cannot be read.
    pub fn current(&self) -> Result<PathBuf, FileError> {
        if let Some(named) = self.named()? {
            return Ok(named);
        }
        let default = self.default_folder();
        // Best effort: the engine's folder stands in for one that cannot be made.
        let _ = std::fs::create_dir_all(&default);
        Ok(if default.exists() {
            default
        } else {
            self.folder.clone()
        })
    }

    /// `liveProviderNames()` with `saved`, the names of the vault's keys: also what Settings > Providers configures and
    /// the keys the settings file holds itself. Blocks.
    ///
    /// # Errors
    /// When the settings cannot be read.
    pub(crate) fn provider_names(&self, mut saved: Vec<String>) -> Result<Vec<String>, FileError> {
        saved.extend(provider_config_envs().into_iter().map(str::to_owned));
        if let Some(Value::Object(keys)) = self.load()?.values.get("keys") {
            saved.extend(keys.keys().cloned());
        }
        Ok(saved)
    }

    /// The settings as they are in the file, without their secrets. Blocks.
    ///
    /// # Errors
    /// When the settings cannot be read.
    pub(crate) fn settings(&self) -> Result<Object, FileError> {
        Ok(self.load()?.values)
    }

    /// The workspace the settings name, when it exists.
    fn named(&self) -> Result<Option<PathBuf>, FileError> {
        Ok(self
            .load()?
            .values
            .get("workspace")
            .and_then(Value::as_str)
            .filter(|w| !w.is_empty())
            .map(|w| self.folder.join(w))
            .filter(|w| w.exists()))
    }

    /// The folder of `defaultWorkspace()`: the engine's own when it is a git checkout, which every version shares, else
    /// one in the home folder.
    fn default_folder(&self) -> PathBuf {
        if self.folder.join(".git").exists() {
            return self.folder.clone();
        }
        self.home
            .join(".omp")
            .join("lucid-workspaces")
            .join("default")
    }

    /// `load()`.
    fn load(&self) -> Result<Settings, FileError> {
        let mut slot = self.reader.lock().expect("lock poisoned");
        let reader = match &mut *slot {
            Some(reader) => reader,
            empty => {
                let note =
                    Arc::new(|line: &str| log(format_args!("workspace: the settings: {line}")));
                empty.insert(Reader::open(&self.settings, Arc::new(NoVault), note)?)
            }
        };
        reader.load()
    }
}
