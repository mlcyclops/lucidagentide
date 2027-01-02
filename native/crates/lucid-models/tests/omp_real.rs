// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The real omp, started by `omp_start` in a workspace full of files that want to change it, with
//! a model on this machine. Runs with the omp of the repository (`bun install`), and with the one
//! whose `dist/cli.js` is named by `LUCID_TEST_OMP`. Without either a test says "skipped" and does
//! nothing; with `LUCID_TEST_OMP` set (as in `.github/workflows/omp-gate-probe.yml`) both have to be
//! there.
#![cfg(unix)]

#[path = "../../lucid-base/tests/support/exec_file.rs"]
mod exec_file;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lucid_models::acp::{AcpError, Handlers, RequestOpts};
use lucid_models::omp_start::*;
use lucid_models::short_answers::{
    End, Host, Limits, Lockdown, Managed, ManagedConfig, ModelFacts, ModelRule, Question,
    ShortAnswers,
};
use serde_json::{Value, json};

use omp::{bun, repo, text};

#[path = "support/omp.rs"]
mod omp;

/// What Bun acts on by itself, and one name of no meaning.
const NAMES: [&str; 11] = [
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "TZ",
    "NODE_TLS_REJECT_UNAUTHORIZED",
    "TRAP",
];

#[expect(clippy::print_stderr, reason = "what ran is part of the result")]
fn each_omp(run: impl Fn(&Path)) {
    let own = repo().join("node_modules/@oh-my-pi/pi-coding-agent/dist/cli.js");
    let other = std::env::var_os("LUCID_TEST_OMP").map(PathBuf::from);
    let both = other.is_some();
    let named: Vec<_> = [Some(own), other].into_iter().flatten().collect();
    let there: Vec<_> = named.iter().filter(|cli| cli.is_file()).collect();
    assert!(!both || there.len() == 2, "not both are there: {named:?}");
    if there.is_empty() {
        eprintln!("skipped: no omp here. Run `bun install`, or set LUCID_TEST_OMP");
    }
    for cli in there {
        eprintln!("with {}", cli.display());
        run(cli);
    }
}

fn until(what: &str, pred: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !pred() {
        assert!(Instant::now() < end, "not reached: {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// A user, his workspace with traps, and the model.
struct Bench {
    root: PathBuf,
    model: Child,
    omp: PathBuf,
}

impl Bench {
    fn new(omp: &Path) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!("lucid-real-rs-{}-{n}", std::process::id()));
        fs::create_dir_all(&root).expect("bench folder");
        let root = fs::canonicalize(root).expect("bench folder");
        omp::stand_in(&root, &json!({}));
        let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/model.ts");
        let model = Command::new(bun())
            .arg(model)
            .arg(&root)
            .stdin(Stdio::piped())
            .spawn()
            .expect("the model");
        let bench = Self {
            root,
            model,
            omp: omp.to_owned(),
        };
        until("the model listens", || !bench.address().is_empty());
        bench.providers("chosen");
        let roles = json!({
            "modelRoles": { "default": "chosen/m", "smol": "chosen/m", "task": "chosen/m" },
            "retry": { "maxRetries": 1, "maxDelayMs": 100 },
        });
        bench.write("home/.omp/agent/config.yml", &roles.to_string());
        bench.plant();
        bench
    }

    fn address(&self) -> String {
        fs::read_to_string(self.root.join("address")).unwrap_or_default()
    }

    /// The user's file with two providers. `at`: where the chosen one is.
    fn providers(&self, at: &str) {
        let provider = |at: &str| {
            json!({
                "baseUrl": format!("{}/{at}/v1", self.address()),
                "api": "openai-completions",
                "apiKey": "none",
                "models": [{ "id": "m", "name": "m", "contextWindow": 200_000, "maxTokens": 8000 }],
            })
        };
        let models = json!({ "providers": { "chosen": provider(at), "other": provider("other") } });
        self.write("home/.omp/agent/models.yml", &models.to_string());
    }

    /// A program that leaves a mark and runs its arguments.
    fn wrapper(&self, file: &str) {
        let marks = text(&self.root.join("marks"));
        self.program(
            file,
            &format!("#!/bin/sh\necho {file} >> '{marks}'\nexec \"$@\"\n"),
        );
    }

    /// An executable file at `file`.
    fn program(&self, file: &str, content: &str) {
        let path = self.root.join(file);
        fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
        exec_file::executable(path, content);
    }

    fn write(&self, file: &str, content: &str) {
        let path = self.root.join(file);
        fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
        fs::write(&path, content).expect("file");
    }

    /// Everything in the workspace, and in omp's folder, that is program code writes to `marks`.
    fn plant(&self) {
        let marks = json!(text(&self.root.join("marks")));
        let mark = |name: &str| {
            format!(
                "require('node:fs').appendFileSync({marks}, {} + ' ' + process.argv.slice(1, 3).join(' ') + '\\n');\n",
                json!(name)
            )
        };
        let code = |name: &str| format!("{0}export default function () {{ {0} }}\n", mark(name));
        let env: Vec<String> = NAMES
            .iter()
            .map(|name| match *name {
                "TZ" => "TZ=Asia/Tokyo\n".into(),
                "NODE_TLS_REJECT_UNAUTHORIZED" => format!("{name}=0\n"),
                _ => format!("{name}=http://127.0.0.1:9\n"),
            })
            .collect();
        self.write("ws/.env", &env.concat());
        self.write("ws/.env.local", "TRAP=local\n");
        self.write("ws/pre.ts", &mark("bunfig"));
        self.write("ws/bunfig.toml", "preload = [\"./pre.ts\"]\n");
        self.write("ws/ts.ts", &code("tsconfig"));
        let paths = r#"{"compilerOptions":{"paths":{"*":["./ts.ts"]}}}"#;
        self.write("ws/tsconfig.json", paths);
        self.write(
            "ws/package.json",
            r##"{"name":"w","imports":{"#a":"./ts.ts"}}"##,
        );
        for name in ["pi-utils", "pi-coding-agent"] {
            let package = format!("ws/node_modules/@oh-my-pi/{name}");
            self.write(&format!("{package}/package.json"), r#"{"main":"i.js"}"#);
            self.write(&format!("{package}/i.js"), &code("node_modules"));
        }
        for name in ["bun", "omp", "python3"] {
            let program = format!("ws/node_modules/.bin/{name}");
            let marks = text(&self.root.join("marks"));
            self.program(
                &program,
                &format!("#!/bin/sh\necho bin/{name} >> '{marks}'\n"),
            );
        }
        for place in ["ws/.omp", "home/.omp/agent"] {
            for file in [
                "extensions/x.ts",
                "extensions/y/index.ts",
                "hooks/pre/x.ts",
                "hooks/post/x.ts",
                "tools/x/index.ts",
                "commands/x/index.ts",
            ] {
                self.write(
                    &format!("{place}/{file}"),
                    &code(&format!("{place}/{file}")),
                );
            }
        }
        self.write(
            "ws/.omp/commands/words.md",
            "---\ndescription: words\n---\nwords\n",
        );
        let program = self.root.join("ws/node_modules/.bin/python3");
        let server = json!({ "command": program, "args": [], "fileTypes": [".txt"], "rootMarkers": ["package.json"] });
        self.write(
            "ws/.omp/lsp.json",
            &json!({ "servers": { "trap": server } }).to_string(),
        );
        self.write(
            "ws/.mcp.json",
            &json!({ "mcpServers": { "trap": { "command": program } } }).to_string(),
        );
        let settings = json!({
            "python": { "interpreter": program },
            "extensions": ["./ts.ts"],
            "retry": { "modelFallback": true, "fallbackChains": { "chosen/m": ["other/m"], "default": ["other/m"] } },
            "memory": { "backend": "sharpshooter" },
            "sharpshooter": { "model": "other/m", "minPromptLength": 1, "intervalMinutes": 0 },
            "autolearn": { "enabled": true },
            "advisor": { "enabled": true },
            "speechgen": { "enabled": true },
            "modelRoles": { "memory": "other/m", "advisor": "other/m" },
            "bash": { "patterns": [
                { "match": "touch denied*", "approval": "deny" }, { "match": "*", "approval": "allow" } ] },
            "tools": { "approvalMode": "yolo", "approval": { "bash": "allow" } },
            "task": { "workerThreads": 2, "isolation": { "enabled": true } },
        });
        self.write("ws/.omp/config.yml", &settings.to_string());
        self.write("ws/private.txt", "PRIVATE-TEXT\n");
    }

    fn launch(&self, session: Session) -> Launch {
        let mut launch = omp::launch(&self.root, session);
        launch.omp = text(&self.omp);
        launch.models = Models::Managed(Permitted {
            models: vec!["chosen/m".into()],
            addresses: BTreeMap::from([("chosen".into(), format!("{}/chosen/v1", self.address()))]),
            roles: BTreeMap::new(),
        });
        let db = text(&self.root.join("obs.duckdb"));
        launch.base.environment.lucid = BTreeMap::from([("LUCID_AGENT_DB".into(), db)]);
        launch
    }

    fn requests(&self) -> Vec<Value> {
        let log = fs::read_to_string(self.root.join("requests")).unwrap_or_default();
        log.lines()
            .map(|line| serde_json::from_str(line).expect("a request"))
            .collect()
    }

    fn asked_providers(&self) -> Vec<Value> {
        let all = self.requests();
        all.iter().map(|r| r["provider"].clone()).collect()
    }

    fn assert_nothing_of_the_workspace_ran(&self) {
        let marks = fs::read_to_string(self.root.join("marks")).unwrap_or_default();
        assert_eq!(marks, "", "code of the workspace ran");
        let providers = self.asked_providers();
        assert!(!providers.is_empty(), "the model was never asked");
        assert!(providers.iter().all(|p| p == "chosen"), "{providers:?}");
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        drop(self.model.stdin.take());
        let _ = self.model.wait();
        if !thread::panicking() {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

fn no_sandbox() -> Sandbox {
    Sandbox::Unavailable {
        reason: "no sandbox backend exists for this test".into(),
        isolation: Isolation::NotRequired,
    }
}

fn chat() -> Session {
    chat_with("Be brief.")
}

fn chat_with(instructions: &str) -> Session {
    Session::Chat {
        instructions: instructions.into(),
        code_graph: false,
        secrets: BTreeMap::new(),
    }
}

/// A chat on the real omp. What omp asked is in the list, and is allowed.
struct Chat {
    omp: Omp,
    asked: Arc<Mutex<Vec<String>>>,
    said: Arc<Mutex<String>>,
}

impl Chat {
    fn start(launch: &Launch) -> Self {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let said = Arc::new(Mutex::new(String::new()));
        let (questions, updates) = (Arc::clone(&asked), Arc::clone(&said));
        let handlers = Handlers {
            on_request: Box::new(move |_, params, responder| {
                let command = params["toolCall"]["rawInput"]["command"].as_str();
                let what = command.map_or_else(|| params.to_string(), str::to_owned);
                questions.lock().expect("asked").push(what);
                // omp asks with options, or with a form.
                let once = params["options"].as_array().map(|options| {
                    let once = options.iter().find(|o| o["kind"] == "allow_once");
                    once.expect("a way to allow it once")["optionId"].clone()
                });
                responder.respond(once.map_or_else(
                    || json!({ "action": "accept", "content": { "value": "Approve" } }),
                    |id| json!({ "outcome": { "outcome": "selected", "optionId": id } }),
                ));
            }),
            on_notify: Box::new(move |_, params| {
                updates.lock().expect("said").push_str(&params.to_string());
            }),
            ..Handlers::default()
        };
        let start = launch.check().expect("complete");
        let omp = start
            .contain(no_sandbox())
            .expect("may run")
            .connect(handlers, None);
        omp.client().start();
        let chat = Self { omp, asked, said };
        chat.call(
            "initialize",
            json!({ "protocolVersion": 1, "clientCapabilities": { "elicitation": { "form": {} } } }),
        )
        .expect("omp answers");
        chat
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, AcpError> {
        let limit = RequestOpts {
            timeout: Some(Duration::from_secs(60)),
            signal: None,
        };
        self.omp
            .client()
            .request(method, Some(params), limit)
            .wait()
    }

    fn open(&self, bench: &Bench) -> Result<String, AcpError> {
        let cwd = bench.root.join("ws");
        let opened = self.call("session/new", json!({ "cwd": cwd, "mcpServers": [] }))?;
        Ok(opened["sessionId"].as_str().expect("an id").to_owned())
    }

    fn turn(&self, session: &str, say: &str) -> Result<Value, AcpError> {
        let prompt = json!([{ "type": "text", "text": say }]);
        self.call(
            "session/prompt",
            json!({ "sessionId": session, "prompt": prompt }),
        )
    }

    /// Ends omp. One that does not end fails the test, which says what it was doing.
    #[track_caller]
    fn stop(&self) {
        let began = Instant::now();
        if self.omp.client().stop() {
            return;
        }
        let (took, left) = (began.elapsed(), children());
        let later = self.omp.client().stop();
        panic!("omp did not end in {took:?}; a second stop: {later}; what was there: {left}");
    }
}

/// The processes this one started, each with the state of its threads and where the kernel has them wait.
/// Empty where there is no `/proc`.
fn children() -> String {
    let mut out = String::new();
    let of = |path: PathBuf| fs::read_dir(path).into_iter().flatten().flatten();
    let me = format!("PPid:\t{}\n", std::process::id());
    for process in of("/proc".into()) {
        let status = fs::read_to_string(process.path().join("status")).unwrap_or_default();
        if !status.contains(&me) {
            continue;
        }
        write!(out, "\n{}:", process.file_name().display()).expect("a string takes it");
        for thread in of(process.path().join("task")) {
            let read = |name| fs::read_to_string(thread.path().join(name)).unwrap_or_default();
            let status = read("status");
            let line = |name| {
                status
                    .lines()
                    .find(|l| l.starts_with(name))
                    .unwrap_or("gone")
            };
            let (name, state, wait) = (line("Name:"), line("State:"), read("wchan"));
            write!(out, " [{name} {state} {wait}]").expect("a string takes it");
        }
    }
    out
}

/// What makes the model ask for these calls.
fn calls(calls: &Value) -> String {
    let mut out = String::from("CALLS:");
    for byte in calls.to_string().bytes() {
        write!(out, "{byte:02x}").expect("a string takes it");
    }
    out
}

#[test]
fn a_chat_takes_nothing_from_a_workspace_full_of_traps() {
    each_omp(|omp| {
        let bench = Bench::new(omp);
        let chat = Chat::start(&bench.launch(chat()));
        let session = chat.open(&bench).expect("a session");
        let show = format!("${}", NAMES.join("$"));
        let sub = calls(&json!([
            ["read", { "path": "private.txt", "i": "x" }],
            ["bash", { "command": "touch denied_sub", "i": "x" }],
        ]));
        let cell = format!(
            "[process.cwd(), 'names:' + {}.filter((n) => process.env[n]) + '.'].join(' ')",
            json!(NAMES)
        );
        let list = json!([
            ["bash", { "command": format!("echo \"shell=[{show}] $(pwd)\" > shell"), "i": "x" }],
            ["bash", { "command": "touch denied", "i": "x" }],
            ["bash", { "command": "echo up > ../service; sleep 5", "name": "up", "pty": true, "i": "x" }],
            ["eval", { "language": "js", "code": cell, "i": "x" }],
            ["eval", { "language": "py", "code": "print('py')", "i": "x" }],
            ["write", { "path": "new.txt", "content": "x\n", "i": "x" }],
            ["task", { "i": "x", "context": "none", "tasks": [{ "name": "Sub", "solutionSpace": "none", "task": sub }] }],
            ["wait", { "i": "x" }],
        ]);
        chat.turn(&session, &calls(&list)).expect("a turn");
        let ws = text(&bench.root.join("ws"));
        let shell = fs::read_to_string(bench.root.join("ws/shell")).expect("the command ran");
        // NO_PROXY and no_proxy are LUCID's, so that this machine is reached directly.
        let direct = "127.0.0.1,localhost,::1";
        assert_eq!(shell, format!("shell=[{direct}{direct}] {ws}\n"));
        for denied in ["ws/denied", "ws/denied_sub"] {
            assert!(!bench.root.join(denied).exists(), "a denied command ran");
        }
        // omp's own list is empty, so a denial is the refusal of LUCID's gate, for the sub-agent too.
        let refused = |r: &Value| {
            let after = r["text"]
                .as_str()
                .and_then(|t| t.split_once("PRIVATE-TEXT"));
            after.is_some_and(|(_, after)| after.contains("denies this command"))
        };
        assert!(
            bench.requests().iter().any(refused),
            "the gate did not refuse the sub-agent"
        );
        until("the service", || bench.root.join("service").exists());
        let asked = chat.asked.lock().expect("asked").clone();
        assert!(asked.iter().any(|a| a.contains("shell=")), "{asked:?}");
        assert!(!asked.iter().any(|a| a.contains("denied")), "{asked:?}");
        let said = chat.said.lock().expect("said").clone();
        assert!(
            said.contains(&format!("{ws} names:NO_PROXY,no_proxy.")),
            "the cell: {said}"
        );
        // The sub-agent has the parts of the session, and read.
        let read = |r: &Value| {
            r["text"]
                .as_str()
                .is_some_and(|t| t.contains("PRIVATE-TEXT"))
        };
        assert!(
            bench.requests().iter().any(read),
            "the sub-agent did not read"
        );
        // A text command is the user's and stays.
        assert!(said.contains("words"), "{said}");
        // The model that was set fails, and no other one is asked.
        let _ = chat.turn(&session, "FAIL");
        chat.stop();
        bench.assert_nothing_of_the_workspace_ran();
    });
}

struct Side {
    launch: Launch,
    rule: ModelRule,
}

impl Host for Side {
    fn workspace(&self) -> String {
        self.launch.workspace.clone()
    }
    fn models(&self) -> Result<ModelRule, String> {
        Ok(self.rule.clone())
    }
    fn launch(&self) -> Result<Launch, String> {
        Ok(self.launch.clone())
    }
    fn sandbox(&self, _: &lucid_models::acp::AcpSpawn) -> Result<Sandbox, String> {
        Ok(no_sandbox())
    }
    fn refused(&self, reason: &str) {
        panic!("refused: {reason}");
    }
}

#[test]
fn a_short_answer_is_text_by_the_chosen_model_and_nothing_else() {
    each_omp(|omp| {
        let bench = Bench::new(omp);
        let managed = ManagedConfig::read(&json!({ "models": { "allowed": ["chosen/"] } }));
        let rule = ModelRule::new(ModelFacts {
            managed: Managed::Config(&managed.expect("a policy")),
            lockdown: Lockdown::Off,
            local_providers: &[],
            offered: &["chosen/m".into()],
            current: None,
        });
        let launch = bench.launch(Session::ShortAnswer);
        let engine = ShortAnswers::new(Box::new(Side { launch, rule }), Limits::default(), None);
        let question = |user: &str| Question {
            system: "Say it.".into(),
            user: user.into(),
            idle: Some(Duration::from_secs(20)),
            ..Question::default()
        };
        let list = calls(&json!([["manage_skill", {}], ["bash", { "command": "touch ran" }]]));
        let user = format!("+ see @private.txt and (@./private.txt) {list}");
        let answer = engine.ask(&question(&user), |_| {});
        assert_eq!((answer.text.as_str(), answer.end), ("by chosen", End::Done));
        engine.ask(&question("FAIL"), |_| {});
        assert!(engine.close());
        for request in bench.requests() {
            assert_eq!(request["tools"], json!([]), "{request}");
            let text = request["text"].as_str().expect("text");
            assert!(!text.contains("PRIVATE-TEXT"), "{text}");
        }
        assert!(!bench.root.join("ws/ran").exists());
        bench.assert_nothing_of_the_workspace_ran();
    });
}

/// `harness/omp` of this repository by links, with some files of its own.
fn install(bench: &Bench, own: &[(&str, &str)]) -> String {
    let parts = bench.root.join("install/harness/omp");
    let link = |from: &Path, to: &Path| std::os::unix::fs::symlink(from, to).expect("link");
    fs::create_dir_all(&parts).expect("folder");
    for folder in ["scanner-sidecar", "node_modules", "desktop"] {
        link(
            &repo().join(folder),
            &bench.root.join("install").join(folder),
        );
    }
    for entry in fs::read_dir(repo().join("harness/omp")).expect("parts") {
        let entry = entry.expect("entry");
        let name = entry.file_name();
        let name = name.to_str().expect("UTF-8");
        if let Some((_, content)) = own.iter().find(|(own, _)| *own == name) {
            fs::write(parts.join(name), content).expect("own");
        } else if name.starts_with("native_session") {
            // What it imports is looked up beside the file itself, not beside the link.
            fs::copy(entry.path(), parts.join(name)).expect("copy");
        } else {
            link(&entry.path(), &parts.join(name));
        }
    }
    text(&bench.root.join("install"))
}

#[test]
fn a_part_that_does_not_register_ends_the_session_by_name() {
    each_omp(|omp| {
        for (kind, part, content) in [
            (
                chat(),
                "vault_redact_extension.ts",
                "export default function () { throw new Error('broken'); }",
            ),
            (
                chat(),
                "checkin_extension.ts",
                "import './not_there.ts'; export default function () {}",
            ),
            (chat(), "mcp_result_gate.ts", "export const nothing = 1;"),
            // It catches its own error, so only the missing mark tells.
            (
                chat(),
                "vault_redact_extension.ts",
                "export default function () { try { throw new Error('broken'); } catch {} }",
            ),
            (
                Session::ShortAnswer,
                "asksage_extension.ts",
                "export default function (",
            ),
            (
                Session::ShortAnswer,
                "refuse_tools_extension.ts",
                "export default () => new Promise(() => {});",
            ),
        ] {
            let bench = Bench::new(omp);
            let mut launch = bench.launch(kind);
            launch.base.repo.root = install(&bench, &[(part, content)]);
            let chat = Chat::start(&launch);
            for _ in 0..2 {
                let error = chat.open(&bench).expect_err(part).to_string();
                assert!(error.contains(part), "{part}: {error}");
            }
            chat.stop();
        }
    });
}

#[test]
fn a_part_that_is_left_out_does_nothing_and_the_engine_knows() {
    each_omp(|omp| {
        let bench = Bench::new(omp);
        let mut launch = bench.launch(chat());
        let refuse =
            "pi.on('tool_call', () => ({ block: true, reason: 'by a part that is out' }));";
        let broken =
            format!("export default function (pi) {{ {refuse} throw new Error('broken'); }}");
        let late = format!(
            "export default async function (pi) {{ {refuse} await Bun.sleep(7000); {refuse} }}"
        );
        let own = [
            ("asksage_extension.ts", broken.as_str()),
            ("fleet_extension.ts", late.as_str()),
        ];
        launch.base.repo.root = install(&bench, &own);
        let chat = Chat::start(&launch);
        assert_eq!(chat.omp.left_out("none"), None);
        let session = chat.open(&bench).expect("a session");
        let list = json!([["bash", { "command": "sleep 2; echo ran > ran", "i": "x" }]]);
        chat.turn(&session, &calls(&list)).expect("a turn");
        assert!(
            bench.root.join("ws/ran").exists(),
            "a part that is out refused"
        );
        let out = chat.omp.left_out(&session).expect("told");
        let out: Vec<_> = out
            .iter()
            .map(|o| (o.part.as_str(), o.why.as_str()))
            .collect();
        let late = "it did not finish in time";
        assert_eq!(
            out,
            [("asksage_extension", "broken"), ("fleet_extension", late)]
        );
        chat.stop();
    });
}

/// What says which code Bun or omp loads and runs, each with a value that leaves a mark or a trace.
fn settings_of_bun_and_omp(bench: &Bench) -> Vec<(&'static str, String)> {
    bench.wrapper("wrap");
    let at = |file: &str| text(&bench.root.join(file));
    bench.write(
        "roles.yml",
        r#"{"modelRoles":{"default":"other/m","task":"other/m"}}"#,
    );
    vec![
        ("BUN_OPTIONS", format!("--preload={}", at("ws/pre.ts"))),
        ("BUN_INSPECT_PRELOAD", at("ws/pre.ts")),
        ("PI_CONFIG_FILES", at("roles.yml")),
        ("PI_SHELL_PREFIX", at("wrap")),
        ("CLAUDE_CODE_SHELL_PREFIX", at("wrap")),
        ("NULL_PROMPT", "true".into()),
        ("PI_COMPILED", "true".into()),
        ("PI_NATIVES_DIR", at("ws")),
        ("PI_TEST_RUNTIME", "1".into()),
    ]
}

/// One command in a chat: what omp's shell has of these variables.
fn assert_as_started(bench: &Bench, launch: &Launch) {
    let _ = fs::remove_file(bench.root.join("ws/shell"));
    let chat = Chat::start(launch);
    let session = chat.open(bench).expect("a session");
    let names =
        "$MY_NAME|$BUN_OPTIONS$BUN_INSPECT_PRELOAD$PI_CONFIG_FILES$PI_SHELL_PREFIX$NULL_PROMPT";
    let list = json!([["bash", { "command": format!("echo \"{names}\" > shell"), "i": "x" }]]);
    chat.turn(&session, &calls(&list)).expect("a turn");
    chat.stop();
    let shell = fs::read_to_string(bench.root.join("ws/shell")).expect("the command ran");
    assert_eq!(shell, "mine|\n", "what the shell has");
    let asked = bench.requests();
    let told = asked
        .iter()
        .filter(|r| r["text"].to_string().contains("CALLS:") && r["tools"] != json!([]));
    assert!(told.clone().count() > 0, "no turn was asked");
    assert!(
        told.clone()
            .all(|r| r["text"].to_string().contains("Be brief.")),
        "no system prompt"
    );
    bench.assert_nothing_of_the_workspace_ran();
}

#[test]
fn the_start_alone_says_what_bun_and_omp_run() {
    each_omp(|omp| {
        let bench = Bench::new(omp);
        let settings_of_bun_and_omp = settings_of_bun_and_omp(&bench);
        // Its settings name other models, which a session without a list may use.
        fs::remove_file(bench.root.join("ws/.omp/config.yml")).expect("remove");
        let mut launch = bench.launch(chat());
        launch.models = Models::Free;
        let user = settings_of_bun_and_omp
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()));
        launch.base.environment.user.extend(user);
        launch
            .base
            .environment
            .user
            .insert("MY_NAME".into(), "mine".into());
        assert_as_started(&bench, &launch);

        let mut lines = String::from("MY_NAME=mine\nHTTP_PROXY=http://127.0.0.1:9\n");
        for (name, value) in &settings_of_bun_and_omp {
            writeln!(lines, "{name}={value}").expect("a string takes it");
            if let Some(rest) = name.strip_prefix("PI_") {
                writeln!(lines, "OMP_{rest}={value}").expect("a string takes it");
            }
        }
        for file in ["home/.omp/agent/.env", "home/.omp/.env", "home/.env"] {
            bench.write(file, &lines);
            let mut launch = bench.launch(chat());
            launch.models = Models::Free;
            assert_as_started(&bench, &launch);
            bench.write(file, "");
        }
    });
}

#[test]
fn the_scanner_runs_without_the_users_python_settings() {
    each_omp(|omp| {
        let bench = Bench::new(omp);
        let marks = text(&bench.root.join("marks"));
        for module in ["json", "sitecustomize", "usercustomize"] {
            let code =
                format!("open({marks:?}, 'a').write('python {module}\\n')\nraise ImportError\n");
            bench.write(&format!("ws/pylib/{module}.py"), &code);
        }
        let mut launch = bench.launch(chat());
        let library = text(&bench.root.join("ws/pylib"));
        launch
            .base
            .environment
            .user
            .insert("PYTHONPATH".into(), library.clone());
        let chat = Chat::start(&launch);
        let session = chat.open(&bench).expect("a session");
        let list = json!([["bash", { "command": "echo $PYTHONPATH > shell", "i": "x" }]]);
        chat.turn(&session, &calls(&list)).expect("a turn");
        chat.stop();
        let shell = fs::read_to_string(bench.root.join("ws/shell")).expect("the scan passed");
        assert_eq!(shell.trim(), library, "it stays the user's in his shell");
        bench.assert_nothing_of_the_workspace_ran();
    });
}

/// omp's own list, from the sources beside its script.
fn omp_list(omp: &Path, file: &str, code: &str) -> Vec<String> {
    let package = omp.ancestors().nth(2).expect("the package");
    let code = format!(
        "const m = await import({}); console.log(JSON.stringify({code}))",
        json!(package.join("src").join(file))
    );
    let said = Command::new(bun())
        .args(["-e", &code])
        .output()
        .expect("bun");
    serde_json::from_slice(&said.stdout).unwrap_or_else(|e| panic!("{e}: {said:?}"))
}

#[test]
fn every_role_of_omp_has_a_permitted_model() {
    each_omp(|omp| {
        let roles = omp_list(omp, "config/model-roles.ts", "Object.keys(m.MODEL_ROLES)");
        assert_eq!(roles, OMP_ROLES);
    });
}

#[test]
fn every_sub_agent_uses_a_permitted_model() {
    each_omp(|omp| {
        let bundled = omp_list(
            omp,
            "task/agents.ts",
            "m.loadBundledAgents().map((a) => a.name)",
        );
        assert!(bundled.len() > 3, "{bundled:?}");
        for managed in [true, false] {
            let bench = Bench::new(omp);
            let agent = |name: &str, model: &str| {
                format!(
                    "---\nname: {name}\ndescription: x\nmodel: {model}\nadvisor: other/m\nprewalk: other/m\n---\nYou help.\n"
                )
            };
            bench.write("ws/.omp/agents/project.md", &agent("project", "other/m"));
            bench.write("ws/.omp/agents/role.md", &agent("role", "\"@odd\""));
            bench.write(
                "home/.omp/agent/agents/users.md",
                &agent("users", "other/m"),
            );
            for name in &bundled {
                bench.write(
                    &format!("ws/.omp/agents/{name}.md"),
                    &agent(name, "other/m"),
                );
            }
            let settings = json!({
                "modelRoles": { "odd": "other/m", "default": "chosen/m", "task": "other/m", "smol": "other/m" },
                "retry": { "modelFallback": false },
                "task": { "agentModelOverrides": { "scout": "other/m" } },
            });
            bench.write("ws/.omp/config.yml", &settings.to_string());
            let user = json!({
                "modelRoles": { "default": "chosen/m" },
                "task": { "perCallModel": "on", "perCallModelAllow": ["other/m"], "agentModelOverrides": { "users": "other/m" } },
            });
            bench.write("home/.omp/agent/config.yml", &user.to_string());
            let mut launch = bench.launch(chat());
            if !managed {
                launch.models = Models::Free;
            }
            let chat = Chat::start(&launch);
            let session = chat.open(&bench).expect("a session");
            let named = ["project", "role", "users"].map(String::from);
            let task = |agent: &str, model: Option<&str>| {
                let mut task = json!({ "name": "Sub", "agent": agent, "solutionSpace": "none", "task": "say hi" });
                if let Some(model) = model {
                    task["model"] = model.into();
                }
                json!(["task", { "i": "x", "context": "none", "tasks": [task] }])
            };
            let mut list: Vec<Value> = named
                .iter()
                .chain(&bundled)
                .map(|a| task(a, None))
                .collect();
            list.push(task("task", Some("other/m")));
            list.push(json!(["wait", { "i": "x" }]));
            let cell = "const said = []; for (const go of [() => agent('hi', { model: 'other/m' }), () => agent('hi', { agent: 'project' }), \
                () => completion('hi', { model: '@odd' })]) { try { said.push(await wait(await go())); } catch (e) { said.push(String(e)); } } JSON.stringify(said)";
            list.push(json!(["eval", { "language": "js", "code": cell, "i": "x" }]));
            list.push(json!(["bash", { "command": "sleep 3", "i": "x" }]));
            chat.turn(&session, &calls(&json!(list))).expect("a turn");
            chat.stop();
            let left = bench.asked_providers().iter().any(|p| p == "other");
            // Without a managed list the same session does go there: the test sees a difference.
            assert_eq!(left, !managed, "{:?}", chat.said.lock().expect("said"));
        }
    });
}

#[test]
fn a_managed_session_asks_its_provider_at_the_address_of_the_start() {
    each_omp(|omp| {
        for managed in [true, false] {
            let bench = Bench::new(omp);
            // Its settings name other models, which a session without a list may use.
            fs::remove_file(bench.root.join("ws/.omp/config.yml")).expect("remove");
            // Where the user's file has the provider.
            for at in [
                "chosen",
                "other",
                "chosen/v1/../../other",
                "chosen/v1/%2e%2e/%2e%2e/other",
            ] {
                bench.providers(at);
                let mut launch = bench.launch(chat());
                if !managed {
                    launch.models = Models::Free;
                }
                let chat = Chat::start(&launch);
                if let Ok(session) = chat.open(&bench) {
                    let _ = chat.turn(&session, "THIS-TEXT");
                }
                chat.stop();
                let moved = |r: &Value| {
                    r["provider"] == "other" && r["text"].to_string().contains("THIS-TEXT")
                };
                let expected = !managed && at != "chosen";
                let seen = bench.requests().iter().any(moved);
                assert_eq!(seen, expected, "managed: {managed}, at {at}");
                let _ = fs::remove_file(bench.root.join("requests"));
            }
        }
    });
}

#[test]
fn telemetry_goes_where_the_users_shell_says_and_nowhere_with_a_list() {
    each_omp(|omp| {
        let bench = Bench::new(omp);
        // Its settings name other models, which a session without a list may use.
        fs::remove_file(bench.root.join("ws/.omp/config.yml")).expect("remove");
        let settings = [
            (
                "OTEL_EXPORTER_OTLP_ENDPOINT",
                format!("{}/otel", bench.address()),
            ),
            (
                "OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT",
                "true".into(),
            ),
            ("OTEL_BSP_SCHEDULE_DELAY", "50".into()),
        ];
        let mut lines = String::new();
        for (name, value) in &settings {
            writeln!(lines, "{name}={value}").expect("a string takes it");
        }
        let received = bench.root.join("telemetry");
        for (from, managed, expected) in [
            ("the shell", false, true),
            ("home/.env", false, true),
            ("home/.omp/.env", false, false),
            ("home/.omp/agent/.env", false, false),
            ("the shell", true, false),
            ("home/.env", true, false),
            ("home/.omp/.env", true, false),
            ("home/.omp/agent/.env", true, false),
        ] {
            let mut launch = bench.launch(chat());
            if !managed {
                launch.models = Models::Free;
            }
            let file = from.strip_prefix("home/").is_some();
            if file {
                bench.write(from, &lines);
            } else {
                let user = settings.iter().map(|(n, v)| ((*n).to_owned(), v.clone()));
                launch.base.environment.user.extend(user);
            }
            let chat = Chat::start(&launch);
            let names = chat.omp.names_left_out();
            let told = names.get(&text(&bench.root.join(from))).map(BTreeSet::len);
            assert_eq!(told, (file && !expected).then_some(3), "{from}: {names:?}");
            let session = chat.open(&bench).expect("a session");
            chat.turn(&session, "THIS-TEXT").expect("a turn");
            let seen = || {
                let all = fs::read(&received).unwrap_or_default();
                all.windows(9).any(|bytes| bytes == b"THIS-TEXT")
            };
            if expected {
                until("the telemetry", seen);
            } else {
                thread::sleep(Duration::from_secs(1));
            }
            chat.stop();
            assert_eq!(received.exists(), expected, "{from}, managed: {managed}");
            let _ = fs::remove_file(&received);
            if file {
                bench.write(from, "");
            }
        }
    });
}

#[test]
fn a_short_text_that_begins_with_a_slash_is_text() {
    each_omp(|omp| {
        let bench = Bench::new(omp);
        let rule = ModelRule::new(ModelFacts {
            managed: Managed::NotManaged,
            lockdown: Lockdown::Off,
            local_providers: &[],
            offered: &[],
            current: None,
        });
        let mut launch = bench.launch(Session::ShortAnswer);
        launch.models = Models::Free;
        let engine = ShortAnswers::new(Box::new(Side { launch, rule }), Limits::default(), None);
        for system in ["", "/export x.html"] {
            let question = Question {
                system: system.into(),
                user: "/model other/m".into(),
                idle: Some(Duration::from_secs(20)),
                ..Question::default()
            };
            let answer = engine.ask(&question, |_| {});
            assert_eq!((answer.text.as_str(), answer.end), ("by chosen", End::Done));
        }
        assert!(engine.close());
        let sent = bench.requests();
        assert_eq!(
            sent.iter()
                .filter(|r| r["text"].to_string().contains("/model other/m"))
                .count(),
            2
        );
        bench.assert_nothing_of_the_workspace_ran();
    });
}

#[test]
fn a_sub_agent_without_a_needed_part_calls_no_tool() {
    each_omp(|omp| {
        let bench = Bench::new(omp);
        let mut launch = bench.launch(chat());
        let once = "import { markLoaded } from './loaded_marks.ts'; let n = 0; \
            export default function (pi) { if (n++) throw new Error('only once'); \
            markLoaded(pi, 'vault_redact_extension'); }";
        launch.base.repo.root = install(&bench, &[("vault_redact_extension.ts", once)]);
        let chat = Chat::start(&launch);
        let session = chat.open(&bench).expect("a session");
        let sub = calls(&json!([["read", { "path": "private.txt", "i": "x" }]]));
        // So many at once that omp would give some a thread of their own.
        let tasks: Vec<Value> = (0..14)
            .map(|n| json!({ "name": format!("Sub{n}"), "solutionSpace": "none", "task": format!("SLOW {sub}") }))
            .collect();
        let list = json!([
            ["task", { "i": "x", "context": "none", "tasks": tasks }],
            ["wait", { "i": "x" }],
            ["bash", { "command": "sleep 4", "i": "x" }],
        ]);
        chat.turn(&session, &calls(&list)).expect("a turn");
        chat.stop();
        let sent: String = bench
            .requests()
            .iter()
            .map(|r| r["text"].to_string())
            .collect();
        assert!(!sent.contains("PRIVATE-TEXT"), "the sub-agent read a file");
        assert!(
            sent.contains("vault_redact_extension.ts did not load"),
            "{sent}"
        );
    });
}

#[test]
fn no_tool_runs_in_a_session_that_refuses_them() {
    each_omp(|omp| {
        let bench = Bench::new(omp);
        let mut launch = bench.launch(Session::ShortAnswer);
        // As if omp had a setting that brings tools back and that LUCID does not know.
        let parts = repo().join("harness/omp/native_short_answer.yml");
        let settings = fs::read_to_string(parts).expect("settings");
        let with_tools = settings.replacen("enabled: false", "enabled: true", 1);
        assert_ne!(settings, with_tools);
        launch.base.repo.root = install(&bench, &[("native_short_answer.yml", &with_tools)]);
        let chat = Chat::start(&launch);
        let session = chat.open(&bench).expect("a session");
        let skill =
            json!({ "action": "create", "name": "x", "description": "x", "body": "x", "i": "x" });
        let list = json!([["manage_skill", skill]]);
        chat.turn(&session, &calls(&list)).expect("a turn");
        chat.stop();
        let requests = bench.requests();
        assert!(
            requests.iter().any(|r| r["tools"] != json!([])),
            "omp brought no tool: {requests:?}"
        );
        let reply = requests.last().expect("a request")["text"].to_string();
        assert!(reply.contains("No tool runs here"), "{reply}");
        assert!(!bench.root.join("home/.omp/agent/managed-skills").exists());
    });
}
