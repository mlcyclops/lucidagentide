// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The controller's routes on real lanes (the holder and the scripted omp of the tests of the lanes).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use lucid_features::controller::pairings::Pairings;
use lucid_features::controller::routes::{Reply, Request};
use lucid_features::controller::{Controller, ControllerHost, Scanned};
use lucid_features::lanes::manager::LaneManager;
use lucid_workspace::host_git::HostGit;
use serde_json::{Value, json};

use super::{Fleet, fleet, fs, lines_of, until};

/// A public key of nobody's: a pairing with it is a remote one.
const ROOT: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEJeRYhGyRF7ZzDzmyXT1-LbGRU25Z2LambePcRQStsxSTvfHBoKrKjhKrCs0tifT_Pp4h5yVtNxnuJZ1-mQ_wGQ";

struct Engine {
    lanes: LaneManager,
    data: PathBuf,
    /// The scan blocks every prompt.
    blocking: AtomicBool,
    log: Mutex<Vec<String>>,
    /// A call of the named part waits while it is held.
    hold_git: Hold,
    hold_lanes: Hold,
    hold_models: Hold,
}

/// A part of the engine that takes long, for as long as a test says.
#[derive(Default)]
struct Hold {
    on: AtomicBool,
    waiting: AtomicBool,
}

impl Hold {
    fn pass(&self) {
        while self.on.load(Ordering::SeqCst) {
            self.waiting.store(true, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn set(&self) {
        self.on.store(true, Ordering::SeqCst);
    }

    fn reached(&self) {
        until("the held call", || self.waiting.load(Ordering::SeqCst));
    }

    fn lift(&self) {
        self.on.store(false, Ordering::SeqCst);
    }
}

impl ControllerHost for Engine {
    fn lanes(&self) -> LaneManager {
        self.hold_lanes.pass();
        self.lanes.clone()
    }

    fn git(&self) -> HostGit {
        self.hold_git.pass();
        HostGit {
            git: PathBuf::from("git"),
            env: std::env::vars().collect(),
            provider_names: Ok(Vec::new()),
            data_root: Some(self.data.clone()),
        }
    }

    fn scan(&self, _text: &str) -> Scanned {
        let block = self.blocking.load(Ordering::SeqCst);
        Scanned {
            block,
            label: if block { "quarantined" } else { "trusted" },
            fail_closed: false,
            findings: usize::from(block),
        }
    }

    fn models(&self) -> Result<Vec<String>, String> {
        self.hold_models.pass();
        Ok(vec!["p/chat".to_owned()])
    }

    fn held_elsewhere(&self, _lane_id: &str) -> bool {
        false
    }

    fn log(&self, line: &str) {
        self.log.lock().expect("log").push(line.to_owned());
    }
}

struct World {
    fleet: Fleet,
    engine: Arc<Engine>,
    controller: Arc<Controller>,
    events: PathBuf,
}

fn world(name: &str) -> World {
    let fleet = fleet(name, false);
    let data = fleet.root.join("data");
    fs::create_dir_all(&data).expect("data");
    let engine = Arc::new(Engine {
        lanes: fleet.manager.clone(),
        data: data.clone(),
        blocking: AtomicBool::new(false),
        log: Mutex::default(),
        hold_git: Hold::default(),
        hold_lanes: Hold::default(),
        hold_models: Hold::default(),
    });
    let events = fleet.root.join("events.ndjson");
    let host: Arc<dyn ControllerHost> = Arc::<Engine>::clone(&engine);
    let controller = Controller::new(host, data, events.clone());
    controller.tick();
    World {
        fleet,
        engine,
        controller,
        events,
    }
}

impl World {
    /// A request as the front door hands it on: with the pairing of `token`, or without one.
    fn ask(&self, method: &str, path: &str, token: Option<&str>, body: &Value) -> (u16, Value) {
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let path = format!("/api/controller/{path}");
        let body = if method == "GET" {
            String::new()
        } else {
            body.to_string()
        };
        let request = Request {
            method,
            path: &path,
            query: (!query.is_empty()).then_some(query),
            body: body.as_bytes(),
        };
        match self
            .controller
            .handle(request, self.controller.verify(token))
        {
            Reply::Json(status, value) => (status, value),
            Reply::Schema(text) => (200, serde_json::from_str(text).expect("the schema")),
            Reply::Forbidden => (403, Value::Null),
        }
    }

    fn post(&self, path: &str, token: &str, body: &Value) -> (u16, Value) {
        self.ask("POST", path, Some(token), body)
    }

    fn get(&self, path: &str, token: &str) -> (u16, Value) {
        self.ask("GET", path, Some(token), &Value::Null)
    }

    /// A pairing of the fleet's folder, and its token.
    fn pair(&self, name: &str, remote: bool) -> String {
        let mut body = json!({ "name": name, "workspace": self.fleet.ws() });
        if remote {
            body["approverRoot"] = json!(ROOT);
        }
        let (status, said) = self.ask("POST", "pair", None, &body);
        assert_eq!(status, 200, "{said}");
        said["data"]["token"].as_str().expect("token").to_owned()
    }

    fn spawn(&self, token: &str) -> String {
        let (status, said) = self.post("spawn", token, &json!({}));
        assert_eq!(status, 200, "{said}");
        said["data"]["lane"]["id"].as_str().expect("id").to_owned()
    }

    /// Sends `text` and waits for the question it ends in.
    fn asked(&self, token: &str, lane: &str, text: &str) -> String {
        let (status, said) = self.post("prompt", token, &json!({ "laneId": lane, "text": text }));
        assert_eq!(status, 202, "{said}");
        until("the parked ask", || {
            self.fleet.manager.pending_ask(lane).is_some()
        });
        let (status, said) = self.get(&format!("ask?laneId={lane}"), token);
        assert_eq!(status, 200, "{said}");
        said["data"]["ask"]["id"].as_str().expect("ask").to_owned()
    }

    fn settled(&self, lane: &str) {
        let file = self.engine.data.join("controller-lanes.json");
        until("the turn is recorded", || {
            let text = fs::read_to_string(&file).unwrap_or_default();
            let stored: Value = serde_json::from_str(&text).unwrap_or_default();
            (stored["lanes"].as_array().into_iter().flatten())
                .any(|l| l["id"] == lane && l.get("inFlight").is_none())
        });
    }

    fn record(&self, lane: &str) -> Value {
        let text = fs::read_to_string(self.engine.data.join("controller-lanes.json"));
        let stored: Value = serde_json::from_str(&text.expect("records")).expect("JSON");
        let lanes = stored["lanes"].as_array().expect("lanes");
        lanes
            .iter()
            .find(|l| l["id"] == lane)
            .cloned()
            .unwrap_or_default()
    }

    fn events(&self) -> Vec<String> {
        let text = fs::read_to_string(&self.events).unwrap_or_default();
        text.lines()
            .map(|line| {
                let line: Value = serde_json::from_str(line).expect("an event");
                let ruling = line["ruling"].as_str().unwrap_or_default();
                format!("{} {ruling}", line["event"].as_str().expect("named"))
                    .trim()
                    .to_owned()
            })
            .collect()
    }

    fn end(self) {
        self.controller.release();
        self.fleet.manager.shutdown();
        let _ = fs::remove_dir_all(&self.fleet.root);
    }
}

#[test]
fn a_controller_reaches_its_own_lanes_and_no_other() {
    let world = world("ctl-own");
    let (own, other) = (world.pair("own", true), world.pair("other", true));
    let lane = world.spawn(&own);
    let ask = world.asked(&own, &lane, "server");

    // No pairing: nothing but the description, and that only for a person's token, which the door checks.
    assert_eq!(world.ask("GET", "lanes", None, &Value::Null).0, 403);
    assert_eq!(world.ask("GET", "schema", None, &Value::Null).0, 200);
    assert_eq!(world.get("lanes", "lucidctl_0000000000000000_x").0, 403);
    assert_eq!(world.get("nothing", &own).0, 403);
    // Another pairing sees none of it, as if the lane were not there.
    assert_eq!(world.get("lanes", &other).1["data"]["lanes"], json!([]));
    for (path, body) in [
        ("cancel", json!({ "laneId": lane })),
        ("close", json!({ "laneId": lane })),
        ("deny", json!({ "laneId": lane, "askId": ask })),
        ("prompt", json!({ "laneId": lane, "text": "x" })),
        (
            "decide",
            json!({ "laneId": lane, "askId": ask, "decision": "d", "cert": "c" }),
        ),
    ] {
        let (status, said) = world.post(path, &other, &body);
        assert_eq!(
            (status, &said["error"]),
            (404, &json!("unknown lane")),
            "{path}"
        );
    }
    for path in ["status", "result", "ask"] {
        assert_eq!(world.get(&format!("{path}?laneId={lane}"), &other).0, 404);
    }
    // A decision nobody signed changes nothing; the ask stays.
    let (status, said) = world.post(
        "decide",
        &own,
        &json!({ "laneId": lane, "askId": ask, "decision": "d", "cert": "c" }),
    );
    assert_eq!(status, 403, "{said}");
    let (status, _) = world.post(
        "decide",
        &own,
        &json!({ "laneId": lane, "askId": "no", "decision": "d", "cert": "c" }),
    );
    assert_eq!(status, 409);
    assert_eq!(
        world.fleet.manager.pending_ask(&lane).expect("parked").id,
        ask
    );
    let busy = world.post("prompt", &own, &json!({ "laneId": lane, "text": "again" }));
    assert_eq!(busy.0, 409);
    // Its own pairing refuses, once.
    let deny = json!({ "laneId": lane, "askId": ask });
    assert_eq!(world.post("deny", &own, &deny).0, 200);
    assert_eq!(world.post("deny", &own, &deny).0, 409);
    world.settled(&lane);
    let record = world.record(&lane);
    assert_eq!(
        (&record["turns"], record.get("inFlight")),
        (&json!(1), None)
    );
    assert_eq!(
        world
            .post("prompt", &own, &json!({ "laneId": lane, "text": "hello" }))
            .0,
        202
    );
    until("the reply", || {
        world.fleet.manager.lane_running(&lane) == Some(false) && world.record(&lane)["turns"] == 2
    });
    let turns = world.get(&format!("result?laneId={lane}"), &own).1["data"]["turns"].clone();
    let last = turns
        .as_array()
        .expect("turns")
        .last()
        .expect("one")
        .clone();
    assert_eq!(last["text"], json!("hi"), "{turns}");
    let after = last["index"].as_u64().expect("index") + 1;
    assert_eq!(
        world
            .get(&format!("result?laneId={lane}&since={after}"), &own)
            .1["data"]["turns"],
        json!([])
    );
    assert_eq!(world.get(&format!("status?laneId={lane}&x=1"), &own).0, 400);
    assert_eq!(world.get(&format!("cancel?laneId={lane}"), &own).0, 400);
    assert!(
        world
            .events()
            .contains(&"controller_ruling remote_refused".to_owned())
    );
    world.end();
}

#[test]
fn a_revoked_pairing_leaves_no_ask_open_and_opens_nothing() {
    let world = world("ctl-unpair");
    let token = world.pair("gone", true);
    let lane = world.spawn(&token);
    world.asked(&token, &lane, "server");
    assert_eq!(
        world
            .ask("POST", "unpair", None, &json!({ "name": "gone" }))
            .0,
        200
    );
    assert!(world.fleet.manager.pending_ask(&lane).is_none(), "refused");
    assert_eq!(world.get("lanes", &token).0, 403);
    assert!(
        world
            .events()
            .contains(&"controller_ruling controller_denied".to_owned())
    );
    assert_eq!(
        world
            .ask("POST", "unpair", None, &json!({ "name": "gone" }))
            .0,
        404
    );
    world.settled(&lane);
    // After a restart the lane of a revoked pairing does not come back.
    world
        .fleet
        .manager
        .remove(&lane, lucid_features::lanes::manager::Force::Yes)
        .expect("ended");
    world.controller.release();
    world.controller.tick();
    assert_eq!(world.fleet.manager.lane_views().len(), 0);
    assert_eq!(world.record(&lane), Value::Null);
    world.end();
}

#[test]
fn a_restart_brings_a_lane_back_idle_and_says_what_was_cut_off() {
    let world = world("ctl-restart");
    let token = world.pair("p", false);
    let lane = world.spawn(&token);
    let (status, _) = world.post(
        "prompt",
        &token,
        &json!({ "laneId": lane, "text": "hello" }),
    );
    assert_eq!(status, 202);
    world.settled(&lane);
    // What an engine that ended mid-turn leaves: the mark, and no lane.
    let file = world.engine.data.join("controller-lanes.json");
    let mut stored: Value =
        serde_json::from_str(&fs::read_to_string(&file).expect("records")).expect("JSON");
    stored["lanes"][0]["inFlight"] = json!({ "runId": "r", "at": "then", "text": "cut" });
    world
        .fleet
        .manager
        .remove(&lane, lucid_features::lanes::manager::Force::Yes)
        .expect("ended");
    fs::write(&file, stored.to_string()).expect("written");
    world.controller.release();
    world.controller.tick();
    let said = world.get("lanes", &token).1;
    assert_eq!(said["data"]["lanes"][0]["id"], json!(lane), "{said}");
    assert_eq!(said["data"]["lanes"][0]["interrupted"], json!("then"));
    let turns = &world.get(&format!("result?laneId={lane}"), &token).1["data"]["turns"];
    let last = turns.as_array().expect("turns").last().expect("one")["text"]
        .as_str()
        .expect("text");
    assert!(last.contains("interrupted by an engine restart"), "{last}");
    assert_eq!(
        world.fleet.manager.lane_running(&lane),
        Some(false),
        "never run again"
    );
    // Closing ends it for good.
    assert_eq!(
        world.post("close", &token, &json!({ "laneId": lane })).0,
        200
    );
    assert_eq!(world.get("lanes", &token).1["data"]["lanes"], json!([]));
    assert_eq!(world.record(&lane), Value::Null);
    world.end();
}

#[test]
fn a_turn_that_runs_when_the_lanes_are_let_go_stays_marked_for_who_takes_them() {
    let world = world("ctl-leave");
    let token = world.pair("p", false);
    let lane = world.spawn(&token);
    let (status, said) = world.post("prompt", &token, &json!({ "laneId": lane, "text": "hang" }));
    assert_eq!(status, 202, "{said}");
    until("the turn", || {
        world.fleet.manager.lane_running(&lane) == Some(true)
    });
    // The order of a program that gives the group away, or ends: the controller first, then the lanes.
    world.controller.release();
    world.fleet.manager.shutdown();
    // Nothing says when the turn's thread is done with it; it has nothing left to wait for.
    thread::sleep(Duration::from_millis(500));
    let record = world.record(&lane);
    assert!(record["inFlight"]["runId"].is_string(), "{record}");
    world.end();
}

#[test]
fn a_revoke_does_not_wait_behind_a_spawn_and_ends_what_it_was_starting() {
    let world = Arc::new(world("ctl-revoke"));
    let token = world.pair("p", false);
    world.engine.hold_git.set();
    let starting = {
        let world = Arc::clone(&world);
        thread::spawn(move || world.post("spawn", &token, &json!({})))
    };
    world.engine.hold_git.reached();
    let revoking = {
        let world = Arc::clone(&world);
        thread::spawn(move || world.ask("POST", "unpair", None, &json!({ "name": "p" })))
    };
    until("the revoke, with the spawn still at work", || {
        revoking.is_finished()
    });
    assert_eq!(revoking.join().expect("unpair").0, 200);
    world.engine.hold_git.lift();
    assert_eq!(starting.join().expect("spawn").0, 403);
    assert_eq!(world.fleet.manager.lane_views().len(), 0);
    Arc::into_inner(world).expect("ours").end();
}

#[test]
fn a_spawn_while_the_lanes_are_taken_over_is_refused() {
    let world = Arc::new(world("ctl-take-over"));
    let token = world.pair("p", false);
    // A spawn that was let in, and is still at work, while another look takes the lanes over.
    world.engine.hold_models.set();
    let starting = {
        let world = Arc::clone(&world);
        let body = json!({ "model": "p/chat" });
        thread::spawn(move || world.post("spawn", &token, &body))
    };
    world.engine.hold_models.reached();
    world.controller.release();
    world.engine.hold_lanes.set();
    let taking = {
        let controller = Arc::clone(&world.controller);
        thread::spawn(move || controller.tick())
    };
    world.engine.hold_lanes.reached();
    world.engine.hold_models.lift();
    until("the spawn's answer", || starting.is_finished());
    assert_eq!(starting.join().expect("spawn").0, 503);
    world.engine.hold_lanes.lift();
    taking.join().expect("the take-over");
    assert_eq!(world.fleet.manager.lane_views().len(), 0);
    Arc::into_inner(world).expect("ours").end();
}

#[test]
fn an_event_log_that_cannot_be_written_leaves_no_half_done_pairing_or_question() {
    let world = world("ctl-unlogged");
    let token = world.pair("p", true);
    let lanes = [world.spawn(&token), world.spawn(&token)];
    for lane in &lanes {
        world.asked(&token, lane, "server");
    }
    fs::remove_file(&world.events).expect("log");
    fs::create_dir(&world.events).expect("log in the way");
    // What the system said of it may name a folder: none of it goes to the caller.
    let pair = json!({ "name": "q", "workspace": world.fleet.ws() });
    let (status, said) = world.ask("POST", "pair", None, &pair);
    assert_eq!(
        (status, &said["error"]),
        (500, &json!("internal error")),
        "pair"
    );
    let (status, said) = world.ask("POST", "unpair", None, &json!({ "name": "q" }));
    assert_eq!(status, 404, "nothing of the failed pairing stays: {said}");
    assert_eq!(
        world.ask("POST", "unpair", None, &json!({ "name": "p" })).0,
        500
    );
    for lane in &lanes {
        assert!(
            world.fleet.manager.pending_ask(lane).is_none(),
            "every question of the revoked pairing is refused"
        );
    }
    world.end();
}

#[test]
fn one_lane_the_restore_cannot_record_leaves_no_other_unchecked() {
    let world = world("ctl-restore-each");
    let token = world.pair("p", false);
    let lanes = [world.spawn(&token), world.spawn(&token)];
    world.controller.release();
    // Revoked while the engine was down, and nothing can be written to the log.
    let pairings = Pairings::new(world.engine.data.join("controller-pairings.json"));
    pairings.unpair("p").expect("revoked");
    let _ = fs::remove_file(&world.events);
    fs::create_dir(&world.events).expect("log in the way");
    let host: Arc<dyn ControllerHost> = Arc::<Engine>::clone(&world.engine);
    let second = Controller::new(host, world.engine.data.clone(), world.events.clone());
    second.tick();
    for lane in &lanes {
        assert_eq!(world.fleet.manager.lane_running(lane), None, "{lane}");
    }
    second.release();
    world.end();
}

#[test]
fn what_the_scan_or_the_log_refuses_does_not_run_and_lanes_are_counted() {
    let world = world("ctl-refused");
    let token = world.pair("p", false);
    let lane = world.spawn(&token);
    world.spawn(&token);
    let (status, said) = world.post("spawn", &token, &json!({}));
    assert_eq!(status, 429, "{said}");
    assert_eq!(
        world
            .post("spawn", &token, &json!({ "model": "p/other" }))
            .0,
        400
    );
    assert_eq!(world.post("spawn", &token, &json!({ "cwd": "/" })).0, 400);
    let prompt = json!({ "laneId": lane, "text": "hello" });
    world.engine.blocking.store(true, Ordering::SeqCst);
    let (status, said) = world.post("prompt", &token, &prompt);
    assert_eq!((status, &said["verdict"]), (422, &json!("quarantined")));
    world.engine.blocking.store(false, Ordering::SeqCst);
    // A log that cannot be written: nothing starts.
    fs::remove_file(&world.events).expect("there");
    fs::create_dir(&world.events).expect("in the way");
    assert_eq!(world.post("prompt", &token, &prompt).0, 500);
    assert_eq!(world.record(&lane).get("inFlight"), None);
    assert_eq!(world.fleet.manager.lane_transcript(&lane), []);
    assert_eq!(lines_of(&world.fleet), [""; 0]);
    world.end();
}

#[test]
fn a_second_program_on_the_folder_has_no_lanes_until_the_first_lets_go() {
    let first = world("ctl-two");
    let token = first.pair("p", false);
    let lane = first.spawn(&token);
    let host: Arc<dyn ControllerHost> = Arc::<Engine>::clone(&first.engine);
    let second = Controller::new(host, first.engine.data.clone(), first.events.clone());
    second.tick();
    let spawn = Request {
        method: "POST",
        path: "/api/controller/spawn",
        query: None,
        body: b"{}",
    };
    match second.handle(spawn, second.verify(Some(&token))) {
        Reply::Json(503, said) => assert!(said["error"].as_str().expect("why").contains("another")),
        other => panic!("{other:?}"),
    }
    // The first lane is the first program's: it stays on record, and comes back with whoever takes over.
    first.controller.release();
    first
        .fleet
        .manager
        .remove(&lane, lucid_features::lanes::manager::Force::Yes)
        .expect("ended");
    second.tick();
    assert_eq!(first.fleet.manager.lane_running(&lane), Some(false));
    second.release();
    first.end();
}
