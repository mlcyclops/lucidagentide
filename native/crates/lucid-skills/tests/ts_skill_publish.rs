// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/skill_publish.test.ts` (P-SKILLREG.2, ADR-0102): the publish seam. The fail-safe contract,
//! the confined local write and its round trip, and `publishersFor`'s local-only default.

mod links;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lucid_skills::skill_publish::{
    LocalRegistryPublisher, PublishDispatcher, PublishReceipt, PublisherStatus, RegistryPublisher,
    RemotePublishers, RemoteTarget, SkillArtifact, SkillRegistryConfig, SkillResource,
    SkillSignature, build_skill_artifact, load_from_local_registry, publishers_for,
};

const SKILL: &str =
    "# incident-triage\n\n1. Pull signals. 2. One hypothesis. 3. Mitigate. 4. Write it up.";

/// A directory that is removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lucid-pub-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn resource(path: &str, content: &str) -> SkillResource {
    SkillResource {
        path: path.into(),
        content: content.into(),
    }
}

fn artifact(name: &str, version: &str, content: &str) -> SkillArtifact {
    build_skill_artifact(name, version, content, Vec::new(), None)
}

#[test]
fn computes_a_stable_sha256_digest_and_stays_unsigned_without_a_signer() {
    let a = artifact("incident-triage", "1.0.0", SKILL);
    assert_eq!(a.digest.len(), 64);
    assert!(a.digest.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!((a.signature, a.key_id), (None, None));
    assert_eq!(artifact("x", "1", SKILL).digest, a.digest);
    assert_eq!(
        artifact("x", "1", "abc").digest,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn a_signer_sets_the_signature_and_key_id() {
    let sign = |c: &str| SkillSignature {
        signature: format!("sig-{}", c.len()),
        key_id: "local-key".into(),
    };
    let a = build_skill_artifact("x", "1.0.0", SKILL, Vec::new(), Some(&sign));
    assert_eq!(a.signature, Some(format!("sig-{}", SKILL.len())));
    assert_eq!(a.key_id.as_deref(), Some("local-key"));
}

#[test]
fn publishes_the_skill_manifest_and_confined_resources() {
    let dir = TempDir::new();
    let root = &dir.0;
    let publisher = LocalRegistryPublisher::new(root.clone());
    let resources = vec![
        resource("scripts/run.sh", "echo hi"),
        resource("../escape.txt", "x"),
    ];
    let a = build_skill_artifact("incident-triage", "1.2.0", SKILL, resources, None);
    let r = publisher.publish(&a);
    assert!(r.ok, "{r:?}");
    let v = root.join("incident-triage").join("1.2.0");
    assert_eq!(r.location.as_deref(), v.to_str());
    assert_eq!(
        std::fs::read_to_string(v.join("SKILL.md")).expect("skill"),
        SKILL
    );
    assert!(v.join("artifact.json").is_file());
    assert!(v.join("res/scripts/run.sh").is_file());
    assert!(!root.join("incident-triage/escape.txt").exists());
    assert!(!v.join("escape.txt").exists());
    assert_eq!(publisher.status().published, 1);
}

#[test]
fn an_invalid_name_or_version_is_a_failed_receipt() {
    let dir = TempDir::new();
    let publisher = LocalRegistryPublisher::new(dir.0.clone());
    for (name, version) in [
        ("Not A Slug", "1.0.0"),
        ("", "1"),
        ("a--b", "1"),
        ("-a", "1"),
        ("a-", "1"),
        ("ok", ""),
        ("ok", ".."),
        ("ok", "-1"),
        ("ok", "1/2"),
        ("ok", "1é"),
    ] {
        let r = publisher.publish(&artifact(name, version, SKILL));
        assert!(!r.ok, "{name} {version}");
        assert_eq!(r.reason.as_deref(), Some("invalid skill name or version"));
    }
    assert_eq!(publisher.status().failed, 10);
    assert_eq!(std::fs::read_dir(&dir.0).expect("root").count(), 0);
}

#[test]
fn publish_then_load_returns_the_same_content_signature_and_resources() {
    let dir = TempDir::new();
    let publisher = LocalRegistryPublisher::new(dir.0.clone());
    let sign = |_: &str| SkillSignature {
        signature: "AAAA".into(),
        key_id: "k1".into(),
    };
    let resources = [resource("refs/notes.md", "notes")];
    let a = build_skill_artifact("triage", "2.0.0", SKILL, resources.to_vec(), Some(&sign));
    assert!(publisher.publish(&a).ok);
    let loaded = load_from_local_registry("triage", Some("2.0.0"), &dir.0).expect("loaded");
    assert_eq!(loaded.content, SKILL);
    assert_eq!(
        (loaded.signature.as_str(), loaded.key_id.as_str()),
        ("AAAA", "k1")
    );
    assert_eq!(loaded.registry_ref, "local:triage:2.0.0");
    assert_eq!(loaded.resources, resources);
}

#[test]
fn omitting_the_version_loads_the_lexically_latest_and_a_missing_skill_is_none() {
    let dir = TempDir::new();
    let publisher = LocalRegistryPublisher::new(dir.0.clone());
    publisher.publish(&artifact("triage", "1.0.0", "v1"));
    publisher.publish(&artifact("triage", "1.2.0", "v2"));
    let latest = load_from_local_registry("triage", None, &dir.0).expect("latest");
    assert_eq!(latest.version, "1.2.0");
    assert_eq!(load_from_local_registry("nope", None, &dir.0), None);
    assert_eq!(load_from_local_registry("triage", Some(".."), &dir.0), None);
    assert_eq!(load_from_local_registry("../triage", None, &dir.0), None);
}

/// A publisher that answers, or panics.
struct Fake {
    name: &'static str,
    panics: bool,
}

impl RegistryPublisher for Fake {
    fn name(&self) -> &str {
        self.name
    }
    fn kind(&self) -> &'static str {
        "test"
    }
    fn publish(&self, a: &SkillArtifact) -> PublishReceipt {
        assert!(!self.panics, "kaboom");
        PublishReceipt {
            ok: true,
            publisher: self.name.into(),
            name: a.name.clone(),
            version: a.version.clone(),
            digest: a.digest.clone(),
            signed: false,
            location: None,
            reason: None,
        }
    }
    fn status(&self) -> PublisherStatus {
        assert!(!self.panics, "kaboom");
        PublisherStatus {
            name: self.name.into(),
            kind: "test".into(),
            ready: true,
            published: 0,
            failed: 0,
            last_error: None,
        }
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a publisher that answers or panics"
)]
fn fake(name: &'static str, panics: bool) -> Arc<dyn RegistryPublisher> {
    Arc::new(Fake { name, panics })
}

#[test]
fn a_throwing_publisher_is_a_failed_receipt_while_others_succeed() {
    let d = PublishDispatcher::new(vec![fake("local", false), fake("boom", true)]);
    let receipts = d.publish(&artifact("x", "1.0.0", "c"), None);
    let got: Vec<(&str, bool)> = receipts
        .iter()
        .map(|r| (r.publisher.as_str(), r.ok))
        .collect();
    assert_eq!(got, [("local", true), ("boom", false)]);
    assert_eq!(
        receipts[1].reason.as_deref(),
        Some("publisher threw: kaboom")
    );
    let statuses = d.statuses();
    assert_eq!(statuses[1].last_error.as_deref(), Some("status() threw"));
    assert!(!statuses[1].ready);
}

#[test]
fn a_named_target_with_no_publisher_is_a_no_op_receipt() {
    let d = PublishDispatcher::new(vec![fake("local", false)]);
    let receipts = d.publish(&artifact("x", "1.0.0", "c"), Some(&["local", "acme-ecr"]));
    assert!(receipts[0].ok);
    assert_eq!(receipts[1].publisher, "acme-ecr");
    assert!(!receipts[1].ok);
    assert_eq!(
        receipts[1].reason.as_deref(),
        Some("no publisher configured for target")
    );
}

fn names(cfg: &SkillRegistryConfig, remotes: &RemotePublishers) -> Vec<String> {
    publishers_for(Some(cfg), remotes)
        .iter()
        .map(|p| p.name().to_owned())
        .collect()
}

#[test]
fn defaults_to_just_the_local_publisher() {
    let none = RemotePublishers::default();
    assert_eq!(names(&SkillRegistryConfig::default(), &none), ["local"]);
    assert_eq!(publishers_for(None, &none).len(), 1);
}

#[test]
fn disabled_publishes_nothing() {
    let off = SkillRegistryConfig {
        enabled: Some(false),
        ..SkillRegistryConfig::default()
    };
    assert_eq!(
        names(&off, &RemotePublishers::default()),
        Vec::<String>::new()
    );
}

#[test]
fn a_declared_remote_is_included_only_once_registered() {
    let cfg = SkillRegistryConfig {
        remotes: vec![RemoteTarget {
            name: "acme-ecr".into(),
            kind: "oci".into(),
            endpoint: None,
        }],
        ..SkillRegistryConfig::default()
    };
    let mut remotes = RemotePublishers::default();
    assert_eq!(names(&cfg, &remotes), ["local"]);
    remotes.register(fake("acme-ecr", false));
    assert_eq!(names(&cfg, &remotes), ["local", "acme-ecr"]);
}

// Not in the TS tests.

#[test]
fn writes_the_manifest_bytes_javascript_writes() {
    let dir = TempDir::new();
    let publisher = LocalRegistryPublisher::new(dir.0.clone());
    publisher.publish(&artifact("t", "1", "abc"));
    let text = std::fs::read_to_string(dir.0.join("t/1/artifact.json")).expect("manifest");
    let (head, time) = text.split_once("\"publishedAt\": \"").expect("publishedAt");
    assert_eq!(
        head,
        "{\n  \"name\": \"t\",\n  \"version\": \"1\",\n  \"digest\": \"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\",\n  \"signature\": \"\",\n  \"keyId\": \"\",\n  \"resources\": [],\n  "
    );
    assert_eq!(time.len(), "2026-01-01T00:00:00.000Z\"\n}".len());
    assert!(time.ends_with("Z\"\n}"), "{time}");
}

#[test]
fn a_write_error_is_a_failed_receipt_and_is_remembered() {
    let dir = TempDir::new();
    std::fs::write(dir.0.join("t"), "a file where the skill folder goes").expect("file");
    let publisher = LocalRegistryPublisher::new(dir.0.clone());
    let r = publisher.publish(&artifact("t", "1", "c"));
    assert!(!r.ok);
    let status = publisher.status();
    assert_eq!(status.failed, 1);
    assert_eq!(status.last_error, r.reason);
    assert!(publisher.publish(&artifact("u", "1", "c")).ok);
    assert_eq!(publisher.status().last_error, None);
}

#[test]
fn a_hand_edited_registry_reads_leniently_and_within_bounds() {
    let dir = TempDir::new();
    let v = dir.0.join("t/1");
    std::fs::create_dir_all(v.join("res")).expect("dirs");
    std::fs::write(v.join("SKILL.md"), b"\xef\xbb\xbfbody\xff").expect("skill");
    std::fs::write(v.join("res/a"), "A").expect("res");
    std::fs::write(
        v.join("artifact.json"),
        r#"{"signature":7,"keyId":"k\ud800","resources":["a",5]}"#,
    )
    .expect("manifest");
    let loaded = load_from_local_registry("t", None, &dir.0).expect("loaded");
    assert_eq!(loaded.content, "\u{feff}body\u{fffd}");
    assert_eq!(loaded.signature, "");
    assert_eq!(loaded.key_id, "k\u{fffd}");
    assert_eq!(loaded.resources, [resource("a", "A")]);
    // a listed path that does not lead to a file under `res`
    for rel in ["missing", "../../x", "../SKILL.md", ""] {
        std::fs::write(
            v.join("artifact.json"),
            format!(r#"{{"resources":["a","{rel}"]}}"#),
        )
        .expect("manifest");
        assert_eq!(load_from_local_registry("t", None, &dir.0), None, "{rel}");
    }
    std::fs::write(v.join("artifact.json"), "{").expect("manifest");
    assert_eq!(load_from_local_registry("t", None, &dir.0), None);
    // one file listed until it outgrows the total
    std::fs::write(v.join("res/a"), "A".repeat(8 << 20)).expect("res");
    let many = ["\"a\""; 9].join(",");
    std::fs::write(
        v.join("artifact.json"),
        format!(r#"{{"resources":[{many}]}}"#),
    )
    .expect("manifest");
    assert_eq!(load_from_local_registry("t", None, &dir.0), None);
}

#[test]
fn debug_leaves_the_body_and_signature_out() {
    let sign = |_: &str| SkillSignature {
        signature: "SIGBYTES".into(),
        key_id: "k".into(),
    };
    let resources = vec![resource("a", "RESOURCEBODY")];
    let a = build_skill_artifact("x", "1", "SKILLBODY", resources, Some(&sign));
    let dir = TempDir::new();
    LocalRegistryPublisher::new(dir.0.clone()).publish(&a);
    let loaded = load_from_local_registry("x", None, &dir.0).expect("loaded");
    let debug = format!("{a:?} {loaded:?}");
    for secret in ["SIGBYTES", "RESOURCEBODY", "SKILLBODY"] {
        assert!(!debug.contains(secret), "{debug}");
    }
}

/// Every entry below `dir`.
fn entries(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir).expect("a folder").count()
}

#[test]
fn publish_writes_only_into_real_folders_of_the_registry() {
    for at in ["t", "t/1", "t/1/res", "t/1/res/sub"] {
        let dir = TempDir::new();
        let (root, outside) = (dir.0.join("root"), dir.0.join("outside"));
        let link = root.join(at);
        std::fs::create_dir_all(link.parent().expect("parent")).expect("dirs");
        std::fs::create_dir_all(&outside).expect("outside");
        links::folder(&outside, &link);
        let a = build_skill_artifact("t", "1", "c", vec![resource("sub/key", "K")], None);
        let publisher = LocalRegistryPublisher::new(root.clone());
        let r = publisher.publish(&a);
        assert!(!r.ok, "{at}: {r:?}");
        assert_eq!(entries(&outside), 0, "{at}");
        assert_eq!(
            load_from_local_registry("t", Some("1"), &root),
            None,
            "{at}"
        );
    }
    // the root itself may be a link the user made
    let dir = TempDir::new();
    let (real, root) = (dir.0.join("real"), dir.0.join("root"));
    std::fs::create_dir_all(&real).expect("real");
    links::folder(&real, &root);
    let a = build_skill_artifact("t", "1", "c", vec![resource("a", "A")], None);
    assert!(LocalRegistryPublisher::new(root.clone()).publish(&a).ok);
    let loaded = load_from_local_registry("t", None, &root).expect("loaded");
    assert_eq!(loaded.resources, [resource("a", "A")]);
}

#[test]
fn a_folder_leading_out_of_the_registry_is_not_read() {
    for at in ["t", "t/1", "t/1/res"] {
        let dir = TempDir::new();
        let (root, outside) = (dir.0.join("root"), dir.0.join("outside"));
        let a = build_skill_artifact("t", "1", "c", vec![resource("a", "A")], None);
        assert!(LocalRegistryPublisher::new(root.clone()).publish(&a).ok);
        std::fs::rename(root.join(at), &outside).expect("moved");
        links::folder(&outside, &root.join(at));
        assert_eq!(
            load_from_local_registry("t", Some("1"), &root),
            None,
            "{at}"
        );
    }
}

#[test]
fn a_listed_resource_that_cannot_be_read_gives_no_artifact() {
    let dir = TempDir::new();
    let a = build_skill_artifact(
        "t",
        "1",
        "c",
        vec![resource("a", "A"), resource("b", "B")],
        None,
    );
    assert!(LocalRegistryPublisher::new(dir.0.clone()).publish(&a).ok);
    let load = || load_from_local_registry("t", None, &dir.0);
    assert_eq!(load().expect("whole").resources.len(), 2);
    let b = dir.0.join("t/1/res/b");
    std::fs::remove_file(&b).expect("removed");
    assert_eq!(load(), None, "missing");
    std::fs::create_dir(&b).expect("folder");
    assert_eq!(load(), None, "not a file");
    std::fs::remove_dir(&b).expect("removed");
    let big = std::fs::File::create(&b).expect("file");
    big.set_len((16 << 20) + 1).expect("sparse");
    assert_eq!(load(), None, "over the bound");
}

#[test]
fn a_load_during_publishes_gives_one_publish_whole() {
    let dir = TempDir::new();
    let skill = |body: &str| {
        let resources = (0..4).map(|i| resource(&format!("r{i}"), body)).collect();
        build_skill_artifact("t", "1", body, resources, None)
    };
    let both = [skill("A"), skill("B")];
    let publisher = LocalRegistryPublisher::new(dir.0.clone());
    assert!(publisher.publish(&both[0]).ok);
    let (mut broken, mut loads) = (0, 0);
    std::thread::scope(|s| {
        let writer = s.spawn(|| (0..1500).all(|_| both.iter().all(|a| publisher.publish(a).ok)));
        while !writer.is_finished() {
            let whole = load_from_local_registry("t", None, &dir.0).is_some_and(|l| {
                l.resources.len() == 4 && l.resources.iter().all(|r| r.content == l.content)
            });
            loads += 1;
            broken += u32::from(!whole);
        }
        assert!(writer.join().expect("writer"), "a publish failed");
    });
    assert_eq!(broken, 0, "of {loads} loads");
}

#[test]
fn a_long_resource_name_is_published() {
    let dir = TempDir::new();
    let name = "n".repeat(250);
    let a = build_skill_artifact("t", "1", "c", vec![resource(&name, "A")], None);
    let r = LocalRegistryPublisher::new(dir.0.clone()).publish(&a);
    assert!(r.ok, "{r:?}");
    let loaded = load_from_local_registry("t", None, &dir.0).expect("loaded");
    assert_eq!(loaded.resources, [resource(&name, "A")]);
}

#[test]
#[cfg_attr(not(unix), ignore = "there are no Unix file modes here")]
fn republishing_keeps_the_permissions_of_the_file_it_replaces() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = TempDir::new();
        let publisher = LocalRegistryPublisher::new(dir.0.clone());
        assert!(publisher.publish(&artifact("t", "1", "c")).ok);
        let skill = dir.0.join("t/1/SKILL.md");
        for mode in [0o600, 0o664] {
            std::fs::set_permissions(&skill, std::fs::Permissions::from_mode(mode)).expect("mode");
            assert!(publisher.publish(&artifact("t", "1", "d")).ok);
            let kept = std::fs::metadata(&skill)
                .expect("skill")
                .permissions()
                .mode();
            assert_eq!(kept & 0o777, mode);
        }
    }
}

// Stricter than the original on Windows: a name it cannot keep as written is refused before anything
// is replaced. Elsewhere these are ordinary names.
#[test]
fn a_name_windows_cannot_keep_leaves_the_published_skill_as_it_was_there() {
    let dir = TempDir::new();
    let publisher = LocalRegistryPublisher::new(dir.0.clone());
    assert!(publisher.publish(&artifact("t", "1", "old")).ok);
    let with = |bad| {
        let resources = vec![resource("a", "A"), resource(bad, "B")];
        build_skill_artifact("t", "1", "new", resources, None)
    };
    let mut cases: Vec<SkillArtifact> = ["q\"uote", "a:b", "C:/x", "trail.", "sub /x"]
        .into_iter()
        .map(with)
        .collect();
    cases.extend([artifact("t", "2.", "new"), artifact("con", "1", "new")]);
    for a in &cases {
        let r = publisher.publish(a);
        let what = format!("{a:?} {r:?}");
        if cfg!(windows) {
            assert_eq!(
                r.reason.as_deref(),
                Some("a name or resource path that Windows cannot keep"),
                "{what}"
            );
            let kept = load_from_local_registry("t", None, &dir.0).expect("kept");
            assert_eq!((kept.content.as_str(), kept.version.as_str()), ("old", "1"));
            assert!(!dir.0.join("t/1/res").exists(), "{what}");
            // Listed, not probed: `con` in a path may answer for the console.
            let skills = std::fs::read_dir(&dir.0).expect("root").count();
            assert_eq!(skills, 1, "{what}");
        } else {
            assert!(r.ok, "{what}");
        }
    }
}

#[test]
fn what_would_not_load_back_is_not_published() {
    let dir = TempDir::new();
    let publisher = LocalRegistryPublisher::new(dir.0.clone());
    let big = "x".repeat((16 << 20) + 1);
    let with = |resources| build_skill_artifact("t", "1", "c", resources, None);
    let most = "x".repeat(13 << 20);
    let long = "p/".repeat(100);
    for (what, a) in [
        ("SKILL.md", artifact("t", "1", &big)),
        ("one resource", with(vec![resource("a", &big)])),
        (
            "all resources",
            with((0..5).map(|i| resource(&format!("r{i}"), &most)).collect()),
        ),
        (
            "the manifest",
            with(
                (0..6000)
                    .map(|i| resource(&format!("{long}{i}"), ""))
                    .collect(),
            ),
        ),
    ] {
        let r = publisher.publish(&a);
        assert!(!r.ok, "{what}");
        assert!(!dir.0.join("t").exists(), "{what}: something was written");
    }
}
