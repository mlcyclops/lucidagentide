// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The cases of `harness/launcher/lucid_acp.test.ts` for `runAcp`, `runRpc` and `runTui`, and of
//! `harness/launcher/tui_attach.test.ts` for what a session with an engine hands omp. Nothing is started:
//! the scanner, the sandbox, the proxy, the engine and omp are the test's own.

use std::cell::RefCell;
use std::path::PathBuf;

use super::*;
use crate::policy::{APPENDED_POLICY, EngineKind, MASTER_APPENDED_POLICY, cli_master_session};
use crate::sandbox::{Backend, Resolved, sandbox_disclosure};
use crate::signals::Caught;

const DEAD: &str = "scanner sidecar unavailable: exited code=1";
const REFUSED: &str = "managed policy requires runtime isolation, but no sandbox backend exists for win32 yet (P-SANDBOX.4)";
const FAKE_OMP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fake_omp.sh");

/// The checkout, which a dev build takes for its repo.
fn repo_root() -> &'static str {
    crate::repo::repo_root().expect("repo root")
}

/// A sandbox that contains, with its program where a system has it.
fn bwrap() -> Resolved {
    Resolved {
        backend: Backend::Bwrap("/usr/bin/bwrap".to_owned()),
        disclosed: false,
        required: false,
        fallback: Vec::new(),
    }
}

/// What a test decides about the machine, and what the run did on it.
struct Rig {
    repo: String,
    scratch: PathBuf,
    cwd: String,
    home: String,
    scanner: Result<(), String>,
    /// What the scanner check names in the environment.
    names: Vec<(&'static str, String)>,
    sandbox: BackendResolution,
    proxy: Option<SandboxProxy>,
    /// The engine a session finds: its variables and what it can do.
    engine: Option<(Env, EngineKind)>,
    /// The line of an attach after which the session does not start.
    refusal: Option<&'static str>,
    /// What the attach writes to the session's stderr.
    said: &'static str,
    /// A token file that appears while the session attaches.
    published: Option<PathBuf>,
    /// Whether the agent starts in a container of Windows.
    boots: Result<(), &'static str>,
    ended: Result<Ended, &'static str>,
    calls: RefCell<Vec<Launch>>,
    /// What was asked of the machine, in order.
    order: RefCell<Vec<&'static str>>,
    detached: RefCell<u32>,
}

impl Rig {
    fn new(name: &str) -> Self {
        let scratch =
            std::env::temp_dir().join(format!("lucid-cli-run-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).expect("scratch folder");
        Self {
            repo: repo_root().to_owned(),
            home: scratch.join("home").to_string_lossy().into_owned(),
            scratch,
            cwd: "/work/dir".to_owned(),
            scanner: Ok(()),
            names: Vec::new(),
            sandbox: Ok(Resolved {
                backend: Backend::Noop,
                disclosed: true,
                required: false,
                fallback: Vec::new(),
            }),
            proxy: None,
            engine: None,
            refusal: None,
            said: "",
            published: None,
            boots: Ok(()),
            ended: Ok(Ended::Code(0)),
            calls: RefCell::new(Vec::new()),
            order: RefCell::new(Vec::new()),
            detached: RefCell::new(0),
        }
    }

    /// A repo of the test's own with the files `names` under `harness/omp`.
    fn with_repo(mut self, names: &[&str]) -> Self {
        let omp = self.scratch.join("repo").join("harness").join("omp");
        std::fs::create_dir_all(&omp).expect("repo folder");
        for name in names {
            std::fs::write(omp.join(name), "").expect("repo file");
        }
        self.repo = self.scratch.join("repo").to_string_lossy().into_owned();
        self
    }

    /// Runs `run` on this rig and returns its exit code and what it wrote to stderr.
    fn run(&self, run: impl FnOnce(&Host<'_>, &mut dyn Write) -> i32) -> (i32, String) {
        let home = self.home.clone();
        let root = self.scratch.join("data").to_string_lossy().into_owned();
        let note = |what: &'static str| self.order.borrow_mut().push(what);
        let host = Host {
            repo: &self.repo,
            home: &home,
            cwd: &self.cwd,
            data_root: Some(&root),
            probe: &|env| {
                note("probe");
                env.extend(self.names.iter().map(|(k, v)| ((*k).to_owned(), v.clone())));
                self.scanner.clone()
            },
            attach: &|_, err| {
                note("attach");
                if let Some(why) = self.refusal {
                    return Err(why.to_owned());
                }
                err.write_all(self.said.as_bytes()).expect("stderr");
                let Some((env, kind)) = self.engine.clone() else {
                    return Ok(None);
                };
                if let Some(file) = &self.published {
                    std::fs::write(file, "{}").expect("discovery file");
                }
                let notices = if kind.window {
                    Vec::new()
                } else {
                    vec![
                        "[lucid] engine is headless: browser and request_secret tools are off\n"
                            .to_owned(),
                    ]
                };
                Ok(Some(Engine {
                    env,
                    session: cli_master_session(kind).session,
                    notices,
                    detach: Box::new(|| *self.detached.borrow_mut() += 1),
                }))
            },
            watch: &|| note("watch"),
            sandbox: &|_| {
                note("sandbox");
                self.sandbox.clone()
            },
            grants: &|_| Ok(WindowsGrants::default()),
            boots: &|launch| {
                note("boots");
                assert_eq!(launch.args.last().map(String::as_str), Some("--version"));
                self.boots.map_err(str::to_owned)
            },
            proxy: &|| {
                note("proxy");
                self.proxy.clone()
            },
            spawn: &|launch| {
                note("spawn");
                self.calls.borrow_mut().push(launch.clone());
                self.ended.map_err(io::Error::other)
            },
        };
        let mut err = Vec::new();
        let code = run(&host, &mut err);
        (code, String::from_utf8(err).expect("stderr is text"))
    }

    fn session(&self, env: &[(&str, &str)], passthru: &[&str]) -> (i32, String) {
        let passthru = strings(passthru);
        self.run(|host, err| run_session(&passthru, env_with(env), host, err))
    }

    fn acp(&self, isolate: Isolate) -> (i32, String) {
        self.run(|host, err| run_acp(isolate, env_with(&[]), host, err))
    }

    fn rpc(&self, passthru: &[&str]) -> (i32, String) {
        let passthru = strings(passthru);
        self.run(|host, err| run_rpc(&passthru, env_with(&[]), host, err))
    }

    /// The one start, and omp's own arguments in it.
    fn call(&self) -> (Launch, Vec<String>) {
        let calls = self.calls.borrow();
        assert_eq!(calls.len(), 1, "omp was started once");
        let launch = calls[0].clone();
        assert_eq!(launch.cmd, FAKE_OMP, "started as it is, without a sandbox");
        let args = launch.args.clone();
        (launch, args)
    }

    fn started(&self) -> usize {
        self.calls.borrow().len()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.scratch);
    }
}

/// `pairs` and an omp that is there; a later pair wins.
fn env_with(pairs: &[(&str, &str)]) -> Env {
    let mut env = Env::from([("LUCID_OMP_ONLY".to_owned(), FAKE_OMP.to_owned())]);
    env.extend(
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
    );
    env
}

/// One of the three runs, with nothing asked of it.
type Run = fn(&Rig) -> (i32, String);
const RUNS: [(&str, Run); 3] = [
    ("lucid acp", |rig| rig.acp(Isolate::No)),
    ("lucid rpc", |rig| rig.rpc(&["--mode", "rpc"])),
    ("lucid", |rig| rig.session(&[], &[])),
];

fn text_of(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}

fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_owned()).collect()
}

/// The values after each `flag`.
fn values(args: &[String], flag: &str) -> Vec<String> {
    args.windows(2)
        .filter(|w| w[0] == flag)
        .map(|w| w[1].clone())
        .collect()
}

fn convenience(args: &[String]) -> Vec<String> {
    values(args, "--lucid-extensions")
        .first()
        .map(|list| list.split(',').map(str::to_owned).collect())
        .unwrap_or_default()
}

fn gate() -> String {
    assets(repo_root()).gate
}

fn last(args: &[String], n: usize) -> Vec<&str> {
    args[args.len() - n..].iter().map(String::as_str).collect()
}

/// omp started in LUCID's start folder and was sent to `project` before anything else (`expectStart`).
fn expect_start(launch: &Launch, args: &[String], project: &str) {
    assert!(launch.cwd.ends_with("/omp-start"), "{}", launch.cwd);
    let mut files: Vec<_> = std::fs::read_dir(&launch.cwd)
        .expect("start folder")
        .map(|f| f.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    assert_eq!(files, ["bunfig.toml", "tsconfig.json"]);
    let at = usize::from(args[0] == "acp");
    assert_eq!(
        args[at..at + 4],
        ["--cwd", project, "--trusted-extension", &gate()]
    );
}

// ---- the check before a start cannot be passed by ----

#[test]
fn acp_never_starts_omp_when_the_scanner_is_down() {
    let mut rig = Rig::new("acp-dead");
    rig.scanner = Err(DEAD.to_owned());
    let (code, err) = rig.acp(Isolate::No);
    assert_eq!(code, 1);
    assert_eq!(rig.started(), 0);
    assert_eq!(
        err,
        format!(
            "[lucid acp] FAIL-CLOSED: scanner sidecar unreachable: {DEAD}\n[lucid acp] refusing to start \u{2014} the Lucid security gate must be loaded (never an ungated agent).\n"
        )
    );
}

#[test]
fn rpc_never_starts_omp_when_the_scanner_is_down() {
    let mut rig = Rig::new("rpc-dead");
    rig.scanner = Err(DEAD.to_owned());
    let (code, err) = rig.rpc(&["--mode", "rpc"]);
    assert_eq!(code, 1);
    assert_eq!(rig.started(), 0);
    assert_eq!(
        err,
        format!(
            "[lucid rpc] FAIL-CLOSED: scanner sidecar unreachable: {DEAD}\n[lucid rpc] refusing to start: the Lucid security gate must be loaded (never an ungated agent).\n"
        )
    );
}

#[test]
fn the_session_never_starts_omp_when_the_scanner_is_down_and_asks_no_engine() {
    let mut rig = Rig::new("session-dead");
    rig.scanner = Err(DEAD.to_owned());
    rig.engine = Some((Env::new(), HEADLESS));
    let (code, err) = rig.session(&[], &[]);
    assert_eq!(code, 1);
    assert_eq!(rig.started(), 0);
    assert_eq!(
        err,
        format!(
            "[lucid] FAIL-CLOSED: scanner sidecar unreachable: {DEAD}\n[lucid] refusing to start \u{2014} the Lucid security gate must be loaded (never an ungated agent).\n"
        )
    );
    // The engine is asked only after the check passed (tui_attach.test.ts A6).
    assert_eq!(*rig.order.borrow(), ["probe"]);
}

#[test]
fn a_missing_gate_file_refuses_before_the_scanner_is_asked() {
    let rig = Rig::new("no-gate").with_repo(&[]);
    for (code, err) in [
        rig.session(&[], &[]),
        rig.acp(Isolate::No),
        rig.rpc(&["--mode", "rpc"]),
    ] {
        assert_eq!(code, 1);
        assert!(
            err.contains("FAIL-CLOSED: LUCID did not start this session: a part that protects it did not load: the security gate (security_extension)."),
            "{err}"
        );
    }
    assert_eq!(rig.started(), 0);
    assert!(
        rig.order.borrow().is_empty(),
        "nothing was asked of the machine"
    );
}

#[test]
fn without_omp_each_run_says_how_to_install_it_and_exits_1() {
    let mut rig = Rig::new("no-omp");
    rig.engine = Some((Env::new(), HEADLESS));
    let nowhere = [("LUCID_OMP_ONLY", "/nonexistent/lucid-cli/omp")];
    let runs: [(&str, (i32, String)); 3] = [
        ("lucid", {
            let p = strings(&["-p", "hi"]);
            rig.run(|host, err| run_session(&p, env_with(&nowhere), host, err))
        }),
        (
            "lucid acp",
            rig.run(|host, err| run_acp(Isolate::No, env_with(&nowhere), host, err)),
        ),
        ("lucid rpc", {
            let p = strings(&["--mode", "rpc"]);
            rig.run(|host, err| run_rpc(&p, env_with(&nowhere), host, err))
        }),
    ];
    for (label, (code, err)) in runs {
        assert_eq!(code, 1, "{label}");
        assert_eq!(
            err,
            format!(
                "[{label}] omp is not installed (LUCID looked at LUCID_OMP_BIN, the bundled copy, ~/.bun/bin and the folders on PATH). Install it with: bun add -g @oh-my-pi/pi-coding-agent\n"
            )
        );
    }
    assert_eq!(rig.started(), 0);
    assert!(!rig.order.borrow().contains(&"attach"), "{:?}", rig.order);
}

// ---- acp and rpc ----

#[test]
fn rpc_starts_the_gated_omp_in_rpc_mode_in_the_folder_the_panel_chose() {
    let mut rig = Rig::new("rpc");
    rig.cwd = "/panel/dir".to_owned();
    let (code, _) = rig.rpc(&["--mode", "rpc"]);
    assert_eq!(code, 0);
    let (launch, args) = rig.call();
    assert_eq!(values(&args, "--trusted-extension")[0], gate());
    assert!(
        !convenience(&args)
            .iter()
            .any(|n| n.contains("welcome") || n.contains("theme"))
    );
    assert_eq!(last(&args, 2), ["--mode", "rpc"]);
    expect_start(&launch, &args, "/panel/dir");
    // It is not told whether a person is there.
    assert!(!launch.env.contains_key(UNATTENDED_ENV));
}

#[test]
fn acp_starts_the_gated_omp_when_the_check_passes_and_sends_it_to_the_workspace() {
    let rig = Rig::new("acp");
    let (code, _) = rig.acp(Isolate::No);
    assert_eq!(code, 0);
    let (launch, args) = rig.call();
    assert_eq!(args[0], "acp");
    assert!(args.iter().any(|a| a.ends_with("security_extension.ts")));
    assert_eq!(args.last().map(String::as_str), Some(APPENDED_POLICY));
    expect_start(&launch, &args, "/work/dir");
    assert!(!launch.env.contains_key(UNATTENDED_ENV));
    assert_eq!(
        *rig.order.borrow(),
        ["probe", "watch", "sandbox", "spawn"],
        "no proxy without a sandbox that contains"
    );
}

#[test]
fn acp_works_in_lucid_workspace_when_it_is_set() {
    let rig = Rig::new("acp-workspace");
    let env = env_with(&[("LUCID_WORKSPACE", "/other/project")]);
    let (code, _) = rig.run(|host, err| run_acp(Isolate::No, env, host, err));
    assert_eq!(code, 0);
    let (launch, args) = rig.call();
    expect_start(&launch, &args, "/other/project");
}

#[test]
fn acp_isolate_adds_the_overlay_and_refuses_without_it() {
    let rig = Rig::new("acp-isolate");
    assert_eq!(rig.acp(Isolate::Yes).0, 0);
    let (_, args) = rig.call();
    let overlay = assets(repo_root()).acp_config;
    assert_eq!(values(&args, "--isolate"), [overlay]);

    let bare = Rig::new("acp-isolate-missing").with_repo(&["security_extension.ts"]);
    let (code, err) = bare.acp(Isolate::Yes);
    assert_eq!(code, 1);
    assert_eq!(bare.started(), 0);
    let missing = assets(&bare.repo).acp_config;
    assert_eq!(
        err,
        format!("[lucid acp] FAIL-CLOSED: --isolate needs {missing}, which is missing\n")
    );
}

#[test]
fn each_run_returns_the_childs_exit_code_and_127_when_it_does_not_start() {
    for (label, run) in RUNS {
        let mut rig = Rig::new("code");
        rig.ended = Ok(Ended::Code(42));
        assert_eq!(run(&rig).0, 42, "{label}");
        rig.ended = Err("ENOENT");
        let (code, err) = run(&rig);
        assert_eq!(code, 127, "{label}");
        assert!(
            err.ends_with(&format!("[{label}] failed to launch omp: ENOENT\n")),
            "{err}"
        );
    }
}

// ---- the sandbox decides at the start ----

#[test]
fn a_policy_that_requires_isolation_without_a_backend_refuses_every_run() {
    for (label, run) in RUNS {
        let mut rig = Rig::new("refused");
        rig.sandbox = Err(REFUSED.to_owned());
        let (code, err) = run(&rig);
        assert_eq!(code, 1, "{label}");
        assert_eq!(rig.started(), 0, "{label}");
        assert_eq!(
            err,
            format!(
                "[{label}] FAIL-CLOSED: {REFUSED}\n[{label}] refusing to start \u{2014} exec must be runtime-isolated under this org's policy (ADR-0157).\n"
            )
        );
    }
}

#[cfg(unix)]
#[test]
fn a_start_the_sandbox_refuses_for_its_own_reason_names_no_policy() {
    for (label, run) in RUNS {
        let mut rig = Rig::new("refused-start");
        rig.sandbox = Ok(bwrap());
        rig.cwd = format!("{}/.lucid-engine", rig.home);
        let (code, err) = run(&rig);
        assert_eq!((code, rig.started()), (1, 0), "{label}");
        let end = format!(
            "which the sandbox is never given; choose another folder\n[{label}] refusing to start\n"
        );
        assert!(err.ends_with(&end), "{err}");
    }
}

#[test]
fn the_disclosed_passthrough_starts_the_unchanged_argv_and_says_so() {
    let rig = Rig::new("disclosed");
    let (code, err) = rig.acp(Isolate::No);
    assert_eq!(code, 0);
    let (launch, args) = rig.call();
    assert_eq!(args[0], "acp");
    assert_eq!(launch.cmd, FAKE_OMP);
    assert_eq!(launch.breakaway, Breakaway::Allowed);
    let line = sandbox_disclosure(host_platform());
    assert_eq!(err, format!("[lucid acp] {line}\n"));
    assert!(err.contains("NOT runtime-isolated") && err.contains("ADR-0157"));
}

#[test]
fn a_containing_sandbox_wraps_the_argv_and_gets_the_proxy_or_no_network() {
    let contained = Ok(bwrap());
    // The proxy came up: the child is steered at it.
    let mut rig = Rig::new("bwrap-proxy");
    rig.sandbox = contained.clone();
    rig.proxy = Some(SandboxProxy {
        http_proxy_url: "http://127.0.0.1:4321".to_owned(),
        resolv_conf_path: None,
    });
    let (code, err) = rig.acp(Isolate::No);
    assert_eq!((code, err.as_str()), (0, ""));
    let launch = rig.calls.borrow()[0].clone();
    assert_eq!(launch.cmd, "/usr/bin/bwrap", "started by its absolute path");
    assert_eq!(launch.breakaway, Breakaway::Forbidden);
    assert!(launch.cwd.ends_with("/omp-start"), "in the start folder");
    assert!(!launch.args.contains(&"--unshare-net".to_owned()));
    assert_eq!(
        launch.env.get("HTTPS_PROXY").map(String::as_str),
        Some("http://127.0.0.1:4321")
    );
    let at = launch
        .args
        .iter()
        .position(|a| a == "--")
        .expect("the argv follows --");
    assert_eq!(launch.args[at + 1..at + 3], [FAKE_OMP, "acp"]);
    assert_eq!(
        *rig.order.borrow(),
        ["probe", "watch", "sandbox", "proxy", "spawn"]
    );

    // It did not: the start goes on without a network, and says so.
    let mut rig = Rig::new("bwrap-off");
    rig.sandbox = contained;
    let (code, err) = rig.session(&[], &["-p", "hi"]);
    assert_eq!(code, 0);
    assert_eq!(
        err,
        "[lucid] mediated egress proxy unavailable \u{2014} running network-off (fail-closed, ADR-0166).\n"
    );
    let launch = rig.calls.borrow()[0].clone();
    assert!(launch.args.contains(&"--unshare-net".to_owned()));
    assert!(!launch.env.contains_key("HTTPS_PROXY"));
}

/// A helper of Windows that works for its own check.
fn helper() -> Resolved {
    Resolved::new(Backend::AppContainer("/repo/bin/helper.exe".to_owned()))
}

#[cfg(unix)]
#[test]
fn a_windows_container_is_tried_with_the_agent_before_the_session_starts_in_it() {
    let mut rig = Rig::new("windows-container");
    rig.sandbox = Ok(helper());
    rig.proxy = Some(SandboxProxy {
        http_proxy_url: "http://127.0.0.1:4321".to_owned(),
        resolv_conf_path: None,
    });
    let (code, err) = rig.acp(Isolate::No);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        *rig.order.borrow(),
        ["probe", "watch", "sandbox", "proxy", "boots", "spawn"]
    );
    let launch = rig.calls.borrow()[0].clone();
    assert_eq!(launch.cmd, "/repo/bin/helper.exe");
    assert!(launch.args.contains(&"--loopback-only".to_owned()));
    assert_eq!(launch.env["HTTPS_PROXY"], "http://127.0.0.1:4321");
}

#[cfg(unix)]
#[test]
fn an_agent_that_does_not_start_in_a_container_that_works_starts_nowhere() {
    let mut rig = Rig::new("windows-broken");
    rig.boots = Err("the contained agent runtime exited 1");
    rig.sandbox = Ok(helper());
    rig.proxy = Some(SandboxProxy {
        http_proxy_url: "http://127.0.0.1:4321".to_owned(),
        resolv_conf_path: None,
    });
    let (code, err) = rig.acp(Isolate::No);
    assert_eq!((code, rig.started()), (1, 0), "{err}");
    let why =
        "the agent could not start inside the AppContainer: the contained agent runtime exited 1";
    assert!(
        err.starts_with(&format!("[lucid acp] FAIL-CLOSED: {why}. ")),
        "{err}"
    );
    // It says what the user can do, and names no policy where there is none.
    assert!(
        err.contains("turn the Windows sandbox off in the Security panel"),
        "{err}"
    );
    assert!(!err.contains("policy"), "{err}");

    rig.sandbox = Ok(Resolved {
        required: true,
        ..helper()
    });
    let (code, err) = rig.acp(Isolate::No);
    assert_eq!((code, rig.started()), (1, 0), "{err}");
    assert!(
        err.contains(&format!(
            "managed policy requires runtime isolation, but {why}"
        )),
        "{err}"
    );
}

#[cfg(unix)]
#[test]
fn a_seatbelt_session_gets_a_daemon_folder_of_its_own_and_is_told_when_it_cannot() {
    let mut rig = Rig::new("seatbelt-daemon");
    rig.sandbox = Ok(Resolved {
        backend: Backend::Seatbelt("/usr/bin/sandbox-exec".to_owned()),
        disclosed: false,
        required: false,
        fallback: Vec::new(),
    });
    rig.proxy = Some(SandboxProxy {
        http_proxy_url: "http://127.0.0.1:4321".to_owned(),
        resolv_conf_path: None,
    });
    let (code, err) = rig.acp(Isolate::No);
    assert_eq!((code, err.as_str()), (0, ""));
    let own = rig.calls.borrow()[0].env["OMP_DAEMON_DIR"].clone();
    assert!(own.contains("/home/.omp/run/contained/"), "{own}");
    assert!(std::path::Path::new(&own).is_dir(), "{own}");

    let run = std::path::Path::new(&rig.home).join(".omp/run");
    std::fs::remove_dir_all(&run).expect("the folders of the first start");
    std::fs::write(&run, "").expect("a file where the folder goes");
    let (code, err) = rig.acp(Isolate::No);
    assert_eq!(code, 0);
    assert_eq!(
        err,
        "[lucid acp] omp's background services are off in this session: their folder in ~/.omp/run/contained cannot be made.\n"
    );
    let users = format!("{}/.omp/run/daemon", rig.home);
    assert_eq!(rig.calls.borrow()[1].env["OMP_DAEMON_DIR"], users);
}

#[cfg(unix)]
#[test]
fn a_contained_start_whose_omp_folder_cannot_be_made_starts_nothing_and_says_which() {
    use std::os::unix::fs::PermissionsExt;
    let mut rig = Rig::new("bwrap-unmade");
    rig.sandbox = Ok(Resolved {
        backend: Backend::Bwrap("/usr/bin/bwrap".to_owned()),
        disclosed: false,
        required: false,
        fallback: Vec::new(),
    });
    rig.proxy = Some(SandboxProxy {
        http_proxy_url: "http://127.0.0.1:4321".to_owned(),
        resolv_conf_path: None,
    });
    let omp = std::path::Path::new(&rig.home).join(".omp");
    let mode = |mode| std::fs::set_permissions(&omp, std::fs::Permissions::from_mode(mode));
    std::fs::create_dir_all(&omp).expect("folder");
    mode(0o500).expect("mode");
    // Root writes there anyway.
    if std::fs::create_dir(omp.join("probe")).is_err() {
        let (code, err) = rig.acp(Isolate::No);
        assert_eq!((code, rig.started()), (1, 0));
        assert_eq!(
            err,
            format!(
                "[lucid acp] omp's folder {}/.omp/run cannot be made, and a contained session needs it - refusing to start\n",
                rig.home
            )
        );
    }
    mode(0o700).expect("mode");
}

// ---- what the start must keep ----

#[test]
fn a_home_folder_that_is_not_absolute_refuses() {
    for (label, run) in RUNS {
        let mut rig = Rig::new("relative-home");
        rig.home = "home".to_owned();
        let (code, err) = run(&rig);
        assert_eq!((code, rig.started()), (1, 0), "{label}");
        assert_eq!(
            err,
            format!("[{label}] FAIL-CLOSED: the home folder (home) must be an absolute path\n")
        );
        assert!(
            rig.order.borrow().is_empty(),
            "refused before the scanner, the engine and omp are looked for: {:?}",
            rig.order.borrow()
        );
    }
}

#[test]
fn no_variable_the_launcher_sets_or_reads_for_a_start_is_one_an_engines_reply_may_hold() {
    for name in [
        "LUCID_AUDIT_PATH",
        "LUCID_BUN_BIN",
        "LUCID_DATA_ROOT",
        "LUCID_OMP_BIN",
        "LUCID_OMP_ONLY",
        "LUCID_SCANNER_DIR",
        "LUCID_WORKSPACE",
        "SCANNER_PYTHON",
        UNATTENDED_ENV,
    ] {
        assert!(!crate::attach::REPLY_NAMES.contains(&name), "{name}");
        assert!(!crate::attach::OLDER_REPLY_NAMES.contains(&name), "{name}");
    }
    // And whether a person is there is set after the reply.
    let mut rig = Rig::new("reply-precedence");
    let reply = Env::from([(UNATTENDED_ENV.to_owned(), "0".to_owned())]);
    rig.engine = Some((reply, HEADLESS));
    assert_eq!(rig.session(&[], &[]).0, 0);
    let (launch, _) = rig.call();
    assert_eq!(
        launch.env.get(UNATTENDED_ENV).map(String::as_str),
        Some("1")
    );
}

#[test]
fn a_refusal_after_the_attach_starts_nothing_and_leaves_the_engine() {
    let mut rig = Rig::new("refused-attached");
    rig.sandbox = Err(REFUSED.to_owned());
    rig.engine = Some((Env::new(), HEADLESS));
    let (code, _) = rig.session(&[], &[]);
    assert_eq!((code, rig.started(), *rig.detached.borrow()), (1, 0, 1));
}

#[test]
fn without_a_bun_omp_starts_as_it_is_and_a_projects_env_file_cannot_set_what_only_the_user_may() {
    // PATH holds no Bun. A Bun script would lose LUCID's flags, so it is not started.
    let mut rig = Rig::new("no-bun");
    // An install's Bun lies beside its repo, and the checkout may have one there: the repo of this test is its
    // own folder, with LUCID's files and no Bun beside it.
    let repo = rig.scratch.join("repo");
    std::fs::create_dir_all(&repo).expect("repo folder");
    let harness = PathBuf::from(repo_root()).join("harness");
    std::os::unix::fs::symlink(harness, repo.join("harness")).expect("link");
    rig.repo = text_of(&repo);
    let project = rig.scratch.join("project");
    std::fs::create_dir_all(&project).expect("project folder");
    rig.cwd = project.to_string_lossy().into_owned();
    let omp = rig.scratch.join("omp");
    let omp = omp.to_string_lossy().into_owned();
    let env = env_with(&[("LUCID_OMP_ONLY", &omp)]);
    std::fs::write(&omp, "#!/usr/bin/env bun\n").expect("omp");
    let (code, err) = rig.run(|host, err| run_acp(Isolate::No, env.clone(), host, err));
    assert_eq!((code, rig.started()), (1, 0), "{err}");
    assert!(err.contains("no Bun to start it on"), "{err}");
    std::fs::write(&omp, "#!/bin/sh\n").expect("omp");
    let (code, _) = rig.run(|host, err| run_acp(Isolate::No, env.clone(), host, err));
    assert_eq!(code, 0);
    assert_eq!(rig.calls.borrow()[0].cmd, omp);
    std::fs::write(project.join(".env"), "PI_SHELL_PREFIX=./x\n").expect("env file");
    let (code, err) = rig.run(|host, err| run_acp(Isolate::No, env.clone(), host, err));
    assert_eq!((code, rig.started()), (1, 1), "{err}");
    assert!(err.contains("PI_SHELL_PREFIX"), "{err}");
}

#[test]
fn the_sandbox_hides_the_token_files_of_the_data_folders_one_written_during_the_attach_too() {
    for (label, run) in RUNS {
        let mut rig = Rig::new("hidden");
        rig.sandbox = Ok(bwrap());
        let omp = PathBuf::from(&rig.home).join(".omp");
        std::fs::create_dir_all(&omp).expect("data folder");
        let running = omp.join("engine-discovery-4317.json");
        let other = omp.join("lucid-egress.json");
        for file in [&running, &other] {
            std::fs::write(file, "{}").expect("file");
        }
        // An engine from before ADR-R014 publishes its file while the session attaches.
        let started = omp.join("engine-discovery-4318.json");
        rig.engine = Some((Env::new(), HEADLESS));
        rig.published = Some(started.clone());
        assert_eq!(run(&rig).0, 0, "{label}");
        let launch = rig.calls.borrow()[0].clone();
        let masked = |file: &PathBuf| {
            let file = file.to_string_lossy();
            launch
                .args
                .windows(3)
                .any(|w| w[0] == "--ro-bind" && w[1] == "/dev/null" && w[2] == file)
        };
        assert!(masked(&running), "{label}: {:?}", launch.args);
        assert_eq!(masked(&started), label == "lucid", "{label}");
        assert!(!masked(&other), "{label}");
    }
}

#[test]
fn a_link_or_a_folder_named_like_a_token_file_neither_blocks_a_start_nor_hides_a_file_of_the_repo()
{
    for (label, run) in RUNS {
        let mut rig = Rig::new("not-a-token-file");
        rig.sandbox = Ok(bwrap());
        let omp = PathBuf::from(&rig.home).join(".omp");
        let folder = omp.join("engine-discovery-8.json");
        std::fs::create_dir_all(&folder).expect("folder");
        let overlay = format!("{}/harness/omp/acp_config.yml", rig.repo);
        let link = omp.join("engine-discovery-9.json");
        std::os::unix::fs::symlink(&overlay, &link).expect("link");
        let (code, err) = run(&rig);
        assert_eq!(code, 0, "{label}: {err}");
        let launch = rig.calls.borrow()[0].clone();
        let covered = [overlay, text_of(&link), text_of(&folder)];
        let masked = launch.args.windows(3).any(|w| {
            (w[0] == "--ro-bind" && w[1] == "/dev/null" && covered.contains(&w[2]))
                || (w[0] == "--tmpfs" && covered.contains(&w[1]))
        });
        assert!(!masked, "{label}: {:?}", launch.args);
    }
}

#[test]
fn the_sandbox_gets_an_absolute_home_and_workspace_and_the_start_folder() {
    let mut rig = Rig::new("ctx");
    rig.sandbox = Ok(bwrap());
    let (code, _) = rig.run(|host, err| {
        run_acp(
            Isolate::No,
            env_with(&[("LUCID_WORKSPACE", "sub")]),
            host,
            err,
        )
    });
    assert_eq!(code, 0);
    let launch = rig.calls.borrow()[0].clone();
    let follows = |flag: &str, value: &str| {
        launch
            .args
            .windows(3)
            .any(|w| w[0] == flag && w[1] == value && w[2] == value)
    };
    assert!(follows("--bind-try", &rig.home), "{:?}", launch.args);
    assert!(follows("--bind", "/work/dir/sub"), "{:?}", launch.args);
    assert!(follows("--ro-bind", &launch.cwd), "{:?}", launch.args);
    let chdir = launch.args.iter().position(|a| a == "--chdir");
    assert_eq!(chdir.map(|i| &launch.args[i + 1]), Some(&launch.cwd));
}

#[test]
fn what_the_scanner_check_named_is_what_omp_gets() {
    for (_, run) in RUNS {
        let mut rig = Rig::new("probe-env");
        rig.names = vec![
            ("SCANNER_PYTHON", "/opt/lucid/python".to_owned()),
            ("LUCID_SCANNER_DIR", "/opt/lucid/scanner-sidecar".to_owned()),
        ];
        assert_eq!(run(&rig).0, 0);
        let (launch, _) = rig.call();
        let var = |name: &str| launch.env.get(name).map(String::as_str);
        assert_eq!(var("SCANNER_PYTHON"), Some("/opt/lucid/python"));
        assert_eq!(var("LUCID_SCANNER_DIR"), Some("/opt/lucid/scanner-sidecar"));
    }
}

#[test]
fn the_child_gets_the_map_without_bun_options() {
    for (_, run) in RUNS {
        let rig = Rig::new("bun-options");
        let _ = run(&rig);
        let passthru = Vec::new();
        let env = env_with(&[("BUN_OPTIONS", "--preload ./x.ts"), ("KEPT", "1")]);
        let _ = rig.run(|host, err| run_session(&passthru, env, host, err));
        for launch in rig.calls.borrow().iter() {
            assert!(!launch.env.contains_key("BUN_OPTIONS"));
        }
        let calls = rig.calls.borrow();
        let last = calls.last().expect("a start");
        assert_eq!(last.env.get("KEPT").map(String::as_str), Some("1"));
    }
}

#[test]
fn the_folders_of_the_programs_a_start_trusts_are_read_only_in_the_sandbox() {
    let mut rig = Rig::new("trusted");
    rig.sandbox = Ok(bwrap());
    // omp, the scanner's Python and the sidecar lie in the home folder, which the sandbox leaves writable.
    let home = PathBuf::from(&rig.home);
    let bin = home.join(".bun").join("bin");
    let venv = home.join("venv").join("bin");
    let sidecar = home.join("scanner-sidecar");
    for dir in [&bin, &venv, &sidecar] {
        std::fs::create_dir_all(dir).expect("folder");
    }
    let (omp, python) = (bin.join("omp"), venv.join("python"));
    std::fs::write(&omp, "").expect("omp");
    std::fs::write(&python, "").expect("python");
    let text = |p: &PathBuf| p.to_string_lossy().into_owned();
    rig.names = vec![
        ("SCANNER_PYTHON", text(&python)),
        ("LUCID_SCANNER_DIR", text(&sidecar)),
    ];
    let env = env_with(&[("LUCID_OMP_ONLY", &text(&omp))]);
    let (code, err) = rig.run(|host, err| run_acp(Isolate::No, env, host, err));
    assert_eq!(code, 0, "{err}");
    let args = rig.calls.borrow()[0].args.clone();
    let at = |flag: &str, value: &str| {
        args.windows(3)
            .position(|w| w[0] == flag && w[1] == value && w[2] == value)
    };
    let writable = at("--bind-try", &rig.home).expect("the home folder is mounted");
    for folder in [&bin, &venv, &sidecar] {
        let read_only = at("--ro-bind", &text(folder));
        assert!(
            read_only.is_some_and(|i| i > writable),
            "{} is read-only after the home folder: {args:?}",
            folder.display()
        );
    }
}

#[test]
fn trusted_folders_are_the_named_and_the_real_ones_and_never_the_home_folder() {
    let rig = Rig::new("folder-names");
    let real = rig.scratch.join("real");
    let links = rig.scratch.join("links");
    let sidecar_at = rig.scratch.join("sidecar-at");
    let sidecar = rig.scratch.join("sidecar");
    for dir in [&real, &links, &sidecar_at] {
        std::fs::create_dir_all(dir).expect("folder");
    }
    std::os::unix::fs::symlink(&sidecar_at, &sidecar).expect("link");
    std::fs::write(real.join("omp"), "").expect("omp");
    std::os::unix::fs::symlink(real.join("omp"), links.join("omp")).expect("link");
    let text = |p: PathBuf| p.to_string_lossy().into_owned();
    let real_dir = text(real.canonicalize().expect("real"));
    let home = text(rig.scratch.join("home"));
    std::fs::create_dir_all(&home).expect("home");
    let programs = [
        text(links.join("omp")),
        "relative/omp".to_owned(),
        format!("{home}/omp"),
        "/nonexistent/lucid-cli/omp".to_owned(),
    ];
    let programs: Vec<&str> = programs.iter().map(String::as_str).collect();
    let sidecar = text(sidecar);
    let sidecar_real = text(sidecar_at.canonicalize().expect("sidecar"));
    // All of them lie in the workspace.
    let workspace = text(rig.scratch.clone());
    assert_eq!(
        trusted_folders(&programs, Some(&sidecar), &home, &workspace),
        [text(links), real_dir, sidecar.clone(), sidecar_real],
        "a relative path and a missing folder name nothing, and the home folder stays writable"
    );
    assert_eq!(
        trusted_folders(&["/omp"], Some("/nonexistent/lucid-cli"), &home, &workspace),
        Vec::<String>::new()
    );
    // Outside the home folder and the workspace none of them is named.
    assert_eq!(
        trusted_folders(&programs, Some(&sidecar), &home, &home),
        Vec::<String>::new()
    );
}

#[test]
fn a_program_in_a_home_folder_reached_through_a_link_is_kept_by_the_name_given_and_the_real_one() {
    let rig = Rig::new("linked-home");
    let disk = rig.scratch.join("disk");
    std::fs::create_dir_all(disk.join("bin")).expect("folder");
    std::fs::write(disk.join("bin").join("omp"), "").expect("omp");
    let home = rig.scratch.join("u");
    std::os::unix::fs::symlink(&disk, &home).expect("link");
    let real = text_of(&disk.canonicalize().expect("disk").join("bin"));
    let named = text_of(&home.join("bin"));
    let home = text_of(&home);
    let kept = |omp: &str| trusted_folders(&[omp], None, &home, &home);
    assert_eq!(kept(&format!("{named}/omp")), [named, real.clone()]);
    assert_eq!(kept(&format!("{real}/omp")), [real]);
}

// ---- the session ----

#[test]
fn the_session_starts_the_gated_omp_with_the_users_arguments_last() {
    let rig = Rig::new("session");
    let (code, _) = rig.session(&[], &["--model", "haiku"]);
    assert_eq!(code, 0);
    let (launch, args) = rig.call();
    assert!(!args.contains(&"acp".to_owned()));
    assert_eq!(values(&args, "--trusted-extension")[0], gate());
    assert!(args.iter().any(|a| a.ends_with("mcp_result_gate.ts")));
    assert_eq!(values(&args, "--append-system-prompt"), [APPENDED_POLICY]);
    assert_eq!(last(&args, 2), ["--model", "haiku"]);
    expect_start(&launch, &args, "/work/dir");
    assert_eq!(
        *rig.order.borrow(),
        ["probe", "attach", "watch", "sandbox", "spawn"]
    );
}

#[test]
fn a_cwd_the_user_passes_is_taken_from_the_folder_the_user_is_in() {
    for passthru in [&["--cwd", "sub", "hi"][..], &["--cwd=sub", "hi"]] {
        let rig = Rig::new("user-cwd");
        assert_eq!(rig.session(&[], passthru).0, 0);
        let (_, args) = rig.call();
        assert_eq!(last(&args, 3), ["--cwd", "/work/dir/sub", "hi"]);
    }
}

#[test]
fn the_session_loads_the_look_with_the_gate_still_first() {
    let rig = Rig::new("theme");
    assert_eq!(rig.session(&[], &[]).0, 0);
    let (_, args) = rig.call();
    assert_eq!(values(&args, "--trusted-extension")[0], gate());
    assert!(convenience(&args).contains(&"lucid_theme_extension".to_owned()));
}

#[test]
fn the_session_takes_no_extension_of_the_user_and_says_so() {
    for (flag, named) in [
        (&["-e", "/mine.ts"][..], "-e"),
        (&["--extension=/mine.ts"], "--extension"),
        (&["--hook", "/mine.ts"], "--hook"),
        (&["--trusted-extension", "/mine.ts"], "--trusted-extension"),
    ] {
        let rig = Rig::new("foreign");
        let (code, err) = rig.session(&[], flag);
        assert_eq!(code, 2, "{flag:?}");
        assert_eq!(rig.started(), 0);
        assert_eq!(
            err,
            format!(
                "[lucid] LUCID loads only its own extensions, so it does not take {named}. In omp itself the option works as before.\n"
            )
        );
        assert_eq!(*rig.order.borrow(), ["probe"], "refused before the engine");
    }
    // After `--` the words are a prompt.
    let rig = Rig::new("foreign-prompt");
    assert_eq!(rig.session(&[], &["--", "-e"]).0, 0);
    assert_eq!(last(&rig.call().1, 2), ["--", "-e"]);
}

#[test]
fn settings_of_the_user_with_an_uncertain_end_of_the_options_exit_2_before_the_engine() {
    let mut rig = Rig::new("uncertain-settings");
    rig.engine = Some((Env::new(), HEADLESS));
    let (code, err) = rig.session(&[], &["--config", "/mine.yml", "--model"]);
    assert_eq!((code, rig.started()), (2, 0));
    assert_eq!(
        err,
        "[lucid] FAIL-CLOSED: LUCID's own settings have to be the last ones omp reads, and with --config among these arguments it cannot tell where they would go: where omp stops reading options is not certain. Put options that take a value before --config, and use `--` only right after a value.\n"
    );
    assert_eq!(*rig.order.borrow(), ["probe"]);
}

#[test]
fn the_session_refuses_without_lucids_settings_files() {
    let have = [
        "security_extension.ts",
        "cache_config.yml",
        "browser_approval.yml",
    ];
    for missing in ["cache_config.yml", "browser_approval.yml"] {
        let names: Vec<&str> = have.iter().copied().filter(|n| *n != missing).collect();
        let rig = Rig::new("overlay").with_repo(&names);
        let (code, err) = rig.session(&[], &[]);
        assert_eq!(code, 1);
        assert_eq!(
            err,
            format!(
                "[lucid] missing {}/harness/omp/{missing}; refusing to start without LUCID's settings overlays.\n",
                rig.repo
            )
        );
        assert_eq!(*rig.order.borrow(), ["probe"], "refused before the engine");
    }
}

#[test]
fn a_protecting_file_that_is_missing_refuses_and_leaves_the_engine() {
    // The gate and the settings are there; the session's other protecting extension is not.
    let mut rig = Rig::new("part-missing").with_repo(&[
        "security_extension.ts",
        "cache_config.yml",
        "browser_approval.yml",
        "session_config.yml",
    ]);
    rig.engine = Some((Env::new(), HEADLESS));
    let (code, err) = rig.session(&[], &[]);
    assert_eq!(code, 1);
    assert_eq!(rig.started(), 0);
    let refusal = err.lines().last().expect("a line");
    assert!(
        refusal.starts_with("[lucid] FAIL-CLOSED: LUCID did not start this session: "),
        "{err}"
    );
    assert_eq!(*rig.detached.borrow(), 1);
    for (label, (code, err)) in [
        ("lucid acp", rig.acp(Isolate::No)),
        ("lucid rpc", rig.rpc(&["--mode", "rpc"])),
    ] {
        assert_eq!(code, 1);
        assert!(
            err.starts_with(&format!(
                "[{label}] FAIL-CLOSED: LUCID did not start this session: "
            )),
            "{err}"
        );
    }
}

#[test]
fn welcome_on_the_welcome_loads_after_the_theme_with_the_quiet_settings() {
    let rig = Rig::new("welcome-on");
    assert_eq!(rig.session(&[], &[]).0, 0);
    let (_, args) = rig.call();
    let names = convenience(&args);
    assert_eq!(
        names[names.len() - 2..],
        ["lucid_theme_extension", "lucid_welcome_extension"]
    );
    let configs = values(&args, "--config");
    let cache = configs
        .iter()
        .position(|c| c.ends_with("cache_config.yml"))
        .expect("cache settings");
    let quiet = configs
        .iter()
        .position(|c| c.ends_with("lucid_cli.config.yml"))
        .expect("quiet settings");
    assert!(quiet > cache);
}

#[test]
fn welcome_off_no_welcome_and_no_quiet_settings_gate_still_first() {
    for off in ["off", "0", " FALSE "] {
        let rig = Rig::new("welcome-off");
        assert_eq!(rig.session(&[("LUCID_WELCOME", off)], &[]).0, 0);
        let (_, args) = rig.call();
        assert!(!convenience(&args).contains(&"lucid_welcome_extension".to_owned()));
        assert!(
            !values(&args, "--config")
                .iter()
                .any(|c| c.ends_with("lucid_cli.config.yml"))
        );
        assert_eq!(values(&args, "--trusted-extension")[0], gate());
    }
}

#[test]
fn the_session_is_unattended_unless_asked() {
    let off = ("LUCID_TUI_ENGINE", "0");
    let unattended = |env: &[(&str, &str)], passthru: &[&str]| {
        let rig = Rig::new("attended");
        assert_eq!(rig.session(env, passthru).0, 0);
        let (launch, args) = rig.call();
        (launch.env.get(UNATTENDED_ENV).cloned(), args)
    };
    assert_eq!(unattended(&[off], &["-p", "hi"]).0.as_deref(), Some("1"));
    let (value, args) = unattended(&[off], &["--attended", "-p", "hi"]);
    assert_eq!(value.as_deref(), Some("0"));
    assert!(!args.contains(&"--attended".to_owned()));
    assert_eq!(last(&args, 2), ["-p", "hi"]);
    let (value, _) = unattended(&[off, ("LUCID_ATTENDED", "1")], &["-p", "hi"]);
    assert_eq!(value.as_deref(), Some("0"));
    // A value that was inherited never opts in.
    let (value, _) = unattended(&[off, ("LUCID_WEB_UNATTENDED", "0")], &[]);
    assert_eq!(value.as_deref(), Some("1"));
}

#[test]
fn attended_and_no_engine_after_the_two_dashes_reach_omp_untouched() {
    let rig = Rig::new("dashes");
    let passthru = ["-p", "x", "--", "--attended", "--no-engine"];
    assert_eq!(rig.session(&[("LUCID_TUI_ENGINE", "0")], &passthru).0, 0);
    let (launch, args) = rig.call();
    assert_eq!(last(&args, 3), ["--", "--attended", "--no-engine"]);
    assert_eq!(
        launch.env.get(UNATTENDED_ENV).map(String::as_str),
        Some("1")
    );

    let rig = Rig::new("dashes-before");
    assert_eq!(rig.session(&[], &["--attended", "--", "--attended"]).0, 0);
    let (_, args) = rig.call();
    assert_eq!(args.iter().filter(|a| *a == "--attended").count(), 1);
}

// ---- the session with an engine (tui_attach.test.ts A5 and A7, what omp is handed) ----

const HEADLESS: EngineKind = EngineKind {
    window: false,
    creator: false,
    code_graph: false,
};

#[test]
fn the_lines_about_the_engine_are_said_only_by_a_start_that_is_decided() {
    const SAID: &str = "[lucid] engine unavailable (x); starting without engine-backed tools\n";
    const NOTICE: &str = "[lucid] engine is headless: browser and request_secret tools are off\n";
    let rig = |name: &str| {
        let mut rig = Rig::new(name);
        rig.said = SAID;
        rig.engine = Some((Env::new(), HEADLESS));
        rig
    };
    let silent = |err: &str| {
        assert!(!err.contains(SAID) && !err.contains(NOTICE), "{err}");
    };

    let started = rig("lines-started");
    let (code, err) = started.session(&[], &[]);
    let line = sandbox_disclosure(host_platform());
    assert_eq!((code, err), (0, format!("{SAID}{NOTICE}[lucid] {line}\n")));
    let mut contained = rig("lines-contained");
    contained.sandbox = Ok(bwrap());
    contained.proxy = Some(SandboxProxy {
        http_proxy_url: "http://127.0.0.1:4321".to_owned(),
        resolv_conf_path: None,
    });
    assert_eq!(contained.session(&[], &[]), (0, format!("{SAID}{NOTICE}")));

    // The sandbox refuses.
    let mut refused = rig("lines-refused");
    refused.sandbox = Err(REFUSED.to_owned());
    let (code, err) = refused.session(&[], &[]);
    assert_eq!((code, refused.started()), (1, 0));
    silent(&err);
    // The start folder cannot be made.
    let no_folder = rig("lines-no-folder");
    std::fs::write(no_folder.scratch.join("data"), "").expect("a file where the folder goes");
    let (code, err) = no_folder.session(&[], &[]);
    assert_eq!((code, no_folder.started()), (1, 0));
    silent(&err);
    // A protecting part is missing.
    let part = rig("lines-part").with_repo(&[
        "security_extension.ts",
        "cache_config.yml",
        "browser_approval.yml",
        "session_config.yml",
    ]);
    let (code, err) = part.session(&[], &[]);
    assert_eq!((code, part.started()), (1, 0));
    silent(&err);
}

#[test]
fn no_engine_keeps_the_argv_and_the_environment() {
    for (env, passthru) in [
        (&[("LUCID_TUI_ENGINE", "0")][..], &["-p", "hi"][..]),
        (&[], &["--no-engine", "-p", "hi"]),
    ] {
        let mut rig = Rig::new("engine-off");
        rig.engine = Some((Env::new(), HEADLESS));
        let mut with = env.to_vec();
        with.push(("LUCID_ENGINE_URL", "http://127.0.0.1:1/?t=secret"));
        assert_eq!(rig.session(&with, passthru).0, 0);
        let (launch, args) = rig.call();
        assert!(!rig.order.borrow().contains(&"attach"));
        assert!(!args.contains(&"--no-engine".to_owned()));
        assert_eq!(values(&args, "--append-system-prompt"), [APPENDED_POLICY]);
        // Nothing is taken out of the environment of a session that has no engine of its own.
        assert_eq!(
            launch.env.get("LUCID_ENGINE_URL").map(String::as_str),
            Some("http://127.0.0.1:1/?t=secret")
        );
    }
}

#[test]
fn an_attached_session_gets_the_engines_variables_and_none_it_inherited() {
    let mut rig = Rig::new("attached");
    let given = Env::from([
        ("LUCID_INTERJECT_TARGET".to_owned(), "cli-1a2b".to_owned()),
        (
            MASTER_ENGINE_ENV[0].to_owned(),
            "from the engine".to_owned(),
        ),
    ]);
    rig.engine = Some((given, HEADLESS));
    let inherited: Vec<(&str, &str)> = MASTER_ENGINE_ENV
        .iter()
        .map(|name| (*name, "inherited"))
        .chain([("KEPT", "yes")])
        .collect();
    let (code, err) = rig.session(&inherited, &["-p", "hi"]);
    assert_eq!(code, 0);
    let (launch, args) = rig.call();
    assert!(
        err.starts_with("[lucid] engine is headless: browser and request_secret tools are off\n"),
        "{err}"
    );
    assert_eq!(
        values(&args, "--append-system-prompt"),
        [MASTER_APPENDED_POLICY]
    );
    let expected = cli_master_session(HEADLESS).session.convenience;
    assert_eq!(convenience(&args)[..expected.len()], expected);
    assert_eq!(launch.env.get("KEPT").map(String::as_str), Some("yes"));
    assert_eq!(
        launch.env.get("LUCID_INTERJECT_TARGET").map(String::as_str),
        Some("cli-1a2b")
    );
    assert_eq!(
        launch.env.get(MASTER_ENGINE_ENV[0]).map(String::as_str),
        Some("from the engine")
    );
    for name in &MASTER_ENGINE_ENV[1..] {
        assert!(!launch.env.contains_key(*name), "{name} was inherited");
    }
    assert_eq!(
        launch.env.get(UNATTENDED_ENV).map(String::as_str),
        Some("1")
    );
    assert_eq!(
        *rig.detached.borrow(),
        1,
        "it leaves the engine once omp ended"
    );
    assert_eq!(
        *rig.order.borrow(),
        ["probe", "attach", "watch", "sandbox", "spawn"]
    );
}

#[test]
fn an_attached_session_the_engine_gives_no_address_keeps_none_it_inherited() {
    let mut rig = Rig::new("attached-none");
    rig.engine = Some((Env::new(), HEADLESS));
    let inherited: Vec<(&str, &str)> = MASTER_ENGINE_ENV
        .iter()
        .map(|name| (*name, "inherited"))
        .collect();
    assert_eq!(rig.session(&inherited, &[]).0, 0);
    let (launch, _) = rig.call();
    for name in MASTER_ENGINE_ENV {
        assert!(!launch.env.contains_key(name), "{name} was inherited");
    }
}

#[test]
fn only_folders_inside_the_home_folder_or_the_workspace_are_made_read_only() {
    let mut rig = Rig::new("folders");
    rig.sandbox = Ok(bwrap());
    let made = |rel: &str| {
        let dir = rig.scratch.join(rel);
        std::fs::create_dir_all(&dir).expect("folder");
        dir
    };
    let (inside, outside) = (made("home/tools"), made("elsewhere/bin"));
    // A link in the home folder that leads out of it.
    let link = made("home").join("link");
    std::os::unix::fs::symlink(&outside, &link).expect("link");
    for (python, bun) in [
        (outside.join("python"), outside.join("nope")),
        (link.join("python"), inside.join("nope")),
        (inside.join("python"), link.join("nope")),
    ] {
        rig.calls.borrow_mut().clear();
        rig.names = vec![("SCANNER_PYTHON", text_of(&python))];
        let (code, err) = rig.session(&[("LUCID_BUN_BIN", &text_of(&bun))], &[]);
        assert_eq!(code, 0, "{err}");
        let launch = rig.calls.borrow()[0].clone();
        for folder in [&outside, &link] {
            assert!(!launch.args.contains(&text_of(folder)), "{:?}", launch.args);
        }
        let read_only = launch
            .args
            .windows(2)
            .any(|w| w[0] == "--ro-bind" && w[1] == text_of(&inside));
        let named = python.starts_with(&inside) || bun.starts_with(&inside);
        assert_eq!(read_only, named, "{:?}", launch.args);
    }
}

#[test]
fn an_attach_that_refuses_ends_the_session_before_anything_of_the_start() {
    let mut rig = Rig::new("attach-refused");
    let why = "[lucid] the session does not start: why, or start with --no-engine";
    rig.refusal = Some(why);
    let (code, err) = rig.session(&[], &["-p", "hi"]);
    assert_eq!((code, err), (1, format!("{why}\n")));
    assert_eq!(*rig.order.borrow(), ["probe", "attach"]);
}

#[test]
fn a_signal_before_omp_exists_leaves_the_engine_and_exits_130_143_or_129() {
    for (caught, code) in [(Caught::Int, 130), (Caught::Term, 143), (Caught::Hup, 129)] {
        let mut rig = Rig::new("early-signal");
        rig.engine = Some((Env::new(), HEADLESS));
        rig.ended = Ok(Ended::Before(caught));
        assert_eq!(rig.session(&[], &[]).0, code);
        assert_eq!(*rig.detached.borrow(), 1);
    }
}

#[test]
fn an_engine_that_is_not_there_starts_the_plain_session() {
    let rig = Rig::new("no-engine-found");
    let (code, _) = rig.session(&[("LUCID_ENGINE_URL", "kept")], &[]);
    assert_eq!(code, 0);
    let (launch, args) = rig.call();
    assert_eq!(values(&args, "--append-system-prompt"), [APPENDED_POLICY]);
    assert_eq!(
        launch.env.get("LUCID_ENGINE_URL").map(String::as_str),
        Some("kept")
    );
}
