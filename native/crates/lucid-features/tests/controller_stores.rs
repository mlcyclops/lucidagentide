// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The two controller files, as this program and the TypeScript engine share them.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;

use lucid_base::common_lock::FileLock;
use lucid_features::controller::StoreError;
use lucid_features::controller::lane_store::{ControllerLane, LaneStore};
use lucid_features::controller::pairings::{NotPaired, Pairings};
use lucid_relay_client::store::PairOptions;
use serde_json::{Value, json};

fn folder(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("lucid-ctl-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("folder");
    root
}

fn lane(id: &str) -> ControllerLane {
    serde_json::from_value(json!({
        "id": id, "pairingId": "p1", "name": "n", "cwd": "/w", "model": "p/m",
        "sessionId": null, "turns": 0, "transcript": [],
    }))
    .expect("a lane")
}

/// Runs `script` with the TypeScript stores on the files of `root` and gives what it printed.
fn typescript(root: &Path, script: &str) -> Value {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let head = format!(
        "const {{ PairingStore }} = await import({store});\n\
         const {{ ControllerLaneStore }} = await import({lanes});\n\
         const pairings = new PairingStore({pairs}), lanes = new ControllerLaneStore({kept});\n",
        store = json!(repo.join("desktop/controller/store.ts")),
        lanes = json!(repo.join("desktop/controller/lane_store.ts")),
        pairs = json!(root.join("controller-pairings.json")),
        kept = json!(root.join("controller-lanes.json")),
    );
    let file = root.join("script.ts");
    fs::write(&file, [head.as_str(), script].concat()).expect("script");
    let run = Command::new("bun").arg(&file).output().expect("bun");
    let said = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{said}");
    serde_json::from_slice(&run.stdout).expect("JSON from the script")
}

#[test]
fn a_pairing_made_by_either_program_opens_in_the_other_and_is_gone_for_both() {
    let root = folder("pairings");
    let pairings = Pairings::new(root.join("controller-pairings.json"));
    let ours = pairings
        .pair("ours", "/w", PairOptions::default())
        .expect("paired");
    pairings
        .add_lane(&ours.pairing.id, "lane-00000001")
        .expect("added");
    let theirs = typescript(
        &root,
        &format!(
            "const own = await pairings.verify({token});\n\
             const made = await pairings.pair('theirs', '/w');\n\
             console.log(JSON.stringify({{ lanes: own?.lanes, token: made.token }}));",
            token = json!(ours.token)
        ),
    );
    assert_eq!(theirs["lanes"], json!(["lane-00000001"]));
    let token = theirs["token"].as_str().expect("token");
    assert_eq!(pairings.verify(Some(token)).expect("opens").name, "theirs");
    assert!(matches!(
        pairings.pair("theirs", "/w", PairOptions::default()),
        Err(NotPaired::Refused(_))
    ));
    let gone = typescript(
        &root,
        "console.log(JSON.stringify(pairings.unpair('ours')?.name ?? null));",
    );
    assert_eq!(gone, json!("ours"));
    assert_eq!(pairings.verify(Some(&ours.token)), None);
    assert_eq!(pairings.for_lane("lane-00000001"), None);
    assert_eq!(pairings.verify(None), None);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn lane_records_pass_between_the_programs_with_what_either_does_not_know() {
    let root = folder("records");
    let lanes = LaneStore::new(root.join("controller-lanes.json"));
    let mut record = lane("lane-0000000a");
    record.extra.insert("later".into(), json!({ "kept": true }));
    assert!(lanes.put(&record).expect("written"));
    let seen = typescript(
        &root,
        "const l = lanes.get('lane-0000000a');\n\
         lanes.put({ ...l, turns: 2, interrupted: 'then' });\n\
         console.log(JSON.stringify(l));",
    );
    assert_eq!(seen["later"], json!({ "kept": true }));
    assert_eq!(seen["sessionId"], Value::Null);
    let back = lanes.get("lane-0000000a").expect("there");
    assert_eq!((back.turns, back.interrupted.as_deref()), (2, Some("then")));
    assert_eq!(back.extra["later"], json!({ "kept": true }));
    lanes.delete("lane-0000000a").expect("deleted");
    assert_eq!(lanes.all(), Ok(Vec::new()));
    let _ = fs::remove_dir_all(&root);
}

/// The TypeScript engine cuts long texts by UTF-16 units and stores what it was sent, half an emoji included.
#[test]
fn half_an_emoji_in_either_file_breaks_neither() {
    let root = folder("halves");
    let lanes = root.join("controller-lanes.json");
    let stored = r#"{ "lanes": [{ "id": "lane-1a2b3c4d", "pairingId": "p1", "name": "n", "cwd": "/w",
        "model": "p/m", "sessionId": null, "turns": 1,
        "transcript": [{ "role": "user", "text": "say \ud83d" }] }] }"#;
    fs::write(&lanes, stored).expect("lanes");
    let read = LaneStore::new(lanes).all().expect("the lanes");
    assert_eq!(read[0].transcript[0].text, "say \u{fffd}");

    let file = root.join("controller-pairings.json");
    let pairings = Pairings::new(file.clone());
    let options = PairOptions::default();
    let paired = pairings.pair("p", "/w", options).expect("paired");
    let text = fs::read_to_string(&file).expect("pairings");
    let text = text.replacen("\"name\"", "\"note\": \"\\ud83d\", \"name\"", 1);
    fs::write(&file, text).expect("pairings");
    assert_eq!(pairings.broken(), None);
    assert!(pairings.verify(Some(&paired.token)).is_some());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_file_that_does_not_read_is_left_as_it_is_and_opens_nothing() {
    let root = folder("broken");
    let (pairs, kept) = (
        root.join("controller-pairings.json"),
        root.join("controller-lanes.json"),
    );
    // A lane without its session key is not what either program writes.
    let short = r#"{"lanes":[{"id":"lane-0000000a","pairingId":"p","name":"n","cwd":"/w","model":"m","turns":0,"transcript":[]}]}"#;
    for text in ["{", short] {
        fs::write(&kept, text).expect("written");
        let lanes = LaneStore::new(kept.clone());
        assert!(lanes.broken().is_some(), "{text}");
        assert_eq!(lanes.put(&lane("lane-0000000b")), Ok(false));
        assert_eq!(fs::read_to_string(&kept).expect("there"), text);
    }
    fs::write(&pairs, "[]").expect("written");
    let pairings = Pairings::new(pairs.clone());
    assert!(pairings.broken().is_some());
    assert!(matches!(
        pairings.pair("a", "/w", PairOptions::default()),
        Err(NotPaired::Refused(_))
    ));
    assert_eq!(pairings.unpair("a"), Ok(None));
    assert_eq!(fs::read_to_string(&pairs).expect("there"), "[]");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn changes_side_by_side_all_stay_and_a_held_lock_stops_the_write() {
    let root = folder("locks");
    let file = root.join("controller-lanes.json");
    thread::scope(|scope| {
        for n in 0..8 {
            let lanes = LaneStore::new(file.clone());
            scope.spawn(move || {
                lanes
                    .put(&lane(&format!("lane-0000000{n}")))
                    .expect("written")
            });
        }
    });
    let lanes = LaneStore::new(file.clone());
    assert_eq!(lanes.all().expect("reads").len(), 8);
    let lock = root.join("locks/controller-lanes.json.lock");
    let held = FileLock::try_acquire(&lock).expect("lock").expect("free");
    let before = fs::read(&file).expect("there");
    assert!(matches!(
        lanes.delete("lane-00000000"),
        Err(StoreError::Busy(_))
    ));
    assert_eq!(fs::read(&file).expect("there"), before);
    drop(held);
    lanes.delete("lane-00000000").expect("written");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_description_and_the_event_names_are_those_of_the_typescript_engine() {
    let root = folder("schema");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let said = typescript(
        &root,
        &format!(
            "const {{ handleController }} = await import({routes});\n\
             const {{ isEventName }} = await import({contracts});\n\
             const url = 'http://localhost/api/controller/schema';\n\
             const answer = await handleController(new Request(url), '/api/controller/schema', null, {{}});\n\
             const named = ['controller_paired', 'controller_unpaired', 'controller_ruling', 'controller_turn_started', 'controller_turn_blocked'];\n\
             console.log(JSON.stringify({{ schema: await answer.text(), named: named.every(isEventName) }}));",
            routes = json!(repo.join("desktop/controller/routes.ts")),
            contracts = json!(repo.join("harness/contracts.ts")),
        ),
    );
    let ours = include_str!("../src/controller/openapi.json");
    assert!(
        said["schema"] == ours,
        "src/controller/openapi.json is not what desktop/controller/openapi.ts answers"
    );
    assert_eq!(said["named"], json!(true));
    let _ = fs::remove_dir_all(&root);
}

/// A copy an earlier run left behind is neither written through nor does it lend the file its rights.
#[cfg(unix)]
#[test]
fn a_leftover_temporary_file_is_not_written_into() {
    use std::os::unix::fs::PermissionsExt as _;

    let root = folder("leftover");
    let other = root.join("other");
    fs::write(&other, "kept").expect("a file of somebody's");
    let pairings = root.join("controller-pairings.json");
    let lanes = root.join("controller-lanes.json");
    let leftover = |file: &Path| {
        let mut tmp = file.as_os_str().to_owned();
        tmp.push(format!(".tmp-{}", std::process::id()));
        PathBuf::from(tmp)
    };
    std::os::unix::fs::symlink(&other, leftover(&pairings)).expect("a link");
    fs::write(leftover(&lanes), "").expect("a leftover");
    fs::set_permissions(leftover(&lanes), fs::Permissions::from_mode(0o644)).expect("rights");
    Pairings::new(pairings.clone())
        .pair("p", "/w", PairOptions::default())
        .expect("paired");
    LaneStore::new(lanes.clone())
        .put(&lane("lane-1a2b3c4d"))
        .expect("stored");
    assert_eq!(fs::read_to_string(&other).expect("other"), "kept");
    for file in [pairings, lanes] {
        let mode = fs::symlink_metadata(&file)
            .expect("stored")
            .permissions()
            .mode();
        assert_eq!(mode & 0o177_777, 0o100_600, "{}", file.display());
    }
    let _ = fs::remove_dir_all(&root);
}
