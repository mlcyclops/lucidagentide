// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Archives and `.lplugin` packages for the tests, signed with a made-up key of this run.

use std::io::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use flate2::Compression;
use flate2::write::DeflateEncoder;
use lucid_skills::plugins::manifest::{Files, validate};
use lucid_skills::plugins::package::{TrustedKey, sha256_hex};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use serde_json::{Map, Value, json};

/// A signing key of this run.
pub(crate) struct Key(Ed25519KeyPair);

impl Key {
    pub(crate) fn new() -> Self {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).expect("a key");
        Self(Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("a key"))
    }

    pub(crate) fn spki(&self) -> Vec<u8> {
        let mut der = vec![
            0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
        ];
        der.extend_from_slice(self.0.public_key().as_ref());
        der
    }

    pub(crate) fn trusted(&self) -> Vec<TrustedKey> {
        vec![TrustedKey::from_spki_der("test-publisher", &self.spki()).expect("an SPKI")]
    }

    pub(crate) fn sign(&self, bytes: &[u8]) -> String {
        STANDARD.encode(self.0.sign(bytes).as_ref())
    }
}

/// One archive entry, with the lies a test may tell about it.
#[derive(Clone)]
pub(crate) struct Entry {
    pub(crate) name: String,
    pub(crate) data: Vec<u8>,
    /// `None` takes STORE or DEFLATE, whichever is smaller.
    pub(crate) method: Option<u16>,
    pub(crate) flags: u16,
    pub(crate) declared: Option<u32>,
    pub(crate) declared_packed: Option<u32>,
    /// Write these bytes as the packed data.
    pub(crate) packed: Option<Vec<u8>>,
}

impl Entry {
    pub(crate) fn new(name: &str, data: impl Into<Vec<u8>>) -> Self {
        Self {
            name: name.to_owned(),
            data: data.into(),
            method: None,
            flags: 0,
            declared: None,
            declared_packed: None,
            packed: None,
        }
    }
}

fn u16le(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn u32le(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn len32(n: usize) -> u32 {
    u32::try_from(n).expect("small")
}

fn len16(n: usize) -> u16 {
    u16::try_from(n).expect("small")
}

/// A ZIP of `entries`; `count` overrides the entry count of the end record.
pub(crate) fn zip(entries: &[Entry], count: Option<u16>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for e in entries {
        let mut deflate = DeflateEncoder::new(Vec::new(), Compression::default());
        deflate.write_all(&e.data).expect("in memory");
        let deflated = deflate.finish().expect("in memory");
        let method = e
            .method
            .unwrap_or(if deflated.len() >= e.data.len() { 0 } else { 8 });
        let body = e.packed.clone().unwrap_or_else(|| {
            if method == 8 {
                deflated.clone()
            } else {
                e.data.clone()
            }
        });
        let packed = e.declared_packed.unwrap_or_else(|| len32(body.len()));
        let size = e.declared.unwrap_or_else(|| len32(e.data.len()));
        let offset = len32(out.len());
        u32le(&mut out, 0x0403_4b50);
        for v in [20, e.flags, method, 0, 0] {
            u16le(&mut out, v);
        }
        for v in [0, packed, size] {
            u32le(&mut out, v);
        }
        u16le(&mut out, len16(e.name.len()));
        u16le(&mut out, 0);
        out.extend_from_slice(e.name.as_bytes());
        out.extend_from_slice(&body);
        u32le(&mut central, 0x0201_4b50);
        for v in [20, 20, e.flags, method, 0, 0] {
            u16le(&mut central, v);
        }
        for v in [0, packed, size] {
            u32le(&mut central, v);
        }
        for v in [len16(e.name.len()), 0, 0, 0, 0] {
            u16le(&mut central, v);
        }
        u32le(&mut central, 0);
        u32le(&mut central, offset);
        central.extend_from_slice(e.name.as_bytes());
    }
    let (at, size) = (len32(out.len()), len32(central.len()));
    out.extend_from_slice(&central);
    u32le(&mut out, 0x0605_4b50);
    let count = count.unwrap_or_else(|| len16(entries.len()));
    for v in [0, 0, count, count] {
        u16le(&mut out, v);
    }
    u32le(&mut out, size);
    u32le(&mut out, at);
    u16le(&mut out, 0);
    out
}

/// What goes wrong with a package's signature.
pub(crate) enum Sign<'a> {
    With(&'a Key),
    /// Signed, then the manifest changed.
    Tampered(&'a Key),
    Text(&'a str),
    None,
}

/// A package to build.
pub(crate) struct Package {
    pub(crate) manifest: Value,
    pub(crate) files: Vec<(String, Vec<u8>)>,
}

impl Package {
    /// The server fixture of `desktop/plugins/fixtures.ts`, with `over` laid on the manifest.
    pub(crate) fn server(over: &Value) -> Self {
        let mut manifest = server_manifest();
        merge(&mut manifest, over);
        Self {
            manifest,
            files: vec![
                (
                    "LICENSE".to_owned(),
                    b"LUCID Premium Plugin License (test fixture)\n".to_vec(),
                ),
                (
                    "app/server.cjs".to_owned(),
                    b"require('http').createServer(() => {}).listen(0);\n".to_vec(),
                ),
                (
                    "app/mcp.cjs".to_owned(),
                    b"process.stdin.resume();\n".to_vec(),
                ),
            ],
        }
    }

    /// A free, civilian web plugin.
    pub(crate) fn web(id: &str, version: &str) -> Self {
        Self {
            manifest: json!({
                "schema": 1, "id": id, "name": "Fixture Web", "version": version, "publisher": "Someone",
                "license": "MIT", "tier": "free", "section": "civilian", "kind": "web",
                "entry": { "root": "web", "index": "index.html" },
                "permissions": ["network:internet"], "csp": { "img-src": ["https://example.com"] },
            }),
            files: vec![
                ("LICENSE".to_owned(), b"MIT\n".to_vec()),
                ("web/index.html".to_owned(), b"<p>hello</p>\n".to_vec()),
                ("web/logo.bin".to_owned(), vec![0, 1, 2, 3]),
                ("web/README".to_owned(), b"read me\n".to_vec()),
            ],
        }
    }

    /// A signed-world shape.
    pub(crate) fn world(id: &str, version: &str) -> Self {
        Self {
            manifest: json!({
                "schema": 1, "id": id, "name": "Fixture World", "version": version,
                "publisher": "TECHLEAD 187 LLC", "license": "LUCID-World-1.0", "tier": "premium",
                "section": "civilian", "kind": "world", "entry": { "module": "world/main.js" },
                "apiVersion": 2,
            }),
            files: vec![
                ("LICENSE".to_owned(), b"World license\n".to_vec()),
                (
                    "world/main.js".to_owned(),
                    format!("export const v = \"{version}\";\n").into_bytes(),
                ),
                ("world/art.png".to_owned(), vec![137, 80, 78, 71, 0, 9]),
                ("world/data file.json".to_owned(), b"{}".to_vec()),
            ],
        }
    }

    /// A daemon with a program and a library.
    pub(crate) fn daemon(id: &str, program: &[u8]) -> Self {
        Self {
            manifest: json!({
                "schema": 1, "id": id, "name": "Fixture Daemon", "version": "1.0.0",
                "publisher": "TECHLEAD 187 LLC", "license": "L", "tier": "premium",
                "section": "government", "kind": "daemon",
                "entry": { "exe": "bin/d.exe", "args": ["--port"], "healthPath": "/health" },
            }),
            files: vec![
                ("LICENSE".to_owned(), b"L\n".to_vec()),
                ("bin/d.exe".to_owned(), program.to_vec()),
                ("bin/lib.DLL".to_owned(), b"library".to_vec()),
            ],
        }
    }

    pub(crate) fn file(mut self, name: &str, data: &[u8]) -> Self {
        self.files.retain(|(n, _)| n != name);
        self.files.push((name.to_owned(), data.to_vec()));
        self
    }

    /// The manifest with the `files` list of these files.
    pub(crate) fn listed(&self) -> Value {
        let mut manifest = self.manifest.clone();
        let files: Map<String, Value> = self
            .files
            .iter()
            .map(|(n, d)| (n.clone(), sha256_hex(d).into()))
            .collect();
        manifest["files"] = files.into();
        manifest
    }

    /// The archive entries: the manifest, the signature, the files.
    pub(crate) fn entries(&self, sign: &Sign<'_>) -> Vec<Entry> {
        let listed = self.listed();
        let canonical = validate(listed.clone(), Files::Required)
            .map_or_else(|_| listed.to_string().into_bytes(), |m| m.canonical_bytes());
        let mut entries = Vec::new();
        let (manifest, signature) = match sign {
            Sign::With(key) => (canonical.clone(), Some(key.sign(&canonical))),
            Sign::Tampered(key) => {
                let signature = key.sign(&canonical);
                let mut changed = listed;
                changed["name"] = "Changed".into();
                (changed.to_string().into_bytes(), Some(signature))
            }
            Sign::Text(text) => (canonical, Some((*text).to_owned())),
            Sign::None => (canonical, None),
        };
        entries.push(Entry::new("lucid-plugin.json", manifest));
        if let Some(signature) = signature {
            entries.push(Entry::new("signature", signature));
        }
        entries.extend(self.files.iter().map(|(n, d)| Entry::new(n, d.clone())));
        entries
    }

    pub(crate) fn zip(&self, sign: &Sign<'_>) -> Vec<u8> {
        zip(&self.entries(sign), None)
    }
}

pub(crate) fn server_manifest() -> Value {
    json!({
        "schema": 1, "id": "fixture-server", "name": "Fixture Server", "version": "0.1.0",
        "publisher": "TECHLEAD 187 LLC", "license": "LUCID-Premium-Plugin-1.0", "tier": "premium",
        "section": "civilian", "kind": "server",
        "entry": { "main": "app/server.cjs", "healthPath": "/api/health" },
        "mcp": { "command": "node", "args": ["app/mcp.cjs"] },
        "ai": { "provider": "lucid" },
        "permissions": ["network:loopback", "fs:plugin-data"],
    })
}

/// Lays the keys of `over` on `base`; a `"<delete>"` value removes the key.
pub(crate) fn merge(base: &mut Value, over: &Value) {
    let (Some(base), Some(over)) = (base.as_object_mut(), over.as_object()) else {
        return;
    };
    for (k, v) in over {
        if v == "<delete>" {
            base.remove(k);
        } else {
            base.insert(k.clone(), v.clone());
        }
    }
}
