//! Port of desktop/collab/link.test.ts. `generateRoomKey`/`generateWriteToken` (collab/crypto.ts) are not in
//! this crate, so keys and tokens are fixed, distinct byte patterns of the same length.
use lucid_relay_client::link::{
    RelayBases, format_browser_link, format_pwa_link, format_relay_link, format_share_link,
    generate_room_id, mint_room_links, parse_share_link,
};

fn room_key() -> Vec<u8> {
    (0..32u8)
        .map(|i| i.wrapping_mul(37).wrapping_add(11))
        .collect()
}

fn write_token() -> Vec<u8> {
    (0..16u8)
        .map(|i| i.wrapping_mul(53).wrapping_add(7))
        .collect()
}

#[test]
fn ts_link_mintroomlinks_an_edit_share_mints_both_capabilities_from_one_room_full_drives_view_watches()
 {
    let room_id = generate_room_id();
    let key = room_key();
    let token = write_token();
    let relay = RelayBases {
        ws_base: "wss://relay.run.app".into(),
        http_base: "https://relay.run.app".into(),
        pwa_base: Some("https://lucid-agent.web.app/remote".into()),
    };
    let links = mint_room_links(&relay, &room_id, &key, &token, true).unwrap();
    for l in [
        &links.full_link,
        &links.view_link,
        &links.browser_link,
        &links.browser_view_link,
    ] {
        assert_eq!(parse_share_link(l).unwrap().room_id, room_id);
    }
    assert!(
        parse_share_link(&links.full_link)
            .unwrap()
            .write_token
            .is_some()
    );
    assert!(
        parse_share_link(&links.browser_link)
            .unwrap()
            .write_token
            .is_some()
    );
    assert!(
        parse_share_link(&links.view_link)
            .unwrap()
            .write_token
            .is_none()
    );
    assert!(
        parse_share_link(&links.browser_view_link)
            .unwrap()
            .write_token
            .is_none()
    );
}

#[test]
fn ts_link_mintroomlinks_a_view_only_share_never_mints_an_edit_capable_browser_link() {
    let relay = RelayBases {
        ws_base: "wss://r".into(),
        http_base: "https://r".into(),
        pwa_base: Some("https://p/remote".into()),
    };
    let links = mint_room_links(
        &relay,
        &generate_room_id(),
        &room_key(),
        &write_token(),
        false,
    )
    .unwrap();
    assert_eq!(links.browser_link, links.browser_view_link);
    assert!(
        parse_share_link(&links.browser_link)
            .unwrap()
            .write_token
            .is_none()
    );
}

#[test]
fn ts_link_mintroomlinks_the_legacy_no_pwabase_browser_form_is_always_token_free_unchanged_behavior()
 {
    let relay = RelayBases {
        ws_base: "wss://relay.local".into(),
        http_base: "https://relay.local".into(),
        pwa_base: None,
    };
    let links = mint_room_links(
        &relay,
        &generate_room_id(),
        &room_key(),
        &write_token(),
        true,
    )
    .unwrap();
    assert_eq!(links.browser_link, links.browser_view_link);
    assert!(links.browser_link.contains("https://relay.local/#"));
    assert!(
        parse_share_link(&links.browser_link)
            .unwrap()
            .write_token
            .is_none()
    );
}

#[test]
fn ts_link_formatpwalink_points_at_the_pwa_page_with_the_secret_in_the_fragment_view_full_parse_round_trips()
 {
    let room_id = generate_room_id();
    let key = room_key();
    let token = write_token();
    let view =
        format_pwa_link("https://lucid-agent.web.app/remote/", &room_id, &key, None).unwrap();
    assert_eq!(
        view,
        format!(
            "https://lucid-agent.web.app/remote/#{}",
            format_share_link(&room_id, &key, None).unwrap()
        )
    );
    let pv = parse_share_link(&view[view.find('#').unwrap() + 1..]).unwrap();
    assert_eq!(pv.room_id, room_id);
    assert!(pv.write_token.is_none());
    let full = format_pwa_link(
        "https://lucid-agent.web.app/remote",
        &room_id,
        &key,
        Some(&token),
    )
    .unwrap();
    assert_eq!(
        full,
        format!(
            "https://lucid-agent.web.app/remote/#{}",
            format_share_link(&room_id, &key, Some(&token)).unwrap()
        )
    );
    assert!(
        parse_share_link(&full[full.find('#').unwrap() + 1..])
            .unwrap()
            .write_token
            .is_some()
    );
}

#[test]
fn ts_link_formatrelaylink_carries_the_relay_endpoint_parse_returns_it_view_full() {
    let room_id = generate_room_id();
    let key = room_key();
    let token = write_token();
    let view = format_relay_link("wss://relay.corp.internal:8790", &room_id, &key, None).unwrap();
    let full = format_relay_link(
        "wss://relay.corp.internal:8790",
        &room_id,
        &key,
        Some(&token),
    )
    .unwrap();
    assert_eq!(
        view,
        format!(
            "wss://relay.corp.internal:8790/r/{}",
            format_share_link(&room_id, &key, None).unwrap()
        )
    );

    let pv = parse_share_link(&view).unwrap();
    assert_eq!(pv.relay.as_deref(), Some("wss://relay.corp.internal:8790"));
    assert_eq!(pv.room_id, room_id);
    assert!(pv.write_token.is_none());
    assert_eq!(pv.key, key);

    let pf = parse_share_link(&full).unwrap();
    assert_eq!(pf.relay.as_deref(), Some("wss://relay.corp.internal:8790"));
    assert!(pf.write_token.is_some());
}

#[test]
fn ts_link_the_browser_form_s_relay_base_is_normalized_to_ws_s_on_parse() {
    let room_id = generate_room_id();
    let key = room_key();
    let browser = format_browser_link(
        "https://relay.example.com",
        &format_share_link(&room_id, &key, None).unwrap(),
    );
    assert_eq!(
        parse_share_link(&browser).unwrap().relay.as_deref(),
        Some("wss://relay.example.com")
    );
    let local = format_browser_link(
        "http://127.0.0.1:8790",
        &format_share_link(&room_id, &key, None).unwrap(),
    );
    assert_eq!(
        parse_share_link(&local).unwrap().relay.as_deref(),
        Some("ws://127.0.0.1:8790")
    );
}

#[test]
fn ts_link_a_bare_link_has_no_relay_endpoint_guest_falls_back_to_its_configured_relay() {
    let link = format_share_link(&generate_room_id(), &room_key(), None).unwrap();
    assert_eq!(parse_share_link(&link).unwrap().relay, None);
}

#[test]
fn ts_link_a_full_link_round_trips_to_the_same_key_write_token_edit_access() {
    let room_id = generate_room_id();
    let key = room_key();
    let token = write_token();
    let link = format_share_link(&room_id, &key, Some(&token)).unwrap();
    let p = parse_share_link(&link).unwrap();
    assert_eq!(p.room_id, room_id);
    assert_eq!(p.key, key);
    assert_eq!(p.write_token, Some(token));
}

#[test]
fn ts_link_a_view_link_key_only_parses_to_read_only_writetoken_null() {
    let room_id = generate_room_id();
    let key = room_key();
    let p = parse_share_link(&format_share_link(&room_id, &key, None).unwrap()).unwrap();
    assert_eq!(p.room_id, room_id);
    assert_eq!(p.key, key);
    assert!(p.write_token.is_none());
}

#[test]
fn ts_link_parses_the_relay_path_form_host_r_roomid_secret() {
    let room_id = generate_room_id();
    let key = room_key();
    let bare = format_share_link(&room_id, &key, None).unwrap();
    let p = parse_share_link(&format!("relay.example.com/r/{bare}")).unwrap();
    assert_eq!(p.room_id, room_id);
    assert_eq!(p.key, key);
}

#[test]
fn ts_link_parses_the_browser_fragment_form_https_relay_roomid_secret() {
    let room_id = generate_room_id();
    let bare = format_share_link(&room_id, &room_key(), Some(&write_token())).unwrap();
    let browser = format_browser_link("https://relay.example.com", &bare);
    assert_eq!(browser, format!("https://relay.example.com/#{bare}"));
    let p = parse_share_link(&browser).unwrap();
    assert_eq!(p.room_id, room_id);
    assert!(p.write_token.is_some());
}

#[test]
fn ts_link_the_dot_join_is_used_never_a_raw_between_roomid_and_secret() {
    let link = format_share_link(&generate_room_id(), &room_key(), None).unwrap();
    assert!(link.contains('.'));
    assert_eq!(link.split('.').count(), 2);
}

#[test]
fn ts_link_malformed_links_are_rejected_fail_closed() {
    assert!(parse_share_link("").is_err());
    let e = parse_share_link("noseparator").unwrap_err();
    assert!(e.to_string().contains("roomId.secret"), "{e}");
    assert!(parse_share_link("room.").is_err());
    let full = format_share_link("room", &[0u8; 32], None).unwrap();
    let bad_secret = &full[..full.len() - 4];
    assert!(parse_share_link(bad_secret).is_err());
}
