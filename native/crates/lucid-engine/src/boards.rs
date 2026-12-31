// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `fleet-boards`: the Fleet window's boards, the routes of `desktop/dev.ts` over
//! [`lucid_workspace::fleet_boards`]. Several front doors may own the group at once, so each change holds a lock in the
//! data folder.

use std::path::{Path, PathBuf};
use std::time::Duration;

use hyper::StatusCode;
use lucid_base::common_lock::group_lock;
use lucid_workspace::fleet_boards::{
    Boards, BoardsError, BoardsStore, add_agents, create_board, drop_agents, move_board,
    parse_agents_body, parse_prune_body, prune_boards, remove_board, rename_board, set_layout,
};
use serde_json::{Value, json};

use crate::local::{Asked, Local, Outcome, body_json, js_string};

/// The writer lock of the boards file, in the data folder.
const WRITE_LOCK: &str = "fleet-boards-write";
/// How long a change waits for another one.
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// The boards of one data folder.
#[derive(Debug)]
pub struct FleetBoards {
    dir: PathBuf,
    store: BoardsStore,
}

impl FleetBoards {
    /// `openBoards(process.env.LUCID_DATA_ROOT || join(homedir(), ".omp"))`; a relative root is read from `folder`,
    /// the engine's working folder.
    #[must_use]
    pub fn new(home: &Path, folder: &Path, data_root: Option<&str>) -> Self {
        let dir = data_root
            .filter(|root| !root.is_empty())
            .map_or_else(|| home.join(".omp"), |root| folder.join(root));
        let store = BoardsStore::open(&dir);
        Self { dir, store }
    }

    /// The reply to a change: the whole boards, or the refusal in plain words.
    fn update(
        &self,
        change: impl FnOnce(&Boards) -> Result<Boards, BoardsError>,
    ) -> Outcome {
        let _lock = match group_lock(&self.dir, WRITE_LOCK, LOCK_WAIT) {
            Ok(Some(lock)) => lock,
            Ok(None) => return Outcome::failed(&"another program is changing the boards"),
            Err(e) => return Outcome::failed(&e),
        };
        match self.store.update(change) {
            Ok(boards) => Outcome::data(&boards),
            Err(e @ BoardsError::Io(_)) => Outcome::failed(&e),
            Err(refusal) => Outcome::json(&json!({ "ok": false, "error": refusal.to_string() })),
        }
    }

    /// `/api/fleet/boards/agents`: checked in full before the store is read; drops apply before adds.
    fn agents(&self, body: &[u8]) -> Outcome {
        let body = serde_json::from_slice(body).unwrap_or(Value::Null);
        match parse_agents_body(&body) {
            Err(e) => Outcome::error(StatusCode::BAD_REQUEST, &e.to_string()),
            Ok(b) => self.update(|s| add_agents(&drop_agents(s, &b.id, &b.drop)?, &b.id, &b.add)),
        }
    }

    fn prune(&self, body: &[u8]) -> Outcome {
        let body = serde_json::from_slice(body).unwrap_or(Value::Null);
        match parse_prune_body(&body) {
            Err(e) => Outcome::error(StatusCode::BAD_REQUEST, &e.to_string()),
            Ok(live) => self.update(|s| Ok(prune_boards(s, &live))),
        }
    }

    /// A change whose body the engine reads with `readBody`.
    fn change(&self, path: &str, body: &[u8]) -> Result<Outcome, Outcome> {
        let body = body_json(body)?;
        // Reading a property of `null` throws.
        if body.is_null() {
            return Err(Outcome::failed(&"the body is null"));
        }
        let text = |name: &str| body.get(name).and_then(Value::as_str).unwrap_or_default();
        let id = js_string(body.get("id"));
        Ok(match path {
            "/api/fleet/boards/create" => self.update(|s| create_board(s, text("name"))),
            "/api/fleet/boards/rename" => self.update(|s| rename_board(s, &id, text("name"))),
            "/api/fleet/boards/remove" => self.update(|s| remove_board(s, &id)),
            "/api/fleet/boards/move" => {
                let to = body.get("to").and_then(Value::as_f64).unwrap_or(f64::NAN);
                self.update(|s| move_board(s, &id, to))
            }
            _ => {
                let focus = body.get("focus").and_then(Value::as_str);
                self.update(|s| set_layout(s, &id, text("layout"), focus))
            }
        })
    }
}

impl Local for FleetBoards {
    fn group(&self) -> &'static str {
        "fleet-boards"
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        match (asked.method, asked.path) {
            ("GET", "/api/fleet/boards") => match self.store.read() {
                Ok(boards) => Outcome::data(&boards),
                Err(e) => Outcome::failed(&e),
            },
            ("POST", "/api/fleet/boards/agents") => self.agents(body),
            ("POST", "/api/fleet/boards/prune") => self.prune(body),
            (
                "POST",
                path @ ("/api/fleet/boards/create"
                | "/api/fleet/boards/rename"
                | "/api/fleet/boards/remove"
                | "/api/fleet/boards/move"
                | "/api/fleet/boards/layout"),
            ) => self.change(path, body).unwrap_or_else(|refused| refused),
            _ => Outcome::error(StatusCode::NOT_FOUND, "not found"),
        }
    }
}
