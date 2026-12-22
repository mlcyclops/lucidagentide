//! `Debug` never prints room keys, write tokens, share links, signed JWTs or bearer tokens.
use lucid_relay_client::link::{RelayBases, mint_room_links, parse_share_link};
use lucid_relay_client::relay_auth::decode_jwt;
use lucid_relay_client::support::HttpRequest;

#[test]
fn char_debug_hides_link_secrets_jwts_and_authorization() {
    let relay = RelayBases {
        ws_base: "wss://r.example".into(),
        http_base: "https://r.example".into(),
        pwa_base: None,
    };
    let links = mint_room_links(&relay, "room1", &[7; 32], &[9; 16], true).unwrap();
    let secret = links.full_link.rsplit('.').next().unwrap().to_string();
    assert!(!format!("{links:?}").contains(&secret));
    let parsed = parse_share_link(&links.full_link).unwrap();
    let d = format!("{parsed:?}");
    assert!(
        !d.contains(&secret) && !d.contains("7, 7") && !d.contains("9, 9"),
        "{d}"
    );

    // header {"alg":"none"}, payload {"sub":"secret-sub"}, signature "sig"
    let jwt = decode_jwt("eyJhbGciOiJub25lIn0.eyJzdWIiOiJzZWNyZXQtc3ViIn0.c2ln").unwrap();
    assert!(!format!("{jwt:?}").contains("secret-sub"));

    let req = HttpRequest {
        headers: vec![("authorization".into(), "Bearer secret-token".into())],
        body: Some("secret-body".into()),
        ..HttpRequest::get("https://x.example/")
    };
    let d = format!("{req:?}");
    assert!(d.contains("authorization") && !d.contains("secret"), "{d}");
}
