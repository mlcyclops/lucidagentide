// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The search, the note, the memory's keys and the YAML beside `harness/launcher/left_out.ts` run by bun, on one made-up
//! tree.

use std::process::Command;

use super::*;

const SCRIPT: &str = r#"
const { findLeftOut, leftOutNote, LeftOutMemory } = await import(process.env.REPO + "/harness/launcher/left_out.ts");
const { readFileSync } = await import("node:fs");
const inputs = JSON.parse(await Bun.stdin.text());
const items = await findLeftOut(process.env.WS, process.env.AGENT, 60000);
const memory = new LeftOutMemory(process.env.DATA);
const first = await memory.isNew(items);
await memory.told(items.slice(0, 1));
await memory.told(items);
const yaml = inputs.yaml.map((text) => {
  try {
    const doc = Bun.YAML.parse(text);
    const list = doc && typeof doc === "object" && !Array.isArray(doc) ? doc.extensions : null;
    return Array.isArray(list) ? list.filter((x) => typeof x === "string" && x !== "") : [];
  } catch { return []; }
});
const hashes = inputs.hashed.map((s) => Bun.hash(s).toString(36));
console.log(JSON.stringify({ items, note: leftOutNote(items), one: leftOutNote(items.slice(0, 1)), first, kept: readFileSync(process.env.DATA + "/lucid-left-out.json", "utf8"), yaml, hashes }));
"#;

const YAML: &[&str] = &[
    "",
    "just text",
    "- extensions",
    "extensions: x",
    "extensions: [a, b]",
    "extensions:\n  - a\n  - 'b'\n  - \"c\"\nother: 1\n",
    "extensions: [1, true, null, \"\", ~, yes, 0x1, 1.5, '1', !!str 2, .inf, -3, Null, FALSE]",
    "extensions: [NULL, .NaN, .NAN, -.Inf, +.inf, 0o7, +5, 1e3, -0x1, on, off, y, n, 1_000, 012, 2026-01-01, nan, inf, .5, 5., +, -, 0x, TrUe, nULL, =]",
    "a:\n  extensions: [no]\n",
    "a: {extensions: [no]}\nextensions: [yes]\n",
    "extensions: [[nested], {k: v}, c]",
    "extensions: [a]\nextensions: [b]\n",
    "extensions: [a]\nextensions: 7\n",
    "a: &x [p, q]\nextensions: *x\n",
    "n: &n p\nextensions: [*n, *n]\n",
    "b: &e extensions\n*e : [k]\n",
    "d: &d {extensions: [m]}\n<<: *d\n",
    "d: &d {extensions: [m]}\n<<: *d\nextensions: [own]\n",
    "---\nextensions: [a]\n---\nextensions: [b]\n",
    "extensions: [a]\nb: [unclosed",
    "extensions: |\n  text\n",
    "extensions:\n  - |\n    block\n  - >-\n    folded\n",
    // Nine levels of ten aliases each: read as events this stays small.
    "a: &a [x,x,x,x,x,x,x,x,x,x]\nb: &b [*a,*a,*a,*a,*a,*a,*a,*a,*a,*a]\nc: &c [*b,*b,*b,*b,*b,*b,*b,*b,*b,*b]\nd: &d [*c,*c,*c,*c,*c,*c,*c,*c,*c,*c]\nextensions: [e]\n",
];

fn put(root: &Path, file: &str, text: &str) {
    let file = root.join(file);
    fs::create_dir_all(file.parent().expect("a parent")).expect("a folder");
    fs::write(file, text).expect("written");
}

/// A made-up home folder with a workspace in it, under `root`.
fn made_up_tree(root: &Path) {
    let ws = root.join("home/ws");
    for file in [
        "home/.omp/agent/extensions/a.ts",
        "home/.omp/agent/extensions/b.d.ts",
        "home/.omp/agent/extensions/c.txt",
        "home/.omp/agent/extensions/.hidden.ts",
        "home/.omp/agent/extensions/folder.js/index.js",
        "home/.omp/agent/extensions/pkg/package.json",
        "home/.omp/agent/extensions/empty/readme",
        "home/.omp/agent/hooks/pre/h.js",
        "home/.omp/agent/hooks/post/i.ts",
        "home/.omp/agent/tools/t.mjs",
        "home/.omp/agent/tools/u.cjs",
        "home/.omp/agent/tools/v/index.ts",
        "home/.omp/agent/commands/w/index.cjs",
        "home/ws/.omp/extensions/x\u{200b}y.ts",
        "home/ws/.omp/extensions/z\u{e000}.ts",
        "home/ws/.omp/extensions/z\u{10000}.ts",
        "home/.claude/tools/k.ts",
        "home/ws/.claude/tools/l.js",
        "home/ws/market/hooks/pre/m.ts",
        "home/ws/market/tools/n.ts",
    ] {
        put(root, file, "");
    }
    put(
        root,
        "home/.omp/agent/config.yml",
        "extensions:\n  - ~/mine.ts\n  - rel/../other.ts\n  - /abs/one.ts\n  - ~/.omp/agent/extensions/a.ts\n",
    );
    for (file, text) in [
        (
            "package.json",
            r#"{"dependencies":{"one":"1","two":"1","off":"1","bare":"1"}}"#,
        ),
        (
            "omp-plugins.lock.json",
            r#"{"plugins":{"off":{"enabled":false},"three":{"enabled":true}}}"#,
        ),
        ("node_modules/one/package.json", r#"{"omp":{}}"#),
        ("node_modules/two/package.json", r#"{"pi":1}"#),
        ("node_modules/off/package.json", r#"{"omp":{}}"#),
        ("node_modules/bare/package.json", r#"{"omp":""}"#),
        ("node_modules/three/package.json", r#"{"omp":true}"#),
    ] {
        put(root, &format!("home/.omp/plugins/{file}"), text);
    }
    let market = ws.join("market");
    let listed = json!({ "plugins": { "p": [{ "installPath": market }, { "installPath": "relative" }, {}], "q": 1 } });
    put(
        root,
        "home/ws/.omp/plugins/installed_plugins.json",
        &listed.to_string(),
    );
}

/// What the TypeScript says of the tree, with the YAML and the hashes it was asked about.
fn engine(root: &Path, inputs: &Value) -> Value {
    let (home, ws, agent) = (
        root.join("home"),
        root.join("home/ws"),
        root.join("home/.omp/agent"),
    );
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let mut child = Command::new(bun)
        .args(["-e", SCRIPT])
        .env("REPO", concat!(env!("CARGO_MANIFEST_DIR"), "/../../.."))
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("WS", &ws)
        .env("AGENT", &agent)
        .env("DATA", root.join("theirs"))
        .env_remove("LUCID_ENGINE_OWNERS")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("bun runs");
    let inputs = inputs.to_string();
    std::io::Write::write_all(
        &mut child.stdin.take().expect("its input"),
        inputs.as_bytes(),
    )
    .expect("sent");
    let out = child.wait_with_output().expect("bun ends");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("JSON")
}

#[test]
fn a_file_of_many_aliases_is_read_at_once() {
    let many = 40_000;
    let text = format!(
        "a: &a\n{}b:\n{}extensions: *a\n",
        "- x\n".repeat(many),
        "- *a\n".repeat(many)
    );
    let began = Instant::now();
    let until = began + Duration::from_secs(60);
    assert_eq!(extensions_of(&text, until).len(), many);
    assert!(
        began.elapsed() < Duration::from_secs(30),
        "{:?}",
        began.elapsed()
    );
    // The time of the search counts inside the file too.
    assert_eq!(extensions_of(&text, began).len(), 0);
}

#[test]
fn many_paths_are_taken_once_each_at_once() {
    let items: Vec<Item> = (0..200_000)
        .map(|n| Item {
            kind: if n < 100_000 { "hook" } else { "tool" },
            path: format!("/made-up/{}", n % 100_000),
        })
        .collect();
    let began = Instant::now();
    let once = once_each(items.iter());
    assert!(
        began.elapsed() < Duration::from_secs(30),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(once.len(), 100_000);
    assert_eq!(
        (once[0].path.as_str(), once[0].kind),
        ("/made-up/0", "tool")
    );
}

#[test]
fn the_search_and_what_is_kept_of_it_are_the_engines() {
    let root = std::env::temp_dir().join(format!("lucid-left-out-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let (home, ws, agent) = (
        root.join("home"),
        root.join("home/ws"),
        root.join("home/.omp/agent"),
    );
    made_up_tree(&root);
    let hashed: Vec<String> = (0..=200)
        .map(|n| "ab/é\n".chars().cycle().take(n).collect())
        .collect();
    let said = engine(&root, &json!({ "yaml": YAML, "hashed": hashed }));

    let text = |p: &Path| p.to_string_lossy().into_owned();
    let items = find(
        &text(&ws),
        &text(&agent),
        &text(&home),
        Duration::from_secs(60),
    );
    assert_eq!(json!(items), said["items"]);
    let all: Vec<&Item> = items.iter().collect();
    assert_eq!(json!(note(&all)), said["note"]);
    assert_eq!(json!(note(&all[..1])), said["one"]);
    let memory = Memory(root.join("ours/lucid-left-out.json"));
    assert_eq!(json!(memory.is_new(&items)), said["first"]);
    memory.told(&items[..1]);
    memory.told(&items);
    assert_eq!(
        json!(fs::read_to_string(&memory.0).expect("kept")),
        said["kept"]
    );
    assert!(!memory.is_new(&items));
    for (i, yaml) in YAML.iter().enumerate() {
        let until = Instant::now() + Duration::from_secs(60);
        let ours: Vec<String> = extensions_of(yaml, until)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(json!(ours), said["yaml"][i], "{yaml:?}");
    }
    let ours: Vec<String> = hashed
        .iter()
        .map(|s| base36(wyhash(s.as_bytes())))
        .collect();
    assert_eq!(json!(ours), said["hashes"]);
    fs::remove_dir_all(root).expect("removed");
}
