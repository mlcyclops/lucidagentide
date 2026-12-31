// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `folders`: the in-app folder browser over [`lucid_attach::fs_browse`], and the system's own folder dialog
//! ([`lucid_base::native_dialog`]), the routes of `desktop/dev.ts`. It has no state files.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use hyper::StatusCode;
use lucid_attach::fs_browse::{FsDeps, list_dir};
use lucid_base::native_dialog::{NativePickOpts, NativePickResult, pick_folder_native};
use lucid_policy::managed_config::{PolicySources, load_policy, managed_workspace_roots};
use serde_json::{Value, json};

use crate::local::{Asked, Local, Outcome, body_json};

/// Shows the folder dialog and waits for the answer.
type Pick = fn(&NativePickOpts) -> NativePickResult;

/// The folder browser and the folder dialog.
pub struct Folders {
    home: PathBuf,
    /// The Windows program that shows the dialog where PowerShell may not.
    helper: PathBuf,
    policy: PolicySources,
    /// The managed `workspaceRoots`, read at the first listing and kept, as the TypeScript engine keeps its policy.
    roots: OnceLock<Option<Vec<String>>>,
    pick: Pick,
}

impl fmt::Debug for Folders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Folders").finish_non_exhaustive()
    }
}

impl Folders {
    /// `folder` is the TypeScript engine's, which holds `bin`.
    #[must_use]
    pub fn new(home: PathBuf, folder: &Path, policy: PolicySources) -> Self {
        Self {
            home,
            helper: folder.join("bin").join("lucid-appcontainer.exe"),
            policy,
            roots: OnceLock::new(),
            pick: pick_folder_native,
        }
    }

    /// Shows the dialog with `pick`, for tests: no test opens a window.
    #[must_use]
    pub fn with_dialog(mut self, pick: Pick) -> Self {
        self.pick = pick;
        self
    }

    fn list(&self, asked: &Asked<'_>) -> Outcome {
        let roots = self
            .roots
            .get_or_init(|| managed_workspace_roots(load_policy(&self.policy).policy.config()));
        let listing = list_dir(
            asked.param("path").as_deref(),
            &FsDeps {
                home: Some(self.home.to_string_lossy().into_owned()),
                allowed_roots: roots.clone(),
                ..FsDeps::default()
            },
        );
        let dirs: Vec<Value> = listing
            .dirs
            .iter()
            .map(|d| json!({ "name": d.name, "path": d.path, "isGit": d.is_git }))
            .collect();
        Outcome::data(&json!({
            "path": listing.path,
            "parent": listing.parent,
            "home": listing.home,
            "isGit": listing.is_git,
            "dirs": dirs,
        }))
    }

    /// `POST /api/fs/pickfolder`: waits for the user.
    fn pick_folder(&self, body: &[u8]) -> Result<Outcome, Outcome> {
        let body = body_json(body)?;
        if body.is_null() {
            return Err(Outcome::failed(&"the body is null"));
        }
        let text = |name: &str| body.get(name).and_then(Value::as_str).map(str::to_owned);
        let picked = (self.pick)(&NativePickOpts {
            title: text("title"),
            button_label: text("buttonLabel"),
            helper_fallback: cfg!(windows).then(|| self.helper.to_string_lossy().into_owned()),
        });
        let mut data = json!({ "supported": picked.supported, "path": picked.path });
        if let Some(reason) = picked.reason {
            data["reason"] = reason.into();
        }
        Ok(Outcome::data(&data))
    }
}

impl Local for Folders {
    fn group(&self) -> &'static str {
        "folders"
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        match (asked.method, asked.path) {
            (_, "/api/fs/list") => self.list(asked),
            ("POST", "/api/fs/pickfolder") => {
                self.pick_folder(body).unwrap_or_else(|refused| refused)
            }
            _ => Outcome::error(StatusCode::NOT_FOUND, "not found"),
        }
    }
}
