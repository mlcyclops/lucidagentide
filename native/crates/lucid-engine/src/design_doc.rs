// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `design-doc`: `/api/design` of `desktop/dev.ts`, the `DESIGN.md` of the current workspace, which the user
//! opens in the editor. It writes nothing of its own.

use std::fs;
use std::path::{Path, PathBuf};

use lucid_workspace::design_doc::{DESIGN_DOC_NAME, design_doc_path};
use serde_json::json;

use crate::local::{Asked, Local, Outcome};
use crate::workspace::Workspace;

/// The workspace's design document.
#[derive(Debug)]
pub struct DesignDoc {
    workspace: Workspace,
}

impl DesignDoc {
    /// `folder` is the TypeScript engine's, `settings` what [`crate::workspace::settings_file`] gives.
    pub fn new(home: &Path, folder: &Path, settings: PathBuf) -> Self {
        Self {
            workspace: Workspace::new(home.to_path_buf(), folder.to_path_buf(), settings),
        }
    }
}

impl Local for DesignDoc {
    fn group(&self) -> &'static str {
        "design-doc"
    }

    fn needs_workspace(&self) -> bool {
        true
    }

    fn answer(&self, _asked: &Asked<'_>, _body: &[u8]) -> Outcome {
        let root = match self.workspace.current() {
            Ok(root) => root,
            Err(e) => return Outcome::failed(&e),
        };
        let path = design_doc_path(&root.to_string_lossy());
        let exists = Path::new(&path).exists();
        // What cannot be read is shown as empty. Only a file is opened: a pipe of that name would never end.
        let content = fs::metadata(&path)
            .ok()
            .filter(fs::Metadata::is_file)
            .and_then(|_| fs::read(&path).ok())
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        Outcome::data(&json!({
            "exists": exists,
            "path": path,
            "name": DESIGN_DOC_NAME,
            "content": content,
        }))
    }
}
