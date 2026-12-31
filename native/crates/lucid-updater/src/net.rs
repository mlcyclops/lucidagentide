// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! HTTP over TLS with the system's certificates and proxies: the updates' GET, redirects followed by hand so that each
//! hop is checked against the feed's hosts, and [`Web`] for the other calls of the app and its engine.

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt as _, Full};
use hyper::body::{Bytes, Incoming};
use hyper::client::conn::http1::handshake;
use hyper::header::{ACCEPT, HOST, HeaderValue, LOCATION, PROXY_AUTHORIZATION, RANGE, USER_AGENT};
use hyper::{Request, Response, Uri};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::client::legacy::connect::proxy::{SocksV4, SocksV5, Tunnel};
use hyper_util::client::proxy::matcher::{Intercept, Matcher};
use hyper_util::rt::{TokioExecutor, TokioIo};
use rustls_platform_verifier::BuilderVerifierExt as _;
use tokio::net::TcpStream;
use url::Url;

use crate::{Error, Source};

/// How long a server may stay silent: at the connect, before its answer, and between two parts of a body.
pub(crate) const SILENCE: Duration = Duration::from_secs(60);
const HOPS: usize = 10;

type Answer = Pin<Box<dyn Future<Output = Result<Response<Incoming>, Error>> + Send>>;

/// The way to one server, over the same connections from one request to the next.
pub struct Channel(Box<dyn Fn(Request<Full<Bytes>>) -> Answer + Send + Sync>);

impl Channel {
    /// Sends `request` and gives the answer's head; no redirect is followed. Call it inside a tokio runtime, and put
    /// your own time limit around it.
    ///
    /// # Errors
    ///
    /// [`Error::Offline`] when there is no answer.
    pub async fn send(&self, request: Request<Full<Bytes>>) -> Result<Response<Incoming>, Error> {
        (self.0)(request).await
    }
}

impl std::fmt::Debug for Channel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Channel").finish_non_exhaustive()
    }
}

/// The updates' client for other requests: the same certificates and proxy settings.
#[derive(Debug)]
pub struct Web(Net);

impl Web {
    /// A client with the system's and the environment's proxies.
    ///
    /// # Errors
    ///
    /// [`Error::Client`] when the system's certificate store cannot be read.
    pub fn new() -> Result<Self, Error> {
        Net::new().map(Self)
    }

    /// The same with `proxies` in place of the system's and the environment's.
    ///
    /// # Errors
    ///
    /// As [`Self::new`].
    pub fn with_proxies(proxies: Matcher) -> Result<Self, Error> {
        Net::new().map(|net| Self(Net { proxies, ..net }))
    }

    /// The way to the server of `url`. An HTTP proxy is asked for plain http too, which it gets whole, without a
    /// tunnel: what bun's `fetch` does.
    pub fn channel(&self, url: &Uri) -> Channel {
        match self.0.proxies.intercept(url) {
            Some(proxy)
                if url.scheme_str() == Some("http")
                    && matches!(proxy.uri().scheme_str(), Some("http" | "https")) =>
            {
                forward(proxy)
            }
            proxy => self.0.way(proxy),
        }
    }
}

pub(crate) struct Net {
    tls: rustls::ClientConfig,
    /// The system's and the environment's proxy (`HTTPS_PROXY`, the Windows and macOS settings).
    proxies: Matcher,
}

impl std::fmt::Debug for Net {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Net").finish_non_exhaustive()
    }
}

impl Net {
    pub(crate) fn new() -> Result<Self, Error> {
        let client = |e: rustls::Error| Error::Client(e.to_string());
        #[expect(
            deprecated,
            reason = "rustls wants aws-lc for its post-quantum key exchange; that needs a C tool chain, and ring is built already"
        )]
        let ring = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(ring)
            .with_safe_default_protocol_versions()
            .map_err(client)?
            .with_platform_verifier()
            .map_err(client)?
            .with_no_client_auth();
        Ok(Self {
            tls,
            proxies: Matcher::from_system(),
        })
    }

    /// The answer to a GET of `url` from byte `from`, after its redirects: a 2xx or a 416.
    pub(crate) async fn get(
        &self,
        source: &Source,
        mut url: Url,
        from: u64,
    ) -> Result<(Url, Response<Incoming>), Error> {
        for _ in 0..HOPS {
            if !source.allows(&url) {
                return Err(Error::Refused(
                    url.host_str()
                        .unwrap_or("an address without a host")
                        .to_owned(),
                ));
            }
            let answer = tokio::time::timeout(SILENCE, self.send(&url, from))
                .await
                .map_err(|_| Error::Offline("it did not answer".to_owned()))??;
            let status = answer.status();
            if status.is_redirection() {
                url = answer
                    .headers()
                    .get(LOCATION)
                    .and_then(|l| l.to_str().ok())
                    .and_then(|l| url.join(l).ok())
                    .ok_or(Error::Status(status.as_u16()))?;
                continue;
            }
            if status.is_success() || status == hyper::StatusCode::RANGE_NOT_SATISFIABLE {
                return Ok((url, answer));
            }
            return Err(Error::Status(status.as_u16()));
        }
        Err(Error::Offline("it redirects without end".to_owned()))
    }

    async fn send(&self, url: &Url, from: u64) -> Result<Response<Incoming>, Error> {
        let uri: Uri = url
            .as_str()
            .parse()
            .map_err(|_| Error::Feed("an address in it is not one".to_owned()))?;
        let mut request = Request::get(uri.clone())
            .header(USER_AGENT, "LUCID-updater")
            .header(ACCEPT, "*/*");
        if from > 0 {
            request = request.header(RANGE, format!("bytes={from}-"));
        }
        let request = request
            .body(Full::default())
            .map_err(|e| Error::Feed(e.to_string()))?;
        // Plain http is only ever a mirror on this computer, which no proxy is asked for.
        let proxy = (url.scheme() == "https")
            .then(|| self.proxies.intercept(&uri))
            .flatten();
        self.way(proxy).send(request).await
    }

    /// The way through `proxy`, or the direct one.
    fn way(&self, proxy: Option<Intercept>) -> Channel {
        let mut http = HttpConnector::new();
        http.enforce_http(false);
        http.set_connect_timeout(Some(SILENCE));
        let https = || {
            HttpsConnectorBuilder::new()
                .with_tls_config(self.tls.clone())
                .https_or_http()
                .enable_http1()
        };
        let Some(proxy) = proxy else {
            return over(https().wrap_connector(http));
        };
        match proxy.uri().scheme_str() {
            // The proxy looks the name up, as Chromium has it do for the old app.
            Some("socks5" | "socks5h") => {
                let mut socks = SocksV5::new(socks_uri(proxy.uri()), http);
                if let Some((user, word)) = proxy.raw_auth() {
                    socks = socks.with_auth(user.to_owned(), word.to_owned());
                }
                over(https().wrap_connector(socks))
            }
            Some(version @ ("socks4" | "socks4a")) => {
                let socks = SocksV4::new(socks_uri(proxy.uri()), http);
                let socks = socks.local_dns(version == "socks4");
                over(https().wrap_connector(socks))
            }
            _ => {
                let mut tunnel = Tunnel::new(proxy.uri().clone(), http);
                if let Some(auth) = proxy.basic_auth() {
                    tunnel = tunnel.with_auth(auth.clone());
                }
                let connector: HttpsConnector<_> = https().wrap_connector(tunnel);
                over(connector)
            }
        }
    }
}

/// Hands each request whole to the HTTP proxy, on a connection of its own.
fn forward(proxy: Intercept) -> Channel {
    Channel(Box::new(move |mut request| {
        let (to, auth) = (proxy.uri().clone(), proxy.basic_auth().cloned());
        Box::pin(async move {
            let offline = |e: &dyn std::error::Error| Error::Offline(deepest(e));
            let host = to.host().unwrap_or_default().trim_matches(['[', ']']);
            let tcp = TcpStream::connect((host, to.port_u16().unwrap_or(80)))
                .await
                .map_err(|e| offline(&e))?;
            let (mut sender, connection) = handshake(TokioIo::new(tcp))
                .await
                .map_err(|e| offline(&e))?;
            tokio::spawn(connection);
            if let Some(auth) = auth {
                request.headers_mut().insert(PROXY_AUTHORIZATION, auth);
            }
            // The server's name and port, without a user's name.
            let server = request
                .uri()
                .authority()
                .and_then(|a| a.as_str().rsplit('@').next())
                .and_then(|a| HeaderValue::from_str(a).ok());
            if let Some(server) = server {
                request.headers_mut().insert(HOST, server);
            }
            sender.send_request(request).await.map_err(|e| offline(&e))
        })
    }))
}

/// The address of a SOCKS proxy with its port, which the connector would otherwise take for that of plain http.
fn socks_uri(proxy: &Uri) -> Uri {
    if proxy.port().is_some() {
        return proxy.clone();
    }
    let host = proxy.host().unwrap_or_default();
    format!("socks5://{host}:1080/")
        .parse()
        .unwrap_or_else(|_| proxy.clone())
}

fn over<C>(connector: C) -> Channel
where
    C: hyper_util::client::legacy::connect::Connect + Clone + Send + Sync + 'static,
{
    let client = Client::builder(TokioExecutor::new()).build(connector);
    Channel(Box::new(move |request| {
        let answer = client.request(request);
        Box::pin(async move { answer.await.map_err(|e| Error::Offline(deepest(&e))) })
    }))
}

/// The innermost reason: the outer ones only say "client error".
fn deepest(e: &dyn std::error::Error) -> String {
    let mut e = e;
    while let Some(inner) = e.source() {
        e = inner;
    }
    e.to_string()
}

/// The next part of `body`, or `None` at its end.
pub(crate) async fn next(body: &mut Incoming) -> Result<Option<Bytes>, Error> {
    loop {
        let frame = tokio::time::timeout(SILENCE, body.frame())
            .await
            .map_err(|_| Error::Offline("the transfer stalled".to_owned()))?;
        match frame {
            None => return Ok(None),
            Some(Err(e)) => return Err(Error::Offline(deepest(&e))),
            Some(Ok(frame)) => {
                if let Ok(data) = frame.into_data() {
                    return Ok(Some(data));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    use super::*;

    /// A SOCKS5 server that asks for a name and a password and answers up to the first byte of TLS.
    #[test]
    fn a_socks_proxy_is_asked_in_its_own_words() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let proxy = format!(
            "socks5://user:word@{}",
            listener.local_addr().expect("address")
        );
        let served = std::thread::spawn(move || {
            let mut stream = listener.accept().expect("connection").0;
            let mut read = |n: usize| {
                let mut got = vec![0; n];
                stream.read_exact(&mut got).expect("a request");
                got
            };
            // Version 5, one method: name and password.
            assert_eq!(read(3), [5, 1, 2]);
            stream.write_all(&[5, 2]).expect("method");
            let mut read = |n: usize| {
                let mut got = vec![0; n];
                stream.read_exact(&mut got).expect("a request");
                got
            };
            assert_eq!(read(11), b"\x01\x04user\x04word");
            stream.write_all(&[1, 0]).expect("welcome");
            let mut request = vec![0; 5 + 14 + 2];
            stream.read_exact(&mut request).expect("a request");
            // Connect to a name, which the proxy looks up, port 443.
            assert_eq!(request, b"\x05\x01\x00\x03\x0emirror.example\x01\xbb");
            stream
                .write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
                .expect("connected");
            let mut first = [0];
            stream.read_exact(&mut first).expect("tls");
            assert_eq!(first, [0x16], "a TLS handshake");
        });
        let mut net = Net::new().expect("client");
        net.proxies = Matcher::builder().all(proxy).build();
        let url = Url::parse("https://mirror.example/latest.yml").expect("url");
        let got = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(net.send(&url, 0));
        served.join().expect("the proxy was asked as SOCKS5");
        assert!(got.is_err(), "nobody answered the handshake");
    }
}
