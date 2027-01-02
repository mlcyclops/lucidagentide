// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `code-graph`: `/api/codegraph` of `desktop/dev.ts` over [`lucid_workspace::code_graph`], on the current
//! workspace. It reads both levels and builds the file graph. Building the symbol graph is lent to the TypeScript
//! engine: it needs the TypeScript compiler's parser.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use lucid_workspace::code_graph::{ingest_code_graph, load_code_graph};
use lucid_workspace::symbol_graph::load_symbol_graph;
use serde_json::{Value, json};

use crate::local::{Asked, Local, Outcome, body_json};
use crate::workspace::Workspace;

/// The code graph of the current workspace.
#[derive(Debug)]
pub struct CodeGraphs {
    workspace: Workspace,
}

impl CodeGraphs {
    /// `folder` is the TypeScript engine's, `settings` the settings file.
    #[must_use]
    pub fn new(home: &Path, folder: &Path, settings: PathBuf) -> Self {
        Self {
            workspace: Workspace::new(home.to_path_buf(), folder.to_path_buf(), settings),
        }
    }

    fn graph(&self, asked: &Asked<'_>, body: &[u8]) -> Result<Outcome, Outcome> {
        let root = self.workspace.current().map_err(|e| Outcome::failed(&e))?;
        let post = asked.method == "POST";
        let symbol = if post {
            let body = body_json(body)?;
            if body.is_null() {
                return Err(Outcome::failed(&"the body is null"));
            }
            body.get("level").and_then(Value::as_str) == Some("symbol")
        } else {
            asked.param("level").as_deref() == Some("symbol")
        };
        if post && symbol {
            return Ok(Outcome::Pass);
        }
        let level = if symbol { "symbol" } else { "file" };
        let data = if symbol {
            load_symbol_graph(&root).map(|g| {
                json!({ "fileCount": g.file_count, "symbolCount": g.symbol_count, "edgeCount": g.edge_count,
                    "updatedAt": g.updated_at, "nodes": g.nodes, "edges": g.edges })
            })
        } else {
            let graph = if post {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
                Some(ingest_code_graph(&root, now))
            } else {
                load_code_graph(&root)
            };
            graph.map(|g| {
                json!({ "fileCount": g.file_count, "symbolCount": 0, "edgeCount": g.edge_count,
                    "updatedAt": g.updated_at, "nodes": g.nodes, "edges": g.edges })
            })
        };
        let ingested = data.is_some();
        let mut data = data.unwrap_or_else(|| {
            json!({ "fileCount": 0, "symbolCount": 0, "edgeCount": 0, "updatedAt": 0, "nodes": [], "edges": [] })
        });
        data["level"] = level.into();
        data["ingested"] = ingested.into();
        data["root"] = root.to_string_lossy().into_owned().into();
        Ok(Outcome::data(&data))
    }
}

impl Local for CodeGraphs {
    fn group(&self) -> &'static str {
        "code-graph"
    }

    fn needs_workspace(&self) -> bool {
        true
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        self.graph(asked, body).unwrap_or_else(|refused| refused)
    }
}
