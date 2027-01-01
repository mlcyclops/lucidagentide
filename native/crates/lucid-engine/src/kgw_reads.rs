// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `kgw-reads`: `GET /api/kgw/assets` of `desktop/dev.ts`, the stored images and sounds of the knowledge
//! world, over [`lucid_skills::kgw_assets`]. The TypeScript engine stores them (the group `knowledge`) and replaces the
//! index in one step, so a reading here sees a whole one.
//!
//! An index over the size limit of [`lucid_skills::kgw_assets`] lists nothing here.

use std::path::{Path, PathBuf};

use lucid_skills::kgw_assets::{AssetKind, list_assets};
use serde_json::json;

use crate::local::{Asked, Local, Outcome};

/// The list of the stored assets.
#[derive(Debug)]
pub struct KgwReads {
    /// `~/.omp/kgw/assets`.
    assets: PathBuf,
}

impl KgwReads {
    /// `home` is the user's.
    pub fn new(home: &Path) -> Self {
        Self {
            assets: home.join(".omp").join("kgw").join("assets"),
        }
    }
}

impl Local for KgwReads {
    fn group(&self) -> &'static str {
        "kgw-reads"
    }

    fn answer(&self, asked: &Asked<'_>, _body: &[u8]) -> Outcome {
        let kind = match asked.param("kind").as_deref() {
            Some("image") => Some(AssetKind::Image),
            Some("audio") => Some(AssetKind::Audio),
            _ => None,
        };
        Outcome::data(&json!({ "assets": list_assets(kind, &self.assets) }))
    }
}
