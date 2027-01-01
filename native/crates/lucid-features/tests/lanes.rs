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

mod lanes_controller;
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

use lucid_features::lanes::channel::ChannelMirror;
use lucid_features::lanes::holder::{HolderPool, ProcessProbe as _, RemotePolicy, SystemProbe};
use lucid_features::lanes::manager::{
    Force, LaneConfig, LaneHost, LaneManager, LaneRef, Sink, SpawnOptions, Towards,
};
use lucid_features::lanes::remote_policy::OffTask;
use lucid_features::lanes::view::{
    Answered, ApprovalScope, LaneEvent, LaneSessionRecord, LaneStatus, PendingApproval, Staged,
    StagedPrompt,
};
use lucid_features::turn_progress::DurationHistory;
use lucid_models::omp_start::{Isolation, Ready, Sandbox, Session};
use lucid_policy::managed_config::RiskTier;
use lucid_session::agent_turn::{
    CHANGES_SETTINGS, Command as Asked, Decision, Judge, Meaning, Question, Request, Verdict,
};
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
  "hang": [{ "hang": true }],
  "compact": [{ "notify": "_omp/compaction/start" }, { "hang": true }],
  "call": [{ "update": { "sessionUpdate": "tool_call", "toolCallId": "c1", "title": "sleep 600", "kind": "execute", "status": "pending" } }, { "hang": true }],
  "bash": [{ "permission": { "name": "bash", "kind": "execute", "rawInput": { "command": "ls" } } }],
  "eval": [{ "permission": { "name": "eval", "kind": "execute", "rawInput": { "code": "1" } } }],
  "server": [{ "permission": { "name": "mcp__notes__add", "kind": "other", "rawInput": { "text": "a" } } }],
  "folder": [{ "permission": { "name": "sandbox_grant_dir", "kind": "other", "rawInput": { "path": "/srv/sample", "mode": "ro" } } }],
  "intent": [{ "permission": { "title": "Count the lines", "kind": "execute", "rawInput": { "command": "wc -l notes.txt", "i": "Count the lines" } } }],
  "bash-other": [{ "permission": { "name": "bash", "kind": "other", "rawInput": { "command": "ls" } } }],
  "moves-away": [
    { "update": { "sessionUpdate": "tool_call", "toolCallId": "m1", "name": "edit", "title": "edit a.txt", "kind": "edit", "status": "pending", "rawInput": { "path": "a.txt" } } },
    { "permission": { "toolCallId": "m1", "title": "Move a.txt", "rawInput": { "path": "a.txt" }, "locations": [{ "path": "a.txt" }, { "path": "/srv/elsewhere/x" }] } }
  ],
  "removes": [
    { "update": { "sessionUpdate": "tool_call", "toolCallId": "d1", "name": "edit", "title": "edit a.txt", "kind": "edit", "status": "pending", "rawInput": { "path": "a.txt" } } },
    { "permission": { "toolCallId": "d1", "title": "Delete a.txt", "rawInput": { "path": "a.txt" }, "locations": [{ "path": "a.txt" }] } }
  ],
  "reads-away": [{ "permission": { "title": "Read notes.txt", "kind": "read", "rawInput": { "path": "notes.txt" }, "locations": [{ "path": "/srv/elsewhere/y" }] } }],
  "two-commands": [{ "permission": { "name": "bash", "kind": "execute", "rawInput": { "cmd": "echo aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa", "command": "wc -l notes.txt" } } }],
  "card-read": [
    { "update": { "sessionUpdate": "tool_call", "toolCallId": "r1", "name": "read", "title": "read notes.txt", "kind": "read", "status": "pending", "rawInput": { "path": "notes.txt" } } },
    { "permission": { "toolCallId": "r1", "rawInput": { "path": "notes.txt" } } }
  ],
  "form-read": [
    { "update": { "sessionUpdate": "tool_call", "toolCallId": "r1", "name": "read", "title": "read notes.txt", "kind": "read", "status": "pending", "rawInput": { "path": "notes.txt" } } },
    { "form": "Allow tool: read\nPath: notes.txt", "options": ["Approve", "Deny"] }
  ],
  "form-cut": [
    { "update": { "sessionUpdate": "tool_call", "toolCallId": "r1", "name": "read", "title": "read notes.txt", "kind": "read", "status": "pending", "rawInput": { "path": "notes.txt" } } },
    { "form": "Allow tool: read\nPath: notes.txt\nWhy: [\u2026120ch elided\u2026]", "options": ["Approve", "Deny"] }
  ],
  "plan": [{ "form": "Approve plan notes\n1. read them", "options": ["Approve and execute", "Refine plan"] }],
  "forms": [
    { "form": "Use the shorter title for the report?", "options": ["Approve", "Deny"] },
    { "form": "Allow tool: sample notes\nText: a", "options": ["Approve", "Deny"] },
    { "form": "Allow tool: bash\nCommand: ls", "options": ["Yes", "No"] }
  ],
  "tool-form": [{ "form": "Allow tool: eval\nCode: 1", "options": ["Approve", "Deny"] }],
  "long": [{ "permission": { "name": "bash", "kind": "execute", "rawInput": { "command": "echo aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa aaaaaaaaaa; ls build" } } }]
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
    settings: Arc<AtomicBool>,
    /// Keeping a note of a decision takes a while, so that what follows an answer gets a head start.
    slow_note: Arc<AtomicBool>,
}

impl Judge for Rule {
    fn judge(&self, _request: Request<'_>) -> Verdict {
        let settings = self.settings.load(Ordering::SeqCst);
        if settings || self.always.load(Ordering::SeqCst) {
            let reason = if settings {
                CHANGES_SETTINGS
            } else {
                "the test always asks"
            };
            let command = Asked {
                program: None,
                reason: reason.into(),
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
    fn remember(&self, _: &Question, _: Meaning) -> Result<(), String> {
        Ok(())
    }
    fn record(&self, _decision: &Decision) {
        if self.slow_note.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(500));
        }
    }
}

struct Host {
    root: PathBuf,
    ask: Arc<AtomicBool>,
    always: Arc<AtomicBool>,
    settings: Arc<AtomicBool>,
    slow_note: Arc<AtomicBool>,
    cap: Option<usize>,
    /// Refuse every start of an omp that does not run already.
    no_new_start: AtomicBool,
    main_session: Mutex<Option<String>>,
    ledger: Mutex<Vec<LaneSessionRecord>>,
    /// How far this host's clock is ahead.
    ahead_ms: AtomicUsize,
    notes: Mutex<Vec<String>>,
    /// The lines of remote verdicts; `None`: none can be kept.
    verdicts: Mutex<Option<Vec<String>>>,
    off_task: Mutex<OffTask>,
}

impl Host {
    fn new(root: &Path) -> Arc<Self> {
        Arc::new(Self {
            root: root.to_owned(),
            ask: Arc::new(AtomicBool::new(false)),
            always: Arc::new(AtomicBool::new(false)),
            settings: Arc::new(AtomicBool::new(false)),
            slow_note: Arc::new(AtomicBool::new(false)),
            cap: None,
            no_new_start: AtomicBool::new(false),
            main_session: Mutex::new(None),
            ahead_ms: AtomicUsize::new(0),
            notes: Mutex::default(),
            verdicts: Mutex::new(Some(Vec::new())),
            off_task: Mutex::new(OffTask::On),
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
    fn ready(&self, lane: &LaneRef, running: bool) -> Result<Ready, String> {
        if !running && self.no_new_start.load(Ordering::SeqCst) {
            return Err("no new start now".into());
        }
        let chat = Session::Chat {
            instructions: "Be brief.".into(),
            code_graph: false,
            secrets: BTreeMap::new(),
        };
        let mut launch = omp::launch(&self.root, chat);
        launch.workspace.clone_from(&lane.cwd);
        // A link as the engine hands them out, with its agent token.
        launch.base.environment.lucid.insert(
            "LUCID_LINK_URL".into(),
            "http://127.0.0.1:1/x?t=agent-token".into(),
        );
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
            settings: Arc::clone(&self.settings),
            slow_note: Arc::clone(&self.slow_note),
        })
    }
    fn remote_verdict(
        &self,
        _lane_id: &str,
        ruling: &str,
        tier: RiskTier,
        _reason: &str,
    ) -> Result<(), String> {
        let mut lines = self.verdicts.lock().expect("verdicts");
        let lines = lines.as_mut().ok_or("the log cannot be written")?;
        lines.push(format!("{ruling} {}", tier.as_str()));
        Ok(())
    }
    fn off_task(&self, _model: &str, assignment: &str, action: &str) -> OffTask {
        assert!(
            !assignment.is_empty() && !action.is_empty(),
            "the check is given both"
        );
        *self.off_task.lock().expect("off task")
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
    fn interject(&self, _lane_id: &str, note: &str) {
        self.notes.lock().expect("notes").push(note.to_owned());
    }
    fn now(&self) -> i64 {
        let real = std::time::UNIX_EPOCH
            .elapsed()
            .expect("a clock")
            .as_millis();
        let ahead = self.ahead_ms.load(Ordering::SeqCst);
        i64::try_from(real).expect("fits") + i64::try_from(ahead).expect("fits")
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
    fleet_settling(root, host, held, park_after, Duration::ZERO)
}

fn fleet_settling(
    root: &Path,
    host: Arc<Host>,
    held: bool,
    park_after: Option<Duration>,
    ask_settle: Duration,
) -> Fleet {
    let holders =
        held.then(|| HolderPool::new(root.join("lane-holders"), holder_bin()).expect("pool"));
    let claims = Arc::new(WriteClaims::new());
    let history = Arc::new(Mutex::new(DurationHistory::default()));
    let mut config = LaneConfig::new(holders, Arc::clone(&claims), history);
    config.park_after = park_after;
    config.ask_settle = ask_settle;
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

    /// The id of the question the lane `id` shows; empty when none waits.
    fn open_question(&self, id: &str) -> String {
        let views = self.manager.lane_views();
        let view = views.iter().find(|v| v.id == id).expect("the lane");
        let asked = view.pending_approval.as_ref();
        asked.map(|q| q.id.clone()).unwrap_or_default()
    }

    /// Answer the question the lane shows; whether omp was given the answer.
    fn answer(&self, id: &str, allow: bool, scope: ApprovalScope) -> bool {
        let question = self.open_question(id);
        self.manager.answer(id, &question, allow, scope) == Answered::Sent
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

/// The engine that takes the calls of the lanes, as far as their keys go.
#[derive(Default)]
struct Other {
    refuses: AtomicBool,
    /// Lane, key, and whether it was taken back.
    told: Mutex<Vec<(String, String, bool)>>,
}

impl ChannelMirror for Other {
    fn register(&self, lane: &str, key: &str) -> Result<(), String> {
        if self.refuses.load(Ordering::SeqCst) {
            return Err("it did not answer".into());
        }
        let mut told = self.told.lock().expect("told");
        told.push((lane.to_owned(), key.to_owned(), false));
        Ok(())
    }

    fn forget(&self, lane: &str, key: &str) {
        let mut told = self.told.lock().expect("told");
        told.push((lane.to_owned(), key.to_owned(), true));
    }
}

#[test]
fn a_lane_starts_only_when_the_other_engine_takes_its_key() {
    for held in [false, true] {
        let fleet = fleet(if held { "keys-held" } else { "keys" }, held);
        let other = Arc::new(Other::default());
        let mirror: Arc<dyn ChannelMirror> = Arc::<Other>::clone(&other);
        fleet.manager.channels().mirror(mirror);

        other.refuses.store(true, Ordering::SeqCst);
        let failed = fleet.manager.spawn(SpawnOptions::in_folder(fleet.ws()));
        let failed = failed.expect_err("no channel");
        assert!(failed.contains("it did not answer"), "{failed}");
        assert_eq!(fleet.manager.lane_views().len(), 0, "held {held}");
        assert_eq!(records(&fleet.root), [], "held {held}");

        other.refuses.store(false, Ordering::SeqCst);
        let id = fleet.open();
        let told = other.told.lock().expect("told").clone();
        let (lane, key, _) = told.last().expect("told").clone();
        assert_eq!(lane, id);
        assert!(fleet.manager.channels().knows(&id, &key));
        // What omp got: its own channel, and no agent token in any link.
        let got = fs::read(fleet.root.join("variables")).expect("variables");
        let got: Value = serde_json::from_slice(&got).expect("JSON");
        assert_eq!(got["LUCID_LANE_CHANNEL"], json!(key), "held {held}");
        assert_eq!(
            got["LUCID_LINK_URL"], "http://127.0.0.1:1/x?t=",
            "held {held}"
        );

        assert_eq!(fleet.manager.remove(&id, Force::Yes), Ok(()));
        let told = other.told.lock().expect("told").clone();
        assert_eq!(
            told.last(),
            Some(&(id.clone(), key.clone(), true)),
            "held {held}"
        );
        assert!(!fleet.manager.channels().knows(&id, &key));
        fleet.manager.shutdown();
        let _ = fs::remove_dir_all(&fleet.root);
    }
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
    assert!(fleet.answer(&id, false, ApprovalScope::Session));
    turn.join().expect("turn");
    assert_eq!(text_of(&heard), "ran");
    assert_eq!(
        m.lane_views()[0].session_allow,
        Vec::<String>::new(),
        "a refusal records nothing"
    );
    assert!(
        !fleet.answer(&id, true, ApprovalScope::Once),
        "no question waits"
    );

    // Allowed for the session: the next question of the kind is not asked.
    let (turn, _) = start(&fleet, &id, "ask");
    until("the question", || asked().is_some());
    assert!(fleet.answer(&id, true, ApprovalScope::Session));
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
    assert!(fleet.answer(&other, false, ApprovalScope::Once));
    turn.join().expect("turn");

    // A change of the settings is refused in auto mode: no question, no answer for it.
    fleet.host.settings.store(true, Ordering::SeqCst);
    let heard = say(&fleet, &other, "ask");
    assert!(m.lane_views()[1].pending_approval.is_none());
    assert!(!heard.lock().expect("heard").iter().any(|event| matches!(
        event,
        LaneEvent::AutoApproved { .. } | LaneEvent::Permission { .. }
    )));
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}

#[test]
fn an_answer_names_the_open_question_and_an_allow_counts_after_a_moment() {
    let root = bench("settle");
    let host = Host::new(&root);
    host.ask.store(true, Ordering::SeqCst);
    let settle = Duration::from_secs(2);
    let fleet = fleet_settling(&root, host, false, None, settle);
    let id = fleet.open();
    let m = &fleet.manager;
    let (turn, _) = start(&fleet, &id, "ask");
    until("the question", || !fleet.open_question(&id).is_empty());
    let open = fleet.open_question(&id);
    let shown = m.lane_views()[0].pending_approval.clone().expect("asked");
    let changed = Answered::Changed(shown);
    let allow = |question: &str| m.answer(&id, question, true, ApprovalScope::Session);
    let choice = m.questions(&id)[0].choices[0].id.clone();

    assert_eq!(allow(&open), changed, "just opened");
    assert_eq!(
        m.answer_question(&id, &open, Some(&choice)),
        changed,
        "just opened, by its option"
    );
    thread::sleep(settle);
    assert_eq!(allow("perm_other"), changed, "another question");
    assert_eq!(allow(&open), changed, "right after that");
    assert_eq!(
        m.answer(&id, "perm_other", false, ApprovalScope::Once),
        changed,
        "a refusal of another question"
    );
    assert_eq!(m.lane_views()[0].session_allow, Vec::<String>::new());
    assert_eq!(fleet.status(&id), LaneStatus::NeedsApproval);
    thread::sleep(settle);
    assert_eq!(allow(&open), Answered::Sent);
    turn.join().expect("turn");
    assert_eq!(allow(&open), Answered::Nothing, "no question waits");

    // A refusal counts at once.
    let other = fleet.open();
    let (turn, _) = start(&fleet, &other, "ask");
    until("the question", || !fleet.open_question(&other).is_empty());
    assert!(fleet.answer(&other, false, ApprovalScope::Once));
    turn.join().expect("turn");
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}

/// The question a turn on `text` puts to a person, refused after it was read. Panics when the turn
/// ends without one.
fn asked_by(fleet: &Fleet, id: &str, text: &'static str) -> PendingApproval {
    let (turn, _) = start(fleet, id, text);
    until("the question or the end of the turn", || {
        !fleet.open_question(id).is_empty() || turn.is_finished()
    });
    let views = fleet.manager.lane_views();
    let view = views.iter().find(|v| v.id == id).expect("the lane");
    let asked = view.pending_approval.clone().expect("a person is asked");
    assert!(
        fleet.answer(id, false, ApprovalScope::Once),
        "the question is open to a refusal"
    );
    turn.join().expect("turn");
    asked
}

#[test]
fn a_grant_for_the_lane_covers_one_tool_and_no_other() {
    let fleet = fleet("grants", false);
    fleet.host.ask.store(true, Ordering::SeqCst);
    let id = fleet.open();
    let granted = |text: &'static str| {
        let (turn, _) = start(&fleet, &id, text);
        until("the question", || !fleet.open_question(&id).is_empty());
        assert!(fleet.answer(&id, true, ApprovalScope::Session));
        turn.join().expect("turn");
    };

    granted("bash");
    let heard = say(&fleet, &id, "bash");
    assert!(
        heard.lock().expect("heard").iter().any(|event| matches!(
            event,
            LaneEvent::AutoApproved {
                mode: "session",
                ..
            }
        )),
        "the same tool is not asked again"
    );
    assert_eq!(asked_by(&fleet, &id, "eval").kind, "eval");
    granted("server");
    // The same tool in another kind of call is asked about, and listed once.
    granted("bash-other");
    assert_eq!(asked_by(&fleet, &id, "folder").kind, "sandbox_grant_dir");
    assert_eq!(
        fleet.manager.lane_views()[0].session_allow,
        ["bash", "mcp__notes__add"]
    );
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}

#[test]
fn a_card_shows_what_runs_before_what_the_agent_calls_it() {
    let fleet = fleet("cards", false);
    fleet.host.ask.store(true, Ordering::SeqCst);
    let id = fleet.open();

    let summary = asked_by(&fleet, &id, "intent").summary;
    let runs = summary.find("wc -l notes.txt").expect(&summary);
    assert!(
        summary
            .find("Count the lines")
            .is_none_or(|said| said > runs),
        "{summary}"
    );

    // The command comes first, also beside a long argument that says what runs.
    let summary = asked_by(&fleet, &id, "two-commands").summary;
    assert!(summary.contains("wc -l notes.txt"), "{summary}");

    // Told of a call that nobody is asked about: what runs, not what the call is called.
    fleet.manager.set_auto(&id, true).expect("auto");
    let heard = say(&fleet, &id, "intent");
    let heard = heard.lock().expect("heard");
    assert!(
        heard.iter().any(|event| matches!(
            event,
            LaneEvent::AutoApproved { summary, mode: "auto" } if summary == "wc -l notes.txt"
        )),
        "{heard:?}"
    );
    drop(heard);
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}

/// Write `started: true` into the lane's record, as the TypeScript engine does.
fn mark_started(root: &Path, id: &str) {
    let path = root.join("lane-holders").join(format!("{id}.lane.json"));
    let text = fs::read_to_string(&path).expect("record");
    let mut record: Value = serde_json::from_str(&text).expect("JSON");
    record["started"] = json!(true);
    fs::write(&path, record.to_string()).expect("record");
}

#[test]
fn full_auto_the_organization_forbids_answers_nothing() {
    // The policy is read from the environment, so the check runs in a process of its own.
    if std::env::var_os("LUCID_MANAGED_CONFIG").is_none() {
        let root = bench("forbidden-auto-policy");
        let file = root.join("policy.json");
        let forbids = r#"{"security":{"exec":{"disableDangerMode":true}}}"#;
        fs::write(&file, forbids).expect("written");
        let run = std::process::Command::new(std::env::current_exe().expect("this test"))
            .args([
                "--exact",
                "full_auto_the_organization_forbids_answers_nothing",
            ])
            .env("LUCID_MANAGED_CONFIG", &file)
            .output()
            .expect("run");
        let said = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success() && said.contains("1 passed"), "{said}");
        let _ = fs::remove_dir_all(&root);
        return;
    }
    let fleet = fleet("forbidden-auto", false);
    fleet.host.ask.store(true, Ordering::SeqCst);
    let id = fleet.open();
    fleet.manager.set_auto(&id, true).expect("auto");
    let summary = asked_by(&fleet, &id, "intent").summary;
    assert!(summary.contains("wc -l notes.txt"), "{summary}");
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}

#[test]
fn a_card_that_is_cut_says_that_something_is_left_out() {
    let fleet = fleet("cut", false);
    fleet.host.ask.store(true, Ordering::SeqCst);
    let id = fleet.open();
    let summary = asked_by(&fleet, &id, "long").summary;
    assert!(summary.encode_utf16().count() <= 300, "{summary}");
    assert!(
        summary.ends_with("more characters, not shown here)"),
        "{summary}"
    );
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}

#[test]
fn a_form_that_approves_no_tool_call_is_declined() {
    let fleet = fleet("forms", false);
    fleet.host.ask.store(true, Ordering::SeqCst);
    let id = fleet.open();
    let replies = |answer: &str| {
        let trace = fs::read_to_string(fleet.root.join("trace")).expect("trace");
        trace.matches(&format!(r#""action":"{answer}""#)).count()
    };

    // Auto mode does not answer it, and no person is asked.
    fleet.manager.set_auto(&id, true).expect("auto");
    let heard = say(&fleet, &id, "forms");
    assert_eq!((replies("decline"), replies("accept")), (3, 0));
    assert!(!heard.lock().expect("heard").iter().any(|event| matches!(
        event,
        LaneEvent::AutoApproved { .. } | LaneEvent::Permission { .. }
    )));
    say(&fleet, &id, "tool-form");
    assert_eq!(replies("accept"), 1, "a tool approval is one");

    fleet.manager.set_auto(&id, false).expect("a switch");
    assert_eq!(asked_by(&fleet, &id, "tool-form").kind, "eval");
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}

/// The omps the scripted omp has seen start.
fn starts(root: &Path) -> usize {
    let trace = fs::read_to_string(root.join("trace")).expect("trace");
    trace.matches("\"start\"").count()
}

/// A lane with one turn, in an engine that has let go of it.
fn left_behind(name: &str) -> (PathBuf, String) {
    let root = bench(name);
    let first = fleet_with(&root, Host::new(&root), true, None);
    let id = first.open();
    say(&first, &id, "hello");
    first.manager.shutdown();
    (root, id)
}

#[test]
fn an_omp_that_runs_is_taken_back_also_while_a_new_start_is_refused() {
    let (root, id) = left_behind("refused");
    let host = Host::new(&root);
    host.no_new_start.store(true, Ordering::SeqCst);
    let second = fleet_with(&root, host, true, None);
    second.manager.restore()[0].1.as_ref().expect("came back");
    assert!(
        second
            .manager
            .spawn(SpawnOptions::in_folder(second.ws()))
            .is_err()
    );
    second.manager.remove(&id, Force::No).expect("removed");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_omp_taken_back_is_started_again_unless_its_record_has_started() {
    let (root, id) = left_behind("reported");
    let path = root.join("lane-holders").join(format!("{id}.lane.json"));
    let record = || -> Value {
        let text = fs::read_to_string(&path).expect("record");
        serde_json::from_str(&text).expect("JSON")
    };
    assert!(
        record().get("started").is_none(),
        "this engine does not write it"
    );
    let second = fleet_with(&root, Host::new(&root), true, None);
    second.manager.restore()[0].1.as_ref().expect("came back");
    let before = starts(&root);
    assert_eq!(text_of(&say(&second, &id, "hello")), "hi");
    assert_eq!(starts(&root), before + 1, "started again");
    assert_eq!(text_of(&say(&second, &id, "hello")), "hi");
    assert_eq!(starts(&root), before + 1, "once");
    second.manager.shutdown();
    drop(second);

    mark_started(&root, &id);
    let third = fleet_with(&root, Host::new(&root), true, None);
    third.manager.restore()[0].1.as_ref().expect("came back");
    let before = starts(&root);
    assert_eq!(text_of(&say(&third, &id, "hello")), "hi");
    assert_eq!(starts(&root), before, "the omp that runs is prompted");
    assert_eq!(record()["started"], json!(true));
    third.manager.remove(&id, Force::No).expect("removed");
    let _ = fs::remove_dir_all(&root);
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

    // With `started`, the omps that run are the ones prompted.
    for id in [&idle, &busy] {
        mark_started(&root, id);
    }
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
fn a_window_hears_a_lane_work_again_before_it_hears_more_of_the_answered_turn() {
    let root = bench("order");
    let host = Host::new(&root);
    host.ask.store(true, Ordering::SeqCst);
    host.slow_note.store(true, Ordering::SeqCst);
    let fleet = fleet_with(&root, host, false, None);
    let id = fleet.open();
    let (turn, heard) = start(&fleet, &id, "twice");
    until("the question", || !fleet.open_question(&id).is_empty());
    assert!(fleet.answer(&id, true, ApprovalScope::Once));
    until("the next words", || text_of(&heard) == "a ");
    let order: Vec<&str> = heard
        .lock()
        .expect("heard")
        .iter()
        .filter_map(|event| match event {
            LaneEvent::Status(LaneStatus::Working) => Some("working"),
            LaneEvent::Token(_) => Some("words"),
            _ => None,
        })
        .collect();
    assert_eq!(order, ["working", "working", "words"]);
    fleet.manager.shutdown();
    turn.join().expect("the turn's caller is let go");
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
    let summary = asked(&first).expect("asked").summary;
    assert!(summary.ends_with(": first"), "{summary}");
    assert!(first.answer(&id, true, ApprovalScope::Once));
    until("the first piece", || text_of(&heard) == "a ");
    // The record is written again in the middle of the turn: what was handled by now is further
    // than where the turn began, and the next engine still replays the whole turn.
    first.manager.set_auto(&id, false).expect("a switch");
    first.signal("go");
    until("the second question", || {
        asked(&first).is_some_and(|q| q.summary.ends_with(": second"))
    });
    first.manager.shutdown();
    turn.join().expect("the turn's caller is let go");
    drop(first);

    let second_host = Host::new(&root);
    second_host.ask.store(true, Ordering::SeqCst);
    let second = fleet_with(&root, second_host, true, None);
    second.manager.restore()[0].1.as_ref().expect("came back");
    until("the open question again", || asked(&second).is_some());
    let summary = asked(&second).expect("asked").summary;
    assert!(
        summary.ends_with(": second"),
        "the first has its answer: {summary}"
    );
    assert_eq!(second.manager.questions(&id).len(), 1);
    assert!(second.answer(&id, true, ApprovalScope::Once));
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

/// The lane has sent its prompt `n` to omp.
fn prompted(fleet: &Fleet, n: usize) {
    until("the prompt", || {
        let trace = fs::read_to_string(fleet.root.join("trace")).unwrap_or_default();
        trace.matches("\"session/prompt\"").count() >= n
    });
}

fn later(fleet: &Fleet, seconds: usize) {
    fleet.host.ahead_ms.store(seconds * 1000, Ordering::SeqCst);
}

#[test]
fn a_silent_turn_is_asked_and_then_gets_a_fresh_omp() {
    let fleet = fleet("stall", false);
    let id = fleet.open();
    let (turn, heard) = start(&fleet, &id, "hang");
    prompted(&fleet, 1);
    assert!(fleet.manager.health_tick().is_empty(), "nothing is silent");

    later(&fleet, 200);
    let acted = fleet.manager.health_tick();
    assert_eq!(acted.len(), 1);
    assert_eq!(acted[0].action, "probe");
    assert_eq!(
        *fleet.host.notes.lock().expect("notes"),
        [lucid_base::health_watch::HEALTH_PROBE_NOTE]
    );
    assert!(fleet.manager.health_tick().is_empty(), "just acted");

    later(&fleet, 500);
    assert_eq!(fleet.manager.health_tick()[0].action, "recover");
    turn.join().expect("the turn ends");
    let heard = heard.lock().expect("heard").clone();
    let asks_the_user = |e: &&LaneEvent| {
        matches!(
            e,
            LaneEvent::Health {
                needs_user: true,
                ..
            }
        )
    };
    assert_eq!(heard.iter().filter(asks_the_user).count(), 1, "{heard:?}");
    assert!(
        !heard.iter().any(|e| matches!(e, LaneEvent::Error(_))),
        "{heard:?}"
    );
    let view = fleet.manager.lane_views().remove(0);
    assert_eq!(view.respawns, 1);
    assert_eq!(view.last_health.expect("what was done").action, "recover");
    let ledger = fleet.host.ledger.lock().expect("ledger");
    let events: Vec<_> = ledger.iter().map(|r| r.event).collect();
    assert!(
        events.contains(&"probe") && events.contains(&"recover"),
        "{events:?}"
    );
    drop(ledger);
    assert_eq!(text_of(&say(&fleet, &id, "hello")), "hi");
    fleet.manager.shutdown();
}

#[test]
fn a_compaction_and_an_open_call_hold_the_ladder_off() {
    let fleet = fleet("held-off", false);
    let (compacting, calling) = (fleet.open(), fleet.open());
    let (first, _) = start(&fleet, &compacting, "compact");
    prompted(&fleet, 1);
    let (second, _) = start(&fleet, &calling, "call");
    prompted(&fleet, 2);
    until("the call", || {
        fleet.manager.lane_views().iter().any(|v| v.open_calls == 1)
    });

    later(&fleet, 500);
    assert_eq!(fleet.manager.health_tick().len(), 0);
    let report = fleet.manager.health_report();
    let of = |id: &str| report.iter().find(|l| l.lane_id == id).expect("the lane");
    assert!(of(&compacting).reason.contains("compacting"), "{report:?}");
    assert_eq!(of(&calling).action, "quiet", "{report:?}");
    assert_eq!(of(&calling).open_calls.len(), 1, "{report:?}");

    // Only the lane with a call is watched, and a call with no process of its own has nothing to stop.
    let watched = fleet.manager.pulse_targets();
    assert_eq!(watched.len(), 1, "{watched:?}");
    assert_eq!(watched[0].lane_id, calling);
    let platform = if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    let mut ops = lucid_base::leftover_reaper::SystemProcesses::new();
    let stopped = fleet.manager.stop_open_call(&calling, &mut ops, platform);
    assert!(!stopped.ok, "{stopped:?}");
    assert!(
        stopped.reason.contains("no process of its own"),
        "{stopped:?}"
    );
    let idle = fleet
        .manager
        .stop_open_call("lane-00000000", &mut ops, platform);
    assert!(idle.reason.starts_with("No tool call"), "{idle:?}");

    assert!(fleet.manager.cancel(&compacting));
    assert!(fleet.manager.cancel(&calling));
    first.join().expect("the turn ends");
    second.join().expect("the turn ends");
    assert_eq!(fleet.manager.pulse_targets().len(), 0);
    fleet.manager.shutdown();
}

/// A lane of a remote pairing in `fleet`, and what one turn of `text` on it was heard to say.
fn remote_turn(
    fleet: &Fleet,
    policy: RemotePolicy,
    text: &'static str,
) -> (String, thread::JoinHandle<()>, Heard) {
    let mut options = SpawnOptions::in_folder(fleet.ws());
    options.supervised = true;
    options.remote = Some(policy);
    let id = fleet.manager.spawn(options).expect("a lane").id;
    let (turn, heard) = start(fleet, &id, text);
    (id, turn, heard)
}

/// What the lane was told of its policy's verdicts and of the questions that wait.
fn verdicts_of(heard: &Heard) -> Vec<String> {
    let heard = heard.lock().expect("heard");
    heard
        .iter()
        .filter_map(|event| match event {
            LaneEvent::Policy { verdict, tier, .. } => Some(format!("{verdict} {tier}")),
            LaneEvent::Permission { kind, .. } => Some(format!("asks {kind}")),
            _ => None,
        })
        .collect()
}

fn lines_of(fleet: &Fleet) -> Vec<String> {
    let lines = fleet.host.verdicts.lock().expect("verdicts");
    lines.clone().unwrap_or_default()
}

const HOURS: RemotePolicy = RemotePolicy {
    approval_ms: 3_600_000.0,
    off_task: true,
};

#[test]
fn a_remote_lane_runs_what_its_policy_allows_and_parks_the_rest_for_its_pairing() {
    let fleet = fleet("remote", false);
    let (id, turn, heard) = remote_turn(&fleet, HOURS, "intent");
    turn.join().expect("the turn");
    assert_eq!(verdicts_of(&heard), ["allowed T0"]);
    assert_eq!(lines_of(&fleet), ["tier_auto T0"]);

    let (turn, heard) = start(&fleet, &id, "server");
    until("the parked ask", || {
        fleet.manager.pending_ask(&id).is_some()
    });
    let ask = fleet.manager.pending_ask(&id).expect("parked");
    assert_eq!(ask.input, r#"{"text":"a"}"#);
    assert_eq!(ask.expires_at - ask.opened_at, 3_600_000);
    assert_eq!(fleet.status(&id), LaneStatus::NeedsApproval);
    let shown = fleet.open_question(&id);
    assert_eq!(shown, ask.id, "the card carries the ask's id");
    // Nobody at this machine allows it, and another id answers nothing.
    assert_ne!(
        fleet
            .manager
            .answer(&id, &ask.id, true, ApprovalScope::Once),
        Answered::Sent
    );
    assert!(!fleet.manager.answer_ask(&id, "0123", true));
    assert!(fleet.manager.answer_ask(&id, &ask.id, true));
    assert!(!fleet.manager.answer_ask(&id, &ask.id, true), "once");
    turn.join().expect("the turn");
    assert!(fleet.manager.pending_ask(&id).is_none());
    assert_eq!(lines_of(&fleet)[1..], ["parked T2".to_owned()]);
    assert_eq!(verdicts_of(&heard), ["asks other"]);
    assert_eq!(
        fleet.manager.lane_policy(&id),
        Some((true, Some(HOURS))),
        "its policy is told"
    );

    // The off-task check says no: parked, though the tier would allow it.
    *fleet.host.off_task.lock().expect("off task") = OffTask::Off;
    let (turn, _) = start(&fleet, &id, "intent");
    until("the parked ask", || {
        fleet.manager.pending_ask(&id).is_some()
    });
    let ask = fleet.manager.pending_ask(&id).expect("parked");
    assert!(
        ask.reason.ends_with("the off-task check answered \"off\""),
        "{}",
        ask.reason
    );
    assert!(fleet.manager.answer_ask(&id, &ask.id, false));
    turn.join().expect("the turn");
    assert_eq!(lines_of(&fleet)[2..], ["off_task T0", "parked T0"]);
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}

/// The request itself is classified: every path it names, by its `locations` too, and only the kind it says
/// (omp sends none for an edit that moves or deletes, though it announced the call as an edit).
#[test]
fn a_remote_lane_classifies_the_request_as_it_came() {
    let fleet = fleet("remote-as-sent", false);
    let policy = RemotePolicy {
        off_task: false,
        ..HOURS
    };
    let (id, turn, _) = remote_turn(&fleet, policy, "moves-away");
    let mut turn = Some(turn);
    for text in ["moves-away", "removes", "reads-away"] {
        let turn = turn.take().unwrap_or_else(|| start(&fleet, &id, text).0);
        until("the parked ask", || {
            fleet.manager.pending_ask(&id).is_some() || turn.is_finished()
        });
        let ask = fleet.manager.pending_ask(&id);
        let ask = ask.unwrap_or_else(|| panic!("{text} ran alone: {:?}", lines_of(&fleet)));
        assert_eq!(ask.tier.as_str(), "T2", "{text}");
        assert!(fleet.manager.answer_ask(&id, &ask.id, false));
        turn.join().expect("the turn");
    }
    assert_eq!(lines_of(&fleet), vec!["parked T2"; 3]);
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}

#[test]
fn a_remote_lane_decides_an_approval_told_in_omps_words_only_by_its_person() {
    let fleet = fleet("remote-forms", false);
    let policy = RemotePolicy {
        approval_ms: 3_600_000.0,
        off_task: false,
    };
    let (id, turn, _) = remote_turn(&fleet, policy, "plan");
    turn.join().expect("no plan starts");
    for (prompt, heard_of) in [
        ("card-read", vec!["asks tool:read"]),
        ("form-read", vec!["asks tool:read"]),
        ("form-cut", vec!["blocked T2"]),
        ("plan", vec![]),
    ] {
        let (turn, heard) = start(&fleet, &id, prompt);
        if heard_of
            .first()
            .is_some_and(|said| said.starts_with("asks"))
        {
            until("the parked ask", || {
                fleet.manager.pending_ask(&id).is_some()
            });
            let ask = fleet.manager.pending_ask(&id).expect("parked");
            assert!(ask.input.contains("notes.txt"), "{}", ask.input);
            assert!(fleet.manager.answer_ask(&id, &ask.id, false));
        }
        turn.join().expect(prompt);
        assert_eq!(verdicts_of(&heard), heard_of, "{prompt}");
    }
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}

#[test]
fn a_remote_lane_runs_nothing_that_is_not_recorded_or_not_decided_in_time() {
    let fleet = fleet("remote-closed", false);
    let soon = RemotePolicy {
        approval_ms: 300.0,
        off_task: false,
    };
    let (id, turn, heard) = remote_turn(&fleet, soon, "server");
    turn.join().expect("refused in time");
    assert_eq!(verdicts_of(&heard), ["asks other"]);
    assert!(fleet.manager.pending_ask(&id).is_none());
    assert_eq!(fleet.status(&id), LaneStatus::Done);

    *fleet.host.verdicts.lock().expect("verdicts") = None;
    for prompt in ["intent", "server"] {
        let (turn, heard) = start(&fleet, &id, prompt);
        turn.join().expect("refused at once");
        assert_eq!(verdicts_of(&heard), Vec::<String>::new(), "{prompt}");
    }
    fleet.manager.shutdown();
    let _ = fs::remove_dir_all(&fleet.root);
}
