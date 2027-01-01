// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `controller`: the routes of `/api/controller/*` over [`lucid_features::controller`], on the lanes of
//! the group `fleet`. The owner table still gives the group to the TypeScript engine.
//!
//! The front door lets the UI token through to every route here, and any other header token only to the routes a
//! controller's token opens; which pairing it is, is looked up here.

use std::collections::HashMap;
use std::fmt;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use hyper::StatusCode;
use lucid_base::scanner_sidecar::{GatePolicy, Limits, Scanner, scan_and_decide};
use lucid_features::controller::routes::{CONTROLLER_ROUTES, Reply, Request};
use lucid_features::controller::{Controller, ControllerHost, Scanned};
use lucid_features::lanes::manager::LaneManager;
use lucid_workspace::host_git::HostGit;
use serde_json::Value;
use tokio::sync::watch;

use crate::fleet::FleetGroup;
use crate::local::{Asked, Asker, Local, Outcome};
use crate::log::log;
use crate::owners::OwnerTable;

const GROUP: &str = "controller";
/// The longest prompt of a controller fits, each of its characters escaped.
const BODY_MAX: u64 = 256 * 1024;
/// How often the controller looks whether the lanes are its own to take.
const LOOK_EVERY: Duration = Duration::from_secs(2);

/// What the controller needs of this engine.
struct Host {
    fleet: Arc<FleetGroup>,
    scanner: Scanner,
    asker: Arc<Asker>,
}

impl ControllerHost for Host {
    fn lanes(&self) -> LaneManager {
        self.fleet.lanes()
    }

    fn git(&self) -> HostGit {
        self.fleet.git()
    }

    fn scan(&self, text: &str) -> Scanned {
        let decision = scan_and_decide(&self.scanner, text, &GatePolicy::default());
        Scanned {
            block: decision.block(),
            label: decision.trust_label().as_str(),
            fail_closed: decision.fail_closed(),
            findings: decision.findings().len(),
        }
    }

    /// The models of the picker, as the engine that has the chat lists them.
    fn models(&self) -> Result<Vec<String>, String> {
        let unread = || "the model list cannot be read; retry shortly".to_owned();
        let (status, body) = self.asker.get("/api/checker-model").ok_or_else(unread)?;
        let listed: Value = serde_json::from_slice(&body).map_err(|_| unread())?;
        let options = (listed["data"]["options"].as_array())
            .filter(|_| status == StatusCode::OK)
            .ok_or_else(unread)?;
        Ok(options
            .iter()
            .filter_map(|o| o["value"].as_str().map(str::to_owned))
            .collect())
    }

    fn ready(&self) -> bool {
        self.asker
            .get("/api/health")
            .is_some_and(|(status, _)| status == StatusCode::OK)
    }

    fn held_elsewhere(&self, lane_id: &str) -> bool {
        self.fleet.held_elsewhere(lane_id)
    }

    fn log(&self, line: &str) {
        log(format_args!("controller: {line}"));
    }
}

/// The controller of this engine's data folder.
pub struct ControllerGroup {
    controller: Arc<Controller>,
    asker: Arc<Asker>,
}

impl fmt::Debug for ControllerGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ControllerGroup").finish_non_exhaustive()
    }
}

impl ControllerGroup {
    /// The controller over the lanes of `fleet`, for the engine installed in `folder`; `env` starts its scanner.
    #[must_use]
    pub fn new(
        fleet: Arc<FleetGroup>,
        home: &Path,
        folder: &Path,
        env: HashMap<String, String>,
    ) -> Arc<Self> {
        let asker = Arc::new(Asker::default());
        let data_root = fleet.data_root();
        let events = home.join(".omp/lucid-events.ndjson");
        let host = Host {
            fleet,
            scanner: Scanner::new(env, folder.to_string_lossy(), Limits::default()),
            asker: Arc::clone(&asker),
        };
        Arc::new(Self {
            controller: Controller::new(Arc::new(host), data_root, events),
            asker,
        })
    }

    /// While the group is this program's: takes the lanes and brings them back. Runs for as long as the program.
    pub fn start(&self, served: watch::Receiver<OwnerTable>) {
        let controller = Arc::clone(&self.controller);
        let started = thread::Builder::new()
            .name("controller lanes".into())
            .spawn(move || {
                loop {
                    // A panic in one look has said so itself; the next look still comes.
                    let _ = panic::catch_unwind(AssertUnwindSafe(|| {
                        if served.borrow().is_ours(GROUP) {
                            controller.tick();
                        } else {
                            controller.release();
                        }
                    }));
                    thread::sleep(LOOK_EVERY);
                }
            });
        if let Err(e) = started {
            log(format_args!("controller: no lane will come back: {e}"));
        }
    }

    /// Whether a change of owner has to wait for a turn of a controller's lane.
    pub fn busy(&self) -> bool {
        self.controller.busy()
    }

    /// The group left this program.
    pub fn release(&self) {
        self.controller.release();
    }

    /// A person dismissed a lane from the fleet.
    ///
    /// # Errors
    /// Its record could not be ended.
    pub fn forget(&self, lane_id: &str) -> Result<(), String> {
        self.controller.forget(lane_id)
    }
}

impl Local for ControllerGroup {
    fn group(&self) -> &'static str {
        GROUP
    }

    fn asker(&self) -> Option<&Asker> {
        Some(&self.asker)
    }

    fn opens_to_others(&self, asked: &Asked<'_>) -> bool {
        CONTROLLER_ROUTES.contains(&asked.path)
    }

    // The token is checked once the body is read, so a stranger's is kept small too.
    fn body_max(&self, _asked: &Asked<'_>) -> Option<(u64, Outcome)> {
        let over = Outcome::Words(StatusCode::PAYLOAD_TOO_LARGE, "payload too large");
        Some((BODY_MAX, over))
    }

    fn answer(&self, asked: &Asked<'_>, body: &[u8]) -> Outcome {
        self.answer_for(asked, body, None)
    }

    fn answer_for(&self, asked: &Asked<'_>, body: &[u8], other: Option<&str>) -> Outcome {
        // Another token than the UI's: a live pairing's, or nothing.
        let pairing = match other {
            None => None,
            Some(token) => match self.controller.verify(Some(token)) {
                Some(pairing) => Some(pairing),
                None => return Outcome::Words(StatusCode::FORBIDDEN, "forbidden"),
            },
        };
        let request = Request {
            method: asked.method,
            path: asked.path,
            query: asked.query,
            body,
        };
        match self.controller.handle(request, pairing) {
            Reply::Json(status, value) => Outcome::Unstored(
                StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                value.to_string().into(),
            ),
            Reply::Schema(text) => Outcome::Unstored(StatusCode::OK, text.into()),
            Reply::Forbidden => Outcome::Words(StatusCode::FORBIDDEN, "forbidden"),
        }
    }
}
