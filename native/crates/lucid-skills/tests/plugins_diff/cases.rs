// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The cases both sides run: packages written to `pkgs`, scenarios of steps over one data folder each, and
//! inputs of the pure functions.

use std::fs;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use lucid_skills::plugins::package::sha256_hex;
use serde_json::{Value, json};

use crate::pack::{Entry, Key, Package, Sign, merge, server_manifest, zip};

pub(crate) struct Cases {
    pub(crate) pure: Value,
    pub(crate) scenarios: Vec<Value>,
}

struct Maker<'a> {
    key: &'a Key,
    pkgs: &'a Path,
}

impl Maker<'_> {
    /// Writes a file under `pkgs` and gives its name.
    fn put(&self, name: &str, bytes: &[u8]) -> String {
        let path = self.pkgs.join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("made");
        fs::write(path, bytes).expect("written");
        name.to_owned()
    }

    fn signed(&self, name: &str, package: &Package) -> String {
        self.put(name, &package.zip(&Sign::With(self.key)))
    }

    fn server(&self, name: &str, version: &str) -> String {
        self.signed(name, &Package::server(&json!({ "version": version })))
    }
}

fn install(pkg: &str, id: &str) -> Value {
    json!({ "op": "bytes", "pkg": pkg, "id": id })
}

fn with(mut step: Value, over: &Value) -> Value {
    merge(&mut step, over);
    step
}

fn op(name: &str, id: &str) -> Value {
    json!({ "op": name, "id": id })
}

fn write(path: &str, data: &[u8]) -> Value {
    json!({ "op": "write", "path": path, "data": STANDARD.encode(data) })
}

fn remove(path: &str) -> Value {
    json!({ "op": "remove", "path": path })
}

fn world_file(pkg: &str) -> Value {
    json!({ "op": "world", "pkg": pkg, "filename": "C:\\Users\\x\\world.lplugin.zip" })
}

fn lifecycle(m: &Maker<'_>) -> Vec<Value> {
    let id = "fixture-server";
    let v1 = m.server("v1.lplugin.zip", "0.1.0");
    let v2 = m.server("v2.lplugin.zip", "0.2.0");
    let version = |v: &str| Package::server(&json!({ "version": v }));
    let mut changed = version("0.3.0").entries(&Sign::With(m.key));
    changed
        .iter_mut()
        .filter(|e| e.name == "app/server.cjs")
        .for_each(|e| e.data.push(b'!'));
    let badhash = m.put("badhash.lplugin.zip", &zip(&changed, None));
    let mut unlisted = version("0.3.0").entries(&Sign::With(m.key));
    unlisted.push(Entry::new("extra.js", "x"));
    let unlisted = m.put("unlisted.lplugin.zip", &zip(&unlisted, None));
    let mut missing = version("0.3.0").entries(&Sign::With(m.key));
    missing.retain(|e| e.name != "app/mcp.cjs");
    let missing = m.put("missing.lplugin.zip", &zip(&missing, None));
    let text = |name: &str, body: &str| {
        m.signed(
            name,
            &version("0.3.0").file("app/server.cjs", body.as_bytes()),
        )
    };
    let evil = text("evil.lplugin.zip", "// EVIL-MARK");
    let down = text("down.lplugin.zip", "// DOWN-MARK");
    // Slices of 200000 code units, the mark in the last; no pair of units lies across a boundary (there the port
    // keeps the pair whole, the TypeScript cuts it).
    let long = format!(
        "{}\u{e9}\u{e9}{}EVIL-MARK",
        "a".repeat(200_000),
        "\u{1f600}".repeat(150_000)
    );
    let long = text("long.lplugin.zip", &long);
    let other = Key::new();
    let sign = |name: &str, sign: Sign<'_>| m.put(name, &version("0.3.0").zip(&sign));
    let unsigned = sign("unsigned.lplugin.zip", Sign::None);
    let wrong = sign("wrongkey.lplugin.zip", Sign::With(&other));
    let tampered = sign("tampered.lplugin.zip", Sign::Tampered(m.key));
    let garbage = sign("garbage.lplugin.zip", Sign::Text("not base64 !!"));
    let empty = sign("empty.lplugin.zip", Sign::Text(" \n"));
    let padded = sign("padded.lplugin.zip", Sign::Text("AAAAA=="));
    let mut steps = vec![
        install(&v1, id),
        op("list", ""),
        op("license", id),
        install(&v2, id),
        op("list", ""),
    ];
    let refused = [
        &badhash, &unlisted, &missing, &evil, &down, &long, &unsigned, &wrong, &tampered, &garbage,
        &empty, &padded,
    ];
    steps.extend(refused.iter().map(|p| install(p, id)));
    steps.extend([
        with(install(&v1, id), &json!({ "scanner": "throws" })),
        with(install(&v1, id), &json!({ "scanner": "down" })),
        with(install(&v1, id), &json!({ "stopFails": true })),
        install(&v1, "another-id"),
        op("license", "not-there"),
        op("license", "Bad Id"),
        install(&v2, id),
        install(&v1, id),
        write("plugin-data/fixture-server/state.json", b"{}"),
        with(op("uninstall", id), &json!({ "keep": true })),
        with(op("uninstall", id), &json!({ "keep": true })),
        with(op("uninstall", "../x"), &json!({ "keep": true })),
        op("list", ""),
        install(&v1, id),
        with(op("uninstall", id), &json!({ "keep": false })),
    ]);
    steps
}

fn urls(m: &Maker<'_>) -> Vec<Value> {
    let id = "fixture-server";
    let v1 = m.server("u1.lplugin.zip", "0.1.0");
    let evil = m.signed(
        "uevil.lplugin.zip",
        &Package::server(&json!({ "version": "0.2.0" })).file("app/server.cjs", b"EVIL-MARK"),
    );
    let size = fs::metadata(m.pkgs.join(&v1)).expect("there").len();
    let get = |url: &str, id: &str, response: Value| json!({ "op": "url", "url": url, "id": id, "response": response });
    let url = "https://store.example.com/p.zip?token=made-up-token";
    let ok = || json!({ "status": 200, "file": v1 });
    let over = |response: Value, more: Value| with(get(url, id, response), &more);
    vec![
        get(url, id, ok()),
        get("http://store.example.com/p.zip", id, ok()),
        get("not a url", id, ok()),
        get("", id, ok()),
        get("https://user:made-up@store.example.com/p.zip", id, ok()),
        get(url, "Bad Id", ok()),
        get(url, "", ok()),
        get(url, id, json!({ "status": 404, "file": v1 })),
        get(url, id, json!({ "status": 302 })),
        get(
            url,
            id,
            json!({ "error": "connection refused", "status": 0 }),
        ),
        get(
            url,
            id,
            json!({ "status": 200, "file": v1, "headers": { "content-length": "600000000" } }),
        ),
        get(
            url,
            id,
            json!({ "status": 200, "file": v1, "headers": { "content-length": "nonsense" } }),
        ),
        over(ok(), json!({ "maxDownload": 100 })),
        over(
            json!({ "status": 200, "file": v1, "headers": { "content-length": "101" } }),
            json!({ "maxDownload": 100 }),
        ),
        over(ok(), json!({ "maxDownload": size })),
        get(url, id, json!({ "status": 200 })),
        over(
            ok(),
            json!({ "egress": { "allowedHosts": [], "deniedHosts": ["example.com"] } }),
        ),
        over(
            ok(),
            json!({ "egress": { "allowedHosts": ["other.org"], "deniedHosts": [] } }),
        ),
        over(
            ok(),
            json!({ "egress": { "allowedHosts": ["example.com"], "deniedHosts": [] } }),
        ),
        get(url, id, json!({ "status": 200, "file": evil })),
        get(url, "another-id", ok()),
        op("list", ""),
    ]
}

fn private(m: &Maker<'_>) -> Vec<Value> {
    let web = |id: &str, version: &str| Package::web(id, version);
    let free = web("my-web", "1.0.0").zip(&Sign::None);
    let sha = sha256_hex(&free);
    let unsigned = m.put("free.lplugin.zip", &free);
    let signed = m.signed("signed.lplugin.zip", &web("my-web", "1.1.0"));
    let signed_sha = sha256_hex(&web("my-web", "1.1.0").zip(&Sign::With(m.key)));
    let changed = |name: &str, over: Value| {
        let mut p = web("my-web", "2.0.0");
        merge(&mut p.manifest, &over);
        m.signed(name, &p)
    };
    let premium = changed("premium.lplugin.zip", json!({ "tier": "premium" }));
    let government = changed("gov.lplugin.zip", json!({ "section": "government" }));
    let store = m.signed("store.lplugin.zip", &web("pathfinder", "1.0.0"));
    let world = m.signed("pworld.lplugin.zip", &Package::world("my-world", "1.0.0"));
    m.put("junk.lplugin.zip", b"this is not an archive");
    m.put("plain.txt", b"x");
    fs::create_dir_all(m.pkgs.join("folder.zip")).expect("made");
    let path = |name: &str| format!("{{pkgs}}/{name}");
    let inspect = |name: &str| json!({ "op": "inspect", "path": path(name) });
    let file = |name: &str, sha: &str, accept: bool| json!({ "op": "file", "path": path(name), "sha": sha, "accept": accept });
    let mut steps = vec![
        inspect(&unsigned),
        file(&unsigned, &sha, false),
        file(&unsigned, "0000", true),
        file(&unsigned, "", true),
        file(&unsigned, &sha, true),
        inspect(&signed),
        file(&signed, &signed_sha, false),
        op("list", ""),
        op("license", "my-web"),
    ];
    for name in [&premium, &government, &store, &world] {
        steps.push(inspect(name));
    }
    steps.extend([
        inspect("junk.lplugin.zip"),
        inspect("plain.txt"),
        inspect("nothing.zip"),
        inspect("folder.zip"),
        json!({ "op": "inspect", "path": "relative.zip" }),
        json!({ "op": "inspect", "path": "" }),
        // A store install, which a file never displaces.
        install(&signed, "my-web"),
        inspect(&unsigned),
        file(&unsigned, &sha, true),
        op("list", ""),
    ]);
    steps
}

fn offered(m: &Maker<'_>) -> Vec<Value> {
    let add = |dir: &str, name: &str, bytes: &[u8]| {
        m.put(&format!("{dir}/{name}"), bytes);
        sha256_hex(bytes)
    };
    let row = |id: &str, version: &str, sha: &str| json!({ "id": id, "version": version, "file": format!("{id}-{version}.lplugin.zip"), "sha256": sha });
    let signed = add(
        "addons",
        "herd-1.0.0.lplugin.zip",
        &Package::web("herd", "1.0.0").zip(&Sign::With(m.key)),
    );
    let unsigned = add(
        "addons",
        "bare-1.0.0.lplugin.zip",
        &Package::web("bare", "1.0.0").zip(&Sign::None),
    );
    add(
        "addons",
        "lies-1.0.0.lplugin.zip",
        &Package::web("lies", "1.0.0").zip(&Sign::With(m.key)),
    );
    let mixed = add(
        "addons",
        "mixed-1.0.0.lplugin.zip",
        &Package::web("other", "1.0.0").zip(&Sign::With(m.key)),
    );
    let index = json!([
        row("herd", "1.0.0", &signed),
        row("bare", "1.0.0", &unsigned),
        row("lies", "1.0.0", &signed),
        row("mixed", "1.0.0", &mixed),
        row("gone", "1.0.0", &mixed),
    ]);
    m.put("addons/index.json", index.to_string().as_bytes());
    m.put("broken/index.json", b"{");
    let ask = |id: &str, dir: &str| json!({ "op": "offered", "id": id, "dir": format!("{{pkgs}}/{dir}") });
    vec![
        ask("herd", "addons"),
        ask("bare", "addons"),
        ask("lies", "addons"),
        ask("mixed", "addons"),
        ask("gone", "addons"),
        ask("nope", "addons"),
        ask("herd", "broken"),
        ask("herd", "absent"),
        op("list", ""),
    ]
}

fn worlds(m: &Maker<'_>) -> Vec<Value> {
    let id = "world-snow";
    let v1 = m.signed("w1.lplugin.zip", &Package::world(id, "1.0.0"));
    let v2 = m.signed("w2.lplugin.zip", &Package::world(id, "1.1.0"));
    let bare = m.put(
        "wbare.lplugin.zip",
        &Package::world(id, "1.2.0").zip(&Sign::None),
    );
    let mut free = Package::world(id, "1.2.0");
    free.manifest["tier"] = "free".into();
    let free = m.put("wfree.lplugin.zip", &free.zip(&Sign::None));
    let server = m.server("wserver.lplugin.zip", "0.1.0");
    let evil = m.signed(
        "wevil.lplugin.zip",
        &Package::world(id, "1.3.0").file("world/main.js", b"EVIL-MARK"),
    );
    let asset = |path: &str| json!({ "op": "asset", "path": path });
    let mut steps = vec![world_file(&v1), op("worlds", ""), op("export", id)];
    let folder = "/worlds/world-snow/1.0.0/";
    let tails = [
        "world/main.js",
        "world/art.png",
        "world/data%20file.json",
        "world%2Fmain.js",
        "world/MAIN.js",
        "LICENSE",
        "lucid-plugin.json",
        "signature",
        "world/../LICENSE",
        "world/%2e%2e/main.js",
        "world%5Cmain.js",
        "/world/main.js",
        "world/main.js%00",
        "world/%zz.js",
        "world/%ff.js",
        "world/nothing.js",
        "",
    ];
    steps.extend(tails.iter().map(|t| asset(&format!("{folder}{t}"))));
    steps.extend([
        asset("/worlds/world-snow/9.9.9/world/main.js"),
        asset("/worlds/world-snow//world/main.js"),
        asset("/worlds/World-Snow/1.0.0/world/main.js"),
        asset("/world/world-snow/1.0.0/world/main.js"),
        world_file(&v2),
        op("worlds", ""),
        asset("/worlds/world-snow/1.0.0/world/main.js"),
        asset("/worlds/world-snow/1.1.0/world/main.js"),
        world_file(&bare),
        world_file(&free),
        world_file(&server),
        world_file(&evil),
        with(world_file(&v1), &json!({ "filename": "world.tar" })),
        with(world_file(&v1), &json!({ "filename": "/" })),
        with(world_file(&v1), &json!({ "expect": "world-other" })),
        with(world_file(&v1), &json!({ "expect": "Bad Id" })),
        with(world_file(&v1), &json!({ "scanner": "down" })),
        op("export", "world-none"),
        remove("plugins/world-snow/world-snow-1.1.0.lplugin.zip"),
        op("export", id),
        with(op("uninstall", id), &json!({ "keep": false })),
        op("worlds", ""),
    ]);
    steps
}

fn daemons(m: &Maker<'_>) -> Vec<Value> {
    let bad = m.signed(
        "dbad.lplugin.zip",
        &Package::daemon("my-daemon", b"MZ BADSIG"),
    );
    let good = m.signed(
        "dgood.lplugin.zip",
        &Package::daemon("my-daemon", b"MZ fine"),
    );
    let win = |pkg: &str| with(install(pkg, "my-daemon"), &json!({ "platform": "win32" }));
    vec![
        win(&bad),
        win(&good),
        win(&bad),
        install(&bad, "my-daemon"),
        op("list", ""),
    ]
}

fn archives(m: &Maker<'_>) -> Vec<Value> {
    let id = "fixture-server";
    let good = || Package::server(&json!({})).entries(&Sign::With(m.key));
    let mut made: Vec<(&str, Vec<u8>)> = vec![
        ("no archive", b"PK nothing".to_vec()),
        ("empty", Vec::new()),
        ("cut", zip(&good(), None).split_off(40)),
        ("zip64 count", zip(&good(), Some(0xFFFF))),
        ("more than there", zip(&good(), Some(40))),
        ("too many", zip(&good(), Some(20_001))),
    ];
    let mut one = |name: &'static str, change: &dyn Fn(&mut Entry)| {
        let mut entries = good();
        entries.push(Entry::new("zz.txt", "a".repeat(100)));
        entries.last_mut().into_iter().for_each(change);
        made.push((name, zip(&entries, None)));
    };
    one("zip64 size", &|e| e.declared = Some(u32::MAX));
    one("zip64 packed", &|e| e.declared_packed = Some(u32::MAX));
    one("encrypted", &|e| e.flags = 1);
    one("expands", &|e| e.declared = Some(0x7FFF_FFFF));
    one("lies smaller", &|e| e.declared = Some(5));
    one("lies larger", &|e| e.declared = Some(500));
    one("lies zero", &|e| e.declared = Some(0));
    one("stored lies", &|e| {
        e.method = Some(0);
        e.declared = Some(5);
    });
    one("method", &|e| e.method = Some(12));
    one("damaged", &|e| {
        e.method = Some(8);
        e.packed = Some(vec![0xFF; 20]);
    });
    one("packed past the end", &|e| {
        e.declared_packed = Some(1_000_000);
    });
    for (name, entry) in [
        ("up", "../x.txt"),
        ("rooted", "/x.txt"),
        ("backslash", "a\\b.txt"),
        ("drive", "C:x.txt"),
        ("stream", "app/server.cjs:hidden"),
        ("device", "app/NUL.txt"),
        ("trailing dot", "app/x."),
        ("control", "a\u{1}b"),
        ("case twice", "APP/server.cjs"),
        ("same twice", "LICENSE"),
        ("long", "x"),
        ("folder entry", "app/"),
    ] {
        let mut entries = good();
        let entry = if name == "long" {
            format!("{}y", "x/".repeat(200))
        } else {
            entry.to_owned()
        };
        entries.push(Entry::new(
            &entry,
            if name == "folder entry" { "" } else { "x" },
        ));
        made.push((name, zip(&entries, None)));
    }
    // A listed name below a listed file cannot be written.
    let nested = Package::server(&json!({}))
        .file("app", b"file")
        .zip(&Sign::With(m.key));
    made.push(("file and folder", nested));
    let mut steps = Vec::new();
    // Installed first: nothing below may touch it.
    let v0 = m.server("a0.lplugin.zip", "0.0.1");
    steps.push(install(&v0, id));
    for (name, bytes) in made {
        let file = m.put(
            &format!("bad/{}.lplugin.zip", name.replace(' ', "-")),
            &bytes,
        );
        steps.push(with(install(&file, id), &json!({ "note": name })));
    }
    let mut no_manifest = good();
    no_manifest.remove(0);
    let mut junk = good();
    junk[0].data = b"{".to_vec();
    let mut bom = good();
    bom[0].data.splice(0..0, [0xEF, 0xBB, 0xBF]);
    for (name, entries) in [
        ("no manifest", no_manifest),
        ("junk manifest", junk),
        ("bom", bom),
    ] {
        let file = m.put(&format!("bad/{name}.lplugin.zip"), &zip(&entries, None));
        steps.push(with(install(&file, id), &json!({ "note": name })));
        steps.push(with(
            json!({ "op": "inspect", "path": format!("{{pkgs}}/{file}") }),
            &json!({ "note": name }),
        ));
    }
    steps.push(op("list", ""));
    steps
}

fn heal(m: &Maker<'_>) -> Vec<Value> {
    let (id, world) = ("fixture-server", "world-snow");
    let server = m.server("h1.lplugin.zip", "0.1.0");
    let snow = m.signed("h2.lplugin.zip", &Package::world(world, "1.0.0"));
    let web = Package::web("my-web", "1.0.0").zip(&Sign::None);
    let sha = sha256_hex(&web);
    let web = m.put("h3.lplugin.zip", &web);
    let backup = "plugin-backups/fixture-server-0.1.0.lplugin.zip";
    let main = "plugins/fixture-server/0.1.0/app/server.cjs";
    let folder = "plugins/fixture-server";
    let health = || op("health", "");
    let restore = |id: &str| op("restore", id);
    let all = || json!({ "op": "restore" });
    let startup = || op("startup", "");
    vec![
        health(),
        install(&server, id),
        world_file(&snow),
        json!({ "op": "file", "path": format!("{{pkgs}}/{web}"), "sha": sha, "accept": true }),
        health(),
        all(),
        write(main, b"changed"),
        health(),
        restore(id),
        health(),
        remove("plugins/world-snow"),
        startup(),
        write("plugins/fixture-server/current.json", b"junk"),
        all(),
        remove("plugins/fixture-server/current.json"),
        restore(id),
        remove(main),
        with(restore(id), &json!({ "stopFails": true })),
        with(restore(id), &json!({ "scanner": "down" })),
        health(),
        restore(id),
        write(backup, b"junk"),
        remove(folder),
        restore(id),
        health(),
        restore(id),
        install(&server, id),
        remove(backup),
        remove(folder),
        health(),
        restore(id),
        install(&server, id),
        remove(folder),
        with(restore(id), &json!({ "scanner": "down" })),
        with(restore(id), &json!({ "scanner": "throws" })),
        health(),
        restore(id),
        write("plugin-ledger.json", b"junk"),
        health(),
        // Installs from before the ledger.
        remove("plugin-ledger.json"),
        remove("plugin-ledger.prev.json"),
        health(),
        startup(),
        health(),
        remove("plugin-ledger.json"),
        remove("plugin-ledger.prev.json"),
        write("plugins/world-snow/world-snow-1.0.0.lplugin.zip", b"junk"),
        startup(),
        remove("plugins/world-snow"),
        restore(world),
        restore("never-there"),
        with(op("uninstall", id), &json!({ "keep": false })),
        with(op("uninstall", world), &json!({ "keep": false })),
        with(op("uninstall", world), &json!({ "keep": false })),
        health(),
    ]
}

/// Manifests, each a base with some keys changed.
fn manifests() -> Vec<String> {
    let base = |p: Package| p.listed();
    let server = base(Package::server(&json!({})));
    let web = base(Package::web("my-web", "1.0.0"));
    let world = base(Package::world("world-x", "1.0.0"));
    let daemon = base(Package::daemon("my-daemon", b"x"));
    let mut out = vec![
        "[]".to_owned(),
        "null".to_owned(),
        "3".to_owned(),
        "{".to_owned(),
        "{}".to_owned(),
        server_manifest().to_string(),
    ];
    let mut over = |base: &Value, changes: Value| {
        for change in changes.as_array().expect("a list") {
            let mut m = base.clone();
            merge(&mut m, change);
            out.push(m.to_string());
        }
    };
    let long = "x".repeat(201);
    for b in [&server, &web, &world, &daemon] {
        over(
            b,
            json!([{}, { "schema": 2 }, { "schema": 1.0 }, { "schema": "1" }, { "id": "A" }, { "id": "-a" },
            { "id": "a".repeat(65) }, { "id": 5 }, { "name": "  " }, { "name": "\u{85}" }, { "name": "\u{feff}" },
            { "name": long }, { "version": "1.0" }, { "version": "1.0.0-rc.1" }, { "version": "1.0.0+b" },
            { "version": "1234567.0.0" }, { "publisher": "<delete>" }, { "license": null }, { "tier": "gold" },
            { "section": "x" }, { "kind": "app" }, { "entry": [] }, { "entry": null }, { "mcp": null },
            { "mcp": { "command": "../x" } }, { "mcp": { "command": "sh" } }, { "mcp": { "command": "node", "args": "x" } },
            { "mcp": { "command": "node", "args": ["a\u{0}"] } }, { "ai": {} }, { "ai": { "provider": "lucid", "x": 1 } },
            { "ai": null }, { "permissions": null }, { "permissions": ["fs:all"] }, { "permissions": "network:loopback" },
            { "permissions": [] }, { "csp": null }, { "csp": {} }, { "files": "<delete>" }, { "files": [] },
            { "files": {} }, { "files": { "LICENSE": "x" } }, { "files": { "../a": "0".repeat(64) } },
            { "files": { "LICENSE": "0".repeat(64), "license": "0".repeat(64) } },
            { "files": { "signature": "0".repeat(64) } }, { "files": { "LICENSE": "A".repeat(64) } },
            { "files": { "a\"b": "0".repeat(64) } }, { "apiVersion": "2" }, { "apiVersion": 0 }, { "apiVersion": 2.0 },
            { "apiVersion": 2.5 }, { "apiVersion": 1001 }, { "apiVersion": "<delete>" },
            { "extra": { "z": [1.5, -0.0, 1e20, 1e21, 1e-7, 123_456_789_012_345_678_u64, true, null],
                "\u{e9}": 1, "\u{1f600}": 2, "\u{ffff}": 3, "10": 4, "9": 5, "line": "\u{2028}\u{7f}\u{8}\t\u{1f}" } }]),
        );
    }
    over(
        &server,
        json!([{ "entry": { "main": "no.js", "healthPath": "/h" } }, { "entry": { "main": "app/server.cjs", "healthPath": "h" } },
        { "entry": { "main": "app/server.cjs", "healthPath": "/a b" } }, { "entry": { "main": "app/server.cjs", "healthPath": "/a#" } },
        { "entry": { "main": "/x", "healthPath": "/h" } }, { "csp": { "img-src": ["https://a.example"] } },
        { "mcp": { "command": "app/none" } }]),
    );
    let origin = |o: &str| json!({ "csp": { "connect-src": [o] } });
    for o in [
        "https://a.example",
        "https://a.example/",
        "https://A.example",
        "https://a.example:443",
        "https://a.example:8443",
        "http://a.example",
        "https://u@a.example",
        "https://[::1]",
        "https://127.1",
        "https://xn--bcher-kva.example",
        "https://b\u{fc}cher.example",
        "wss://a.example",
        "https://*.example.com",
        "https://a.example.",
        "",
    ] {
        over(&web, json!([origin(o)]));
    }
    over(
        &web,
        json!([{ "permissions": [] }, { "csp": { "script-src": [] } }, { "csp": { "img-src": "x" } },
        { "csp": { "img-src": vec!["https://a.example"; 17] } }, { "csp": { "media-src": [1] } },
        { "entry": { "root": "..", "index": "index.html" } }, { "entry": { "root": "web", "index": "no.html" } }]),
    );
    over(
        &world,
        json!([{ "entry": { "module": "world/main.mjs" } }, { "entry": { "module": "world/main.JS" } },
        { "mcp": { "command": "node" } }, { "ai": { "provider": "lucid" } }]),
    );
    over(
        &daemon,
        json!([{ "entry": { "exe": "bin/d.exe", "args": [1], "healthPath": "/h" } },
        { "entry": { "exe": "bin/d.exe", "args": null, "healthPath": "/h" } },
        { "entry": { "exe": "con", "healthPath": "/h" } }]),
    );
    out
}

fn paths() -> Vec<String> {
    [
        "a",
        "a/b.js",
        "",
        "/a",
        "a/",
        "a//b",
        ".",
        "..",
        "a/./b",
        "a/../b",
        "a.",
        "a ",
        " a",
        "a\\b",
        "a:b",
        "a*b",
        "a?b",
        "a\"b",
        "a<b",
        "a>b",
        "a|b",
        "a\u{0}b",
        "a\u{1f}b",
        "a\u{7f}b",
        "a\u{80}b",
        "CON",
        "con.txt",
        "Con.tar.gz",
        "console",
        "nul.",
        "com0",
        "com9.x",
        "com10",
        "lpt1",
        "LPT\u{b9}",
        "a/aux/b",
        "con.\u{2028}",
        "\u{1f600}",
        "...",
        "..a",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .chain([
        "x".repeat(400),
        "x".repeat(401),
        "\u{1f600}".repeat(200),
        "\u{1f600}".repeat(201),
    ])
    .collect()
}

fn signatures(m: &Maker<'_>) -> Vec<Value> {
    let package = Package::server(&json!({}));
    let manifest = package.listed().to_string();
    let good = package
        .entries(&Sign::With(m.key))
        .into_iter()
        .find(|e| e.name == "signature")
        .map(|e| String::from_utf8(e.data).expect("base64"))
        .expect("signed");
    let bare = good.trim_end_matches('=').to_owned();
    [
        good.clone(),
        format!("  {good}\n"),
        bare.clone(),
        format!("{bare}="),
        format!("{bare}==="),
        format!("{good}A"),
        format!("{bare}A"),
        bare[1..].to_owned(),
        "A".to_owned(),
        "=".to_owned(),
        "AA=A".to_owned(),
        "AA-_".to_owned(),
        "AA AA".to_owned(),
        String::new(),
    ]
    .iter()
    .map(|sig| json!({ "manifest": manifest, "sig": sig }))
    .chain([json!({ "manifest": manifest, "sig": good, "noKeys": true })])
    .collect()
}

fn urls_asked() -> Vec<Value> {
    [
        "https://a.example/x",
        "HTTPS://A.example",
        "http://a.example",
        "http://127.0.0.1:1/x",
        "http://localhost/x",
        "http://LOCALHOST/x",
        "http://127.1/x",
        "http://[::1]/x",
        "ftp://a/x",
        "file:///x",
        "x",
        "https://",
        "https://u@a.example",
        "https://:p@a.example",
        "https://@a.example",
        "  https://a.example  ",
    ]
    .iter()
    .flat_map(|u| {
        [
            json!({ "url": u, "loopback": false }),
            json!({ "url": u, "loopback": true }),
        ]
    })
    .collect()
}

fn scannable() -> Vec<Value> {
    [
        ("a.js", "x"),
        ("a.CJS", "x"),
        ("a.mjs", "x"),
        ("a.htm", "x"),
        ("a.yml", "x"),
        ("a.exe", "x"),
        ("a.png", "x"),
        ("LICENSE", "x"),
        ("LICENSE", "x\u{0}"),
        ("dir.js/file", "x\u{0}"),
        ("dir.x/file", "x"),
        (".env", "x"),
        ("a.", "x"),
        ("a.jsx.bin", "x"),
        ("a.\u{17f}h", "x"),
    ]
    .iter()
    .map(|(n, d)| json!({ "name": n, "data": STANDARD.encode(d) }))
    .collect()
}

fn pure(m: &Maker<'_>) -> Value {
    let hex = "a".repeat(64);
    let row =
        |id: &str, file: &str| json!({ "id": id, "version": "1.0.0", "file": file, "sha256": hex });
    json!({
        "paths": paths(),
        "manifests": manifests(),
        "signatures": signatures(m),
        "urls": urls_asked(),
        "scannable": scannable(),
        "unavailable": [
            "fail-closed: scan unavailable (x)", "Scanner Not Running", "scan timeout after 5000ms",
            "scan timeout after ms", "scan timeout after 5s", "write to scanner failed", "a finding",
            "malformed scan response", "scanner stdin not writable", "",
        ],
        "offered": [
            null, {}, "x", [null, 1, []],
            [row("a", "a-1.0.0.lplugin.zip"), row("a", "a-1.0.0.lplugin.zip"), row("b", "../b-1.0.0.lplugin.zip"),
             row("c", "c-2.0.0.lplugin.zip"), row("D", "D-1.0.0.lplugin.zip"), { "id": "e" }],
        ],
        "verdicts": [
            r#"{"status":"Valid","subject":"CN=TECHLEAD 187 LLC, O=x"}"#,
            r#"{"status":"Valid","subject":"O=x, cn=\"TECHLEAD 187 LLC\""}"#,
            r#"{"status":"Valid","subject":"CN=Other"}"#, r#"{"status":"Valid","subject":""}"#,
            r#"{"status":"Valid","subject":"CN="}"#, r#"{"status":"NotSigned"}"#, r#"{"status":5}"#,
            "{}", "[]", "null", "5", "\"x\"", "", "junk", "  {\"status\":\"HashMismatch\"}\r\n",
        ],
        "needs": ["a.exe", "A.EXE", "a.dll", "a.Dll", ".exe", "exe", "a.exe.txt", "dir.exe/a"],
    })
}

impl Cases {
    pub(crate) fn build(key: &Key, pkgs: &Path) -> Self {
        let m = Maker { key, pkgs };
        let scenarios = [
            ("lifecycle", lifecycle(&m)),
            ("urls", urls(&m)),
            ("private", private(&m)),
            ("offered", offered(&m)),
            ("worlds", worlds(&m)),
            ("daemons", daemons(&m)),
            ("archives", archives(&m)),
            ("heal", heal(&m)),
        ]
        .into_iter()
        .map(|(name, steps)| json!({ "name": name, "steps": steps }))
        .collect();
        Self {
            pure: pure(&m),
            scenarios,
        }
    }
}
