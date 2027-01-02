// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `incidents` behind the front door: the four routes of `desktop/dev.ts` answered here over the files of
//! `desktop/incident_store.ts`, ported from `desktop/engine_recovery.test.ts` and `desktop/incident_report.test.ts`.

mod common;

use std::collections::BTreeSet;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{AGAIN, Conn, ENGINE, Folder, SmallEngine, bun, free_port, header, repo, soon, up};
use lucid_base::common_lock::group_lock;
use lucid_engine::engine::EngineState;
use lucid_engine::incidents::Incidents;
use lucid_engine::owner_switch::Guards;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::{FrontDoor, Limits};
use lucid_policy::incident_report::{IncidentEvent, IncidentInput, IncidentKind, IncidentOutcome};
use lucid_policy::incident_store::{
    INCIDENT_KEEP, incident_report, list_incidents, prune_incidents, record_incident,
};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::watch;

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

/// The owner table with the group `incidents` given to `owner`.
fn table(owner: &str) -> OwnerTable {
    let text =
        std::fs::read_to_string(repo().join("docs/parity/engine-owners.json")).expect("the table");
    let mut table: Value = serde_json::from_str(&text).expect("JSON");
    for group in table["groups"].as_array_mut().expect("groups") {
        if group["name"] == "incidents" {
            group["owner"] = json!(owner);
        }
    }
    OwnerTable::from_json(&table.to_string()).expect("a table")
}

/// A home folder and a data root beside it, with the incident folder of that root.
struct Place {
    _folder: Folder,
    home: PathBuf,
    root: PathBuf,
}

impl Place {
    fn new() -> Self {
        let folder = Folder::new();
        let (home, root) = (folder.0.join("home"), folder.0.join("data"));
        std::fs::create_dir_all(&home).expect("made");
        Self {
            _folder: folder,
            home,
            root,
        }
    }

    fn dir(&self) -> PathBuf {
        self.root.join("incidents")
    }

    fn incidents(&self) -> Arc<Incidents> {
        let root = self.root.to_string_lossy();
        Arc::new(Incidents::new(&self.home, Some(&root), TOKEN.to_owned()))
    }

    /// Records an incident at `now`; its id.
    fn record(&self, kind: IncidentKind, now: i64) -> String {
        let input = IncidentInput {
            kind,
            outcome: IncidentOutcome::Pending,
            product: "LucidAgent".into(),
            version: "2.3.0-beta.8".into(),
            platform: "win32".into(),
            arch: "x64".into(),
            summary: "The previous run exited without a clean shutdown.".into(),
            events: vec![IncidentEvent {
                at: 1_790_000_000_000,
                what: "Found engine 4242 from the previous run".into(),
            }],
            processes: None,
            logs: None,
            home: None,
        };
        record_incident(&input, Some(&self.dir()), now)
            .expect("recorded")
            .id
    }

    /// Records `count` incidents from `first`, a second apart, in a TypeScript engine that does not own the group and
    /// so deletes none; their ids, oldest first.
    fn record_without_the_group(&self, count: usize, first: i64) -> Vec<String> {
        let ids = bun(
            RECORD_WITHOUT_THE_GROUP,
            &json!({ "dir": self.dir(), "count": count, "first": first }),
        );
        serde_json::from_value(ids).expect("the ids")
    }

    /// Whether the two files of the incident `id` are there; a half of the pair fails the test.
    fn has(&self, id: &str) -> bool {
        let [record, report] =
            ["json", "md"].map(|ext| self.dir().join(format!("{id}.{ext}")).exists());
        assert_eq!(record, report, "{id}");
        record
    }
}

const RECORD_WITHOUT_THE_GROUP: &str = r#"
const { takeOwners } = await import("./desktop/engine_owners.ts");
const { recordIncident } = await import("./desktop/incident_store.ts");
const { dir, count, first } = await Bun.stdin.json();
const table = await Bun.file("docs/parity/engine-owners.json").text();
takeOwners(Object.fromEntries(JSON.parse(table).groups.map((g) => [g.name, g.name === "incidents" ? "rust" : "typescript"])), table);
const input = { kind: "unclean-shutdown", outcome: "pending", product: "LucidAgent", version: "2.3.0-beta.8", platform: "win32", arch: "x64", summary: "The previous run exited without a clean shutdown.", events: [] };
console.log(JSON.stringify(Array.from({ length: count }, (_, n) => recordIncident(input, dir, first + n * 1000).id)));
"#;

/// The ids of the list the front door answers, in its order.
async fn listed(front: &Front) -> Vec<String> {
    let (status, list) = front.json("GET", "/api/incidents", "").await;
    assert_eq!(status, 200, "{list}");
    list["data"]
        .as_array()
        .expect("a list")
        .iter()
        .map(|v| v["id"].as_str().expect("an id").to_owned())
        .collect()
}

struct Front {
    addr: SocketAddr,
    _engine: SmallEngine,
    _state: watch::Sender<EngineState>,
}

impl Front {
    /// A front door whose engine answers `engine` to everything.
    async fn start(owner: &str, incidents: Option<Arc<Incidents>>) -> Self {
        Self::with(owner, incidents, Limits::default()).await
    }

    async fn with(owner: &str, incidents: Option<Arc<Incidents>>, limits: Limits) -> Self {
        let engine = SmallEngine::start(|mut c| async move {
            while let Some(head) = c.head().await {
                let _ = c.body(&head).await;
                c.send(
                    "HTTP/1.1 200 X\r\nX-Lucid-Channel-Proof: p\r\nContent-Length: 6\r\n\r\nengine",
                )
                .await;
            }
        })
        .await;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("binds");
        let addr = listener.local_addr().expect("bound");
        let (state, watched) = watch::channel(up(engine.addr));
        let (_, owners) = watch::channel(table(owner));
        let mut door = FrontDoor::new(addr.port(), watched, owners, limits);
        if let Some(incidents) = incidents {
            door = door.with_incidents(incidents);
        }
        tokio::spawn(door.serve(listener));
        Self {
            addr,
            _engine: engine,
            _state: state,
        }
    }

    async fn send(
        &self,
        method: &str,
        target: &str,
        token: &str,
        body: &str,
    ) -> (u16, String, Vec<u8>) {
        let length = if method == "POST" {
            format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            )
        } else {
            String::new()
        };
        Conn::open(self.addr)
            .await
            .ask(format!(
                "{method} {target} HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {token}\r\n{length}\r\n{body}",
                self.addr
            ))
            .await
    }

    /// The status and JSON body of a request with the UI token.
    async fn json(&self, method: &str, target: &str, body: &str) -> (u16, Value) {
        let (status, head, body) = self.send(method, target, TOKEN, body).await;
        let value = serde_json::from_slice(&body).unwrap_or_else(|_| panic!("{head}"));
        (status, value)
    }
}

fn report_path(dir: &Path, id: &str) -> String {
    dir.join(format!("{id}.md")).to_string_lossy().into_owned()
}

#[tokio::test]
async fn every_route_needs_the_ui_token() {
    let place = Place::new();
    let front = Front::start("rust", Some(place.incidents())).await;
    for token in ["", "no", &TOKEN[1..]] {
        for (method, target) in [
            ("GET", "/api/incidents"),
            ("GET", "/api/incidents/report?id=20260923T101500Z-a1b2"),
            ("POST", "/api/incidents/seen"),
            ("POST", "/api/incidents/update"),
        ] {
            let (status, _, body) = front.send(method, target, token, "{}").await;
            assert_eq!((status, &body[..]), (403, &b"forbidden"[..]), "{target}");
        }
    }
}

#[tokio::test]
async fn the_list_is_newest_first_with_the_view_the_window_gets() {
    let place = Place::new();
    let old = place.record(IncidentKind::UncleanShutdown, 1_790_000_000_000);
    let new = place.record(IncidentKind::AgentChildFailed, 1_790_000_100_000);
    // A path in the record is never trusted: the view derives it from the folder and the id.
    let file = place.dir().join(format!("{new}.json"));
    let mut record: Value =
        serde_json::from_str(&std::fs::read_to_string(&file).expect("read")).expect("JSON");
    record["reportPath"] = json!("C:/Windows/System32/config/SAM");
    std::fs::write(&file, record.to_string()).expect("written");

    let front = Front::start("rust", Some(place.incidents())).await;
    let (status, head, body) = front.send("GET", "/api/incidents", TOKEN, "").await;
    assert_eq!(status, 200);
    assert_eq!(
        header(&head, "content-type"),
        Some("application/json; charset=utf-8")
    );
    assert_eq!(header(&head, "cache-control"), Some("no-store"));
    let list: Value = serde_json::from_slice(&body).expect("JSON");
    let metas = list_incidents(Some(&place.dir()));
    let views = list["data"].as_array().expect("a list");
    assert_eq!(views.len(), 2);
    assert_eq!(
        (&views[0]["id"], &views[1]["id"]),
        (&json!(new), &json!(old))
    );
    let first = &views[0];
    let keys: Vec<&str> = first
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "id",
            "kind",
            "outcome",
            "createdAt",
            "issueTitle",
            "issueBody",
            "issueUrl",
            "reportPath",
            "seen"
        ]
    );
    assert_eq!(first["kind"], "agent-child-failed");
    assert_eq!(first["outcome"], "pending");
    assert_eq!(first["createdAt"], 1_790_000_100_000_i64);
    assert_eq!(first["issueTitle"], metas[0].issue_title.as_str());
    assert_eq!(
        first["reportPath"],
        report_path(&place.dir(), &new).as_str()
    );
    assert!(
        first["issueUrl"]
            .as_str()
            .expect("text")
            .starts_with("https://github.com/mlcyclops/lucidagentide/issues/new?title=")
    );
    assert_eq!(first["seen"], false);
}

#[tokio::test]
async fn the_list_deletes_what_is_beyond_the_newest_and_nothing_else() {
    let place = Place::new();
    let ids = place.record_without_the_group(INCIDENT_KEEP + 5, 1_790_000_000_000);
    assert!(ids.iter().all(|id| place.has(id)), "nothing deleted yet");
    // Older than every record, and none of them an incident.
    let foreign = [
        "notes.txt",
        "20200101T000000Z-aaaa.md",
        "20200101T000000Z-bbbb.json",
        "20200101T000000Z-bbbb.md",
    ]
    .map(|name| place.dir().join(name));
    for file in &foreign {
        std::fs::write(file, "{}").expect("written");
    }
    let front = Front::start("rust", Some(place.incidents())).await;
    let newest: Vec<String> = ids.iter().rev().take(INCIDENT_KEEP).cloned().collect();

    assert_eq!(listed(&front).await, newest);
    let (old, kept) = ids.split_at(5);
    assert!(old.iter().all(|id| !place.has(id)));
    assert!(kept.iter().all(|id| place.has(id)));
    assert!(foreign.iter().all(|file| file.exists()));

    let later = place
        .record_without_the_group(1, 1_790_000_100_000)
        .remove(0);
    let now = listed(&front).await;
    assert_eq!(now[0], later);
    assert_eq!(now[1..], newest[..INCIDENT_KEEP - 1]);
    assert!(place.has(&later) && !place.has(&kept[0]));
}

#[test]
fn a_record_another_process_writes_after_the_folder_was_read_stays() {
    let place = Place::new();
    let ids = place.record_without_the_group(INCIDENT_KEEP + 5, 1_790_000_000_000);
    let mut read = list_incidents(Some(&place.dir()));
    let meanwhile = place
        .record_without_the_group(1, 1_790_000_100_000)
        .remove(0);

    prune_incidents(&place.dir(), &mut read);

    assert_eq!(read.len(), INCIDENT_KEEP);
    assert!(place.has(&meanwhile));
    let (old, kept) = ids.split_at(5);
    assert!(old.iter().all(|id| !place.has(id)));
    assert!(kept.iter().all(|id| place.has(id)));
}

#[tokio::test]
async fn a_start_with_the_group_deletes_the_old_ones_unasked() {
    let place = Place::new();
    let ids = place.record_without_the_group(INCIDENT_KEEP + 5, 1_790_000_000_000);
    let owners = place.home.join("owners.json");
    std::fs::write(&owners, r#"{"incidents":"rust"}"#).expect("written");
    let watch = repo().join("desktop");
    let mut program = tokio::process::Command::new(env!("CARGO_BIN_EXE_lucid-engine-rs"));
    for name in [
        "LUCID_MAIN_PID",
        "LUCID_PARENT_WATCH_MS",
        "LUCID_ENGINE_NONCE",
        "LUCID_MAIN_TOKEN",
        "LUCID_VAULT_MAIN_TOKEN",
        "LUCID_SETTINGS_TOKEN",
        "LUCID_ENGINE_HANDOFF",
        "LUCID_WHISPER_PORT",
        "LUCID_LANE_HOLDERS",
    ] {
        program.env_remove(name);
    }
    let mut program = program
        .args(["--port", &free_port().to_string(), "--owners"])
        .arg(&owners)
        .arg("--engine-folder")
        .arg(&place.home)
        .args(["--", "bun", "-e", ENGINE])
        .arg(&watch)
        .env("LUCID_DATA_ROOT", &place.root)
        // Never the helper or the files of whoever runs the tests.
        .env("OMP_DAEMON_DIR", &place.root)
        .env("HOME", &place.home)
        .env("USERPROFILE", &place.home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("the program starts");
    let (old, kept) = ids.split_at(5);
    soon("the old incidents go", async {
        while old.iter().any(|id| {
            ["json", "md"]
                .iter()
                .any(|ext| place.dir().join(format!("{id}.{ext}")).exists())
        }) {
            tokio::time::sleep(AGAIN).await;
        }
    })
    .await;
    assert!(kept.iter().all(|id| place.has(id)));
    program.kill().await.expect("it can be killed");
}

#[tokio::test]
async fn each_change_of_owner_that_gives_the_group_deletes_the_old_ones() {
    let place = Place::new();
    let (owners, served) = watch::channel(table("typescript"));
    let task = tokio::spawn(
        place
            .incidents()
            .prune_when_owned(served, Guards::default()),
    );
    let beyond = |first| place.record_without_the_group(INCIDENT_KEEP + 1, first);
    let gone = |id: &str| {
        let id = id.to_owned();
        let file = place.dir().join(format!("{id}.md"));
        soon("the oldest goes", async move {
            while file.exists() {
                tokio::time::sleep(AGAIN).await;
            }
        })
    };

    for first in [1_790_000_000_000, 1_790_000_100_000] {
        let ids = beyond(first);
        owners.send_replace(table("typescript"));
        tokio::time::sleep(AGAIN).await;
        assert!(place.has(&ids[0]), "not this program's group");
        owners.send_replace(table("rust"));
        gone(&ids[0]).await;
    }
    drop(owners);
    soon("the task ends", task).await.expect("no panic");
}

/// The rounds in which two front doors write the same incident at once.
const ROUNDS: usize = 50;

/// In each round, adds a note of `who` to the incident `id` at the moment `other` adds its own; both tell in `meet`
/// that they are there.
async fn add_notes(front: &Front, meet: &Path, id: &str, who: &str, other: &str) {
    for round in 0..ROUNDS {
        std::fs::write(meet.join(format!("{who}-{round}")), "").expect("written");
        let there = meet.join(format!("{other}-{round}"));
        let since = Instant::now();
        while !there.exists() {
            assert!(
                since.elapsed() < Duration::from_secs(30),
                "{other} is not in round {round}"
            );
            std::thread::yield_now();
        }
        let body = json!({ "id": id, "outcome": "pending", "note": format!("{who} {round}") });
        // A disk that is busy for seconds can hold the lock for longer than a change waits. The answer then says that
        // nothing was written, so the note is given again.
        soon("the note is taken", async {
            loop {
                let (status, answer) = front
                    .json("POST", "/api/incidents/update", &body.to_string())
                    .await;
                assert_eq!(status, 200, "{who} {round}");
                if !answer["data"].is_null() {
                    assert_eq!(answer["data"]["id"], id, "{who} {round}");
                    return;
                }
            }
        })
        .await;
    }
}

/// The second writer of the next test, in a process of its own.
#[tokio::test]
#[ignore = "started by two_front_doors_lose_no_note"]
async fn the_other_front_door() {
    let Ok(id) = std::env::var("NOTES_ID") else {
        return;
    };
    let path = |name| PathBuf::from(std::env::var_os(name).expect("set by the test"));
    let (home, root) = (path("NOTES_HOME"), path("NOTES_ROOT"));
    let incidents = Incidents::new(&home, root.to_str(), TOKEN.to_owned());
    let front = Front::start("rust", Some(Arc::new(incidents))).await;
    add_notes(&front, &root.join("meet"), &id, "second", "first").await;
}

#[tokio::test]
async fn two_front_doors_lose_no_note() {
    let place = Place::new();
    let id = place.record(IncidentKind::UncleanShutdown, 1_790_000_000_000);
    let meet = place.root.join("meet");
    std::fs::create_dir_all(&meet).expect("made");
    let mut other = tokio::process::Command::new(std::env::current_exe().expect("a path"))
        .args(["--exact", "the_other_front_door", "--ignored"])
        .env("NOTES_ID", &id)
        .env("NOTES_HOME", &place.home)
        .env("NOTES_ROOT", &place.root)
        .stdout(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("it starts");
    let front = Front::start("rust", Some(place.incidents())).await;
    add_notes(&front, &meet, &id, "first", "second").await;
    assert!(other.wait().await.expect("it ends").success());

    let meta = &list_incidents(Some(&place.dir()))[0];
    let notes: BTreeSet<&str> = meta.input.events.iter().map(|e| e.what.as_str()).collect();
    let lost: Vec<String> = ["first", "second"]
        .iter()
        .flat_map(|who| (0..ROUNDS).map(move |round| format!("{who} {round}")))
        .filter(|note| !notes.contains(note.as_str()))
        .collect();
    assert_eq!(lost, [""; 0]);
}

#[tokio::test]
async fn while_another_writes_nothing_is_changed_or_deleted() {
    let place = Place::new();
    let ids = place.record_without_the_group(INCIDENT_KEEP + 5, 1_790_000_000_000);
    let front = Front::start("rust", Some(place.incidents())).await;
    let held = group_lock(&place.dir(), "incidents-write", Duration::ZERO)
        .expect("a lock file")
        .expect("free");

    let id = &ids[ids.len() - 1];
    let (_, answer) = front
        .json(
            "POST",
            "/api/incidents/seen",
            &json!({ "id": id }).to_string(),
        )
        .await;
    assert_eq!(answer, json!({ "ok": true, "data": { "ok": false } }));
    let body = json!({ "id": id, "outcome": "recovered" }).to_string();
    let (_, answer) = front.json("POST", "/api/incidents/update", &body).await;
    assert_eq!(answer, json!({ "ok": true, "data": null }));
    let newest: Vec<String> = ids.iter().rev().take(INCIDENT_KEEP).cloned().collect();
    assert_eq!(listed(&front).await, newest);
    assert!(ids.iter().all(|id| place.has(id)));

    drop(held);
    assert_eq!(listed(&front).await, newest);
    assert!(ids[..5].iter().all(|id| !place.has(id)));
}

#[tokio::test]
async fn a_report_is_rebuilt_from_the_record_and_a_bad_id_is_refused() {
    let place = Place::new();
    let id = place.record(IncidentKind::UncleanShutdown, 1_790_000_000_000);
    // The file's own text is never what is served.
    std::fs::write(place.dir().join(format!("{id}.md")), "planted").expect("written");
    let front = Front::start("rust", Some(place.incidents())).await;

    let (status, body) = front
        .json("GET", &format!("/api/incidents/report?id={id}"), "")
        .await;
    assert_eq!(status, 200);
    let markdown = incident_report(&id, Some(&place.dir())).expect("a report");
    assert_eq!(
        body,
        json!({ "ok": true, "data": { "markdown": markdown } })
    );
    assert!(markdown.starts_with("# LUCID did not shut down cleanly last time\n"));

    for target in [
        "/api/incidents/report",
        "/api/incidents/report?id=..%2F20260923T101500Z-a1b2",
        "/api/incidents/report?id=20260923T101500Z-A1B2",
    ] {
        let (status, body) = front.json("GET", target, "").await;
        assert_eq!(
            (status, body),
            (
                400,
                json!({ "ok": false, "error": "id must be an incident id string" })
            ),
            "{target}"
        );
    }
    let (status, head, body) = front
        .send(
            "GET",
            "/api/incidents/report?id=20260923T101500Z-a1b2",
            TOKEN,
            "",
        )
        .await;
    assert_eq!(
        (status, &body[..]),
        (404, &br#"{"ok":false,"error":"no such incident"}"#[..])
    );
    assert_eq!(
        header(&head, "content-type"),
        Some("application/json;charset=utf-8")
    );
}

#[tokio::test]
async fn seen_marks_the_notice_shown() {
    let place = Place::new();
    let id = place.record(IncidentKind::UncleanShutdown, 1_790_000_000_000);
    let front = Front::start("rust", Some(place.incidents())).await;

    for body in [
        "{not json",
        "[]",
        "null",
        r#"{"id":5}"#,
        r#"{"id":"../x-a1b2"}"#,
    ] {
        let (status, answer) = front.json("POST", "/api/incidents/seen", body).await;
        assert_eq!(
            (status, answer),
            (
                400,
                json!({ "ok": false, "error": "id must be an incident id string" })
            ),
            "{body}"
        );
    }
    let (_, answer) = front
        .json(
            "POST",
            "/api/incidents/seen",
            r#"{"id":"20260923T101500Z-a1b2"}"#,
        )
        .await;
    assert_eq!(answer, json!({ "ok": true, "data": { "ok": false } }));
    let (_, answer) = front
        .json(
            "POST",
            "/api/incidents/seen",
            &json!({ "id": id }).to_string(),
        )
        .await;
    assert_eq!(answer, json!({ "ok": true, "data": { "ok": true } }));
    let (_, list) = front.json("GET", "/api/incidents", "").await;
    assert_eq!(list["data"][0]["seen"], true);
}

#[tokio::test]
async fn an_update_settles_the_outcome_and_appends_the_redacted_note() {
    let place = Place::new();
    let id = place.record(IncidentKind::EngineUnreachable, 1_790_000_000_000);
    let front = Front::start("rust", Some(place.incidents())).await;

    for (body, error) in [
        (
            json!({ "id": id, "outcome": "fixed" }),
            "outcome must be recovered, not-recovered or pending",
        ),
        (
            json!({ "id": id, "outcome": "pending", "note": 3 }),
            "note must be a string",
        ),
        (
            json!({ "id": id, "outcome": "pending", "note": "x".repeat(301) }),
            "note must be at most 300 characters",
        ),
        (
            json!({ "id": 7, "outcome": "pending" }),
            "id must be an incident id string",
        ),
    ] {
        let (status, answer) = front
            .json("POST", "/api/incidents/update", &body.to_string())
            .await;
        assert_eq!(
            (status, answer),
            (400, json!({ "ok": false, "error": error })),
            "{body}"
        );
    }

    let home = place.home.to_string_lossy();
    let note = format!("  Restarted from {home}/logs with token=abcdefgh12345678  ");
    let (status, answer) = front
        .json(
            "POST",
            "/api/incidents/update",
            &json!({ "id": id, "outcome": "recovered", "note": note }).to_string(),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(answer["data"]["id"], id.as_str());
    assert_eq!(answer["data"]["outcome"], "recovered");
    let meta = &list_incidents(Some(&place.dir()))[0];
    let last = meta.input.events.last().expect("an event");
    assert_eq!(last.what, "Restarted from ~/logs with token=<redacted>");
    assert_eq!(meta.input.events.len(), 2);

    let (_, answer) = front
        .json(
            "POST",
            "/api/incidents/update",
            r#"{"id":"20260923T101500Z-a1b2","outcome":"pending"}"#,
        )
        .await;
    assert_eq!(answer, json!({ "ok": true, "data": null }));
}

#[tokio::test]
async fn without_a_data_root_outside_omp_nothing_is_found() {
    let place = Place::new();
    let inside = place.home.join(".omp/data").to_string_lossy().into_owned();
    for root in [None, Some(inside.as_str()), Some("relative/data")] {
        let incidents = Arc::new(Incidents::new(&place.home, root, TOKEN.to_owned()));
        let front = Front::start("rust", Some(incidents)).await;
        let (_, list) = front.json("GET", "/api/incidents", "").await;
        assert_eq!(list, json!({ "ok": true, "data": [] }), "{root:?}");
        let (status, _) = front
            .json("GET", "/api/incidents/report?id=20260923T101500Z-a1b2", "")
            .await;
        assert_eq!(status, 404);
    }
}

#[tokio::test]
async fn the_typescript_engine_answers_while_it_owns_the_group() {
    let place = Place::new();
    let front = Front::start("typescript", Some(place.incidents())).await;
    let (status, _, body) = front.send("GET", "/api/incidents", TOKEN, "").await;
    assert_eq!((status, &body[..]), (200, &b"engine"[..]));
    let front = Front::start("rust", None).await;
    let (status, _, _) = front.send("GET", "/api/incidents", TOKEN, "").await;
    assert_eq!(status, 501);
}

#[tokio::test]
async fn an_upload_that_stops_half_way_is_given_up() {
    let place = Place::new();
    let limits = Limits {
        body_wait: std::time::Duration::from_millis(200),
        ..Limits::default()
    };
    let front = Front::with("rust", Some(place.incidents()), limits).await;
    let request = format!(
        "POST /api/incidents/seen HTTP/1.1\r\nHost: {}\r\nx-lucid-token: {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: 40\r\n\r\n{{\"id\":",
        front.addr
    );
    let mut client = Conn::open(front.addr).await;
    let asked = tokio::time::timeout(std::time::Duration::from_secs(5), client.ask(request));
    let (status, _, _) = asked.await.expect("an answer within 5 s");
    assert_eq!(status, 408);
}

#[tokio::test]
async fn a_number_json_parse_takes_does_not_spoil_the_body() {
    let place = Place::new();
    let id = place.record(IncidentKind::UncleanShutdown, 1_790_000_000_000);
    let front = Front::start("rust", Some(place.incidents())).await;
    let body = format!(r#"{{"id":"{id}","x":1e999}}"#);
    let (status, answer) = front.json("POST", "/api/incidents/seen", &body).await;
    assert_eq!(
        (status, answer),
        (200, json!({ "ok": true, "data": { "ok": true } }))
    );
}
