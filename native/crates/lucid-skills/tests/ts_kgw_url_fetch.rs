//! Ports of desktop/`kgw_url_fetch.test.ts`, one Rust test per TS test (`ts_kgw_url_fetch_<name>`).

mod common;

use common::*;
use lucid_policy::address::blocked_address;
use lucid_skills::kgw_url_fetch::*;
use std::time::{Duration, Instant};

fn fetch(url: &str, f: &Fetcher, d: &Dns) -> SafeFetchResult {
    safe_fetch_text(url, &SafeFetchOptions::default(), d, f)
}

fn fetch_with(url: &str, o: &SafeFetchOptions, f: &Fetcher, d: &Dns) -> SafeFetchResult {
    safe_fetch_text(url, o, d, f)
}

fn refused(r: &SafeFetchResult) -> bool {
    matches!(r, SafeFetchResult::Refused { .. })
}

fn is_page(r: &SafeFetchResult) -> bool {
    matches!(r, SafeFetchResult::Page { .. })
}

fn reason(r: &SafeFetchResult) -> &str {
    match r {
        SafeFetchResult::Refused { reason } => reason,
        SafeFetchResult::Page { .. } => panic!("expected a refusal, got {r:?}"),
    }
}

fn call(url: &str, host: &str) -> Call {
    Call {
        url: url.into(),
        host: host.into(),
    }
}

#[test]
fn ts_kgw_url_fetch_only_http_and_https() {
    let f = fetcher(|_, _, _| Ok(html_utf8("x")));
    let d = public();
    for u in [
        "ftp://example.com/",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "data:text/html,hi",
        "not a url",
    ] {
        assert!(refused(&fetch(u, &f, &d)), "{u}");
    }
    assert_eq!(f.calls(), []);
}

#[test]
fn ts_kgw_url_fetch_no_credentials_in_the_url() {
    let f = fetcher(|_, _, _| Ok(html_utf8("x")));
    let d = public();
    assert!(refused(&fetch("https://user:pw@example.com/", &f, &d)));
    assert!(refused(&fetch("https://user@example.com/", &f, &d)));
    assert_eq!(f.calls(), []);
}

#[test]
fn ts_kgw_url_fetch_ports_80_and_443_only() {
    let f = fetcher(|_, _, _| Ok(html_utf8("<p>ok</p>")));
    let d = public();
    assert!(refused(&fetch("http://example.com:8080/", &f, &d)));
    assert!(refused(&fetch("https://example.com:22/", &f, &d)));
    assert_eq!(f.calls(), []);
    assert!(is_page(&fetch("https://example.com:443/a", &f, &d)));
    assert!(is_page(&fetch("http://example.com:443/b", &f, &d)));
    assert!(is_page(&fetch("http://example.com:80/c", &f, &d)));
}

const BLOCKED_V4: &[&str] = &[
    "0.0.0.0",
    "0.1.2.3",
    "127.0.0.1",
    "127.255.255.254",
    "10.0.0.1",
    "10.255.255.255",
    "172.16.0.1",
    "172.31.255.255",
    "192.168.0.1",
    "192.168.255.255",
    "169.254.169.254",
    "169.254.0.1",
    "100.64.0.1",
    "100.127.255.255",
    "224.0.0.1",
    "239.255.255.250",
    "240.0.0.1",
    "255.255.255.255",
    "192.0.2.1",
    "198.18.0.1",
    "198.51.100.7",
    "203.0.113.9",
];
const BLOCKED_V6: &[&str] = &[
    "::",
    "::1",
    "0:0:0:0:0:0:0:1",
    "fc00::1",
    "fd12:3456:789a::1",
    "fe80::1",
    "fe80::1%eth0",
    "febf::1",
    "fec0::1",
    "ff02::1",
    "ff05::1:3",
    "::ffff:127.0.0.1",
    "::ffff:10.0.0.1",
    "::ffff:192.168.1.1",
    "::ffff:7f00:1",
    "::ffff:a9fe:a9fe",
    "64:ff9b::10.0.0.1",
    "64:ff9b::a00:1",
    "2002:7f00:1::",
    "2002:a00:1::1",
    "::127.0.0.1",
    "2001::1",
    "2001:db8::1",
    "100::1",
    "[::1]",
];
const PUBLIC_IPS: &[&str] = &[
    "93.184.216.34",
    "8.8.8.8",
    "1.1.1.1",
    "172.32.0.1",
    "172.15.255.255",
    "100.128.0.1",
    "100.63.255.255",
    "192.169.0.1",
    "2606:4700:4700::1111",
    "2a00:1450:4001::200e",
    "::ffff:8.8.8.8",
    "64:ff9b::808:808",
    "2002:808:808::1",
];

#[test]
fn ts_kgw_url_fetch_every_loopback_private_link_local_cgnat_multicast_unspecified_and_reserved_address_is_refused()
 {
    for ip in BLOCKED_V4.iter().chain(BLOCKED_V6) {
        assert!(blocked_address(ip).is_some(), "{ip}");
    }
}

#[test]
fn ts_kgw_url_fetch_public_addresses_pass() {
    for ip in PUBLIC_IPS {
        assert_eq!(blocked_address(ip), None, "{ip}");
    }
}

#[test]
fn ts_kgw_url_fetch_anything_that_is_not_an_address_is_refused() {
    for s in [
        "",
        "example.com",
        "1.2.3",
        "256.1.1.1",
        "1::2::3",
        "12345::",
        "::g",
    ] {
        assert!(blocked_address(s).is_some(), "{s:?}");
    }
}

#[test]
fn ts_kgw_url_fetch_a_host_is_refused_when_any_of_its_addresses_is_private() {
    let f = fetcher(|_, _, _| Ok(html_utf8("x")));
    let d = dns(&[
        ("mixed.example", &["93.184.216.34", "10.0.0.1"]),
        ("v6.example", &["2606:4700:4700::1111", "fd00::5"]),
    ]);
    let r = fetch("https://mixed.example/", &f, &d);
    assert!(reason(&r).contains("private"), "{r:?}");
    assert_eq!(f.calls(), []);
    assert!(refused(&fetch("https://v6.example/", &f, &d)));
    assert!(refused(&fetch("https://nothing.example/", &f, &d)));
}

#[test]
fn ts_kgw_url_fetch_an_ip_literal_is_checked_without_asking_the_resolver() {
    let f = fetcher(|_, _, _| Ok(html_utf8("x")));
    let d = public();
    for u in [
        "http://127.0.0.1/",
        "http://[::1]/",
        "http://2130706433/",
        "http://0x7f.1/",
        "http://[::ffff:7f00:1]/",
        "http://169.254.169.254/latest/meta-data/",
        "http://[fe80::1]/",
    ] {
        assert!(refused(&fetch(u, &f, &d)), "{u}");
    }
    assert!(d.asked.borrow().is_empty());
    assert_eq!(f.calls(), []);
}

#[test]
fn ts_kgw_url_fetch_the_request_goes_to_the_checked_address_with_the_real_host_name_in_the_host_header()
 {
    let f = fetcher(|_, _, _| Ok(html_utf8("<title>Tides</title><p>Low tide</p>")));
    let r = fetch("https://example.com/page?q=1", &f, &public());
    assert_eq!(
        r,
        SafeFetchResult::Page {
            text: "Low tide".into(),
            title: "Tides".into(),
            final_url: "https://example.com/page?q=1".into()
        }
    );
    assert_eq!(
        f.calls(),
        vec![call("https://93.184.216.34/page?q=1", "example.com")]
    );
    let v6 = fetcher(|_, _, _| Ok(html_utf8("<p>v6</p>")));
    fetch(
        "http://six.example/",
        &v6,
        &dns(&[("six.example", &["2606:4700:4700::1111"])]),
    );
    let c = v6.calls();
    assert_eq!(
        url::Url::parse(&c[0].url).unwrap().host_str(),
        Some("[2606:4700:4700::1111]")
    );
    assert_eq!(c[0].host, "six.example");
}

fn hosts() -> Dns {
    dns(&[
        ("example.com", &["93.184.216.34"]),
        ("other.example", &["93.184.216.35"]),
        ("internal.example", &["10.0.0.5"]),
    ])
}

#[test]
fn ts_kgw_url_fetch_a_redirect_is_re_validated_from_scratch_one_to_an_internal_host_is_refused() {
    let f = fetcher(|_, _, _| Ok(redirect(302, "http://internal.example/admin")));
    assert!(refused(&fetch("https://example.com/", &f, &hosts())));
    assert_eq!(f.calls().len(), 1);
    let scheme = fetcher(|_, _, _| Ok(redirect(301, "file:///etc/passwd")));
    assert!(refused(&fetch("https://example.com/", &scheme, &hosts())));
    let literal = fetcher(|_, _, _| Ok(redirect(307, "http://127.0.0.1:80/")));
    assert!(refused(&fetch("https://example.com/", &literal, &hosts())));
}

#[test]
fn ts_kgw_url_fetch_relative_and_cross_host_redirects_are_followed_up_to_3() {
    let f = fetcher(|url, n, _| {
        Ok(match n {
            0 => redirect(301, "/second"),
            1 => redirect(302, "https://other.example/third"),
            2 => redirect(308, "fourth"),
            _ => html_utf8(&format!("<p>{}</p>", url::Url::parse(url).unwrap().path())),
        })
    });
    let r = fetch("https://example.com/first", &f, &hosts());
    assert_eq!(
        r,
        SafeFetchResult::Page {
            text: "/fourth".into(),
            title: "other.example/fourth".into(),
            final_url: "https://other.example/fourth".into()
        }
    );
    let c = f.calls();
    let names: Vec<&str> = c.iter().map(|c| c.host.as_str()).collect();
    assert_eq!(
        names,
        [
            "example.com",
            "example.com",
            "other.example",
            "other.example"
        ]
    );
    assert_eq!(
        url::Url::parse(&c[3].url).unwrap().host_str(),
        Some("93.184.216.35")
    );
}

#[test]
fn ts_kgw_url_fetch_a_fourth_redirect_is_refused_and_so_is_a_redirect_without_a_location() {
    let lp = fetcher(|_, n, _| Ok(redirect(302, &format!("/hop{n}"))));
    let r = fetch("https://example.com/", &lp, &hosts());
    assert!(reason(&r).contains("more than 3"), "{r:?}");
    assert_eq!(lp.calls().len(), 4);
    let nowhere = fetcher(|_, _, _| Ok(resp(303, &[], vec![])));
    assert!(refused(&fetch("https://example.com/", &nowhere, &hosts())));
}

#[test]
fn ts_kgw_url_fetch_a_body_over_the_size_cap_is_refused_whether_declared_or_streamed() {
    // TS: a 500-byte string body (Bun declares its length). Rust: the same, declared explicitly.
    let big = fetcher(|_, _, _| {
        Ok(resp(
            200,
            &[
                ("content-type", "text/html; charset=utf-8"),
                ("content-length", "500"),
            ],
            vec![vec![b'x'; 500]],
        ))
    });
    let o = SafeFetchOptions {
        max_bytes: Some(100),
        ..Default::default()
    };
    let r = fetch_with("https://example.com/", &o, &big, &public());
    assert!(reason(&r).contains("limit"), "{r:?}");
    let streamed = fetcher(|_, _, _| {
        Ok(resp(
            200,
            &[("content-type", "text/plain")],
            (0..10).map(|_| vec![120u8; 40]).collect(),
        ))
    });
    assert!(refused(&fetch_with(
        "https://example.com/",
        &o,
        &streamed,
        &public()
    )));
    let roomy = SafeFetchOptions {
        max_bytes: Some(1000),
        ..Default::default()
    };
    assert!(is_page(&fetch_with(
        "https://example.com/",
        &roomy,
        &streamed,
        &public()
    )));
}

#[test]
fn ts_kgw_url_fetch_only_html_plain_text_markdown_and_json_are_read() {
    let typed = |t: Option<&'static str>| {
        fetcher(move |_, _, _| {
            let h: Vec<(&str, &str)> = t.map(|t| ("content-type", t)).into_iter().collect();
            Ok(resp(200, &h, vec![b"body".to_vec()]))
        })
    };
    for t in [
        Some("image/png"),
        Some("application/octet-stream"),
        Some("application/pdf"),
        Some("text/javascript"),
        None,
    ] {
        assert!(
            refused(&fetch("https://example.com/", &typed(t), &public())),
            "{t:?}"
        );
    }
    for t in [
        "text/plain; charset=utf-8",
        "text/markdown",
        "application/json",
        "TEXT/HTML",
    ] {
        assert!(
            is_page(&fetch("https://example.com/", &typed(Some(t)), &public())),
            "{t}"
        );
    }
}

#[test]
fn ts_kgw_url_fetch_a_plain_text_page_is_titled_by_its_host_and_path() {
    let f = fetcher(|_, _, _| Ok(html("  line one\r\nline two  ", "text/plain")));
    assert_eq!(
        fetch("https://example.com/notes.txt", &f, &public()),
        SafeFetchResult::Page {
            text: "line one\nline two".into(),
            title: "example.com/notes.txt".into(),
            final_url: "https://example.com/notes.txt".into(),
        }
    );
}

#[test]
fn ts_kgw_url_fetch_an_error_status_is_refused() {
    let f = fetcher(|_, _, _| {
        Ok(resp(
            404,
            &[("content-type", "text/html")],
            vec![b"missing".to_vec()],
        ))
    });
    let r = fetch("https://example.com/", &f, &public());
    assert!(reason(&r).contains("404"), "{r:?}");
}

/// A resolver that is slow: answers after `ms`, past a shorter deadline.
struct SlowDns(u64);
impl Resolver for SlowDns {
    fn resolve(&self, _host: &str) -> Result<Vec<String>, String> {
        std::thread::sleep(Duration::from_millis(self.0));
        Ok(vec!["93.184.216.34".into()])
    }
}

#[test]
fn ts_kgw_url_fetch_the_whole_fetch_has_one_deadline_the_resolver_included() {
    // TS: a fetch that hangs until aborted. Rust: a transport that waits for the deadline, then gives up.
    let hang = fetcher(|_, _, req| {
        std::thread::sleep(req.deadline.saturating_duration_since(Instant::now()));
        Err("aborted".into())
    });
    let o = SafeFetchOptions {
        timeout_ms: Some(30),
        ..Default::default()
    };
    let r = fetch_with("https://example.com/", &o, &hang, &public());
    assert!(reason(&r).contains("did not answer within"), "{r:?}");
    // TS: a resolver that never answers. Rust: a resolver that answers after the deadline; no request is made.
    let calls_before = hang.calls().len();
    let r = safe_fetch_text("https://example.com/", &o, &SlowDns(80), &hang);
    assert!(reason(&r).contains("did not answer within"), "{r:?}");
    assert_eq!(hang.calls().len(), calls_before);
}

#[test]
fn ts_kgw_url_fetch_a_fetch_that_throws_is_a_one_line_reason_never_a_throw() {
    let boom = fetcher(|_, _, _| Err("connect ECONNREFUSED\nmore".into()));
    let r = fetch("https://example.com/", &boom, &public());
    assert!(!reason(&r).contains('\n'), "{r:?}");
}

#[test]
fn ts_kgw_url_fetch_strips_scripts_styles_comments_and_tags_decodes_entities_and_collapses_whitespace()
 {
    let page = [
        "<!doctype html><html><head><title>Tide &amp; Moon</title><style>p { color: red }</style>",
        "<script>alert('x')</script></head><body>",
        "<!-- hidden note -->",
        "<h1>Low   tide</h1><p>Rocks &lt;and&gt; pools&nbsp;at &#39;dawn&#39; &#x41;nd dusk.</p>",
        "<div>one<br>two</div><noscript>enable js</noscript><script src=x>",
        "</body></html>",
    ]
    .join("\n");
    let r = html_to_text(&page);
    assert_eq!(r.title, "Tide & Moon");
    assert_eq!(
        r.text,
        "Low tide\n\nRocks <and> pools at 'dawn' And dusk.\n\none\ntwo"
    );
    for gone in ["alert", "color", "hidden note", "enable js"] {
        assert!(!r.text.contains(gone), "{gone}");
    }
}

#[test]
fn ts_kgw_url_fetch_bad_numeric_entities_become_a_replacement_character_unknown_names_stay() {
    assert_eq!(
        html_to_text("<p>&#0; &#xD800; &bogus; &amp;</p>").text,
        "\u{fffd} \u{fffd} &bogus; &"
    );
}

#[test]
fn ts_kgw_url_fetch_a_body_read_error_is_refused_not_a_cut_page() {
    let f = fetcher(|_, _, _| {
        Ok(Response {
            status: 200,
            headers: vec![("content-type".into(), "text/plain".into())],
            body: Box::new(
                [
                    Ok(b"first half".to_vec()),
                    Err("connection reset".to_string()),
                ]
                .into_iter(),
            ),
        })
    });
    assert_eq!(
        fetch("https://example.com/", &f, &public()),
        SafeFetchResult::Refused {
            reason: "The page could not be fetched (connection reset).".into()
        }
    );
}

#[test]
fn ts_kgw_url_fetch_replacement_charset_labels_fall_back_to_utf8() {
    // TextDecoder throws for these labels, so the TS decodes as UTF-8.
    for cs in ["replacement", "iso-2022-kr", "hz-gb-2312"] {
        let ct = format!("text/plain; charset={cs}");
        let f = fetcher(move |_, _, _| Ok(html("hello", &ct)));
        let r = fetch("https://example.com/", &f, &public());
        assert!(
            matches!(&r, SafeFetchResult::Page { text, .. } if text == "hello"),
            "{cs}: {r:?}"
        );
    }
}
