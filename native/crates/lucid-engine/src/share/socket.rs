// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The real socket of a share: what [`lucid_relay_client::relay_client::CollabSocket`] drives. A task per socket reads
//! and writes it; the thread of the share is told through `wake` that there is something to read. No redirect is
//! followed, so the address dialed is the one that was checked.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use lucid_relay_client::relay_client::{
    MAX_ENVELOPE_BYTES, SendError, SocketEvent, WebSocket, WebSocketFactory,
};
use rustls_platform_verifier::BuilderVerifierExt as _;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, crypto::ring};
use tokio_tungstenite::client_async_with_config;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};
use url::Url;

/// Events read and not yet taken; past that the socket is not read.
const EVENTS: usize = 64;
/// Bytes given to a socket and not yet written; past that a send fails.
const UNSENT_MAX: usize = 64 * 1024 * 1024;
/// For the connection, TLS and the handshake together.
const DIAL: Duration = Duration::from_secs(30);
/// For what is still to be written once the socket is closed here.
const FLUSH: Duration = Duration::from_secs(5);
/// For one message: a relay that reads no more does not keep the socket and what waits for it.
const WRITE: Duration = Duration::from_secs(30);
/// What a socket that went without a close frame reports.
const ABNORMAL: u16 = 1006;

/// Tells the thread of a share that a socket has something for it. It rings once, until the thread has answered: however
/// much comes in, one call waits, so nothing else for the thread waits behind more than that.
pub(super) struct Bell {
    rung: AtomicBool,
    ring: Box<dyn Fn() + Send + Sync>,
}

impl Bell {
    pub(super) fn new(ring: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            rung: AtomicBool::new(false),
            ring: Box::new(ring),
        })
    }

    fn ring(&self) {
        if !self.rung.swap(true, Ordering::AcqRel) {
            (self.ring)();
        }
    }

    /// The thread is about to read: what comes from now on rings again.
    pub(super) fn answer(&self) {
        self.rung.swap(false, Ordering::AcqRel);
    }
}

pub(super) type Wake = Arc<Bell>;

enum Out {
    Text(String),
    Binary(Vec<u8>),
    Close(u16),
}

struct Socket {
    out: mpsc::UnboundedSender<Out>,
    events: RefCell<mpsc::Receiver<SocketEvent>>,
    open: Arc<AtomicBool>,
    unsent: Arc<AtomicUsize>,
}

impl Socket {
    fn queue(&self, out: Out, bytes: usize) -> Result<(), SendError> {
        if self.unsent.fetch_add(bytes, Ordering::Relaxed) > UNSENT_MAX {
            self.unsent.fetch_sub(bytes, Ordering::Relaxed);
            return Err(SendError);
        }
        self.out.send(out).map_err(|_| SendError)
    }
}

impl WebSocket for Socket {
    fn is_open(&self) -> bool {
        self.open.load(Ordering::Acquire)
    }

    fn send_text(&self, data: &str) -> Result<(), SendError> {
        self.queue(Out::Text(data.to_owned()), data.len())
    }

    fn send_binary(&self, data: &[u8]) -> Result<(), SendError> {
        self.queue(Out::Binary(data.to_vec()), data.len())
    }

    fn close(&self, code: u16) {
        self.open.store(false, Ordering::Release);
        self.events.borrow_mut().close();
        let _ = self.out.send(Out::Close(code));
    }

    fn poll(&self) -> Option<SocketEvent> {
        self.events.borrow_mut().try_recv().ok()
    }
}

/// Dials on `runtime`.
pub(super) fn factory(runtime: Handle, wake: Wake) -> WebSocketFactory {
    Rc::new(move |url: &str| {
        let (out, from_share) = mpsc::unbounded_channel();
        let (to_share, events) = mpsc::channel(EVENTS);
        let open = Arc::new(AtomicBool::new(false));
        let unsent = Arc::new(AtomicUsize::new(0));
        let line = Line {
            to_share,
            wake: Arc::clone(&wake),
            open: Arc::clone(&open),
            unsent: Arc::clone(&unsent),
        };
        runtime.spawn(line.run(url.to_owned(), from_share));
        Rc::new(Socket {
            out,
            events: RefCell::new(events),
            open,
            unsent,
        })
    })
}

/// The task's side of a socket.
struct Line {
    to_share: mpsc::Sender<SocketEvent>,
    wake: Wake,
    open: Arc<AtomicBool>,
    unsent: Arc<AtomicUsize>,
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

impl Line {
    async fn tell(&self, event: SocketEvent) {
        // A socket that was closed takes no more.
        if self.to_share.send(event).await.is_ok() {
            self.wake.ring();
        }
    }

    async fn run(self, url: String, mut from_share: mpsc::UnboundedReceiver<Out>) {
        let (code, reason) = self.talk(&url, &mut from_share).await;
        self.open.store(false, Ordering::Release);
        self.tell(SocketEvent::Close { code, reason }).await;
    }

    /// Runs the connection to its end: the close code and reason.
    async fn talk(
        &self,
        url: &str,
        from_share: &mut mpsc::UnboundedReceiver<Out>,
    ) -> (u16, String) {
        let gone = || (ABNORMAL, String::new());
        let dialing = timeout(DIAL, dial(url));
        tokio::pin!(dialing);
        // Nothing can be sent before the socket is open, so all that can come is the end.
        let stream = tokio::select! {
            stream = &mut dialing => stream,
            _ = from_share.recv() => return gone(),
        };
        let Ok(Some(stream)) = stream else {
            return gone();
        };
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_ENVELOPE_BYTES))
            .max_frame_size(Some(MAX_ENVELOPE_BYTES));
        let handshake = timeout(DIAL, client_async_with_config(url, stream, Some(config)));
        let Ok(Ok((socket, _))) = handshake.await else {
            return gone();
        };
        let (mut sink, mut source) = socket.split();
        self.open.store(true, Ordering::Release);
        self.tell(SocketEvent::Open).await;
        // Writing goes on while a message waits for room on the way to the share.
        let writing = async {
            while let Some(out) = from_share.recv().await {
                let (message, bytes) = match out {
                    Out::Text(text) => {
                        let n = text.len();
                        (Message::text(text), n)
                    }
                    Out::Binary(data) => {
                        let n = data.len();
                        (Message::binary(data), n)
                    }
                    Out::Close(code) => {
                        let frame = CloseFrame {
                            code: CloseCode::from(code),
                            reason: "".into(),
                        };
                        let _ = timeout(FLUSH, sink.send(Message::Close(Some(frame)))).await;
                        return (code, String::new());
                    }
                };
                let sent = timeout(WRITE, sink.send(message)).await;
                self.unsent.fetch_sub(bytes, Ordering::Relaxed);
                if !matches!(sent, Ok(Ok(()))) {
                    break;
                }
            }
            gone()
        };
        let reading = async {
            loop {
                match source.next().await {
                    Some(Ok(Message::Text(text))) => {
                        self.tell(SocketEvent::Text(text.as_str().to_owned())).await;
                    }
                    Some(Ok(Message::Binary(data))) => {
                        self.tell(SocketEvent::Binary(data.into())).await;
                    }
                    Some(Ok(Message::Close(frame))) => {
                        return frame.map_or((1005, String::new()), |f| {
                            (f.code.into(), f.reason.as_str().to_owned())
                        });
                    }
                    // Pings are answered by the library.
                    Some(Ok(_)) => {}
                    Some(Err(_)) | None => return gone(),
                }
            }
        };
        tokio::select! {
            end = writing => end,
            end = reading => end,
        }
    }
}

/// A connection to the host and port of a ws(s) address, with TLS for `wss`. `None` when there is none.
#[expect(
    deprecated,
    reason = "ring is the provider the other clients of the app use; another one needs a C tool chain"
)]
async fn dial(url: &str) -> Option<Box<dyn Stream>> {
    let url = Url::parse(url).ok()?;
    let secure = match url.scheme() {
        "ws" => false,
        "wss" => true,
        _ => return None,
    };
    // An IPv6 address stands in brackets in the address and without them everywhere else.
    let host = url.host_str()?.trim_matches(['[', ']']).to_owned();
    let port = url.port_or_known_default()?;
    let tcp = TcpStream::connect((host.as_str(), port)).await.ok()?;
    let _ = tcp.set_nodelay(true);
    if !secure {
        return Some(Box::new(tcp));
    }
    let config = ClientConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()
        .ok()?
        .with_platform_verifier()
        .ok()?
        .with_no_client_auth();
    let name = ServerName::try_from(host).ok()?;
    let tls = TlsConnector::from(Arc::new(config)).connect(name, tcp);
    Some(Box::new(tls.await.ok()?))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn one_call_waits_however_often_the_bell_rings() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let bell = Bell::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        });
        for _ in 0..1_000 {
            bell.ring();
        }
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        bell.answer();
        bell.ring();
        bell.ring();
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }
}
