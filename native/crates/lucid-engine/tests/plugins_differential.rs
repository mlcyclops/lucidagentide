// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure parts of the plugin runtime against the TypeScript modules themselves (`desktop/plugins/*.ts`), run
//! on bun: ports, policy, web paths, the run-again record, the launch selection, and the MCP entry with its
//! environment. Bun needs no installed packages: the two modules of `runtime.ts` that do are stood in for.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use lucid_engine::plugins::intent::{
    Autostart, autostart_plugins, clear_run_intent, is_dev_version, read_run_intent_version,
    read_run_intents, set_run_intent,
};
use lucid_engine::plugins::ports::{plugin_origin, preferred_port};
use lucid_engine::plugins::runtime::{PluginRuntime, RuntimeDeps, node_args};
use lucid_engine::plugins::web::{resolve_web_file, web_csp};
use lucid_skills::plugins::installed::read_installed;
use lucid_skills::plugins::manifest::Csp;
use serde_json::{Value, json};

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");

const SCRIPT: &str = r#"
const fs = require("node:fs"), path = require("node:path");
Bun.plugin({ name: "stand-ins", setup(b) {
  b.onLoad({ filter: /desktop[\\/]security_log\.ts$/ }, () => ({ loader: "ts", contents: "export function recordBlock() {}" }));
  b.onLoad({ filter: /desktop[\\/]plugins[\\/]install\.ts$/ }, () => ({ loader: "ts", contents: "export function uninstallBesideRust() {}\nexport function uninstallPlugin() {}\nexport function logPluginAttempt() {}" }));
} });
const desktop = process.env.REPO + "/desktop/";
const runtime = await import(desktop + "plugins/runtime.ts");
const intent = await import(desktop + "plugins/intent.ts");
const ports = await import(desktop + "plugins/ports.ts");
const { isDevVersion } = await import(desktop + "release_cleanup.ts");
const input = JSON.parse(fs.readFileSync(process.env.INPUT, "utf8"));
const out = {};
out.ports = input.ids.map(runtime.preferredPort);
out.csp = input.csp.map((csp) => runtime.webCsp({ csp }));
out.web = input.paths.map((p) => {
  const file = runtime.resolveWebFile(input.webRoot, "index.html", p);
  return file === null ? null : path.relative(input.webRoot, file).replaceAll("\\", "/");
});
out.dev = input.versions.map(isDevVersion);
out.origin = input.urls.map(ports.pluginOrigin);
out.args = input.exes.map((exe) => runtime.nodeArgs(exe, ["main.js", "x"]));
const listed = intent.readRunIntents(input.rustIntents);
out.intents = { listed, versions: listed.map((id) => intent.readRunIntentVersion(id, input.rustIntents)) };
for (const [id, version] of input.records) intent.setRunIntent(id, input.tsIntents, version);
out.mcp = input.mcp.map(({ dir, id, node, appVersion }) => {
  const manifest = JSON.parse(fs.readFileSync(path.join(dir, "lucid-plugin.json"), "utf8"));
  const rt = new runtime.PluginRuntime({ nodeExe: () => node, agentBin: () => "/made-up/omp", onMcpChange() {}, appVersion });
  return rt.mcpServerFor({ manifest, dir }, 47123);
});
out.autostart = [];
for (const s of input.autostart) {
  const lines = [], forgotten = [], waits = [];
  let intents = [...s.intents];
  const results = structuredClone(s.results);
  const outcomes = await intent.autostartPlugins({
    intents: () => [...intents], installed: (id) => !s.missing.includes(id), appVersion: s.appVersion,
    writtenBy: (id) => s.writtenBy[id] ?? null, integrityProblem: (id) => s.problems[id] ?? null,
    start: async (id) => { const error = results[id]?.shift(); return error ? { ok: false, error } : { ok: true }; },
    forget: (id) => { forgotten.push(id); intents = intents.filter((x) => x !== id); },
    sleep: async (ms) => { waits.push(ms); intents = intents.filter((x) => !s.stoppedMeanwhile.includes(x)); },
    log: (l) => lines.push(l),
  });
  out.autostart.push({ outcomes, lines, forgotten, waits });
}
fs.writeFileSync(process.env.OUTPUT, JSON.stringify(out));
"#;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
    std::fs::write(path, text).expect("written");
}

/// A scripted launch: what the ledger says, and what each start answers.
struct Script {
    case: Value,
    intents: Mutex<Vec<String>>,
    results: Mutex<HashMap<String, VecDeque<String>>>,
    lines: Mutex<Vec<String>>,
    forgotten: Mutex<Vec<String>>,
    waits: Mutex<Vec<u64>>,
}

/// `v` with the files of the flags that name one spelled long: this engine names its start folder as the system does,
/// TypeScript as it was named, which on Windows may be a short name (`RUNNER~1`).
fn long_names(v: &Value) -> Value {
    match v {
        Value::String(s) => ["--config=", "--tsconfig-override="]
            .iter()
            .find_map(|flag| {
                let real = std::fs::canonicalize(s.strip_prefix(flag)?).ok()?;
                Some(Value::String(format!("{flag}{}", real.display())))
            })
            .unwrap_or_else(|| v.clone()),
        Value::Array(a) => a.iter().map(long_names).collect(),
        Value::Object(m) => {
            Value::Object(m.iter().map(|(k, v)| (k.clone(), long_names(v))).collect())
        }
        other => other.clone(),
    }
}

fn strings(value: &Value) -> Vec<String> {
    let list = value.as_array().expect("a list");
    list.iter()
        .map(|v| v.as_str().expect("text").to_owned())
        .collect()
}

impl Script {
    fn new(case: &Value) -> Self {
        let results = case["results"].as_object().expect("results");
        Self {
            case: case.clone(),
            intents: Mutex::new(strings(&case["intents"])),
            results: Mutex::new(
                results
                    .iter()
                    .map(|(id, r)| (id.clone(), strings(r).into()))
                    .collect(),
            ),
            lines: Mutex::default(),
            forgotten: Mutex::default(),
            waits: Mutex::default(),
        }
    }
}

impl Autostart for Script {
    fn intents(&self) -> Vec<String> {
        self.intents.lock().expect("intents").clone()
    }
    fn installed(&self, id: &str) -> bool {
        !strings(&self.case["missing"]).iter().any(|m| m == id)
    }
    fn app_version(&self) -> &str {
        self.case["appVersion"].as_str().expect("a version")
    }
    fn written_by(&self, id: &str) -> Option<String> {
        self.case["writtenBy"][id].as_str().map(str::to_owned)
    }
    fn integrity_problem(&self, id: &str) -> impl Future<Output = Option<String>> + Send {
        std::future::ready(self.case["problems"][id].as_str().map(str::to_owned))
    }
    fn start(&self, id: &str) -> impl Future<Output = Result<(), String>> + Send {
        let mut results = self.results.lock().expect("results");
        let next = results.get_mut(id).and_then(VecDeque::pop_front);
        std::future::ready(match next.filter(|e| !e.is_empty()) {
            Some(error) => Err(error),
            None => Ok(()),
        })
    }
    fn forget(&self, id: &str) {
        self.forgotten
            .lock()
            .expect("forgotten")
            .push(id.to_owned());
        self.intents.lock().expect("intents").retain(|x| x != id);
    }
    fn sleep(&self, wait: Duration) -> impl Future<Output = ()> + Send {
        let ms = u64::try_from(wait.as_millis()).expect("short");
        self.waits.lock().expect("waits").push(ms);
        let stopped = strings(&self.case["stoppedMeanwhile"]);
        self.intents
            .lock()
            .expect("intents")
            .retain(|x| !stopped.contains(x));
        std::future::ready(())
    }
    fn log(&self, line: &str) {
        self.lines.lock().expect("lines").push(line.to_owned());
    }
}

#[tokio::test]
#[expect(clippy::too_many_lines, reason = "one run of bun answers every case")]
async fn the_rust_parts_answer_as_the_typescript_ones() {
    let dir = Dir(std::env::temp_dir().join(format!("lucid-plugins-diff-{}", std::process::id())));
    let base = &dir.0;
    let _ = std::fs::remove_dir_all(base);
    let home = base.join("home");
    std::fs::create_dir_all(&home).expect("home");

    // A package with a web root, and the things a request may name.
    let package = base.join("package");
    let web_root = package.join("site");
    for file in [
        "index.html",
        "app.js",
        "sub/index.html",
        "sub/page.html",
        "a b.txt",
        "\u{20ac}.txt",
        ".hidden",
        "dir.d/x",
        "plain/x.css",
        ".well-known/x",
    ] {
        write(&web_root.join(file), "x");
    }
    write(&package.join("secret"), "x");
    let paths = [
        "/",
        "",
        "/index.html",
        "/app.js",
        "//app.js",
        "/app.js/",
        "/%41pp.js",
        "/sub/",
        "/sub",
        "/sub/page",
        "/sub/page.html",
        "/sub//page.html",
        "/sub/..",
        "/..",
        "/nope",
        "/nope.js",
        "/%2e%2e/secret",
        "/..%2fsecret",
        "/../secret",
        "/a%20b.txt",
        "/a b.txt",
        "/%",
        "/%4",
        "/%zz",
        "/%e2%82%ac.txt",
        "/%80",
        "/%c0%af",
        "/%ed%a0%80",
        "/%f4%90%80%80",
        "/.hidden",
        "/dir.d",
        "/dir.d/x",
        "/plain",
        "/plain/",
        "/.well-known/x",
        "/con",
        "/x.",
        "/a\\b",
        "/a%5cb",
        "/a:b",
        "/%00",
        "/%23",
        "/%2f%2fapp.js",
        "/APP.JS/..x",
    ];
    let ids = ["a", "remote-spokes", "herd", "fixture-server", "x-1", "0"];
    let csp = json!([
        {},
        { "img-src": ["https://a.example"] },
        { "img-src": ["https://a.example", "https://b.example:8443"], "media-src": ["https://m.example"],
          "connect-src": ["https://c.example"] },
    ]);
    let versions = [
        "2.8.4",
        "2.8.4-dev",
        "2.8.4-dev.3",
        "2.8.4-developer",
        "2.8.4-beta.1",
        "2.8.4-Dev",
        "2.8-dev",
        "v2.8.4-dev",
        "2.8.4-dev_1",
        "",
        "2.8.4.1-dev",
        "2.8.4-dev-1",
    ];
    let urls = [
        "http://localhost:47100/",
        "http://127.0.0.1:47899/x?y",
        "http://localhost:47900/",
        "http://localhost:47099/",
        "https://localhost:47100/",
        "http://example.com:47100/",
        "http://localhost/",
        "not a url",
        "http://LOCALHOST:47123/",
    ];
    let exes = [
        "/opt/lucid/bun",
        "/r/bun-linux-x64",
        "C:/lucid/bun.exe",
        "/x/BUN",
        "/x/bunny",
        "/opt/lucid/lucidagentide-desktop",
        "/usr/bin/node",
        "/x/xbun",
    ];

    let rust_intents = base.join("rust-intents");
    let ts_intents = base.join("ts-intents");
    let records = [
        ("zeta", "2.8.4"),
        ("alpha", "2.8.4-dev.1"),
        ("Bad Id", "1"),
        ("../up", "1"),
    ];
    for (id, version) in records {
        set_run_intent(id, &rust_intents, version);
    }
    write(
        &rust_intents.join("old-record"),
        "2027-01-01T00:00:00.000Z\n",
    );
    write(&rust_intents.join(".DS_Store"), "x");

    // One installed package with an MCP server, and one whose command is its own file.
    let plugins = base.join("data/plugins");
    for (id, command) in [("mcp-node", "node"), ("mcp-own", "bin/tool")] {
        let version = plugins.join(id).join("0.1.0");
        let sha = "0".repeat(64);
        let manifest = json!({
            "schema": 1, "id": id, "name": "n", "version": "0.1.0", "publisher": "p", "license": "MIT",
            "tier": "free", "section": "civilian", "kind": "server",
            "entry": { "main": "app/s.js", "healthPath": "/h" },
            "mcp": { "command": command, "args": ["app/mcp.js", "--x", "not/listed", "../app/s.js"] },
            "files": { "LICENSE": sha, "app/s.js": sha, "app/mcp.js": sha, "bin/tool": sha },
        });
        write(&version.join("lucid-plugin.json"), &manifest.to_string());
        let pointer = json!({ "id": id, "version": "0.1.0" });
        write(&plugins.join(id).join("current.json"), &pointer.to_string());
    }

    let text = |p: &Path| p.to_string_lossy().into_owned();
    let mut env: HashMap<String, String> = [
        "PATH",
        "Path",
        "PATHEXT",
        "SystemRoot",
        "SYSTEMROOT",
        "windir",
        "SystemDrive",
        "COMSPEC",
        "TEMP",
        "TMP",
        "TMPDIR",
    ]
    .iter()
    .filter_map(|k| Some(((*k).to_owned(), std::env::var(k).ok()?)))
    .collect();
    for (name, value) in [
        ("HOME", text(&home)),
        ("USERPROFILE", text(&home)),
        ("LUCID_DATA_ROOT", text(&base.join("data"))),
        ("LANG", "en_US.UTF-8".to_owned()),
        ("XDG_DATA_HOME", text(&base.join("xdg"))),
        ("OPENAI_API_KEY", "made-up-for-this-test".to_owned()),
        ("LUCID_LICENSE_DEV", "1".to_owned()),
        ("LUCID_LICENSE_DEV_PUB", "made-up-public-key".to_owned()),
    ] {
        env.insert(name.to_owned(), value);
    }

    let mut mcp = Vec::new();
    for id in ["mcp-node", "mcp-own"] {
        for node in ["/made-up/bun", "/made-up/electron"] {
            for app_version in ["2.8.4", "2.8.4-dev.1"] {
                let installed = read_installed(&plugins, id).expect("installed");
                mcp.push(json!({ "id": id, "dir": text(&installed.dir), "node": node,
                    "appVersion": app_version }));
            }
        }
    }

    let autostart = json!([
        { "appVersion": "2.8.4", "intents": ["a", "b", "c", "d", "e", "f"], "missing": ["b"],
          "writtenBy": { "a": "2.8.4", "c": "2.8.4-dev", "e": "2.8.3", "f": "2.8.4" },
          "problems": { "e": "app/s.js does not match" },
          "results": { "a": ["no port", ""], "f": ["x", "y", "z"] }, "stoppedMeanwhile": [] },
        { "appVersion": "2.8.4-dev.2", "intents": ["a", "c", "d"], "missing": [],
          "writtenBy": { "c": "2.8.4-dev" }, "problems": {},
          "results": { "a": ["x", "x", "x"], "c": ["y"] }, "stoppedMeanwhile": ["a"] },
        { "appVersion": "2.8.4", "intents": [], "missing": [], "writtenBy": {}, "problems": {},
          "results": {}, "stoppedMeanwhile": [] },
    ]);

    let input = json!({
        "ids": ids, "csp": csp, "webRoot": text(&web_root), "paths": paths.as_slice(), "versions": versions,
        "urls": urls, "exes": exes, "rustIntents": text(&rust_intents), "tsIntents": text(&ts_intents),
        "records": records, "mcp": mcp, "autostart": autostart,
    });
    let input_path = base.join("input.json");
    let output_path = base.join("output.json");
    write(&input_path, &input.to_string());
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let ran = Command::new(bun)
        .args(["--no-env-file", "--no-install", "-e", SCRIPT])
        .current_dir(base)
        .env_clear()
        .envs(&env)
        .env("REPO", REPO)
        .env("INPUT", &input_path)
        .env("OUTPUT", &output_path)
        .output()
        .expect("bun runs");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let ts: Value = serde_json::from_str(&std::fs::read_to_string(&output_path).expect("written"))
        .expect("JSON");

    assert_eq!(json!(ids.map(preferred_port)), ts["ports"]);

    let origins = |v: &Value| if v.is_null() { Vec::new() } else { strings(v) };
    let policies: Vec<String> = csp
        .as_array()
        .expect("a list")
        .iter()
        .map(|c| {
            web_csp(&Csp {
                img_src: origins(&c["img-src"]),
                media_src: origins(&c["media-src"]),
                connect_src: origins(&c["connect-src"]),
            })
        })
        .collect();
    assert_eq!(json!(policies), ts["csp"]);

    for (path, theirs) in paths.iter().zip(ts["web"].as_array().expect("a list")) {
        // The same file, not the same spelling: where case does not tell two names apart, TypeScript answers with the
        // name as it was asked for and this engine with the file's own.
        let theirs = theirs
            .as_str()
            .map(|name| std::fs::canonicalize(web_root.join(name)).expect("TypeScript's file"));
        let ours = resolve_web_file(&package, &web_root, "index.html", path);
        assert_eq!(ours, theirs, "{path:?}");
    }

    assert_eq!(json!(versions.map(is_dev_version)), ts["dev"]);
    assert_eq!(json!(urls.map(plugin_origin)), ts["origin"]);

    for (exe, theirs) in exes.iter().zip(ts["args"].as_array().expect("a list")) {
        let args = vec!["main.js".to_owned(), "x".to_owned()];
        let ours = node_args(Path::new(exe), args, &env, &home).expect("a start folder");
        assert_eq!(long_names(&json!(ours)), long_names(theirs), "{exe}");
    }

    // Each side reads what the other wrote.
    let listed = read_run_intents(&rust_intents);
    let found: Vec<Option<String>> = listed
        .iter()
        .map(|id| read_run_intent_version(id, &rust_intents))
        .collect();
    assert_eq!(
        json!({ "listed": listed, "versions": found }),
        ts["intents"]
    );
    assert_eq!(read_run_intents(&ts_intents), ["alpha", "zeta"]);
    assert_eq!(
        read_run_intent_version("alpha", &ts_intents).as_deref(),
        Some("2.8.4-dev.1")
    );
    let shape = |dir: &Path| {
        let text = std::fs::read_to_string(dir.join("zeta")).expect("a record");
        let digits: String = text
            .chars()
            .map(|c| if c.is_ascii_digit() { '0' } else { c })
            .collect();
        digits
    };
    assert_eq!(shape(&rust_intents), shape(&ts_intents));
    clear_run_intent("zeta", &ts_intents);
    clear_run_intent("zeta", &ts_intents);
    assert_eq!(read_run_intents(&ts_intents), ["alpha"]);

    for (case, theirs) in mcp.iter().zip(ts["mcp"].as_array().expect("a list")) {
        let node = PathBuf::from(case["node"].as_str().expect("node"));
        let mut deps = RuntimeDeps::new(env.clone(), home.clone(), base.join("desktop"));
        deps.node_exe = Box::new(move || Some(node.clone()));
        deps.agent_bin = Box::new(|| "/made-up/omp".into());
        deps.app_version = case["appVersion"].as_str().expect("a version").into();
        let installed = read_installed(&plugins, case["id"].as_str().expect("id")).expect("there");
        let server = PluginRuntime::new(deps)
            .mcp_server_for(&installed, 47123)
            .expect("a server");
        let variables: Vec<Value> = server
            .env
            .iter()
            .map(|e| json!({ "name": e.name, "value": e.value }))
            .collect();
        let ours = json!({ "name": server.name, "command": server.command, "args": server.args,
            "env": variables });
        assert_eq!(long_names(&ours), long_names(theirs), "{case}");
    }

    let cases = autostart.as_array().expect("a list");
    for (case, theirs) in cases
        .iter()
        .zip(ts["autostart"].as_array().expect("a list"))
    {
        let script = Script::new(case);
        let delays = [Duration::from_secs(5), Duration::from_secs(20)];
        let outcomes = autostart_plugins(&script, &delays).await;
        let ours = json!({
            "outcomes": outcomes,
            "lines": *script.lines.lock().expect("lines"),
            "forgotten": *script.forgotten.lock().expect("forgotten"),
            "waits": *script.waits.lock().expect("waits"),
        });
        // The TypeScript leaves a hole in its outcomes for a plugin it did not try.
        let mut theirs = theirs.clone();
        theirs["outcomes"]
            .as_array_mut()
            .expect("outcomes")
            .retain(|o| !o.is_null());
        assert_eq!(ours, theirs, "{case}");
    }
}
