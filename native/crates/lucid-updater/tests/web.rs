// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! [`Web`] against a proxy on this computer: what it is asked for each kind of address.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, channel};

use http_body_util::Full;
use hyper::Request;
use lucid_updater::{Proxies, Web};

/// A proxy that answers each request head with `answer` and reports the head.
fn proxy(answer: &'static str) -> (String, Receiver<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("binds");
    let url = format!(
        "http://user:word@{}",
        listener.local_addr().expect("an address")
    );
    let (tell, heads) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.expect("a connection");
            let mut lines = BufReader::new(stream.try_clone().expect("a stream")).lines();
            let head: Vec<String> = std::iter::from_fn(|| lines.next()?.ok())
                .take_while(|line| !line.is_empty())
                .collect();
            tell.send(head).expect("the test waits");
            stream.write_all(answer.as_bytes()).expect("writes");
        }
    });
    (url, heads)
}

async fn head(web: &Web, url: &str) -> Option<u16> {
    let request = Request::head(url).body(Full::default()).expect("a request");
    let channel = web.channel(request.uri());
    channel
        .send(request)
        .await
        .ok()
        .map(|a| a.status().as_u16())
}

#[tokio::test]
async fn an_http_proxy_gets_plain_requests_whole_and_tunnels_for_tls() {
    let (url, heads) = proxy("HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n");
    let web = Web::with_proxies(Proxies::builder().all(url.clone()).build()).expect("a client");
    assert_eq!(head(&web, "http://probe.invalid/x?y=1").await, Some(204));
    let sent = heads.recv().expect("a request");
    assert_eq!(sent[0], "HEAD http://probe.invalid/x?y=1 HTTP/1.1");
    let sent: Vec<String> = sent.iter().map(|l| l.to_lowercase()).collect();
    assert!(sent.contains(&"host: probe.invalid".to_owned()), "{sent:?}");
    assert!(
        sent.contains(&"proxy-authorization: basic dxnlcjp3b3jk".to_owned()),
        "{sent:?}"
    );

    let (url, heads) = proxy("HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n");
    let web = Web::with_proxies(Proxies::builder().all(url).build()).expect("a client");
    assert_eq!(head(&web, "https://probe.invalid/x").await, None);
    let sent = heads.recv().expect("a request");
    assert_eq!(sent[0], "CONNECT probe.invalid:443 HTTP/1.1");
}

#[tokio::test]
async fn a_host_outside_the_proxy_is_asked_itself() {
    let (server, heads) = proxy("HTTP/1.1 301 Moved\r\nLocation: /n\r\nContent-Length: 0\r\n\r\n");
    let server = server.replace("user:word@", "");
    // The proxy is one nothing listens on.
    let proxies = Proxies::builder()
        .all("http://127.0.0.1:9")
        .no("127.0.0.1")
        .build();
    let web = Web::with_proxies(proxies).expect("a client");
    // No redirect is followed.
    assert_eq!(head(&web, &format!("{server}/direct")).await, Some(301));
    assert_eq!(heads.recv().expect("a request")[0], "HEAD /direct HTTP/1.1");
}
