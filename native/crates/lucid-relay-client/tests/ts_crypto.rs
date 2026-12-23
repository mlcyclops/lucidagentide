// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/crypto.test.ts` (8 tests).

use lucid_relay_client::crypto::{
    CryptoError, RoomKey, generate_room_key, generate_write_token, open, pack_envelope, seal,
    unpack_envelope,
};
use lucid_relay_client::frames::{Frame, HostFrame};
use serde_json::json;

fn frame() -> Frame {
    Frame::Host(HostFrame::Event {
        event: json!({ "type": "token", "text": "hello from the host" }),
        lane: None,
        seq: None,
    })
}

fn key() -> RoomKey {
    RoomKey::import(&generate_room_key().expect("rng")).expect("32 bytes")
}

#[test]
fn keys_and_tokens_are_the_wire_spec_sizes() {
    assert_eq!(generate_room_key().expect("rng").len(), 32);
    assert_eq!(generate_write_token().expect("rng").len(), 16);
}

#[test]
fn seal_then_open_round_trips_a_frame_under_the_same_room_key() {
    let key = key();
    let sealed = seal(&key, &frame()).expect("seal");
    assert!(sealed.len() > 12);
    let back: serde_json::Value =
        serde_json::from_slice(&open(&key, &sealed).expect("open")).expect("json");
    assert_eq!(Frame::from_json(&back), Some(frame()));
}

#[test]
fn a_different_room_key_cannot_open_the_frame() {
    let sealed = seal(&key(), &frame()).expect("seal");
    assert_eq!(open(&key(), &sealed), Err(CryptoError::Auth));
}

#[test]
fn a_tampered_ciphertext_fails_the_auth_tag() {
    let key = key();
    let mut sealed = seal(&key, &frame()).expect("seal");
    *sealed.last_mut().expect("not empty") ^= 0xff;
    assert_eq!(open(&key, &sealed), Err(CryptoError::Auth));
}

#[test]
fn a_too_short_buffer_is_rejected_never_half_decoded() {
    let err = open(&key(), &[0; 8]).expect_err("too short");
    assert!(err.to_string().contains("too short"), "{err}");
}

#[test]
fn import_rejects_a_wrong_size_key() {
    let err = RoomKey::import(&[0; 31]).expect_err("31 bytes");
    assert!(err.to_string().contains("32 bytes"), "{err}");
}

#[test]
fn envelope_preserves_the_peer_id_and_the_sealed_payload() {
    let env = pack_envelope(0xdead_beef, &[1, 2, 3, 4, 5]);
    assert_eq!(env.len(), 4 + 5);
    assert_eq!(
        unpack_envelope(&env),
        Some((0xdead_beef, &[1u8, 2, 3, 4, 5][..]))
    );
    assert_eq!(unpack_envelope(&[0; 3]), None);
}

#[test]
fn a_full_seal_envelope_unpack_open_path_round_trips() {
    let key = key();
    let wire = pack_envelope(7, &seal(&key, &frame()).expect("seal"));
    let (peer, sealed) = unpack_envelope(&wire).expect("envelope");
    assert_eq!(peer, 7);
    let back: serde_json::Value =
        serde_json::from_slice(&open(&key, sealed).expect("open")).expect("json");
    assert_eq!(Frame::from_json(&back), Some(frame()));
}
