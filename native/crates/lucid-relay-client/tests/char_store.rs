//! Characterization tests for desktop/controller/store.ts (it has no TS tests). Each test pins one behavior of
//! the TS `PairingStore` as read from its source; the differential suite replays the TS itself.
use lucid_relay_client::store::{
    Crl, PAIRING_LANES_MAX, PairOptions, PairingStore, RemotePolicy, SPOKE_NODE_RE_DOC,
    is_lane_count, is_pairing_name, is_remote_policy, is_spoke_node,
};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static SEQ: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "lrc-char-store-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("create the temp dir");
        TempDir(p)
    }
    fn file(&self) -> PathBuf {
        self.0.join("pairings.json")
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const SPOKE: &str = "n_0123456789abcdef0123456789abcdef";
const FAKE_HASH: &str = "$argon2id$v=19$m=65536,t=2,p=1$x$y";

fn remote() -> RemotePolicy {
    RemotePolicy {
        extra: serde_json::Map::new(),
        root: "A".repeat(43),
        approval_hours: 2,
        off_task: false,
        crl: Crl {
            extra: serde_json::Map::new(),
            version: 2,
            serials: vec!["s".into()],
            next_update: None,
        },
        presence_required: false,
    }
}

fn opts() -> PairOptions {
    PairOptions {
        remote: None,
        max_lanes: None,
        spoke_node: None,
        read_only: false,
    }
}

fn read(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).expect("read the store file"))
        .expect("the store file is JSON")
}

/// A fixed store file with two pairings (no argon2 needed for lane and CRL bookkeeping).
fn fixed_store(dir: &TempDir) -> PathBuf {
    let path = dir.file();
    let body = json!({ "pairings": [
        { "id": "0011223344556677", "name": "hermes", "workspace": "/w", "hash": FAKE_HASH,
          "createdAt": "2026-01-01T00:00:00.000Z", "lanes": ["l1"] },
        { "id": "8899aabbccddeeff", "name": "two", "workspace": "/w2", "hash": FAKE_HASH,
          "createdAt": "2026-01-01T00:00:00.000Z", "lanes": ["l2", "l3"],
          "remote": { "root": "A".repeat(43), "approvalHours": 2, "offTask": false, "crl": { "version": 2, "serials": ["s"] } } },
        { "id": "fedcba9876543210", "name": "held", "workspace": "/w3", "hash": FAKE_HASH,
          "createdAt": "2026-01-01T00:00:00.000Z", "lanes": [],
          "remote": { "root": "A".repeat(43), "approvalHours": 2, "offTask": false, "crl": { "version": 4, "serials": [], "nextUpdate": 100 } } }
    ]});
    std::fs::write(
        &path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&body).expect("serialize the fixture")
        ),
    )
    .expect("write the fixture");
    path
}

fn write_raw(dir: &TempDir, text: &str) -> PathBuf {
    let path = dir.file();
    std::fs::write(&path, text).expect("write the raw store file");
    path
}

fn one_pairing(extra: &Value) -> String {
    let mut p = json!({ "id": "0011223344556677", "name": "hermes", "workspace": "/w", "hash": FAKE_HASH,
        "createdAt": "2026-01-01T00:00:00.000Z", "lanes": [] });
    for (k, v) in extra.as_object().expect("extra fields are an object") {
        p[k] = v.clone();
    }
    json!({ "pairings": [p] }).to_string()
}

// ---- pure predicates ----

#[test]
fn char_spoke_node_is_n_underscore_and_32_lowercase_hex() {
    assert_eq!(SPOKE_NODE_RE_DOC, "^n_[0-9a-f]{32}$");
    assert!(is_spoke_node(SPOKE));
    for bad in [
        "",
        "n_",
        &SPOKE.to_uppercase(),
        &format!("{SPOKE}0"),
        &SPOKE[..33],
        "x_0123456789abcdef0123456789abcdef",
        &format!("{SPOKE}\n"),
    ] {
        assert!(!is_spoke_node(bad), "{bad:?}");
    }
}

#[test]
fn char_pairing_name_is_alnum_first_then_up_to_47_of_alnum_space_dot_dash_underscore() {
    for ok in ["a", "9", "Hermes 2.0_x-y", &"a".repeat(48)] {
        assert!(is_pairing_name(ok), "{ok:?}");
    }
    for bad in [
        "",
        " a",
        "-a",
        ".a",
        "_a",
        &"a".repeat(49),
        "a/b",
        "a\\b",
        "a\nb",
        "héllo",
        "a\tb",
    ] {
        assert!(!is_pairing_name(bad), "{bad:?}");
    }
}

#[test]
fn char_lane_count_is_an_integer_from_1_to_8() {
    assert_eq!(PAIRING_LANES_MAX, 8);
    for n in [1, 2, 8] {
        assert!(is_lane_count(n));
    }
    for n in [i64::MIN, -1, 0, 9, i64::MAX] {
        assert!(!is_lane_count(n));
    }
}

#[test]
fn char_remote_policy_root_is_40_to_400_base64url_chars() {
    for (root, ok) in [
        ("A".repeat(39), false),
        ("A".repeat(40), true),
        ("A".repeat(400), true),
        ("A".repeat(401), false),
        (format!("{}=", "A".repeat(42)), false),
        (format!("{}+", "A".repeat(42)), false),
        ("aZ09_-".repeat(10), true),
    ] {
        assert_eq!(
            is_remote_policy(&RemotePolicy {
                extra: serde_json::Map::new(),
                root: root.clone(),
                ..remote()
            }),
            ok,
            "{root}"
        );
    }
}

#[test]
fn char_remote_policy_approval_hours_is_1_to_24() {
    for (h, ok) in [(0, false), (1, true), (24, true), (25, false)] {
        assert_eq!(
            is_remote_policy(&RemotePolicy {
                extra: serde_json::Map::new(),
                approval_hours: h,
                ..remote()
            }),
            ok,
            "{h}"
        );
    }
}

#[test]
fn char_remote_policy_crl_numbers_are_safe_integers() {
    let max = (1u64 << 53) - 1;
    let with = |version: u64, next_update: Option<u64>| RemotePolicy {
        extra: serde_json::Map::new(),
        crl: Crl {
            extra: serde_json::Map::new(),
            version,
            serials: vec![],
            next_update,
        },
        ..remote()
    };
    assert!(is_remote_policy(&with(0, None)));
    assert!(is_remote_policy(&with(max, Some(max))));
    assert!(is_remote_policy(&with(0, Some(0))));
    assert!(!is_remote_policy(&with(max + 1, None)));
    assert!(!is_remote_policy(&with(0, Some(max + 1))));
}

// ---- open / broken ----

#[test]
fn char_open_missing_file_is_an_empty_working_store() {
    let dir = TempDir::new();
    let st = PairingStore::open(&dir.file());
    assert_eq!(st.broken(), None);
    assert!(st.by_id("0011223344556677").is_none());
    assert!(!dir.file().exists(), "open never writes");
}

#[test]
fn char_open_unreadable_path_reports_unreadable_with_the_fs_message() {
    let dir = TempDir::new();
    std::fs::create_dir(dir.file()).unwrap();
    let st = PairingStore::open(&dir.file());
    let b = st.broken().expect("broken");
    assert!(
        b.starts_with("pairing store unreadable: ") && b.len() > "pairing store unreadable: ".len(),
        "{b}"
    );
}

#[test]
fn char_open_malformed_json_or_shape_reports_malformed() {
    for text in [
        "",
        "not json",
        "null",
        "[]",
        "{}",
        "{\"pairings\":{}}",
        "{\"pairings\":[null]}",
        "{\"pairings\":[1]}",
    ] {
        let dir = TempDir::new();
        let st = PairingStore::open(&write_raw(&dir, text));
        assert_eq!(st.broken(), Some("pairing store is malformed"), "{text:?}");
    }
}

#[test]
fn char_open_rejects_any_invalid_pairing_field() {
    let bad = [
        json!({ "id": 7 }),
        json!({ "name": null }),
        json!({ "lanes": [1] }),
        json!({ "lanes": "l" }),
        json!({ "readOnly": "yes" }),
        json!({ "maxLanes": 0 }),
        json!({ "maxLanes": 9 }),
        json!({ "maxLanes": 2.5 }),
        json!({ "spokeNode": "n_x" }),
        json!({ "spokeNode": null }),
        json!({ "remote": null }),
        json!({ "remote": { "root": "A".repeat(43), "approvalHours": 2, "offTask": false } }),
        json!({ "remote": { "root": "A".repeat(43), "approvalHours": 1.5, "offTask": false, "crl": { "version": 0, "serials": [] } } }),
        json!({ "remote": { "root": "A".repeat(43), "approvalHours": "2", "offTask": false, "crl": { "version": 0, "serials": [] } } }),
        json!({ "remote": { "root": "A".repeat(43), "approvalHours": 2, "offTask": 1, "crl": { "version": 0, "serials": [] } } }),
        json!({ "remote": { "root": "A".repeat(43), "approvalHours": 2, "offTask": false, "crl": { "version": -1, "serials": [] } } }),
        json!({ "remote": { "root": "A".repeat(43), "approvalHours": 2, "offTask": false, "crl": { "version": 0, "serials": [1] } } }),
        json!({ "remote": { "root": "A".repeat(43), "approvalHours": 2, "offTask": false, "crl": { "version": 0, "serials": [], "nextUpdate": -5 } } }),
        json!({ "remote": { "root": "A".repeat(43), "approvalHours": 2, "offTask": false, "presence": "optional", "crl": { "version": 0, "serials": [] } } }),
    ];
    for extra in bad {
        let dir = TempDir::new();
        let st = PairingStore::open(&write_raw(&dir, &one_pairing(&extra)));
        assert_eq!(st.broken(), Some("pairing store is malformed"), "{extra}");
        assert!(st.by_id("0011223344556677").is_none());
    }
}

#[test]
fn char_open_accepts_every_optional_field_and_integral_floats() {
    let dir = TempDir::new();
    let extra = json!({ "readOnly": true, "maxLanes": 8.0, "spokeNode": SPOKE,
        "remote": { "root": "A".repeat(43), "approvalHours": 24, "offTask": true, "presence": "required",
                    "crl": { "version": 3, "serials": ["x"], "nextUpdate": 9 } } });
    let st = PairingStore::open(&write_raw(&dir, &one_pairing(&extra)));
    assert_eq!(st.broken(), None);
    let p = st.by_id("0011223344556677").unwrap();
    assert!(p.read_only);
    assert_eq!(p.max_lanes, Some(8));
    assert_eq!(p.spoke_node.as_deref(), Some(SPOKE));
    let r = p.remote.as_ref().unwrap();
    assert!(r.presence_required && r.off_task);
    assert_eq!(r.approval_hours, 24);
    assert_eq!(
        r.crl,
        Crl {
            extra: serde_json::Map::new(),
            version: 3,
            serials: vec!["x".into()],
            next_update: Some(9)
        }
    );
}

#[test]
fn char_broken_store_refuses_pair_unpair_verify_and_retain() {
    let dir = TempDir::new();
    let path = write_raw(&dir, "garbage");
    let mut st = PairingStore::open(&path);
    assert_eq!(
        st.pair("hermes", "/w", opts()).err().as_deref(),
        Some("pairing store is malformed")
    );
    assert!(st.unpair("hermes").unwrap().is_none());
    assert!(
        st.verify(Some(
            "lucidctl_0011223344556677_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
        ))
        .is_none()
    );
    st.retain_lanes(&HashSet::new()).unwrap();
    st.add_lane("x", "l").unwrap();
    st.remove_lane("x", "l").unwrap();
    st.advance_crl(
        "x",
        &Crl {
            extra: serde_json::Map::new(),
            version: 9,
            serials: vec![],
            next_update: None,
        },
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "garbage",
        "a broken store is never overwritten"
    );
}

// ---- pair ----

#[test]
fn char_pair_mints_token_id_hash_and_timestamp_shapes() {
    let dir = TempDir::new();
    let mut st = PairingStore::open(&dir.file());
    let r = st.pair("hermes", "/work/space", opts()).unwrap();
    let p = &r.pairing;
    assert_eq!(p.id.len(), 16);
    assert!(
        p.id.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    let secret = r
        .token
        .strip_prefix(&format!("lucidctl_{}_", p.id))
        .expect("token prefix");
    assert_eq!(secret.len(), 43);
    assert!(
        secret
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    );
    assert!(p.hash.starts_with("$argon2id$"), "{}", p.hash);
    assert!(
        !p.hash.contains(&r.token) && !p.hash.contains(secret),
        "token is never stored in the clear"
    );
    assert_eq!(p.created_at.len(), 24);
    assert!(
        p.created_at.ends_with('Z')
            && p.created_at.as_bytes()[10] == b'T'
            && p.created_at.as_bytes()[19] == b'.'
    );
    assert_eq!(
        (p.name.as_str(), p.workspace.as_str()),
        ("hermes", "/work/space")
    );
    assert!(
        p.lanes.is_empty()
            && !p.read_only
            && p.remote.is_none()
            && p.max_lanes.is_none()
            && p.spoke_node.is_none()
    );
}

#[test]
fn char_pair_ids_and_tokens_are_unique() {
    let dir = TempDir::new();
    let mut st = PairingStore::open(&dir.file());
    let a = st.pair("a", "/w", opts()).unwrap();
    let b = st.pair("b", "/w", opts()).unwrap();
    assert_ne!(a.pairing.id, b.pairing.id);
    assert_ne!(a.token, b.token);
}

#[test]
fn char_pair_validation_messages_in_ts_order() {
    let dir = TempDir::new();
    let mut st = PairingStore::open(&dir.file());
    st.pair("taken", "/w", opts()).unwrap();
    let cases: Vec<(&str, PairOptions, &str)> = vec![
        ("", opts(), "invalid pairing name"),
        (" bad", opts(), "invalid pairing name"),
        (
            "taken",
            PairOptions {
                max_lanes: Some(0),
                ..opts()
            },
            "a pairing with that name exists",
        ),
        (
            "r",
            PairOptions {
                remote: Some(RemotePolicy {
                    extra: serde_json::Map::new(),
                    root: "x".into(),
                    ..remote()
                }),
                max_lanes: Some(0),
                spoke_node: Some("bad".into()),
                read_only: false,
            },
            "invalid remote policy",
        ),
        (
            "m",
            PairOptions {
                max_lanes: Some(0),
                spoke_node: Some("bad".into()),
                ..opts()
            },
            "maxLanes must be an integer from 1 to 8",
        ),
        (
            "m",
            PairOptions {
                max_lanes: Some(9),
                ..opts()
            },
            "maxLanes must be an integer from 1 to 8",
        ),
        (
            "m",
            PairOptions {
                max_lanes: Some(-1),
                ..opts()
            },
            "maxLanes must be an integer from 1 to 8",
        ),
        (
            "s",
            PairOptions {
                spoke_node: Some(String::new()),
                ..opts()
            },
            "spokeNode must be n_ and 32 hex",
        ),
    ];
    let before = std::fs::read_to_string(dir.file()).unwrap();
    for (name, o, msg) in cases {
        assert_eq!(st.pair(name, "/w", o).err().as_deref(), Some(msg), "{name}");
    }
    assert_eq!(
        std::fs::read_to_string(dir.file()).unwrap(),
        before,
        "a refused pair writes nothing"
    );
}

#[test]
fn char_pair_persists_optional_fields_only_when_set() {
    let dir = TempDir::new();
    let mut st = PairingStore::open(&dir.file());
    st.pair(
        "plain",
        "/w",
        PairOptions {
            read_only: false,
            ..opts()
        },
    )
    .unwrap();
    let full_remote = RemotePolicy {
        extra: serde_json::Map::new(),
        presence_required: true,
        crl: Crl {
            extra: serde_json::Map::new(),
            version: 5,
            serials: vec!["a".into()],
            next_update: Some(7),
        },
        ..remote()
    };
    st.pair(
        "full",
        "/w",
        PairOptions {
            remote: Some(full_remote),
            max_lanes: Some(3),
            spoke_node: Some(SPOKE.into()),
            read_only: true,
        },
    )
    .unwrap();
    let file = read(&dir.file());
    let plain = file["pairings"][0].as_object().unwrap();
    for k in ["readOnly", "remote", "maxLanes", "spokeNode"] {
        assert!(!plain.contains_key(k), "plain pairing must omit {k}");
    }
    let full = &file["pairings"][1];
    assert_eq!(full["readOnly"], json!(true));
    assert_eq!(full["maxLanes"], json!(3));
    assert_eq!(full["spokeNode"], json!(SPOKE));
    assert_eq!(
        full["remote"],
        json!({ "root": "A".repeat(43), "approvalHours": 2, "offTask": false, "presence": "required",
                "crl": { "version": 5, "serials": ["a"], "nextUpdate": 7 } })
    );
    let crl_no_next = &json!({ "version": 2, "serials": ["s"] });
    st.pair(
        "r",
        "/w",
        PairOptions {
            remote: Some(remote()),
            ..opts()
        },
    )
    .unwrap();
    let r = &read(&dir.file())["pairings"][2]["remote"];
    assert_eq!(&r["crl"], crl_no_next, "nextUpdate omitted when absent");
    assert!(
        r.get("presence").is_none(),
        "presence omitted when not required"
    );
}

#[test]
fn char_file_format_is_two_space_json_with_trailing_newline_and_ts_field_names() {
    let dir = TempDir::new();
    let mut st = PairingStore::open(&dir.file());
    let r = st
        .pair(
            "hermes",
            "/w",
            PairOptions {
                read_only: true,
                ..opts()
            },
        )
        .unwrap();
    let text = std::fs::read_to_string(dir.file()).unwrap();
    assert!(
        text.starts_with("{\n  \"pairings\": [\n    {\n      \""),
        "{text}"
    );
    assert!(text.ends_with("\n}\n") && !text.ends_with("\n\n"), "{text}");
    assert!(
        text.contains("\"lanes\": []"),
        "empty array printed as []: {text}"
    );
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        v,
        json!({ "pairings": [{ "id": r.pairing.id, "name": "hermes", "workspace": "/w", "hash": r.pairing.hash,
            "createdAt": r.pairing.created_at, "lanes": [], "readOnly": true }] })
    );
}

#[cfg(unix)]
#[test]
fn char_save_creates_parent_dirs_0700_and_file_0600_without_leaving_a_temp_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new();
    let path = dir.0.join("a").join("b").join("pairings.json");
    let mut st = PairingStore::open(&path);
    st.pair("hermes", "/w", opts()).unwrap();
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(dir.0.join("a"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        std::fs::metadata(dir.0.join("a").join("b"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let names: Vec<String> = std::fs::read_dir(dir.0.join("a").join("b"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, vec!["pairings.json".to_string()]);
}

#[test]
fn char_open_path_under_a_regular_file_is_unreadable_not_empty() {
    let dir = TempDir::new();
    std::fs::write(dir.0.join("blocker"), "file, not a dir").unwrap();
    let mut st = PairingStore::open(&dir.0.join("blocker").join("pairings.json"));
    let b = st.broken().expect("ENOTDIR is not ENOENT").to_string();
    assert!(b.starts_with("pairing store unreadable: "), "{b}");
    assert_eq!(st.pair("hermes", "/w", opts()).err(), Some(b));
}

#[cfg(unix)]
#[test]
fn char_pair_save_failure_is_returned_as_err() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new();
    let mut st = PairingStore::open(&dir.file());
    std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o500)).unwrap();
    let writable = std::fs::write(dir.0.join("probe"), "").is_ok();
    let r = st.pair("hermes", "/w", opts());
    std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o700)).unwrap();
    if writable {
        return; // running as root: permissions do not block writes, nothing to pin
    }
    let e = r.expect_err("save failure surfaces as Err");
    assert_ne!(e, "");
    assert!(!dir.file().exists());
}

#[test]
fn char_reopen_reads_back_what_was_saved() {
    let dir = TempDir::new();
    let mut st = PairingStore::open(&dir.file());
    let r = st
        .pair(
            "hermes",
            "/w",
            PairOptions {
                max_lanes: Some(4),
                spoke_node: Some(SPOKE.into()),
                ..opts()
            },
        )
        .unwrap();
    st.add_lane(&r.pairing.id, "l1").unwrap();
    let again = PairingStore::open(&dir.file());
    assert_eq!(again.broken(), None);
    let p = again.by_id(&r.pairing.id).unwrap();
    assert_eq!(p.lanes, vec!["l1".to_string()]);
    assert_eq!(p.max_lanes, Some(4));
    assert_eq!(p.hash, r.pairing.hash);
}

// ---- verify ----

#[test]
fn char_verify_accepts_the_minted_token_and_rejects_everything_else() {
    let dir = TempDir::new();
    let mut st = PairingStore::open(&dir.file());
    let r = st.pair("hermes", "/w", opts()).unwrap();
    assert_eq!(
        st.verify(Some(&r.token)).map(|p| p.id),
        Some(r.pairing.id.clone())
    );
    let mut wrong = r.token.clone().into_bytes();
    let last = wrong.len() - 1;
    wrong[last] = if wrong[last] == b'A' { b'B' } else { b'A' };
    let wrong = String::from_utf8(wrong).unwrap();
    assert!(st.verify(Some(&wrong)).is_none(), "wrong secret");
    assert!(st.verify(None).is_none());
    assert!(st.verify(Some("")).is_none());
    assert!(
        st.verify(Some(&format!(" {}", r.token))).is_none(),
        "no trimming"
    );
    assert!(st.verify(Some(&r.token.to_uppercase())).is_none());
    assert!(
        st.verify(Some(&format!(
            "lucidctl_ffffffffffffffff_{}",
            &r.token[26..]
        )))
        .is_none(),
        "unknown id"
    );
}

#[test]
fn char_verify_with_an_unparseable_hash_is_null_not_an_error() {
    let dir = TempDir::new();
    let st = PairingStore::open(&fixed_store(&dir));
    assert!(
        st.verify(Some(&format!(
            "lucidctl_0011223344556677_{}",
            "A".repeat(43)
        )))
        .is_none()
    );
}

#[test]
fn char_unpair_revokes_the_token_at_once() {
    let dir = TempDir::new();
    let mut st = PairingStore::open(&dir.file());
    let r = st.pair("hermes", "/w", opts()).unwrap();
    let gone = st.unpair("hermes").unwrap().unwrap();
    assert_eq!(gone.id, r.pairing.id);
    assert!(st.verify(Some(&r.token)).is_none());
    assert!(
        st.unpair("hermes").unwrap().is_none(),
        "second unpair is null"
    );
    assert_eq!(read(&dir.file()), json!({ "pairings": [] }));
}

#[test]
fn char_argon2id_hash_made_by_bun_verifies_in_rust() {
    let fx: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/store_argon2.json"
        ))
        .unwrap(),
    )
    .unwrap();
    let dir = TempDir::new();
    let st = PairingStore::open(&write_raw(&dir, fx["file"].as_str().unwrap()));
    assert_eq!(st.broken(), None);
    let token = fx["token"].as_str().unwrap();
    let p = st.verify(Some(token)).expect("Bun-made hash verifies");
    assert_eq!(p.name, "hermes");
    assert!(p.hash.starts_with("$argon2id$v=19$m=65536,t=2,p=1$"));
    assert!(st.verify(fx["wrongToken"].as_str()).is_none());
}

// ---- lanes ----

#[test]
fn char_add_lane_appends_even_duplicates_and_ignores_unknown_pairings() {
    let dir = TempDir::new();
    let path = fixed_store(&dir);
    let mut st = PairingStore::open(&path);
    st.add_lane("0011223344556677", "l1").unwrap();
    assert_eq!(
        st.by_id("0011223344556677").unwrap().lanes,
        vec!["l1", "l1"]
    );
    assert_eq!(read(&path)["pairings"][0]["lanes"], json!(["l1", "l1"]));
    let before = std::fs::read_to_string(&path).unwrap();
    st.add_lane("nope", "l9").unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        before,
        "unknown pairing: no save"
    );
}

#[test]
fn char_remove_lane_drops_every_copy_and_skips_save_when_absent() {
    let dir = TempDir::new();
    let path = fixed_store(&dir);
    let mut st = PairingStore::open(&path);
    st.add_lane("0011223344556677", "l1").unwrap();
    st.remove_lane("0011223344556677", "l1").unwrap();
    assert_eq!(
        st.by_id("0011223344556677").unwrap().lanes,
        Vec::<String>::new()
    );
    let before = std::fs::read_to_string(&path).unwrap();
    st.remove_lane("0011223344556677", "missing").unwrap();
    st.remove_lane("nope", "l2").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn char_retain_lanes_keeps_only_listed_lanes_and_saves_only_on_change() {
    let dir = TempDir::new();
    let path = fixed_store(&dir);
    let before = std::fs::read_to_string(&path).unwrap();
    let mut st = PairingStore::open(&path);
    st.retain_lanes(&["l1", "l2", "l3"].iter().map(ToString::to_string).collect())
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        before,
        "no change: no save"
    );
    st.retain_lanes(&["l3".to_string()].into_iter().collect())
        .unwrap();
    assert_eq!(
        st.by_id("0011223344556677").unwrap().lanes,
        Vec::<String>::new()
    );
    assert_eq!(st.by_id("8899aabbccddeeff").unwrap().lanes, vec!["l3"]);
    assert_eq!(read(&path)["pairings"][1]["lanes"], json!(["l3"]));
}

#[test]
fn char_by_id_and_pairing_for_lane_find_live_pairings_only() {
    let dir = TempDir::new();
    let mut st = PairingStore::open(&fixed_store(&dir));
    assert_eq!(st.by_id("8899aabbccddeeff").unwrap().name, "two");
    assert!(st.by_id("missing").is_none());
    assert_eq!(st.pairing_for_lane("l3").unwrap().id, "8899aabbccddeeff");
    assert!(st.pairing_for_lane("nope").is_none());
    st.unpair("two").unwrap();
    assert!(st.by_id("8899aabbccddeeff").is_none());
    assert!(st.pairing_for_lane("l3").is_none());
}

// ---- CRL ----

#[test]
fn char_advance_crl_only_moves_forward() {
    let dir = TempDir::new();
    let path = fixed_store(&dir);
    let mut st = PairingStore::open(&path);
    let before = std::fs::read_to_string(&path).unwrap();
    for v in [1, 2] {
        st.advance_crl(
            "8899aabbccddeeff",
            &Crl {
                extra: serde_json::Map::new(),
                version: v,
                serials: vec!["new".into()],
                next_update: None,
            },
        )
        .unwrap();
    }
    st.advance_crl(
        "0011223344556677",
        &Crl {
            extra: serde_json::Map::new(),
            version: 9,
            serials: vec![],
            next_update: None,
        },
    )
    .unwrap();
    st.advance_crl(
        "missing",
        &Crl {
            extra: serde_json::Map::new(),
            version: 9,
            serials: vec![],
            next_update: None,
        },
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        before,
        "older, equal, no remote, unknown: unchanged"
    );
    st.advance_crl(
        "8899aabbccddeeff",
        &Crl {
            extra: serde_json::Map::new(),
            version: 3,
            serials: vec!["s".into(), "t".into()],
            next_update: None,
        },
    )
    .unwrap();
    assert_eq!(
        read(&path)["pairings"][1]["remote"]["crl"],
        json!({ "version": 3, "serials": ["s", "t"] })
    );
}

#[test]
fn char_advance_crl_once_next_update_is_held_a_list_without_it_is_refused() {
    let dir = TempDir::new();
    let path = fixed_store(&dir);
    let mut st = PairingStore::open(&path);
    st.advance_crl(
        "fedcba9876543210",
        &Crl {
            extra: serde_json::Map::new(),
            version: 5,
            serials: vec!["x".into()],
            next_update: None,
        },
    )
    .unwrap();
    assert_eq!(
        st.by_id("fedcba9876543210")
            .unwrap()
            .remote
            .as_ref()
            .unwrap()
            .crl
            .version,
        4
    );
    st.advance_crl(
        "fedcba9876543210",
        &Crl {
            extra: serde_json::Map::new(),
            version: 5,
            serials: vec!["x".into()],
            next_update: Some(200),
        },
    )
    .unwrap();
    assert_eq!(
        read(&path)["pairings"][2]["remote"]["crl"],
        json!({ "version": 5, "serials": ["x"], "nextUpdate": 200 })
    );
    // a list without nextUpdate may still replace one that never had it
    st.advance_crl(
        "8899aabbccddeeff",
        &Crl {
            extra: serde_json::Map::new(),
            version: 9,
            serials: vec![],
            next_update: Some(50),
        },
    )
    .unwrap();
    st.advance_crl(
        "8899aabbccddeeff",
        &Crl {
            extra: serde_json::Map::new(),
            version: 10,
            serials: vec!["z".into()],
            next_update: None,
        },
    )
    .unwrap();
    assert_eq!(
        st.by_id("8899aabbccddeeff")
            .unwrap()
            .remote
            .as_ref()
            .unwrap()
            .crl,
        Crl {
            extra: serde_json::Map::new(),
            version: 9,
            serials: vec![],
            next_update: Some(50)
        }
    );
}

#[test]
fn char_unknown_fields_inside_remote_and_crl_survive_a_save() {
    let dir = TempDir::new();
    let extra = json!({ "remote": { "root": "A".repeat(43), "approvalHours": 2, "offTask": false,
        "future": {"x": 1}, "crl": { "version": 3, "serials": [], "later": "y" } } });
    let path = write_raw(&dir, &one_pairing(&extra));
    let mut st = PairingStore::open(&path);
    st.add_lane("0011223344556677", "lane-1").unwrap();
    let saved = read(&path);
    let r = &saved["pairings"][0]["remote"];
    assert_eq!(r["future"], json!({"x": 1}));
    assert_eq!(r["crl"]["later"], json!("y"));
}
