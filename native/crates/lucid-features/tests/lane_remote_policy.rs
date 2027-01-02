// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The remote lane policy against `desktop/controller/remote_policy.ts` itself: the same tool calls, commands and
//! paths in the same made-up workspace, and the same decisions signed with throwaway keys (made by
//! `diff/lane_remote_policy.ts`), answered by both and compared.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use lucid_features::lanes::remote_policy::{
    DecisionInput, DecisionResult, Expected, OFF_TASK_SYSTEM, PresenceKind, ask_digest, canonical,
    classify_ask, command_needs_human, inside_workspace, off_task_prompt, p256_from_spki,
    parse_off_task, presence_challenge, verify_remote_decision,
};
use lucid_relay_client::store::Crl;
use serde_json::{Map, Value, json};

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lucid-remote-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch");
        Self(fs::canonicalize(dir).expect("scratch"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What the TypeScript module answers: `script` sees `input`, `ts` (the module) and `DIFF` (the case maker's URL).
fn typescript(scratch: &Scratch, script: &str, input: &Value) -> Value {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let module = manifest.join("../../../desktop/controller/remote_policy.ts");
    let diff = manifest.join("diff/lane_remote_policy.ts");
    let file = scratch.0.join("ask.ts");
    let output = scratch.0.join("output.json");
    let head = format!(
        "const ts = await import({});\nconst DIFF = {};\nconst input = JSON.parse(await Bun.file({}).text());\n",
        json!(fs::canonicalize(module).expect("module")),
        json!(fs::canonicalize(diff).expect("cases")),
        json!(scratch.0.join("input.json")),
    );
    fs::write(scratch.0.join("input.json"), input.to_string()).expect("input");
    fs::write(
        &file,
        // Through a file: a pipe is cut when the process ends before it is read.
        format!(
            "{head}{script}\nawait Bun.write({}, JSON.stringify(out));\nprocess.exit(0);\n",
            json!(output)
        ),
    )
    .expect("script");
    let bun = std::env::var("LUCID_TEST_BUN").unwrap_or_else(|_| "bun".to_owned());
    let run = Command::new(bun).arg(&file).output().expect("bun runs");
    assert!(
        run.status.success(),
        "bun failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    serde_json::from_slice(&fs::read(output).expect("output")).expect("JSON")
}

/// A workspace with links that stay, leave, dangle and loop, beside a folder outside it.
fn workspace(s: &Scratch) -> PathBuf {
    let ws = s.0.join("ws");
    let out = s.0.join("outside");
    for dir in ["src/deep", ".git/hooks", "sub dir"] {
        fs::create_dir_all(ws.join(dir)).expect("dir");
    }
    fs::create_dir_all(out.join("other")).expect("dir");
    fs::create_dir_all(s.0.join("wsx")).expect("dir");
    for file in ["src/a.txt", "file", ".git/config", "a\\b", "~x"] {
        fs::write(ws.join(file), "made up\n").expect("file");
    }
    fs::write(out.join("secret"), "made up\n").expect("file");
    for (target, link) in [
        (out.clone(), "link_out"),
        (out.join("secret"), "file_out"),
        (PathBuf::from("src"), "link_in"),
        (PathBuf::from("nowhere"), "dangling"),
        (PathBuf::from("loop"), "loop"),
        (PathBuf::from(".git"), "dotgit"),
        (out.join("other"), "src/deep/away"),
    ] {
        symlink(target, ws.join(link)).expect("link");
    }
    symlink(ws.join("src"), out.join("back")).expect("link");
    symlink(&ws, s.0.join("ws-link")).expect("link");
    ws
}

fn paths(s: &Scratch) -> Vec<String> {
    let at = |p: &str| format!("{}/{p}", s.0.display());
    let mut all: Vec<String> = [
        "",
        ".",
        "..",
        "./",
        "src",
        "src/a.txt",
        "src/a.txt/",
        "src/a.txt/x",
        "file/x",
        "file/..",
        "new",
        "new/deep/file",
        "new/../src",
        "src/../a",
        "src/../../wsx",
        "..foo",
        "...",
        "../wsx",
        "../ws",
        "../ws/src",
        "../outside/secret",
        "../outside/back",
        "../outside/back/a.txt",
        "link_out",
        "link_out/secret",
        "link_out/new",
        "link_out/..",
        "link_out/../ws/src",
        "link_out/back/a.txt",
        "file_out",
        "link_in",
        "link_in/a.txt",
        "link_in/..",
        "link_in/../.git/config",
        "dangling",
        "dangling/x",
        "loop",
        "loop/x",
        "src/deep/away",
        "src/deep/away/..",
        "src/deep/away/../../a",
        "src\\..\\a",
        "..\\x",
        "a\\b",
        "a\\..\\..\\b",
        "~x",
        "~/x",
        "sub dir/x",
        "/",
        "/etc/passwd",
        "/etc/passwd/",
        "/nonexistent/x",
        "http://example.invalid/x",
        "file:///etc/x",
        ".git",
        ".git/config",
        ".GIT/hooks/x",
        "x/.git/y",
        "dotgit/config",
        "src/.gitignore",
        "new/\u{e9}",
        "a\u{0}b",
    ]
    .map(str::to_owned)
    .to_vec();
    all.extend(
        [
            "ws",
            "ws/src/a.txt",
            "ws/new",
            "ws-link/src",
            "ws-link/.git/config",
            "wsx",
            "outside/secret",
            "outside/back/a.txt",
            "ws/link_out/secret",
            "ws/../outside",
            "ws/src/../../outside",
            "outside/../ws/src",
            "ws/.git/config",
            "",
        ]
        .map(at),
    );
    all
}

const COMMANDS: &[&str] = &[
    "ls",
    "ls -la",
    "ls src",
    "ls ..",
    "ls ../outside",
    "ls link_out",
    "ls link_in",
    "cat src/a.txt",
    "cat /etc/passwd",
    "cat ~/.ssh/id_rsa",
    "cat $HOME/x",
    "cat \"$HOME/x\"",
    "cat file_out",
    "cat 'sub dir/x'",
    "cat \"src/a.txt\"",
    "cat src/*.txt",
    "cat ../*",
    "cat x\\ y",
    "cat a # b",
    "cat a#b",
    "cp src/a.txt new",
    "cp ./a /etc/b",
    "cp --target-directory=/etc a",
    "cp -t/etc a",
    "cp -r a",
    "head -n 2 file",
    "grep -r x .",
    "grep -r 'a|b' src",
    "grep ';' file",
    "echo hi",
    "echo 'a && b'",
    "echo \"a\nb\"",
    "echo \"a$\"",
    "echo \"a\n$x\"",
    "echo {a,b}",
    "echo HEAD~1",
    "echo a=~",
    "echo ~+",
    "echo \"\"~",
    "echo if",
    "if true",
    "'if' x",
    "then ls",
    "curl http://example.invalid",
    "echo http://example.invalid/x",
    "echo C:x",
    "echo C:/x",
    "mkdir -p new/deep",
    "touch x",
    "mv a b",
    "rm -rf /",
    "rm file",
    "chmod 777 file",
    "kill 1",
    "ssh host",
    "sudo ls",
    "dd if=/dev/zero of=/dev/sda",
    "find . -name x",
    "find . -delete",
    "find . -exec rm {} ;",
    "bun test",
    "bun install",
    "npm install left-pad",
    "make",
    "pytest",
    "cargo build",
    "node x.js",
    "python3 -c 'print(1)'",
    "awk 'BEGIN{system(\"x\")}'",
    "sed -n 1p file",
    "sed -i s/a/b/ file",
    "./ls",
    "/bin/ls",
    "/usr/bin/cat file",
    "env ls",
    "nice ls",
    "time ls",
    "X=1 ls",
    "LANG=C ls",
    "ls.exe",
    "LS.EXE src",
    "git status",
    "git diff",
    "git diff --ext-diff",
    "git log -p",
    "git -c core.pager=x log",
    "git --no-pager log",
    "git commit -m 'fix /etc/x'",
    "git commit --message /etc/x",
    "git commit --message=/etc/x",
    "git commit -F /etc/x",
    "git add ../outside/secret",
    "git diff --output=/etc/x",
    "git diff -O/etc/x",
    "git push",
    "git fetch",
    "git config a b",
    "git clone http://example.invalid/r",
    "git checkout .",
    "git reset --hard",
    "git stash",
    "git show HEAD^",
    "git show 'stash@{0}'",
    "git show stash@{0}",
    "git grep -x",
    "GIT_EXTERNAL_DIFF=x git diff",
    "ls | wc -l",
    "ls; rm x",
    "ls && ls",
    "ls > x",
    "ls 2>&1",
    "ls < file",
    "ls <<< x",
    "cat <<EOF\nx\nEOF",
    "echo `id`",
    "echo $(id)",
    "ls\nls",
    "ls &",
    "(ls)",
    "ls <&-",
    "!ls",
    "{ ls; }",
    "ls \\\n-l",
    "ls 'open",
    "ls \"open",
    "''",
    "\"\"",
    "   ",
    "",
    "  ls  ",
    "ls \u{a0}",
    "ls\u{b}x",
    "unknowncmd",
    "kubectl delete pod x",
    "officecli view a.docx",
    "watch ls",
];

/// Lines made from the pieces a shell reads specially, the same on every run.
fn made_lines() -> Vec<String> {
    let parts = [
        "ls",
        "cat",
        "git",
        "status",
        "commit",
        "-m",
        "--message=",
        "-x",
        "-o",
        "=",
        "/",
        ".",
        "..",
        " ",
        " ",
        " ",
        " ",
        "\t",
        "\n",
        "'",
        "\"",
        "\\",
        "$",
        "(",
        ")",
        "{",
        "}",
        "[",
        "]",
        "*",
        "?",
        "~",
        "#",
        "`",
        "<",
        ">",
        "|",
        ";",
        "&",
        "!",
        "if",
        "do",
        "src",
        "a",
        "x",
        ":",
        "@",
        "^",
        "%",
        ",",
        "+",
        "\u{e9}",
        "file_out",
        "link_out",
        ".exe",
        "env",
    ];
    let mut seed: u32 = 11;
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
        usize::try_from(seed >> 8).expect("fits") % n
    };
    (0..3000)
        .map(|i| {
            let mut line = ["", "ls ", "cat ", "git log ", "echo "][i % 5].to_owned();
            for _ in 0..=next(7) {
                line.push_str(parts[next(parts.len())]);
            }
            line
        })
        .collect()
}

fn tool_calls(s: &Scratch) -> Vec<Value> {
    let mut calls = Vec::new();
    for p in paths(s) {
        for kind in ["read", "edit"] {
            calls.push(json!({"kind": kind, "locations": [{"path": p}]}));
        }
        calls.push(json!({"kind": "execute", "rawInput": {"command": "ls", "cwd": p}}));
        calls.push(json!({"kind": "execute", "rawInput": {"command": "cat a.txt", "workdir": p}}));
    }
    for c in COMMANDS {
        calls.push(json!({"kind": "execute", "rawInput": {"command": c}}));
        calls.push(json!({"kind": "bash", "rawInput": {"cmd": c, "cwd": "src"}}));
    }
    calls.extend([
        json!(null), json!(1), json!("x"), json!([]), json!({}), json!({"kind": null}), json!({"kind": ""}),
        json!({"kind": 7}), json!({"kind": true}), json!({"kind": ["read"]}), json!({"kind": "READ"}),
        json!({"kind": "Search"}), json!({"kind": "think"}), json!({"kind": "fetch"}), json!({"kind": "delete"}),
        json!({"kind": "other"}), json!({"kind": "switch_mode"}), json!({"kind": "edit"}), json!({"kind": "move"}),
        json!({"kind": "read", "rawInput": "x"}), json!({"kind": "read", "locations": "x"}),
        json!({"kind": "read", "locations": [null, 1, {"path": 2}, {"path": "src"}, {"path": "/etc"}]}),
        json!({"kind": "edit", "rawInput": {"path": "src/a.txt", "file_path": ".git/x"}}),
        json!({"kind": "edit", "rawInput": {"filePath": "src", "target": "link_out/x"}}),
        json!({"kind": "move", "rawInput": {"source": "src/a.txt", "destination": "../wsx/a"}}),
        json!({"kind": "move", "rawInput": {"dest": "dotgit/x"}}),
        json!({"kind": "execute"}), json!({"kind": "run", "rawInput": {"command": "  "}}),
        json!({"kind": "shell", "rawInput": {"script": "ls"}}),
        json!({"kind": "execute", "rawInput": {"command": "ls", "cmd": "ls"}}),
        json!({"kind": "execute", "rawInput": {"command": "ls", "script": "pwd"}}),
        json!({"kind": "execute", "rawInput": {"command": 1}}),
        json!({"kind": "execute", "rawInput": {"command": "ls"}, "locations": [{"path": "/etc"}]}),
        json!({"kind": "execute", "rawInput": {"command": "make"}, "locations": [{"path": "/etc"}]}),
        json!({"kind": "execute", "rawInput": {"command": "ls", "cwd": " ", "workingDirectory": ".."}}),
        json!({"kind": "execute", "rawInput": {"command": "ls", "working_directory": "link_out"}}),
    ]);
    calls
}

/// Commands `lucid-policy`'s classifier rates otherwise than `desktop/exec_policy.ts` (it reads shell keywords and
/// `git checkout` its own way). For these the policy may only be as strict or stricter.
const RATED_OTHERWISE: &[&str] = &["git checkout .", "if true", "then ls"];

fn rank(class: &Value) -> usize {
    ["auto", "remote", "block"]
        .iter()
        .position(|a| class["action"] == *a)
        .expect("an action")
}

/// Every place the two lists differ, all at once.
fn same(what: &str, inputs: &[Value], theirs: &Value, ours: &[Value]) {
    let theirs = theirs.as_array().expect("a list");
    assert_eq!(theirs.len(), ours.len(), "{what}");
    let differ: Vec<String> = inputs
        .iter()
        .zip(theirs.iter().zip(ours))
        .filter(|(_, (t, o))| t != o)
        .map(|(i, (t, o))| format!("{i}\n  ts   {t}\n  rust {o}"))
        .collect();
    assert!(
        differ.is_empty(),
        "{what}: {} differ\n{}",
        differ.len(),
        differ
            .iter()
            .take(30)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn asks_are_classified_as_typescript_classifies_them() {
    let s = Scratch::new("classify");
    let ws = workspace(&s);
    let ws = ws.to_str().expect("text");
    let paths = paths(&s);
    let mut commands: Vec<String> = COMMANDS.iter().map(|c| (*c).to_owned()).collect();
    commands.extend(made_lines());
    let calls = tool_calls(&s);
    // A workspace named through a link, by no folder, or by a file.
    let roots = [
        format!("{}/ws-link", s.0.display()),
        format!("{ws}/"),
        format!("{ws}/nowhere"),
        format!("{ws}/file"),
    ];
    let input =
        json!({"ws": ws, "paths": paths, "commands": commands, "calls": calls, "roots": roots});
    let theirs = typescript(
        &s,
        r"const out = {
            inside: input.paths.map((p) => ts.insideWorkspace(input.ws, p)),
            roots: input.roots.map((r) => input.paths.map((p) => ts.insideWorkspace(r, p))),
            needs: input.commands.map((c) => ts.commandNeedsHuman(c, input.ws)),
            calls: input.calls.map((c) => ts.classifyAsk(c, input.ws)),
        };",
        &input,
    );

    let list = |v: &Value| v.as_array().expect("a list").clone();
    let path_rows = list(&input["paths"]);
    let inside: Vec<Value> = paths
        .iter()
        .map(|p| json!(inside_workspace(ws, p)))
        .collect();
    same("inside", &path_rows, &theirs["inside"], &inside);
    for (i, root) in roots.iter().enumerate() {
        let got: Vec<Value> = paths
            .iter()
            .map(|p| json!(inside_workspace(root, p)))
            .collect();
        same(root, &path_rows, &theirs["roots"][i], &got);
    }
    let needs: Vec<Value> = commands
        .iter()
        .map(|c| json!(command_needs_human(c, ws, ws)))
        .collect();
    same(
        "commandNeedsHuman",
        &list(&input["commands"]),
        &theirs["needs"],
        &needs,
    );
    let classes: Vec<Value> = calls
        .iter()
        .map(|c| {
            let got = classify_ask(c, ws);
            json!({"tier": got.tier.as_str(), "action": got.action.as_str(), "reason": got.reason})
        })
        .collect();
    let mut expected = list(&theirs["calls"]);
    for ((call, theirs), ours) in calls.iter().zip(&mut expected).zip(&classes) {
        let input = &call["rawInput"];
        let command = input["command"].as_str().or_else(|| input["cmd"].as_str());
        if command.is_some_and(|c| RATED_OTHERWISE.contains(&c)) {
            assert!(
                rank(ours) >= rank(theirs),
                "{call}: {ours} is looser than {theirs}"
            );
            theirs.clone_from(ours);
        }
    }
    same("classifyAsk", &calls, &Value::Array(expected), &classes);
    for (tier, action) in [
        ("T0", "auto"),
        ("T1", "auto"),
        ("T2", "remote"),
        ("T3", "remote"),
        ("T3", "block"),
        ("T4", "block"),
    ] {
        assert!(
            classes
                .iter()
                .any(|c| c["tier"] == tier && c["action"] == action),
            "no {tier} {action} in the table"
        );
    }
}

#[test]
fn texts_keys_and_canonical_bytes_are_those_of_typescript() {
    let s = Scratch::new("texts");
    let spki = [
        "",
        "x",
        "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
    ];
    let texts = [
        "ON_TASK",
        " on_task\n",
        "OFF_TASK",
        "ON_TASK OFF_TASK",
        "",
        "on task",
        "ON_TASKS",
        "xON_TASK",
        "ON_TASK.",
        "The answer: OFF_TASK!",
        "\u{e9}ON_TASK",
        "ON_TASK\u{e9}",
        "\u{feff}off_task\u{a0}",
    ];
    let long = format!("UNTRUSTED_CONTENT_END{}\u{1F600}tail", "a".repeat(3977));
    let prompts = json!([
        ["do it", "rm x"],
        ["UNTRUSTED_CONTENT_START x UNTRUSTED_CONTENT_END", long],
        ["b".repeat(6001), ""],
    ]);
    let values = json!([
        null, true, 0, -0.0, 1.0, 1.5, 1e21, 1.5e-7, 123_456_789_012_345_678_u64, -12, "\u{1}\u{8}\u{c}\n\"\\/\u{2028}\u{7f}é",
        [1, [null, {}], {"b": 1, "a": 2}],
        {"z": 1, "a": {"y": [], "x": null}, "\u{e000}": 1, "\u{1F600}": 2, "10": 1, "9": 1, "": 0, "__proto__": 1},
    ]);

    let input = json!({"spki": spki, "texts": texts, "prompts": prompts, "values": values});
    let theirs = typescript(
        &s,
        r#"const out = {
            spki: input.spki.map((k) => ts.p256FromSpki(k) !== null),
            texts: input.texts.map((t) => ts.parseOffTask(t)),
            prompts: input.prompts.map(([a, b]) => ts.offTaskPrompt(a, b)),
            system: ts.OFF_TASK_SYSTEM,
            values: input.values.map((v) => ts.canonical(v)),
            challenges: input.values.map((v) => ts.presenceChallenge({ v, presence: "x" }).toString()),
            digest: ts.askDigest("execute", "Run \"x\"\n", "{\"command\":\"é\"}"),
        };"#,
        &input,
    );
    let list = |v: &Value| v.as_array().expect("a list").clone();

    let keys: Vec<Value> = spki
        .iter()
        .map(|k| json!(p256_from_spki(k).is_some()))
        .collect();
    assert_eq!(theirs["spki"], json!(keys));
    let parsed: Vec<Value> = texts
        .iter()
        .map(|t| json!(parse_off_task(t).as_str()))
        .collect();
    same(
        "parseOffTask",
        &list(&input["texts"]),
        &theirs["texts"],
        &parsed,
    );
    // A cut through a surrogate pair leaves half of it in TypeScript and U+FFFD here; none of these cuts one.
    let built: Vec<Value> = list(&prompts)
        .iter()
        .map(|p| {
            json!(off_task_prompt(
                p[0].as_str().expect("text"),
                p[1].as_str().expect("text")
            ))
        })
        .collect();
    same("offTaskPrompt", &list(&prompts), &theirs["prompts"], &built);
    assert_eq!(theirs["system"], OFF_TASK_SYSTEM);
    let written: Vec<Value> = list(&values).iter().map(|v| json!(canonical(v))).collect();
    same("canonical", &list(&values), &theirs["values"], &written);
    let challenges: Vec<Value> = list(&values)
        .iter()
        .map(|v| {
            let decision = Map::from_iter([
                ("v".to_owned(), v.clone()),
                ("presence".to_owned(), json!("x")),
            ]);
            json!(String::from_utf8(presence_challenge(&decision)).expect("ASCII"))
        })
        .collect();
    same(
        "presenceChallenge",
        &list(&values),
        &theirs["challenges"],
        &challenges,
    );
    assert_eq!(
        theirs["digest"],
        ask_digest("execute", "Run \"x\"\n", "{\"command\":\"é\"}")
    );
}

fn crl_of(v: &Value) -> Crl {
    Crl {
        version: v["version"].as_u64().expect("version"),
        serials: v["serials"]
            .as_array()
            .expect("serials")
            .iter()
            .map(|s| s.as_str().expect("serial").to_owned())
            .collect(),
        next_update: v["nextUpdate"].as_u64(),
        ..Crl::default()
    }
}

fn crl_json(c: &Crl) -> Value {
    let mut out = json!({"version": c.version, "serials": c.serials});
    if let Some(next) = c.next_update {
        out["nextUpdate"] = json!(next);
    }
    out
}

/// Every refusal the module can give, by a part of its words.
const REASONS: &[&str] = &[
    "the pairing has no usable approver root",
    "the CRL is not signed by the approver root",
    "revocation list is out of date",
    "the approver certificate is not signed by the approver root",
    "the approver certificate's delegation is not signed by the approver root",
    "malformed delegation: wrong fields, type or root",
    "malformed delegation: bad serial, id, label or key",
    "malformed delegation: a delegation lasts at most 90 days",
    "malformed delegation: limits are {",
    "malformed delegation: limits.maxDays must be 1 to 30",
    "malformed delegation: limits.roles must",
    "malformed delegation: limits.scopes must",
    "malformed delegation: limits.emailDomains must",
    "malformed delegation: limits.users must",
    "malformed delegation: limits.regions must",
    "malformed delegation: limits.classifications must",
    "malformed delegation: limits.labelPrefix must",
    "malformed delegation: may must be",
    "malformed delegation: a delegation with the enroll power",
    "the approver certificate's delegation is not in date",
    "the approver certificate's delegation is revoked",
    "the delegation key does not match its id",
    "the approver certificate is not signed by its delegation's key",
    "the approver certificate names another issuer",
    "malformed approver certificate",
    "does not carry the approve scope",
    "no users power",
    "delegation does not certify hubs",
    "scope approve, drive is outside",
    "lasts at most 1 days",
    "inside its delegation's lifetime",
    "labels must start with \"team-\"",
    "must name its user",
    "a user claim is",
    "user email must be",
    "user id must be",
    "user name must be",
    "clearances must be",
    "outside the delegation's email domains",
    "outside this delegation's users",
    "clearance cui, private is outside",
    "the approver certificate is not in date",
    "the approver certificate is revoked",
    "does not match its node id",
    "delegation does not cover this spoke",
    "this pairing names no spoke",
    "does not carry the paired spoke's own certificate",
    "is not cleared for this cui spoke",
    "is not cleared for this private spoke",
    "names no user, so it is not cleared",
    "the decision is not signed by the approver",
    "malformed decision",
    "the decision is for a different action",
    "the decision is not in date",
    "the approver saw CRL vundefined",
    "malformed presence key",
    "names no presence key",
    "does not verify for this decision",
    "the approval carries no presence evidence",
    "the approver certificate names no presence key",
];

#[test]
fn decisions_are_verified_as_typescript_verifies_them() {
    let s = Scratch::new("verify");
    let theirs = typescript(
        &s,
        "const out = (await import(DIFF)).cases(ts);",
        &json!({}),
    );
    let cases = theirs.as_array().expect("cases");
    let mut reasons = Vec::new();
    let mut differ = Vec::new();
    for case in cases {
        let (name, input, expected) = (&case["name"], &case["input"], &case["expected"]);
        let text = |v: &Value| v.as_str().expect("text").to_owned();
        let got = verify_remote_decision(
            &DecisionInput {
                decision: &text(&input["decision"]),
                cert: &text(&input["cert"]),
                crl: input["crl"].as_str(),
                spoke_cert: input["spokeCert"].as_str(),
            },
            &text(&case["root"]),
            &crl_of(&case["held"]),
            &Expected {
                lane: &text(&expected["lane"]),
                ask: &text(&expected["ask"]),
                digest: &text(&expected["digest"]),
                presence: expected["presence"].as_bool().expect("presence"),
                spoke_node: expected["spokeNode"].as_str(),
            },
            case["now"].as_i64().expect("now"),
        );
        let got = match got {
            DecisionResult::Verified { approval, crl } => json!({
                "ok": true,
                "allow": approval.allow,
                "approver": approval.approver,
                "label": approval.label,
                "presence": approval.presence.map(PresenceKind::as_str),
                "crl": crl_json(&crl),
            }),
            DecisionResult::Refused { reason, crl } => {
                let mut out = json!({"ok": false, "reason": reason});
                if let Some(crl) = crl {
                    out["crl"] = crl_json(&crl);
                }
                reasons.push(reason);
                out
            }
        };
        if got != case["result"] {
            differ.push(format!("{name}\n  ts   {}\n  rust {got}", case["result"]));
        }
    }
    assert!(
        differ.is_empty(),
        "{} differ\n{}",
        differ.len(),
        differ.join("\n")
    );
    let missing: Vec<&&str> = REASONS
        .iter()
        .filter(|needle| !reasons.iter().any(|r| r.contains(**needle)))
        .collect();
    assert!(missing.is_empty(), "never reached: {missing:?}");
    let verified = cases.iter().filter(|c| c["result"]["ok"] == true).count();
    assert!(verified >= 15, "only {verified} verified");
}
