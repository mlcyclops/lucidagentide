// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The registry reader: the shared signing vector, what installs, what is left out and what is refused.

mod host;
mod links;

use std::path::Path;

use host::{Host, TempDir, locked};
use lucid_policy::json::Value as Json;
use lucid_skills::lock::Locks;
use lucid_skills::registry_install::{
    InstallResult, TrustedKey, install_registry_skill, left_out_note, replaced_note, trusted_keys,
    verify_signature,
};
use lucid_skills::skill_publish::{SkillResource, manifest_signing_text};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, Ed25519KeyPair, KeyPair as _};
use serde_json::{Value, json};

const VECTOR: &str = include_str!("../../../../desktop/fixtures/skill_manifest_v1.json");

fn vector() -> Value {
    serde_json::from_str(VECTOR).expect("vector")
}

fn text(v: &Value) -> &str {
    v.as_str().expect("text")
}

fn b64(s: &str) -> Vec<u8> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(s)
        .expect("base64")
}

fn encode(b: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(b)
}

#[test]
fn the_shared_vector_signs_and_verifies_here() {
    let v = vector();
    let input = &v["input"];
    let resources: Vec<SkillResource> = input["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .map(|r| SkillResource {
            path: text(&r["path"]).into(),
            content: text(&r["content"]).into(),
        })
        .collect();
    let signed = manifest_signing_text(
        text(&input["name"]),
        text(&input["version"]),
        text(&input["content"]),
        &resources,
    );
    assert_eq!(signed, text(&v["text"]));
    assert_eq!(host::sha(&signed), text(&v["textSha256"]));
    let examples = v["examples"].as_array().expect("examples");
    assert_eq!(examples.len(), 2);
    for e in examples {
        let keys =
            trusted_keys(&json!([{ "id": e["keyId"], "spki": e["publicKeySpki"] }]).to_string());
        let got = verify_signature(&signed, text(&e["manifestSignature"]), &keys);
        assert_eq!(got, Ok(text(&e["keyId"])), "{}", e["algorithm"]);
        let changed = signed.replace("notes", "other");
        assert!(verify_signature(&changed, text(&e["manifestSignature"]), &keys).is_err());
        if e["algorithm"] == "ed25519" {
            // deterministic: this side signs the same bytes
            let key = Ed25519KeyPair::from_pkcs8_maybe_unchecked(&b64(text(&e["privateKeyPkcs8"])))
                .expect("key");
            assert_eq!(
                encode(key.sign(signed.as_bytes()).as_ref()),
                text(&e["manifestSignature"])
            );
        }
    }
}

/// A publisher's key and its entry in the trust list.
struct Signer {
    ed: Option<Ed25519KeyPair>,
    ec: Option<EcdsaKeyPair>,
    id: &'static str,
}

impl Signer {
    fn ed25519(id: &'static str) -> Self {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).expect("key");
        let ed = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("pair");
        Self {
            ed: Some(ed),
            ec: None,
            id,
        }
    }

    fn p256(id: &'static str) -> Self {
        let rng = SystemRandom::new();
        let pkcs8 =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).expect("key");
        let ec = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
            .expect("pair");
        Self {
            ed: None,
            ec: Some(ec),
            id,
        }
    }

    fn entry(&self) -> Value {
        let (prefix, key): (&[u8], &[u8]) = match (&self.ed, &self.ec) {
            (Some(k), _) => (b"\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00", k.public_key().as_ref()),
            (_, Some(k)) => (
                b"\x30\x59\x30\x13\x06\x07\x2a\x86\x48\xce\x3d\x02\x01\x06\x08\x2a\x86\x48\xce\x3d\x03\x01\x07\x03\x42\x00",
                k.public_key().as_ref(),
            ),
            _ => unreachable!(),
        };
        json!({ "id": self.id, "spki": encode(&[prefix, key].concat()) })
    }

    fn sign(&self, message: &str) -> String {
        let bytes = message.as_bytes();
        match (&self.ed, &self.ec) {
            (Some(k), _) => encode(k.sign(bytes).as_ref()),
            (_, Some(k)) => encode(
                k.sign(&SystemRandom::new(), bytes)
                    .expect("signed")
                    .as_ref(),
            ),
            _ => unreachable!(),
        }
    }
}

fn keys(signers: &[&Signer]) -> Vec<TrustedKey> {
    let entries: Vec<Value> = signers.iter().map(|s| s.entry()).collect();
    trusted_keys(&Value::from(entries).to_string())
}

const SKILL: &str = "# notes\n\nWrite the notes.\n";

#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Signed,
    Unsigned,
}

/// An artifact of `files`, signed over `SKILL.md` and, when the list is signed, over the list of files.
fn artifact(signer: &Signer, files: &[(&str, &str)], list: List) -> Value {
    let resources: Vec<SkillResource> = files
        .iter()
        .map(|(path, content)| SkillResource {
            path: (*path).into(),
            content: (*content).into(),
        })
        .collect();
    let mut a = json!({
        "name": "notes", "version": "1.0.0", "content": SKILL, "signature": signer.sign(SKILL),
        "keyId": signer.id, "registryRef": "local:notes:1.0.0",
        "resources": files.iter().map(|(p, c)| json!({ "path": p, "content": c })).collect::<Vec<_>>(),
    });
    if list == List::Signed {
        a["manifestSignature"] = signer
            .sign(&manifest_signing_text("notes", "1.0.0", SKILL, &resources))
            .into();
    }
    a
}

fn install(a: &Value, ws: &Path, trusted: &[TrustedKey], host: &Host) -> InstallResult {
    let parsed = Json::parse(&a.to_string()).expect("json");
    install_registry_skill(&parsed, ws, &Locks::of_home(ws), trusted, host)
}

/// Every file of the installed skill and its marker.
fn installed(ws: &Path) -> (Vec<String>, Value) {
    let root = ws.join(".omp/skills/notes");
    let mut files = Vec::new();
    let mut folders = vec![root.clone()];
    while let Some(at) = folders.pop() {
        for e in std::fs::read_dir(at).expect("folder") {
            let e = e.expect("entry");
            if e.file_type().expect("type").is_dir() {
                folders.push(e.path());
            } else {
                let rel = e
                    .path()
                    .strip_prefix(&root)
                    .expect("inside")
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push(rel);
            }
        }
    }
    files.sort();
    let marker = std::fs::read_to_string(root.join(".lucid-registry.json")).expect("marker");
    (files, serde_json::from_str(&marker).expect("marker json"))
}

fn siblings(ws: &Path, under: &str) -> Vec<String> {
    std::fs::read_dir(ws.join(under)).map_or_else(
        |_| Vec::new(),
        |d| {
            d.map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
                .collect()
        },
    )
}

#[test]
fn a_signed_list_installs_every_file_with_its_hash() {
    for signer in [Signer::ed25519("ed"), Signer::p256("ec")] {
        let (dir, host) = (TempDir::new(), Host::default());
        let a = artifact(
            &signer,
            &[("refs/a.md", "A"), ("run.sh", "echo")],
            List::Signed,
        );
        let r = install(&a, &dir.0, &keys(&[&signer]), &host);
        assert!(r.ok, "{r:?}");
        assert_eq!(
            (r.stage, r.key_id.as_deref(), r.reason),
            ("done", Some(signer.id), None)
        );
        let (files, marker) = installed(&dir.0);
        assert_eq!(
            files,
            [".lucid-registry.json", "SKILL.md", "refs/a.md", "run.sh"]
        );
        assert_eq!(
            marker["files"]["refs/a.md"],
            "559aead08264d5795d3909718cdd05abd49572e84fe55590eef31a88a08fdffd"
        );
        assert_eq!(marker.get("filesLeftOut"), None);
        assert_eq!(locked(&host.scanned).len(), 3, "SKILL.md and both files");
        assert_eq!(siblings(&dir.0, ".omp/skills"), ["notes"]);
    }
}

#[test]
fn without_a_signed_list_skill_md_installs_alone_and_the_card_says_so() {
    let signer = Signer::ed25519("k");
    let (dir, host) = (TempDir::new(), Host::default());
    for list in [Value::Null, Value::from("")] {
        let mut a = artifact(
            &signer,
            &[("refs/a.md", "A"), ("../out", "FLAG")],
            List::Unsigned,
        );
        a["manifestSignature"] = list;
        let r = install(&a, &dir.0, &keys(&[&signer]), &host);
        assert!(r.ok, "{r:?}");
        assert_eq!(r.reason, Some(left_out_note(2)));
        let (files, marker) = installed(&dir.0);
        assert_eq!(files, [".lucid-registry.json", "SKILL.md"]);
        assert_eq!(marker["filesLeftOut"], 2);
    }
    assert!(!dir.0.join(".omp/skills/out").exists());
}

#[test]
fn a_list_that_does_not_match_installs_nothing_and_keeps_the_earlier_install() {
    let signer = Signer::ed25519("k");
    let other = Signer::ed25519("other");
    let trusted = keys(&[&signer, &other]);
    let (dir, host) = (TempDir::new(), Host::default());
    assert!(
        install(
            &artifact(&signer, &[("a", "old")], List::Signed),
            &dir.0,
            &trusted,
            &host
        )
        .ok
    );
    let good = artifact(&signer, &[("a", "new"), ("b", "B")], List::Signed);
    let cases: Vec<(&str, Value)> = vec![
        (
            "changed",
            with(&good, "/resources/0/content", "tampered".into()),
        ),
        ("renamed", with(&good, "/resources/0/path", "c".into())),
        (
            "removed",
            with(
                &good,
                "/resources",
                json!([{ "path": "a", "content": "new" }]),
            ),
        ),
        (
            "added",
            with(
                &good,
                "/resources",
                json!([{ "path": "a", "content": "new" }, { "path": "b", "content": "B" }, { "path": "x", "content": "" }]),
            ),
        ),
        ("emptied", with(&good, "/resources", Value::Null)),
        ("version", with(&good, "/version", "2.0.0".into())),
        ("not text", with(&good, "/manifestSignature", 7.into())),
        (
            "another trusted key",
            with(
                &good,
                "/manifestSignature",
                other
                    .sign(&manifest_signing_text(
                        "notes",
                        "1.0.0",
                        SKILL,
                        &[
                            SkillResource {
                                path: "a".into(),
                                content: "new".into(),
                            },
                            SkillResource {
                                path: "b".into(),
                                content: "B".into(),
                            },
                        ],
                    ))
                    .into(),
            ),
        ),
    ];
    for (what, a) in cases {
        let r = install(&a, &dir.0, &trusted, &host);
        assert_eq!((r.ok, r.stage), (false, "signature"), "{what}: {r:?}");
        let kept = std::fs::read_to_string(dir.0.join(".omp/skills/notes/a")).expect("kept");
        assert_eq!(kept, "old", "{what}");
    }
    assert_eq!(locked(&host.blocks).len(), 8);
}

/// `a` with the value at `pointer` replaced.
fn with(a: &Value, pointer: &str, value: Value) -> Value {
    let mut a = a.clone();
    *a.pointer_mut(pointer).expect("there") = value;
    a
}

#[test]
fn unsigned_untrusted_and_unusable_keys_install_nothing() {
    let signer = Signer::ed25519("k");
    let (dir, host) = (TempDir::new(), Host::default());
    let a = artifact(&signer, &[], List::Unsigned);
    let rsa = trusted_keys(r#"[{"id":"r","spki":"MIIBIjANBgkq"}]"#);
    for (what, a, trusted, why) in [
        (
            "unsigned",
            with(&a, "/signature", "".into()),
            keys(&[&signer]),
            "unsigned artifact",
        ),
        (
            "no keys",
            a.clone(),
            Vec::new(),
            "no trusted registry keys configured",
        ),
        (
            "another key",
            a.clone(),
            keys(&[&Signer::ed25519("x")]),
            "signature does not match any trusted registry key",
        ),
        (
            "other kind",
            a.clone(),
            rsa,
            "signature does not match any trusted registry key (trusted keys that are neither Ed25519 nor ECDSA P-256 are not used: 1)",
        ),
    ] {
        let r = install(&a, &dir.0, &trusted, &host);
        assert_eq!(
            (r.stage, r.reason.as_deref()),
            ("signature", Some(why)),
            "{what}"
        );
    }
    assert!(!dir.0.join(".omp").exists());
    for (what, a, why) in [
        (
            "name",
            with(&a, "/name", "../x".into()),
            "invalid skill name (must be kebab-case)",
        ),
        (
            "content",
            with(&a, "/content", " \n".into()),
            "empty skill content",
        ),
        (
            "resources",
            with(&a, "/resources", "x".into()),
            "the skill's resources are not a list",
        ),
    ] {
        let r = install(&a, &dir.0, &keys(&[&signer]), &host);
        assert_eq!(
            (r.stage, r.reason.as_deref()),
            ("validate", Some(why)),
            "{what}"
        );
    }
}

#[test]
fn a_signed_list_of_paths_that_leave_the_folder_is_refused() {
    let signer = Signer::ed25519("k");
    let (dir, host) = (TempDir::new(), Host::default());
    for files in [
        &[("../x", "1")][..],
        &[("SKILL.md", "1")],
        &[(".lucid-registry.json", "{}")],
        &[("a", "1"), ("A", "2")],
    ] {
        let r = install(
            &artifact(&signer, files, List::Signed),
            &dir.0,
            &keys(&[&signer]),
            &host,
        );
        assert_eq!((r.ok, r.stage), (false, "validate"), "{files:?}");
    }
    assert!(!dir.0.join(".omp").exists());
}

#[test]
fn a_flagged_file_or_a_dead_scanner_installs_nothing() {
    let signer = Signer::ed25519("k");
    let (dir, host) = (TempDir::new(), Host::default());
    let a = artifact(&signer, &[("a", "FLAG")], List::Signed);
    let r = install(&a, &dir.0, &keys(&[&signer]), &host);
    assert_eq!((r.stage, r.findings), ("scan", Some(2)));
    let dead = Host {
        dead: true,
        ..Host::default()
    };
    let r = install(&a, &dir.0, &keys(&[&signer]), &dead);
    assert_eq!(
        r.reason.as_deref(),
        Some("scanner unavailable: scanner not running")
    );
    assert_eq!(
        serde_json::to_value(&r).expect("json")["trust"],
        "quarantined"
    );
    assert_eq!(locked(&dead.blocks)[0].findings, "scanner-unavailable");
    assert!(!dir.0.join(".omp").exists());
}

#[test]
fn an_earlier_folder_that_holds_anything_else_is_kept() {
    let signer = Signer::ed25519("k");
    let trusted = keys(&[&signer]);
    let a = artifact(&signer, &[("refs/a.md", "A")], List::Signed);
    let skill = |dir: &TempDir, rel: &str| dir.0.join(".omp/skills/notes").join(rel);
    // unchanged, with a file manager's litter: replaced, nothing kept
    let (dir, host) = (TempDir::new(), Host::default());
    assert!(install(&a, &dir.0, &trusted, &host).ok);
    std::fs::write(skill(&dir, ".DS_Store"), "x").expect("litter");
    let r = install(&a, &dir.0, &trusted, &host);
    assert_eq!((r.ok, r.reason), (true, None));
    assert_eq!(
        siblings(&dir.0, ".omp/skills-replaced"),
        Vec::<String>::new()
    );
    assert_eq!(siblings(&dir.0, ".omp/skills"), ["notes"]);
    for edit in ["SKILL.md", "refs/a.md", "mine.txt", "no marker"] {
        let (dir, host) = (TempDir::new(), Host::default());
        assert!(install(&a, &dir.0, &trusted, &host).ok);
        let target = if edit == "no marker" {
            std::fs::remove_file(skill(&dir, ".lucid-registry.json")).expect("removed");
            "SKILL.md"
        } else {
            std::fs::write(skill(&dir, edit), "my edit").expect("edit");
            edit
        };
        let before = std::fs::read(skill(&dir, target)).expect("before");
        let r = install(&a, &dir.0, &trusted, &host);
        let kept = siblings(&dir.0, ".omp/skills-replaced");
        assert_eq!(kept.len(), 1, "{edit}");
        let folder = Path::new(".omp").join("skills-replaced").join(&kept[0]);
        assert_eq!(
            r.reason,
            Some(replaced_note(&folder.to_string_lossy())),
            "{edit}"
        );
        let held = std::fs::read(dir.0.join(&folder).join(target)).expect("kept file");
        assert_eq!(held, before, "{edit}");
        assert_eq!(
            installed(&dir.0).1["replacedFolder"],
            folder.to_string_lossy().as_ref()
        );
    }
}

#[test]
fn a_linked_skills_folder_takes_no_install() {
    let signer = Signer::ed25519("k");
    let trusted = keys(&[&signer]);
    let a = artifact(&signer, &[], List::Unsigned);
    for at in [".omp", ".omp/skills"] {
        let (dir, host) = (TempDir::new(), Host::default());
        let (ws, outside) = (dir.0.join("ws"), dir.0.join("outside"));
        std::fs::create_dir_all(ws.join(at).parent().expect("parent")).expect("dirs");
        std::fs::create_dir_all(&outside).expect("outside");
        links::folder(&outside, &ws.join(at));
        let r = install(&a, &ws, &trusted, &host);
        assert_eq!((r.ok, r.stage), (false, "write"), "{at}: {r:?}");
        assert_eq!(
            std::fs::read_dir(&outside).expect("outside").count(),
            0,
            "{at}"
        );
    }
    // the place an earlier folder would be kept in
    let (dir, host) = (TempDir::new(), Host::default());
    let outside = dir.0.join("outside");
    std::fs::create_dir_all(&outside).expect("outside");
    std::fs::create_dir_all(dir.0.join(".omp/skills/notes")).expect("hand made");
    std::fs::write(dir.0.join(".omp/skills/notes/SKILL.md"), "mine").expect("mine");
    links::folder(&outside, &dir.0.join(".omp/skills-replaced"));
    let r = install(&a, &dir.0, &trusted, &host);
    assert_eq!((r.ok, r.stage), (false, "write"), "{r:?}");
    assert_eq!(
        std::fs::read_to_string(dir.0.join(".omp/skills/notes/SKILL.md")).expect("kept"),
        "mine"
    );
}
