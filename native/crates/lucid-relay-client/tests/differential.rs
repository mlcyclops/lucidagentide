//! Differential harness: every module replays the TS-generated cases from fixtures/differential.json.
#[path = "differential/answer_chips.rs"]
mod answer_chips;
#[path = "differential/browser_keys.rs"]
mod browser_keys;
#[path = "differential/cli_forwarder.rs"]
mod cli_forwarder;
#[path = "differential/crypto.rs"]
mod crypto;
#[path = "differential/device_stt_policy.rs"]
mod device_stt_policy;
#[path = "differential/drive_file.rs"]
mod drive_file;
#[path = "differential/drive_relay_codes.rs"]
mod drive_relay_codes;
#[path = "differential/fanout_host.rs"]
mod fanout_host;
#[path = "differential/fleet_status.rs"]
mod fleet_status;
#[path = "differential/guest.rs"]
mod guest;
#[path = "differential/headed_browser_reveal.rs"]
mod headed_browser_reveal;
#[path = "differential/host.rs"]
mod host;
#[path = "differential/lane_transcript.rs"]
mod lane_transcript;
#[path = "differential/linediff.rs"]
mod linediff;
#[path = "differential/link.rs"]
mod link;
#[path = "differential/net_addrs.rs"]
mod net_addrs;
#[path = "differential/netdiag.rs"]
mod netdiag;
#[path = "differential/prefer_p2p.rs"]
mod prefer_p2p;
#[path = "differential/preview_snapshot.rs"]
mod preview_snapshot;
#[path = "differential/pwa_history.rs"]
mod pwa_history;
#[path = "differential/qr.rs"]
mod qr;
#[path = "differential/relay_auth.rs"]
mod relay_auth;
#[path = "differential/relay_client.rs"]
mod relay_client;
#[path = "differential/relay_policy.rs"]
mod relay_policy;
#[path = "differential/relay_presence.rs"]
mod relay_presence;
#[path = "differential/relay_token_cache.rs"]
mod relay_token_cache;
#[path = "differential/remote_entitlement.rs"]
mod remote_entitlement;
#[path = "differential/share_awareness.rs"]
mod share_awareness;
#[path = "differential/signaling.rs"]
mod signaling;
#[path = "differential/store.rs"]
mod store;
#[path = "differential/sync_state.rs"]
mod sync_state;
#[path = "differential/tool_describe.rs"]
mod tool_describe;
#[path = "differential/turn_journal.rs"]
mod turn_journal;

use serde_json::Value;

fn cases(module: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/differential.json"
    ))
    .expect("fixture present; run `bun native/crates/lucid-relay-client/diff/gen.ts`");
    let all: Value = serde_json::from_str(&text).expect("fixture is JSON");
    all[module].as_array().cloned().unwrap_or_default()
}

#[test]
fn differential_browser_keys() {
    let c = cases("browser_keys");
    assert!(
        c.len() >= 10,
        "browser_keys needs at least 10 cases, has {}",
        c.len()
    );
    browser_keys::run(&c);
}

#[test]
fn differential_cli_forwarder() {
    let c = cases("cli_forwarder");
    assert!(
        c.len() >= 10,
        "cli_forwarder needs at least 10 cases, has {}",
        c.len()
    );
    cli_forwarder::run(&c);
}

#[test]
fn differential_device_stt_policy() {
    let c = cases("device_stt_policy");
    assert!(
        c.len() >= 10,
        "device_stt_policy needs at least 10 cases, has {}",
        c.len()
    );
    device_stt_policy::run(&c);
}

#[test]
fn differential_drive_file() {
    let c = cases("drive_file");
    assert!(
        c.len() >= 10,
        "drive_file needs at least 10 cases, has {}",
        c.len()
    );
    drive_file::run(&c);
}

#[test]
fn differential_drive_relay_codes() {
    let c = cases("drive_relay_codes");
    assert!(
        c.len() >= 10,
        "drive_relay_codes needs at least 10 cases, has {}",
        c.len()
    );
    drive_relay_codes::run(&c);
}

#[test]
fn differential_fleet_status() {
    let c = cases("fleet_status");
    assert!(
        c.len() >= 10,
        "fleet_status needs at least 10 cases, has {}",
        c.len()
    );
    fleet_status::run(&c);
}

#[test]
fn differential_link() {
    let c = cases("link");
    assert!(
        c.len() >= 10,
        "link needs at least 10 cases, has {}",
        c.len()
    );
    link::run(&c);
}

#[test]
fn differential_net_addrs() {
    let c = cases("net_addrs");
    assert!(
        c.len() >= 10,
        "net_addrs needs at least 10 cases, has {}",
        c.len()
    );
    net_addrs::run(&c);
}

#[test]
fn differential_preview_snapshot() {
    let c = cases("preview_snapshot");
    assert!(
        c.len() >= 10,
        "preview_snapshot needs at least 10 cases, has {}",
        c.len()
    );
    preview_snapshot::run(&c);
}

#[test]
fn differential_qr() {
    let c = cases("qr");
    assert!(c.len() >= 10, "qr needs at least 10 cases, has {}", c.len());
    qr::run(&c);
}

#[test]
fn differential_relay_auth() {
    let c = cases("relay_auth");
    assert!(
        c.len() >= 10,
        "relay_auth needs at least 10 cases, has {}",
        c.len()
    );
    relay_auth::run(&c);
}

#[test]
fn differential_relay_presence() {
    let c = cases("relay_presence");
    assert!(
        c.len() >= 10,
        "relay_presence needs at least 10 cases, has {}",
        c.len()
    );
    relay_presence::run(&c);
}

#[test]
fn differential_relay_token_cache() {
    let c = cases("relay_token_cache");
    assert!(
        c.len() >= 10,
        "relay_token_cache needs at least 10 cases, has {}",
        c.len()
    );
    relay_token_cache::run(&c);
}

#[test]
fn differential_share_awareness() {
    let c = cases("share_awareness");
    assert!(
        c.len() >= 10,
        "share_awareness needs at least 10 cases, has {}",
        c.len()
    );
    share_awareness::run(&c);
}

#[test]
fn differential_signaling() {
    let c = cases("signaling");
    assert!(
        c.len() >= 10,
        "signaling needs at least 10 cases, has {}",
        c.len()
    );
    signaling::run(&c);
}

#[test]
fn differential_store() {
    let c = cases("store");
    assert!(
        c.len() >= 10,
        "store needs at least 10 cases, has {}",
        c.len()
    );
    store::run(&c);
}

#[test]
fn differential_headed_browser_reveal() {
    let c = cases("headed_browser_reveal");
    assert!(
        c.len() >= 10,
        "headed_browser_reveal needs at least 10 cases, has {}",
        c.len()
    );
    headed_browser_reveal::run(&c);
}

#[test]
fn differential_linediff() {
    let c = cases("linediff");
    assert!(
        c.len() >= 10,
        "linediff needs at least 10 cases, has {}",
        c.len()
    );
    linediff::run(&c);
}

#[test]
fn differential_answer_chips() {
    let c = cases("answer_chips");
    assert!(
        c.len() >= 10,
        "answer_chips needs at least 10 cases, has {}",
        c.len()
    );
    answer_chips::run(&c);
}

#[test]
fn differential_tool_describe() {
    let c = cases("tool_describe");
    assert!(
        c.len() >= 10,
        "tool_describe needs at least 10 cases, has {}",
        c.len()
    );
    tool_describe::run(&c);
}

#[test]
fn differential_lane_transcript() {
    let c = cases("lane_transcript");
    assert!(
        c.len() >= 10,
        "lane_transcript needs at least 10 cases, has {}",
        c.len()
    );
    lane_transcript::run(&c);
}

#[test]
fn differential_netdiag() {
    let c = cases("netdiag");
    assert!(
        c.len() >= 10,
        "netdiag needs at least 10 cases, has {}",
        c.len()
    );
    netdiag::run(&c);
}

#[test]
fn differential_sync_state() {
    let c = cases("sync_state");
    assert!(
        c.len() >= 10,
        "sync_state needs at least 10 cases, has {}",
        c.len()
    );
    sync_state::run(&c);
}

#[test]
fn differential_crypto() {
    let c = cases("crypto");
    assert!(
        c.len() >= 10,
        "crypto needs at least 10 cases, has {}",
        c.len()
    );
    crypto::run(&c);
}

#[test]
fn differential_guest() {
    let c = cases("guest");
    assert!(
        c.len() >= 10,
        "guest needs at least 10 cases, has {}",
        c.len()
    );
    guest::run(&c);
}

#[test]
fn differential_host() {
    let c = cases("host");
    assert!(
        c.len() >= 10,
        "host needs at least 10 cases, has {}",
        c.len()
    );
    host::run(&c);
}

#[test]
fn differential_prefer_p2p() {
    let c = cases("prefer_p2p");
    assert!(
        c.len() >= 10,
        "prefer_p2p needs at least 10 cases, has {}",
        c.len()
    );
    prefer_p2p::run(&c);
}

#[test]
fn differential_relay_client() {
    let c = cases("relay_client");
    assert!(
        c.len() >= 10,
        "relay_client needs at least 10 cases, has {}",
        c.len()
    );
    relay_client::run(&c);
}

#[test]
fn differential_relay_policy() {
    let c = cases("relay_policy");
    assert!(
        c.len() >= 10,
        "relay_policy needs at least 10 cases, has {}",
        c.len()
    );
    relay_policy::run(&c);
}
