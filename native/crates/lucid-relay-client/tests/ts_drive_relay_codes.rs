//! Port of `desktop/collab/drive_relay_codes.test.ts`: link selection, append/cap, expiry, and PIN encryption
//! at rest with fail-closed decryption.
use lucid_relay_client::drive_relay_codes::{
    DEFAULT_CODE_TTL_MS, ReconnectLink, ReconnectOpts, ReconnectResolution, RelayCode, append_code,
    build_code, build_file_content, choose_reconnect_link, file_is_encrypted, latest_valid_code,
    parse_codes, read_file_content, resolve_reconnect,
};
use serde_json::json;

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "fixture builder mirrors the TS RelayCode literal, whose `edit` field is a boolean"
)]
fn rc(ts: f64, room_id: &str, expiry_ms: f64, link: &str, edit: bool) -> RelayCode {
    RelayCode {
        ts,
        room_id: room_id.into(),
        expiry_ms,
        link: link.into(),
        edit,
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "expected-value builder mirrors the TS `{ link, edit }` literal"
)]
fn link(link: &str, edit: bool) -> ReconnectLink {
    ReconnectLink {
        link: link.into(),
        edit,
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the TS opts literal `{ allowEdit, lastWasEdit, fullLink, viewLink }`"
)]
fn opts(
    allow_edit: bool,
    last_was_edit: bool,
    full: Option<&str>,
    view: Option<&str>,
) -> ReconnectOpts {
    ReconnectOpts {
        allow_edit,
        full_link: full.map(Into::into),
        view_link: view.map(Into::into),
        last_was_edit,
    }
}

#[test]
fn ts_drive_relay_codes_view_link_by_default() {
    assert_eq!(
        choose_reconnect_link(&opts(false, false, Some("F"), Some("V"))),
        Some(link("V", false))
    );
}

#[test]
fn ts_drive_relay_codes_edit_link_when_the_share_is_an_edit_share() {
    assert_eq!(
        choose_reconnect_link(&opts(true, false, Some("F"), Some("V"))),
        Some(link("F", true))
    );
}

#[test]
fn ts_drive_relay_codes_edit_link_when_the_last_session_link_was_edit() {
    assert_eq!(
        choose_reconnect_link(&opts(false, true, Some("F"), Some("V"))),
        Some(link("F", true))
    );
}

#[test]
fn ts_drive_relay_codes_falls_back_to_whatever_link_exists_null_when_none() {
    assert_eq!(
        choose_reconnect_link(&opts(true, false, None, Some("V"))),
        Some(link("V", false))
    ); // wanted edit, only view exists
    assert_eq!(choose_reconnect_link(&ReconnectOpts::default()), None);
}

#[test]
fn ts_drive_relay_codes_appends_and_caps_to_the_newest_n() {
    let mut codes: Vec<RelayCode> = vec![];
    for i in 0..25 {
        codes = append_code(
            &codes,
            build_code(
                &format!("L{i}"),
                false,
                "r",
                f64::from(i + 1),
                DEFAULT_CODE_TTL_MS,
            ),
            20,
        );
    }
    assert_eq!(codes.len(), 20);
    assert_eq!(codes[0].link, "L5"); // oldest 5 dropped
    assert_eq!(codes[codes.len() - 1].link, "L24");
}

#[test]
fn ts_drive_relay_codes_latestvalidcode_skips_expired_picks_the_freshest() {
    let now = 1_000_000.0;
    let codes = vec![
        rc(now - 5000.0, "a", now - 1.0, "expired", false),
        rc(now - 3000.0, "b", now + 10_000.0, "older-valid", false),
        rc(now - 1000.0, "c", now + 10_000.0, "freshest", true),
    ];
    assert_eq!(latest_valid_code(&codes, now).unwrap().link, "freshest");
    assert_eq!(latest_valid_code(&codes[..1], now), None); // all expired
}

#[test]
fn ts_drive_relay_codes_keeps_only_well_formed_entries_drops_junk() {
    let parsed = parse_codes(&json!([
        { "ts": 1, "roomId": "r", "expiryMs": 2, "link": "L", "edit": false },
        { "ts": "nope", "roomId": "r", "expiryMs": 2, "link": "L", "edit": false },
        null, 5, { "link": "L" },
    ]));
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].link, "L");
}

#[test]
fn ts_drive_relay_codes_non_array_empty() {
    assert_eq!(parse_codes(&json!("x")), vec![]);
}

fn file_codes() -> Vec<RelayCode> {
    vec![build_code(
        "wss://relay/r/room.secret.tok",
        true,
        "room",
        1_700_000_000_000.0,
        DEFAULT_CODE_TTL_MS,
    )]
}

#[test]
fn ts_drive_relay_codes_plaintext_round_trips_and_is_not_encrypted() {
    let codes = file_codes();
    let text = build_file_content(&codes, None);
    assert!(!file_is_encrypted(&text));
    assert!(text.contains("room.secret")); // link visible (no PIN chosen)
    assert_eq!(read_file_content(&text, None), Some(codes));
}

#[test]
fn ts_drive_relay_codes_pin_encrypted_link_is_not_in_the_file_round_trips_with_the_right_pin() {
    let codes = file_codes();
    let text = build_file_content(&codes, Some("4291"));
    assert!(file_is_encrypted(&text));
    assert!(!text.contains("room.secret")); // the link is ciphertext at rest
    assert_eq!(read_file_content(&text, Some("4291")), Some(codes));
}

#[test]
fn ts_drive_relay_codes_fail_closed_wrong_pin_missing_pin_and_tamper_all_return_null() {
    let text = build_file_content(&file_codes(), Some("4291"));
    assert_eq!(read_file_content(&text, Some("0000")), None); // wrong PIN
    assert_eq!(read_file_content(&text, None), None); // encrypted but no PIN
    // tamper: flip a character in the ciphertext `data` -> GCM auth fails -> null
    let mut obj: serde_json::Value = serde_json::from_str(&text).unwrap();
    let data = obj["data"].as_str().unwrap().to_string();
    let flip = if &data[40..41] == "A" { "B" } else { "A" };
    obj["data"] = json!(format!("{}{}{}", &data[..40], flip, &data[41..]));
    let tampered = serde_json::to_string(&obj).unwrap();
    assert_eq!(read_file_content(&tampered, Some("4291")), None);
}

#[test]
fn ts_drive_relay_codes_two_encryptions_of_the_same_data_differ_fresh_salt_iv_yet_both_decrypt() {
    let codes = file_codes();
    let a = build_file_content(&codes, Some("pin"));
    let b = build_file_content(&codes, Some("pin"));
    assert_ne!(a, b); // random salt + iv
    assert_eq!(read_file_content(&a, Some("pin")), Some(codes.clone()));
    assert_eq!(read_file_content(&b, Some("pin")), Some(codes));
}

#[test]
fn ts_drive_relay_codes_garbage_empty_file_null_never_throws() {
    assert_eq!(read_file_content("not json", Some("x")), None);
    assert_eq!(read_file_content("{}", None), None);
}

const NOW: f64 = 1_000_000.0;

fn fresh() -> RelayCode {
    build_code(
        "wss://relay/r/room.KEY.TOKEN",
        true,
        "room",
        NOW,
        DEFAULT_CODE_TTL_MS,
    ) // expiry = now + 12h
}

fn stale() -> RelayCode {
    rc(
        NOW - 20_000.0,
        "old",
        NOW - 1.0,
        "wss://relay/r/old.K",
        false,
    )
}

fn ok_fresh() -> ReconnectResolution {
    ReconnectResolution::Ok {
        link: fresh().link,
        edit: true,
    }
}

#[test]
fn ts_drive_relay_codes_ok_returns_the_freshest_non_expired_link_plaintext_file() {
    let body = build_file_content(&[stale(), fresh()], None);
    assert_eq!(resolve_reconnect(&body, None, NOW), ok_fresh());
}

#[test]
fn ts_drive_relay_codes_ok_decrypts_an_encrypted_file_with_the_right_pin() {
    let body = build_file_content(&[fresh()], Some("8317"));
    assert_eq!(resolve_reconnect(&body, Some("8317"), NOW), ok_fresh());
}

#[test]
fn ts_drive_relay_codes_locked_an_encrypted_file_with_no_pin_never_leaks_a_link() {
    let body = build_file_content(&[fresh()], Some("8317"));
    assert_eq!(
        resolve_reconnect(&body, None, NOW),
        ReconnectResolution::Locked
    );
}

#[test]
fn ts_drive_relay_codes_bad_pin_an_encrypted_file_with_the_wrong_pin_fails_closed_no_link() {
    let body = build_file_content(&[fresh()], Some("8317"));
    assert_eq!(
        resolve_reconnect(&body, Some("0000"), NOW),
        ReconnectResolution::BadPin
    );
}

#[test]
fn ts_drive_relay_codes_expired_decrypts_but_every_code_is_stale() {
    let body = build_file_content(&[stale()], None);
    assert_eq!(
        resolve_reconnect(&body, None, NOW),
        ReconnectResolution::Expired
    );
}

#[test]
fn ts_drive_relay_codes_empty_no_codes_or_an_unreadable_body() {
    assert_eq!(
        resolve_reconnect(&build_file_content(&[], None), None, NOW),
        ReconnectResolution::Empty
    );
    assert_eq!(
        resolve_reconnect("not json", None, NOW),
        ReconnectResolution::Empty
    );
}

/// Not a TS test: interop. A PIN envelope made by the TS (`diff/drive_relay_codes.ts`) decrypts in Rust.
#[test]
fn envelope_fixture_from_ts_decrypts_in_rust() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/drive_envelope.json"
    ))
    .unwrap();
    let fx: serde_json::Value = serde_json::from_str(&text).unwrap();
    let body = fx["text"].as_str().unwrap();
    let want: Vec<RelayCode> = parse_codes(&fx["codes"]);
    assert_eq!(want.len(), 1);
    assert!(file_is_encrypted(body));
    assert_eq!(read_file_content(body, fx["pin"].as_str()), Some(want));
    assert_eq!(read_file_content(body, fx["wrongPin"].as_str()), None);
    assert_eq!(
        resolve_reconnect(body, None, 0.0),
        ReconnectResolution::Locked
    );
}
