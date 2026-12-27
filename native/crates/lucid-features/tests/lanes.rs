// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The lanes on the real `lucid-holder` and a scripted omp (`harness/mcp/testing/fake_acp_agent.ts`
//! in its steps mode), started the one way omp is started. Unix only: the holder's endpoint is a
//! Unix socket here, and the processes are looked at by their pids.

#![cfg(unix)]
#![expect(
    clippy::fn_params_excessive_bools,
    reason = "held or not is the one switch of a test fleet"
)]

#[path = "../../lucid-models/tests/support/omp.rs"]
mod omp;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lucid_features::lanes::holder::{HolderPool, ProcessProbe as _, SystemProbe};
use lucid_features::lanes::manager::{
    Force, LaneConfig, LaneHost, LaneManager, LaneRef, Sink, SpawnOptions, Towards,
};
use lucid_features::lanes::view::{
    ApprovalScope, LaneEvent, LaneSessionRecord, LaneStatus, Staged, StagedPrompt,
};
use lucid_features::turn_progress::DurationHistory;
use lucid_models::omp_start::{Isolation, Ready, Sandbox, Session};
use lucid_session::agent_turn::{Command as Asked, Decision, Judge, Meaning, Request, Verdict};
use lucid_workspace::write_claims::{Claimant, WriteClaims, WriteVerdict};
use serde_json::{Value, json};

fn until(what: &str, pred: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !pred() {
        assert!(Instant::now() < end, "not reached: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// The holder program: `LUCID_HOLDER_BIN`, or built once from `native/lucid-holder`.
fn holder_bin() -> PathBuf {
    static BIN: LazyLock<PathBuf> = LazyLock::new(|| {
        if let Some(bin) = std::env::var_os("LUCID_HOLDER_BIN") {
            return PathBuf::from(bin);
        }
        let exe = std::env::current_exe().expect("this test");
        // <target>/debug/deps/<test>
        let target = exe
            .ancestors()
            .nth(3)
            .expect("target folder")
            .join("lucid-holder-test");
        let manifest = omp::repo().join("native/lucid-holder/Cargo.toml");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let built = Command::new(cargo)
            .args(["build", "--locked", "--manifest-path"])
            .arg(&manifest)
            .arg("--target-dir")
            .arg(&target)
            .status()
            .expect("cargo runs");
        assert!(built.success(), "lucid-holder builds");
        target.join("debug/lucid-holder")
    });
    BIN.clone()
}

const PROMPTS: &str = r#"{
  "hello": [{ "chunk": "hi" }],
  "slow": [{ "chunk": "one " }, { "file": "go" }, { "chunk": "two three" }],
  "ask": [{ "ask": "run it" }, { "chunk": "ran" }],
  "again": [{ "chunk": "back" }],
  "twice": [{ "ask": "first" }, { "chunk": "a " }, { "file": "go" }, { "ask": "second" }, { "chunk": "b" }],
  "hang": [{ "hang": true }]
}"#;

/// A folder with a scripted omp in it.
fn bench(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let root = std::env::temp_dir().join(format!("lucid-lanes-{name}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("bench folder");
    let root = fs::canonicalize(root).expect("bench folder");
    let prompts: Value = serde_json::from_str(PROMPTS).expect("prompts");
    omp::stand_in(&root, &json!({ "chat": true, "prompts": prompts }));
    root
}

struct Rule {
    ask: Arc<AtomicBool>,
    always: Arc<AtomicBool>,
}

impl Judge for Rule {
    fn judge(&self, _request: Request<'_>) -> Verdict {
        if self.always.load(Ordering::SeqCst) {
            let command = Asked {
                program: None,
                reason: "the test always asks".into(),
                always_ask: true,
                programs: Vec::new(),
                reach: 0,
            };
            Verdict::AskCommand(command)
        } else if self.ask.load(Ordering::SeqCst) {
            Verdict::Ask
        } else {
            Verdict::Allow {
                reason: "the test allows".into(),
            }
        }
    }
    fn remember(&self, _command: &Asked, _meaning: Meaning) {}
    fn record(&self, _decision: &Decision) {}
}

struct Host {
    root: PathBuf,
    ask: Arc<AtomicBool>,
    always: Arc<AtomicBool>,
    cap: Option<usize>,
    main_session: Mutex<Option<String>>,
    ledger: Mutex<Vec<LaneSessionRecord>>,
}

impl Host {
    fn new(root: &Path) -> Arc<Self> {
        Arc::new(Self {
            root: root.to_owned(),
            ask: Arc::new(AtomicBool::new(false)),
            always: Arc::new(AtomicBool::new(false)),
            cap: None,
            main_session: Mutex::new(None),
            ledger: Mutex::new(Vec::new()),
        })
    }

    fn events(&self) -> Vec<String> {
        let ledger = self.ledger.lock().expect("ledger");
        ledger
            .iter()
            .map(|r| format!("{} {}", r.event, r.lane_id))
            .collect()
    }
}

impl LaneHost for Host {
    fn ready(&self, lane: &LaneRef) -> Result<Ready, String> {
        let chat = Session::Chat {
            instructions: "Be brief.".into(),
            code_graph: false,
            secrets: BTreeMap::new(),
        };
        let mut launch = omp::launch(&self.root, chat);
        launch.workspace.clone_from(&lane.cwd);
        let checked = launch.check().map_err(|e| e.to_string())?;
        let sandbox = Sandbox::Unavailable {
            reason: "no sandbox backend exists for this test".into(),
            isolation: Isolation::NotRequired,
        };
        checked.contain(sandbox).map_err(|e| e.to_string())
    }
    fn judge(&self, _lane: &LaneRef) -> Box<dyn Judge> {
        Box::new(Rule {
            ask: Arc::clone(&self.ask),
            always: Arc::clone(&self.always),
        })
    }
    fn master_model(&self) -> String {
        "p/chat".into()
    }
    fn master_session_id(&self) -> Option<String> {
        self.main_session.lock().expect("main").clone()
    }
    fn max_lanes(&self) -> Option<usize> {
        self.cap
    }
    fn record_lane_session(&self, record: &LaneSessionRecord) {
        self.ledger.lock().expect("ledger").push(record.clone());
    }
}

struct Fleet {
    root: PathBuf,
    host: Arc<Host>,
    claims: Arc<WriteClaims>,
    manager: LaneManager,
}

/// A manager over `root`. `held`: lanes run under the real holder.
fn fleet_with(root: &Path, host: Arc<Host>, held: bool, park_after: Option<Duration>) -> Fleet {
    let holders =
        held.then(|| HolderPool::new(root.join("lane-holders"), holder_bin()).expect("pool"));
    let claims = Arc::new(WriteClaims::new());
    let history = Arc::new(Mutex::new(DurationHistory::default()));
    let mut config = LaneConfig::new(holders, Arc::clone(&claims), history);
    config.park_after = park_after;
    let dynamic: Arc<dyn LaneHost> = Arc::<Host>::clone(&host);
    let manager = LaneManager::new(dynamic, config);
    let running = manager.clone();
    claims.set_is_running(move |id| running.lane_running(id) == Some(true));
    Fleet {
        root: root.to_owned(),
        host,
        claims,
        manager,
    }
}

fn fleet(name: &str, held: bool) -> Fleet {
    let root = bench(name);
    let host = Host::new(&root);
    fleet_with(&root, host, held, None)
}

impl Fleet {
    fn ws(&self) -> String {
        omp::text(&self.root.join("ws"))
    }

    fn open(&self) -> String {
        self.manager
            .spawn(SpawnOptions::in_folder(self.ws()))
            .expect("a lane")
            .id
    }

    fn signal(&self, name: &str) {
        fs::write(self.root.join("signals").join(name), "").expect("signal");
    }

    /// The holder records on disk: lane id, holder pid, agent pid.
    fn records(&self) -> Vec<(String, u32, u32)> {
        records(&self.root)
    }

    fn status(&self, id: &str) -> LaneStatus {
        let views = self.manager.lane_views();
        views.iter().find(|v| v.id == id).expect("the lane").status
    }
}

fn records(root: &Path) -> Vec<(String, u32, u32)> {
    let Ok(entries) = fs::read_dir(root.join("lane-holders")) else {
        return Vec::new();
    };
    let mut out: Vec<(String, u32, u32)> = entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".lane.json"))
        .map(|e| {
            let record: Value =
                serde_json::from_str(&fs::read_to_string(e.path()).expect("record")).expect("JSON");
            let pid = |key: &str| u32::try_from(record[key].as_u64().expect("pid")).expect("pid");
            (
                record["laneId"].as_str().expect("id").to_owned(),
                pid("pid"),
                pid("childPid"),
            )
        })
        .collect();
    out.sort();
    out
}

fn alive(pid: u32) -> bool {
    // A process that ended and waits for its parent still has its pid.
    let state = fs::read_to_string(format!("/proc/{pid}/stat")).ok();
    match state {
        Some(stat) => !stat
            .rsplit(')')
            .next()
            .is_some_and(|rest| rest.trim_start().starts_with('Z')),
        None => cfg!(not(target_os = "linux")) && SystemProbe.exists(pid),
    }
}

type Heard = Arc<Mutex<Vec<LaneEvent>>>;

fn listener() -> (Sink, Heard) {
    let heard: Heard = Arc::default();
    let into = Arc::clone(&heard);
    let sink: Sink =
        Arc::new(move |event: &LaneEvent| into.lock().expect("heard").push(event.clone()));
    (sink, heard)
}

fn text_of(heard: &Heard) -> String {
    let heard = heard.lock().expect("heard");
    heard
        .iter()
        .filter_map(|event| match event {
            LaneEvent::Token(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn errors_of(heard: &Heard) -> Vec<String> {
    let heard = heard.lock().expect("heard");
    heard
        .iter()
        .filter_map(|event| match event {
            LaneEvent::Error(message) => Some(message.clone()),
            _ => None,
        })
        .collect()
}

/// One whole turn; what was heard.
fn say(fleet: &Fleet, id: &str, text: &str) -> Heard {
    let (sink, heard) = listener();
    fleet.manager.prompt(id, text, &sink, Vec::new());
    heard
}

/// A turn on a thread of its own; joined by the caller.
fn start(fleet: &Fleet, id: &str, text: &'static str) -> (thread::JoinHandle<()>, Heard) {
    let (sink, heard) = listener();
    let (manager, id) = (fleet.manager.clone(), id.to_owned());
    let turn = thread::spawn(move || manager.prompt(&id, text, &sink, Vec::new()));
    (turn, heard)
}

#[test]
fn a_lane_without_a_holder_runs_a_turn_and_ends_with_the_engine() {
    let fleet = fleet("plain", false);
    let id = fleet.open();
    assert_eq!(fleet.status(&id), LaneStatus::AwaitingInput);
    let heard = say(&fleet, &id, "hello");
    assert_eq!(text_of(&heard), "hi");
    assert_eq!(heard.lock().expect("heard").last(), Some(&LaneEvent::Done));
    let view = &fleet.manager.lane_views()[0];
    assert_eq!(
        (view.status, view.turns, view.held_runtime),
        (LaneStatus::Done, 1, None)
    );
    let transcript = fleet.manager.lane_transcript(&id);
    let said: Vec<(&str, &str)> = transcript
        .iter()
        .map(|t| (t.role.as_str(), t.text.as_str()))
        .collect();
    assert_eq!(said, [("user", "hello"), ("assistant", "hi")]);
    assert_eq!(fleet.host.events(), [format!("spawn {id}")]);
    fleet.manager.shutdown();
    assert_eq!(fleet.status(&id), LaneStatus::Stopped);
    assert_eq!(
        errors_of(&say(&fleet, &id, "hello")),
        ["agent is stopped - respawn it to continue"]
    );
    let _ = fs::remove_dir_all(&fleet.root);
}

#[test]
fn a_spawn_that_is_refused_leaves_nothing() {
    let root = bench("refused");
    let mut host = Host::new(&root);
    Arc::get_mut(&mut host).expect("one owner").cap = Some(1);
    let fleet = fleet_with(&root, host, false, None);
    let spawn = |options: SpawnOptions| fleet.manager.spawn(options).map(|view| view.id);
    assert_eq!(
        spawn(SpawnOptions::in_folder("  ")),
        Err("not a directory: \"\"".into())
    );
    let missing = omp::text(&root.join("nowhere"));
    assert_eq!(
        spawn(SpawnOptions::in_folder(&missing)),
        Err(format!("not a directory: \"{missing}\""))
    );
    let mut named = SpawnOptions::in_folder(fleet.ws());
    named.id = Some("lane-XYZ".into());
    assert_eq!(
        spawn(named),
        Err("agent id \"lane-XYZ\" is malformed or in use".into())
    );
    let mut named = SpawnOptions::in_folder(fleet.ws());
    named.id = Some("lane-0123abcd".into());
    assert_eq!(spawn(named.clone()), Ok("lane-0123abcd".into()));
    assert_eq!(
        spawn(named),
        Err("agent id \"lane-0123abcd\" is malformed or in use".into())
    );
    assert_eq!(
        spawn(SpawnOptions::in_folder(fleet.ws())),
        Err("your organization allows at most 1 agents at once (fleet.maxLanes)".into())
    );
    // An omp that cannot start: the reason travels, and no lane stays.
    fs::remove_file(omp::script(&root)).expect("omp gone");
    assert!(fleet.manager.stop("lane-0123abcd"));
    let failed = spawn(SpawnOptions::in_folder(fleet.ws())).expect_err("no omp");
    assert!(
        failed.starts_with("refusing to start the agent"),
        "{failed}"
    );
    assert_eq!(fleet.manager.lane_views().len(), 1);
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_queue_stages_once_per_id_and_keeps_its_order() {
    let fleet = fleet("queue", false);
    let id = fleet.open();
    let staged = |text: &str| StagedPrompt {
        text: text.into(),
        ..StagedPrompt::default()
    };
    let m = &fleet.manager;
    assert_eq!(
        m.enqueue(&id, staged("  "), None),
        Staged::Refused("nothing to stage".into())
    );
    assert_eq!(
        m.enqueue(&id, staged(" a "), Some("stage-0001")),
        Staged::Queued(1)
    );
    assert_eq!(
        m.enqueue(&id, staged("a"), Some("stage-0001")),
        Staged::Duplicate(1)
    );
    assert_eq!(m.enqueue(&id, staged("b"), None), Staged::Queued(2));
    assert_eq!(
        m.stage_if_busy(&id, staged("c"), "stage-0002"),
        None,
        "an idle lane takes a prompt"
    );
    assert!(m.queue_move(&id, 0, Towards::End));
    assert!(!m.queue_move(&id, 1, Towards::End));
    assert_eq!(m.queue_peek(&id, 0).expect("first").text, "b");
    assert!(
        m.queue_remove(&id, 0, Some("a")),
        "the text decides, not the place"
    );
    assert_eq!(m.queue_take(&id, 0).expect("left").text, "b");
    assert_eq!(
        m.queue_take(&id, 0).expect_err("empty"),
        "that staged prompt already ran or was removed"
    );
    for n in 0..8 {
        assert_eq!(m.enqueue(&id, staged("hello"), None), Staged::Queued(n + 1));
    }
    assert_eq!(
        m.enqueue(&id, staged("hello"), None),
        Staged::Refused("queue is full (8) - let the agent drain first".into())
    );
    let (sink, heard) = listener();
    m.drain(&id, &sink, None);
    assert_eq!(text_of(&heard), "hi");
    assert_eq!(m.lane_views()[0].queued.len(), 7);
    let mut files = staged("hello");
    files.attachments = vec!["f1".into()];
    assert!(m.queue_remove(&id, 0, None));
    assert_eq!(m.enqueue(&id, files, None), Staged::Queued(7));
    for _ in 0..6 {
        assert!(m.queue_remove(&id, 0, None));
    }
    let (sink, heard) = listener();
    m.drain(&id, &sink, None);
    assert_eq!(
        errors_of(&heard),
        ["The staged prompt was not sent: the attached files could not be read"]
    );
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}

#[test]
fn a_question_waits_for_a_person_and_every_other_end_refuses() {
    let fleet = fleet("ask", false);
    fleet.host.ask.store(true, Ordering::SeqCst);
    let id = fleet.open();
    let m = &fleet.manager;
    let asked = || m.lane_views()[0].pending_approval.clone();

    // Refused: the turn goes on without the tool.
    let (turn, heard) = start(&fleet, &id, "ask");
    until("the question", || asked().is_some());
    assert_eq!(fleet.status(&id), LaneStatus::NeedsApproval);
    assert_eq!(asked().expect("asked").kind, "execute");
    assert!(m.answer(&id, false, ApprovalScope::Session));
    turn.join().expect("turn");
    assert_eq!(text_of(&heard), "ran");
    assert_eq!(
        m.lane_views()[0].session_allow,
        Vec::<String>::new(),
        "a refusal records nothing"
    );
    assert!(
        !m.answer(&id, true, ApprovalScope::Once),
        "no question waits"
    );

    // Allowed for the session: the next question of the kind is not asked.
    let (turn, _) = start(&fleet, &id, "ask");
    until("the question", || asked().is_some());
    assert!(m.answer(&id, true, ApprovalScope::Session));
    turn.join().expect("turn");
    assert_eq!(m.lane_views()[0].session_allow, ["execute"]);
    let heard = say(&fleet, &id, "ask");
    let granted = heard.lock().expect("heard").iter().any(|event| {
        matches!(
            event,
            LaneEvent::AutoApproved {
                mode: "session",
                ..
            }
        )
    });
    assert!(granted, "allowed by the session grant");

    // Cancel refuses the question and ends the turn as canceled.
    let other = fleet.open();
    let (turn, _) = start(&fleet, &other, "ask");
    until("the question", || {
        m.lane_views()[1].pending_approval.is_some()
    });
    assert!(m.cancel(&other));
    turn.join().expect("turn");
    assert_eq!(fleet.status(&other), LaneStatus::AwaitingInput);
    assert_eq!(m.lane_views()[1].turns, 0);

    // Auto mode answers a waiting question, and later ones are not asked.
    let (turn, _) = start(&fleet, &other, "ask");
    until("the question", || {
        m.lane_views()[1].pending_approval.is_some()
    });
    m.set_auto(&other, true).expect("auto");
    turn.join().expect("turn");
    assert_eq!(fleet.status(&other), LaneStatus::Done);

    // What the judge always asks about reaches a person, auto mode or not.
    fleet.host.always.store(true, Ordering::SeqCst);
    let (turn, _) = start(&fleet, &other, "ask");
    until("the question", || {
        m.lane_views()[1].pending_approval.is_some()
    });
    let asked = m.lane_views()[1].pending_approval.clone().expect("asked");
    assert!(
        asked
            .summary
            .ends_with("(always asks: the test always asks)"),
        "{}",
        asked.summary
    );
    m.set_auto(&other, true).expect("auto stays on");
    assert!(
        m.lane_views()[1].pending_approval.is_some(),
        "auto mode does not answer it"
    );
    assert!(m.answer(&other, false, ApprovalScope::Once));
    turn.join().expect("turn");
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}

#[test]
fn one_lane_is_promoted_and_the_ledger_says_when() {
    let fleet = fleet("promote", false);
    let (a, b) = (fleet.open(), fleet.open());
    let m = &fleet.manager;
    say(&fleet, &a, "hello");
    let promoted = m.promote(&a).expect("promoted");
    assert!(promoted.lane.promoted && promoted.live.is_none());
    assert_eq!(promoted.transcript.len(), 2);
    let (turn, _) = start(&fleet, &b, "slow");
    until("the first piece", || {
        m.lane_live_turn(&b).is_some_and(|live| live.text == "one ")
    });
    let promoted = m.promote(&b).expect("promoted in a turn");
    assert_eq!(promoted.live.expect("live").text, "one ");
    assert_eq!(m.promoted_lane().expect("one").id, b);
    assert!(!m.lane_views()[0].promoted, "the first was demoted");
    assert_eq!(m.demote(None).expect("demoted").id, b);
    assert_eq!(m.promoted_lane(), None);
    fleet.signal("go");
    turn.join().expect("turn");
    assert_eq!(
        fleet.host.events(),
        [
            format!("spawn {a}"),
            format!("spawn {b}"),
            format!("promote {a}"),
            format!("demote {a}"),
            format!("promote {b}"),
            format!("demote {b}")
        ]
    );
    m.stop(&a);
    assert_eq!(
        m.promote(&a).expect_err("stopped"),
        "agent is stopped - respawn it before promoting"
    );
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}

#[test]
fn two_lanes_never_write_the_same_file_in_turns_that_overlap() {
    let fleet = fleet("claims", false);
    let (a, b) = (fleet.open(), fleet.open());
    let (turn_a, _) = start(&fleet, &a, "slow");
    let (turn_b, _) = start(&fleet, &b, "hang");
    until("both run", || {
        fleet.manager.lane_running(&a) == Some(true) && fleet.manager.lane_running(&b) == Some(true)
    });
    let who = |id: &str| Claimant {
        id: id.to_owned(),
        name: "ws".into(),
    };
    let ws = fleet.ws();
    let claim = |id: &str, wait: u64| {
        fleet.claims.acquire(
            &who(id),
            &["notes.md"],
            &ws,
            Duration::from_millis(wait),
            |_| {},
        )
    };
    assert_eq!(claim(&a, 0), WriteVerdict::Claimed);
    let WriteVerdict::Held(held) = claim(&b, 50) else {
        panic!("the second writer waits")
    };
    assert_eq!(held.on.expect("the holder").id, a);
    // The first lane's turn ends: its files are free, and the second writer gets the file.
    let waiting = thread::scope(|scope| {
        let second = scope.spawn(|| claim(&b, 20_000));
        fleet.signal("go");
        turn_a.join().expect("turn");
        second.join().expect("claim")
    });
    assert_eq!(waiting, WriteVerdict::Claimed);
    assert!(
        matches!(claim(&a, 0), WriteVerdict::Held(_)),
        "an idle lane claims nothing"
    );
    fleet.manager.cancel(&b);
    turn_b.join().expect("turn");
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}

#[test]
fn a_held_lane_is_stopped_and_removed_without_a_process_or_a_file_left() {
    let fleet = fleet("held", true);
    let id = fleet.open();
    let records = fleet.records();
    let (_, holder, agent) = records[0].clone();
    assert_eq!(records.len(), 1);
    assert!(alive(holder) && alive(agent));
    assert_eq!(fleet.manager.lane_views()[0].held_runtime, Some("install"));
    assert_eq!(text_of(&say(&fleet, &id, "hello")), "hi");
    assert!(fleet.manager.stop(&id));
    until("both ended", || !alive(holder) && !alive(agent));
    assert_eq!(fleet.records(), []);
    // Respawned in place: a new holder, the same lane, its memory carried.
    let view = fleet.manager.respawn(&id).expect("back");
    assert_eq!((view.respawns, view.status), (1, LaneStatus::AwaitingInput));
    assert_eq!(text_of(&say(&fleet, &id, "again")), "back");
    assert_eq!(fleet.manager.lane_transcript(&id).len(), 4);
    let (_, holder, agent) = fleet.records()[0].clone();
    fleet.manager.remove(&id, Force::No).expect("removed");
    until("both ended", || !alive(holder) && !alive(agent));
    assert_eq!(fleet.manager.lane_views(), []);
    let left: Vec<String> = fs::read_dir(fleet.root.join("lane-holders"))
        .expect("folder")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, Vec::<String>::new(), "no record, socket or spool");
    let starts: Vec<_> = fs::read_dir(fleet.root.join("own"))
        .expect("own")
        .flatten()
        .collect();
    assert!(starts.is_empty(), "no start folder: {starts:?}");
    let _ = fs::remove_dir_all(&fleet.root);
}

#[test]
fn a_parked_lane_costs_nothing_and_comes_back_with_its_memory() {
    let fleet = fleet("parked", true);
    let id = fleet.open();
    say(&fleet, &id, "hello");
    let (_, holder, agent) = fleet.records()[0].clone();
    let (turn, _) = start(&fleet, &id, "slow");
    until("the turn runs", || {
        fleet.manager.lane_running(&id) == Some(true)
    });
    assert!(!fleet.manager.park(&id), "a lane in a turn keeps its omp");
    fleet.signal("go");
    turn.join().expect("turn");

    assert!(fleet.manager.park(&id));
    until("both ended", || !alive(holder) && !alive(agent));
    let view = fleet.manager.lane_views()[0].clone();
    assert!(view.parked);
    assert_eq!(
        (view.status, view.turns, view.held_runtime),
        (LaneStatus::Done, 2, None)
    );
    assert_eq!(fleet.records(), []);
    assert!(
        fleet
            .root
            .join(format!("lane-holders/{id}.parked.json"))
            .is_file()
    );

    // The next prompt starts an omp again; the conversation so far opens it.
    assert_eq!(text_of(&say(&fleet, &id, "again")), "back");
    let view = fleet.manager.lane_views()[0].clone();
    assert!(!view.parked);
    assert_eq!(
        (view.turns, view.respawns),
        (3, 0),
        "coming back from rest is no failure"
    );
    assert!(
        !fleet
            .root
            .join(format!("lane-holders/{id}.parked.json"))
            .exists()
    );
    let trace = fs::read_to_string(fleet.root.join("trace")).expect("trace");
    let last = trace
        .lines()
        .rev()
        .find(|l| l.contains("\"session/prompt\""))
        .expect("a prompt");
    assert!(
        last.contains("[SESSION RECOVERY]") && last.contains("USER: hello"),
        "{last}"
    );
    assert!(last.contains("LANE: one two three"), "{last}");
    fleet.manager.remove(&id, Force::No).expect("removed");
    let _ = fs::remove_dir_all(&fleet.root);
}

#[test]
fn an_idle_lane_parks_itself_and_the_thread_that_waited_ends() {
    let root = bench("idle");
    let fleet = fleet_with(
        &root,
        Host::new(&root),
        true,
        Some(Duration::from_millis(300)),
    );
    let id = fleet.open();
    assert_eq!(text_of(&say(&fleet, &id, "hello")), "hi");
    assert!(!fleet.manager.lane_views()[0].parked);
    until("parked", || fleet.manager.lane_views()[0].parked);
    until("no process", || fleet.records().is_empty());
    #[cfg(target_os = "linux")]
    until("no thread of the lanes", || {
        let names: Vec<String> = fs::read_dir("/proc/self/task")
            .expect("tasks")
            .flatten()
            .filter_map(|task| fs::read_to_string(task.path().join("comm")).ok())
            .collect();
        !names.iter().any(|name| name.starts_with("lane-"))
    });
    assert_eq!(text_of(&say(&fleet, &id, "again")), "back");
    fleet.manager.remove(&id, Force::No).expect("removed");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_engine_that_goes_away_leaves_its_held_lanes_to_the_next() {
    let root = bench("handover");
    let first = fleet_with(&root, Host::new(&root), true, None);
    let idle = first.open();
    let busy = first.open();
    say(&first, &idle, "hello");
    let (turn, heard) = start(&first, &busy, "slow");
    until("the first piece", || text_of(&heard) == "one ");
    let before = first.records();
    first.manager.shutdown();
    turn.join().expect("the turn's caller is let go");
    assert_eq!(
        first.status(&busy),
        LaneStatus::Working,
        "let go of, not failed"
    );
    assert_eq!(first.records(), before, "both records stay");
    assert!(
        before
            .iter()
            .all(|(_, holder, agent)| alive(*holder) && alive(*agent))
    );
    drop(first);

    let second = fleet_with(&root, Host::new(&root), true, None);
    let back = second.manager.restore();
    let mut ids: Vec<&str> = back
        .iter()
        .map(|(id, lane)| {
            lane.as_ref().expect("came back");
            id.as_str()
        })
        .collect();
    ids.sort_unstable();
    let mut expected = [idle.as_str(), busy.as_str()];
    expected.sort_unstable();
    assert_eq!(ids, expected);
    assert_eq!(second.status(&idle), LaneStatus::AwaitingInput);
    assert_eq!(second.status(&busy), LaneStatus::Working);
    // The omp's calls back carry the channel key the first engine gave it: this engine takes them.
    for id in [&idle, &busy] {
        let record =
            fs::read_to_string(root.join(format!("lane-holders/{id}.lane.json"))).expect("record");
        let record: Value = serde_json::from_str(&record).expect("JSON");
        assert!(
            second
                .manager
                .channels()
                .knows(id, record["channel"].as_str().expect("key"))
        );
    }
    assert_eq!(second.manager.lane_transcript(&idle).len(), 2);
    assert_eq!(
        errors_of(&say(&second, &busy, "hello")),
        ["agent is busy - one turn at a time per agent"]
    );
    second.signal("go");
    assert!(second.manager.join_resumed(&busy));
    let transcript = second.manager.lane_transcript(&busy);
    assert_eq!(
        transcript.last().expect("the answer").text,
        "one two three",
        "nothing lost, nothing twice"
    );
    assert_eq!(second.status(&busy), LaneStatus::Done);
    assert_eq!(second.records(), before, "the same holders and agents");
    assert_eq!(text_of(&say(&second, &idle, "again")), "back");
    let trace = fs::read_to_string(root.join("trace")).expect("trace");
    assert_eq!(
        trace.matches("\"start\"").count(),
        2,
        "no omp was started again"
    );
    assert_eq!(
        trace.matches("\"session/prompt\"").count(),
        3,
        "no prompt was sent again"
    );
    for id in [&idle, &busy] {
        second.manager.remove(id, Force::No).expect("removed");
    }
    until("all ended", || {
        before
            .iter()
            .all(|(_, holder, agent)| !alive(*holder) && !alive(*agent))
    });
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_answer_given_before_the_engine_went_is_not_asked_again_and_an_open_question_is() {
    let root = bench("answers");
    let first_host = Host::new(&root);
    first_host.ask.store(true, Ordering::SeqCst);
    let first = fleet_with(&root, first_host, true, None);
    let id = first.open();
    let asked = |fleet: &Fleet| fleet.manager.lane_views()[0].pending_approval.clone();
    let (turn, heard) = start(&first, &id, "twice");
    until("the first question", || asked(&first).is_some());
    assert_eq!(asked(&first).expect("asked").summary, "first");
    assert!(first.manager.answer(&id, true, ApprovalScope::Once));
    until("the first piece", || text_of(&heard) == "a ");
    // The record is written again in the middle of the turn: what was handled by now is further
    // than where the turn began, and the next engine still replays the whole turn.
    first.manager.set_auto(&id, false).expect("a switch");
    first.signal("go");
    until("the second question", || {
        asked(&first).is_some_and(|q| q.summary == "second")
    });
    first.manager.shutdown();
    turn.join().expect("the turn's caller is let go");
    drop(first);

    let second_host = Host::new(&root);
    second_host.ask.store(true, Ordering::SeqCst);
    let second = fleet_with(&root, second_host, true, None);
    second.manager.restore()[0].1.as_ref().expect("came back");
    until("the open question again", || asked(&second).is_some());
    assert_eq!(
        asked(&second).expect("asked").summary,
        "second",
        "the first has its answer"
    );
    assert_eq!(second.manager.questions(&id).len(), 1);
    assert!(second.manager.answer(&id, true, ApprovalScope::Once));
    assert!(second.manager.join_resumed(&id));
    assert_eq!(
        second
            .manager
            .lane_transcript(&id)
            .last()
            .expect("the answer")
            .text
            .lines()
            .last(),
        Some("a b")
    );
    let trace = fs::read_to_string(root.join("trace")).expect("trace");
    assert_eq!(
        trace.matches("\"reply\"").count(),
        2,
        "each question got one answer"
    );
    second.manager.remove(&id, Force::No).expect("removed");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_lane_whose_holder_is_gone_comes_back_parked_and_none_is_started_over_a_silent_one() {
    let root = bench("gone");
    let first = fleet_with(&root, Host::new(&root), true, None);
    let id = first.open();
    say(&first, &id, "hello");
    let (_, holder, agent) = first.records()[0].clone();
    first.manager.shutdown();
    drop(first);

    // The holder lives, and its endpoint does not answer: the record stays, and no lane is started
    // under its id over the omp that may still run.
    let record =
        fs::read_to_string(root.join(format!("lane-holders/{id}.lane.json"))).expect("record");
    let record: Value = serde_json::from_str(&record).expect("JSON");
    let socket = PathBuf::from(record["endpoint"].as_str().expect("endpoint"));
    let away = socket.with_extension("away");
    fs::rename(&socket, &away).expect("moved");
    let silent = fleet_with(&root, Host::new(&root), true, None);
    let back = silent.manager.restore();
    let why = back[0].1.as_ref().expect_err("not reached");
    assert!(why.starts_with("its holder did not answer ("), "{why}");
    assert!(why.ends_with(
        "its record is kept for the next start, and the agent is not started again over it"
    ));
    assert!(silent.manager.unreached_holder(&id).is_some());
    let mut over = SpawnOptions::in_folder(silent.ws());
    over.id = Some(id.clone());
    let refused = silent.manager.spawn(over).expect_err("not started over it");
    assert!(
        refused.contains("still runs under a holder that did not answer"),
        "{refused}"
    );
    assert_eq!(silent.records().len(), 1);
    assert!(alive(holder) && alive(agent));
    drop(silent);
    fs::rename(&away, &socket).expect("moved back");

    // The holder ends while no engine is there, as after its keep-for.
    SystemProbe.kill_group(agent);
    SystemProbe.kill(holder);
    until("gone", || !alive(holder) && !alive(agent));

    let second = fleet_with(&root, Host::new(&root), true, None);
    let back = second.manager.restore();
    assert_eq!(back.len(), 1);
    let view = back[0].1.as_ref().expect("parked, not lost");
    assert!(view.parked);
    assert_eq!(second.manager.lane_transcript(&id).len(), 2);
    assert_eq!(second.records(), []);
    second.manager.shutdown();
    drop(second);

    // Nobody spoke to it: the engine after that one finds it too.
    let third = fleet_with(&root, Host::new(&root), true, None);
    let back = third.manager.restore();
    assert_eq!(back.len(), 1, "still there");
    assert!(back[0].1.as_ref().expect("parked").parked);
    assert_eq!(third.manager.lane_transcript(&id).len(), 2);
    assert_eq!(text_of(&say(&third, &id, "again")), "back");
    third.manager.remove(&id, Force::No).expect("removed");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn auto_mode_of_a_parked_lane_stays_as_it_was_set_last() {
    for (while_parked, after) in [(None, true), (Some(false), false)] {
        let root = bench("auto");
        let first = fleet_with(&root, Host::new(&root), true, None);
        let id = first.open();
        say(&first, &id, "hello");
        first.manager.set_auto(&id, true).expect("on");
        assert!(first.manager.park(&id));
        if let Some(on) = while_parked {
            first.manager.set_auto(&id, on).expect("set");
        }
        first.manager.shutdown();
        drop(first);

        let second = fleet_with(&root, Host::new(&root), true, None);
        second.manager.set_auto_default(true);
        let back = second.manager.restore();
        let view = back[0].1.as_ref().expect("parked");
        assert_eq!((view.parked, view.auto_approve), (true, after));
        // Stopped, it leaves no record for a switch to write again.
        assert!(second.manager.stop(&id));
        second.manager.set_auto(&id, true).expect("on");
        let record = root.join(format!("lane-holders/{id}.parked.json"));
        assert!(!record.exists());
        second.manager.remove(&id, Force::No).expect("removed");
        let _ = fs::remove_dir_all(&root);
    }
}

fn signal(pid: u32, name: &str) {
    let sent = Command::new("kill")
        .args([name, &pid.to_string()])
        .status()
        .expect("kill runs");
    assert!(sent.success(), "{name}");
}

#[test]
fn a_prompt_while_the_lane_is_being_parked_waits_and_keeps_its_new_omp() {
    let fleet = fleet("parking", true);
    let id = fleet.open();
    say(&fleet, &id, "hello");
    let (_, holder, _) = fleet.records()[0].clone();
    // A holder that does not run cannot confirm the end of its omp.
    signal(holder, "-STOP");
    let (manager, lane) = (fleet.manager.clone(), id.clone());
    let parking = thread::spawn(move || manager.park(&lane));
    until("parked", || fleet.manager.lane_views()[0].parked);
    let (turn, heard) = start(&fleet, &id, "again");
    thread::sleep(Duration::from_millis(500));
    let kept = fleet.records();
    signal(holder, "-CONT");
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].1, holder, "no second omp beside the one that ends");
    parking.join().expect("parked");
    turn.join().expect("turn");
    assert_eq!(text_of(&heard), "back", "{:?}", errors_of(&heard));

    let now = fleet.records();
    assert_eq!(now.len(), 1, "the new holder has its record");
    assert!(now[0].1 != holder && alive(now[0].1) && alive(now[0].2));
    until("the first ended", || !alive(holder));
    let view = fleet.manager.lane_views()[0].clone();
    assert_eq!((view.parked, view.held_runtime), (false, Some("install")));
    assert_eq!(text_of(&say(&fleet, &id, "hello")), "hi");
    fleet.manager.remove(&id, Force::No).expect("removed");
    let _ = fs::remove_dir_all(&fleet.root);
}

#[test]
fn a_sink_may_ask_for_the_lane_when_its_prompt_is_refused() {
    let fleet = fleet("sink", false);
    let id = fleet.open();
    let (turn, _) = start(&fleet, &id, "slow");
    until("the turn runs", || {
        fleet.manager.lane_running(&id) == Some(true)
    });
    let refused = || {
        let (tx, rx) = std::sync::mpsc::channel();
        let (manager, lane) = (fleet.manager.clone(), id.clone());
        thread::spawn(move || {
            let views = manager.clone();
            let sink: Sink = Arc::new(move |event: &LaneEvent| {
                if let LaneEvent::Error(why) = event {
                    let _ = tx.send((why.clone(), views.lane_views().len()));
                }
            });
            manager.prompt(&lane, "hello", &sink, Vec::new());
        });
        rx.recv_timeout(Duration::from_secs(20)).expect("answered")
    };
    assert_eq!(
        refused(),
        ("agent is busy - one turn at a time per agent".into(), 1)
    );
    fleet.signal("go");
    turn.join().expect("turn");
    assert!(fleet.manager.stop(&id));
    assert_eq!(
        refused(),
        ("agent is stopped - respawn it to continue".into(), 1)
    );
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}

const LANES: usize = 12;

/// The engine of `twelve_lanes_survive_an_engine_that_is_killed`: a process of its own, so that it
/// can be killed. Does nothing as a test.
#[test]
fn engine_process() {
    let (Ok(mode), Some(root)) = (
        std::env::var("LANES_ENGINE"),
        std::env::var_os("LANES_ROOT"),
    ) else {
        return;
    };
    let root = PathBuf::from(root);
    let fleet = fleet_with(&root, Host::new(&root), true, None);
    let put = |name: &str, value: &Value| {
        fs::write(root.join(format!("{name}.tmp")), value.to_string()).expect("write");
        fs::rename(root.join(format!("{name}.tmp")), root.join(name)).expect("rename");
    };
    if mode == "first" {
        let began = Instant::now();
        let turns: Vec<_> = (0..LANES)
            .map(|n| {
                let (manager, ws) = (
                    fleet.manager.clone(),
                    omp::text(&root.join(format!("lanes/{n}"))),
                );
                thread::spawn(move || {
                    let id = manager
                        .spawn(SpawnOptions::in_folder(ws))
                        .expect("a lane")
                        .id;
                    let (sink, _) = listener();
                    manager.prompt(&id, "slow", &sink, Vec::new());
                })
            })
            .collect();
        until("twelve turns in flight", || {
            let views = fleet.manager.lane_views();
            views.len() == LANES
                && views.iter().all(|v| {
                    fleet
                        .manager
                        .lane_live_turn(&v.id)
                        .is_some_and(|live| live.text == "one ")
                })
        });
        let ids: Vec<String> = fleet
            .manager
            .lane_views()
            .into_iter()
            .map(|v| v.id)
            .collect();
        put(
            "ready",
            &json!({ "ids": ids, "ms": began.elapsed().as_millis() }),
        );
        // Killed here by the test.
        for turn in turns {
            let _ = turn.join();
        }
        return;
    }
    let began = Instant::now();
    let back = fleet.manager.restore();
    let ms = began.elapsed().as_millis();
    let came: Vec<Value> = back
        .iter()
        .map(|(id, lane)| json!({ "id": id, "status": lane.as_ref().map_or("lost", |v| v.status.as_str()) }))
        .collect();
    put("restored", &json!({ "lanes": came, "ms": ms }));
    let mut said = serde_json::Map::new();
    for (id, _) in &back {
        assert!(fleet.manager.join_resumed(id), "a turn was resumed");
        let transcript = fleet.manager.lane_transcript(id);
        said.insert(
            id.clone(),
            json!(
                transcript
                    .iter()
                    .map(|t| t.text.clone())
                    .collect::<Vec<_>>()
            ),
        );
    }
    put("done", &Value::Object(said));
    let began = Instant::now();
    for (id, _) in &back {
        fleet.manager.remove(id, Force::No).expect("removed");
    }
    put("removed", &json!({ "ms": began.elapsed().as_millis() }));
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one run from the first engine to the last process"
)]
fn twelve_lanes_survive_an_engine_that_is_killed() {
    let root = bench("twelve");
    for n in 0..LANES {
        fs::create_dir_all(root.join(format!("lanes/{n}"))).expect("lane folder");
    }
    let engine = |mode: &str| {
        Command::new(std::env::current_exe().expect("this test"))
            .args([
                "engine_process",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("LANES_ENGINE", mode)
            .env("LANES_ROOT", &root)
            .env("LUCID_HOLDER_BIN", holder_bin())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .expect("an engine")
    };
    let read = |name: &str| -> Value {
        let path = root.join(name);
        until(name, || path.is_file());
        serde_json::from_str(&fs::read_to_string(path).expect("file")).expect("JSON")
    };

    let mut first = engine("first");
    let ready = read("ready");
    let mut ids: Vec<String> = ready["ids"]
        .as_array()
        .expect("ids")
        .iter()
        .map(|id| id.as_str().expect("id").to_owned())
        .collect();
    ids.sort();
    assert_eq!(ids.len(), LANES);
    let before = records(&root);
    assert_eq!(before.len(), LANES);
    first.kill().expect("killed");
    first.wait().expect("reaped");
    assert!(
        before
            .iter()
            .all(|(_, holder, agent)| alive(*holder) && alive(*agent)),
        "every lane runs on"
    );

    let mut second = engine("second");
    let restored = read("restored");
    let mut came: Vec<(String, String)> = restored["lanes"]
        .as_array()
        .expect("lanes")
        .iter()
        .map(|l| {
            (
                l["id"].as_str().expect("id").to_owned(),
                l["status"].as_str().expect("status").to_owned(),
            )
        })
        .collect();
    came.sort();
    let expected: Vec<(String, String)> = ids
        .iter()
        .map(|id| (id.clone(), "working".to_owned()))
        .collect();
    assert_eq!(
        came, expected,
        "no lane lost, none twice, every turn still runs"
    );
    assert_eq!(records(&root), before, "the same holders and agents");
    fs::write(root.join("signals/go"), "").expect("signal");
    let done = read("done");
    for id in &ids {
        assert_eq!(
            done[id],
            json!(["slow", "one two three"]),
            "lane {id}: nothing lost, nothing twice"
        );
    }
    let removed = read("removed");
    assert!(second.wait().expect("ended").success());
    until("no process left", || {
        before
            .iter()
            .all(|(_, holder, agent)| !alive(*holder) && !alive(*agent))
    });
    let left: Vec<String> = fs::read_dir(root.join("lane-holders"))
        .expect("folder")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, Vec::<String>::new());
    let trace = fs::read_to_string(root.join("trace")).expect("trace");
    assert_eq!(
        trace.matches("\"start\"").count(),
        LANES,
        "no omp was started again"
    );
    assert_eq!(
        trace.matches("\"session/prompt\"").count(),
        LANES,
        "no prompt was sent again"
    );
    println!(
        "lanes: {LANES} opened and in a turn after {} ms; taken back after {} ms; removed after {} ms",
        ready["ms"], restored["ms"], removed["ms"]
    );
    let _ = fs::remove_dir_all(&root);
}
