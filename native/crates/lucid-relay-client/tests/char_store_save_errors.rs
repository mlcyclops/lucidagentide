//! Every mutator surfaces a failed save, like TS #save (writeFileSync throws).
#![cfg(unix)]
use lucid_relay_client::store::{Crl, PairOptions, PairingStore, RemotePolicy};
use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;

fn crl(version: u64) -> Crl {
    Crl {
        extra: serde_json::Map::new(),
        version,
        serials: vec![],
        next_update: None,
    }
}

#[test]
fn char_every_mutator_returns_the_save_error() {
    let dir = std::env::temp_dir().join(format!("lrc-save-err-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut st = PairingStore::open(&dir.join("pairings.json"));
    let opts = |remote| PairOptions {
        remote,
        max_lanes: None,
        spoke_node: None,
        read_only: false,
    };
    let a = st.pair("a", "/w", opts(None)).unwrap();
    let r = st
        .pair(
            "r",
            "/w",
            opts(Some(RemotePolicy {
                extra: serde_json::Map::new(),
                root: "A".repeat(43),
                approval_hours: 2,
                off_task: false,
                crl: crl(1),
                presence_required: false,
            })),
        )
        .unwrap();
    st.add_lane(&a.pairing.id, "l1").unwrap();

    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let writable = std::fs::write(dir.join("probe"), b"").is_ok();
    if !writable {
        assert!(st.add_lane(&a.pairing.id, "l2").is_err());
        assert!(st.remove_lane(&a.pairing.id, "l1").is_err());
        assert!(st.retain_lanes(&HashSet::new()).is_err());
        assert!(st.advance_crl(&r.pairing.id, &crl(2)).is_err());
        assert!(st.unpair("a").is_err());
    }
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
