// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The holder proper: start the agent, keep its stdout in the spool, serve one client at a time on the endpoint,
//! and end when told to, when the agent exited and its client has seen that, or when no client came back in time.

use crate::platform;
use crate::proto::{self, CLOSE_STDIN, ERR, EXIT, KILL, ORPHAN, OUT, STDIN, TRIM};
use crate::spool::Spool;
use interprocess::local_socket::{prelude::*, GenericFilePath, ListenerOptions, Stream};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// Recent stderr kept for a client that attaches later (the engine quotes the last line of a failure).
const ERR_TAIL: usize = 64 * 1024;
/// The most bytes queued for a client. What comes after them is not queued: its writer reads on from the spool, which
/// has every byte. This bounds what one slow client costs the holder in memory.
const CLIENT_QUEUE_BYTES: usize = 8 * 1024 * 1024;
/// How much of the spool a writer that catches up takes at once.
const CATCH_UP_BYTES: usize = 1024 * 1024;
/// The most agent output in one frame.
const OUT_CHUNK: usize = 64 * 1024;
const HANDSHAKE_MAX: usize = 4096;
/// How long a connection may take to finish the handshake; one that stalls is closed (LH-04).
const HANDSHAKE_TIME: Duration = Duration::from_secs(5);
/// LH-08: the most agent output the spool keeps at once. A turn that writes more loses its oldest output (only a
/// client that comes back from before the cut misses it, and it is told so); the disk use stays bounded.
const SPOOL_CAP: u64 = 128 * 1024 * 1024;

pub struct Config {
    pub dir: PathBuf,
    pub id: String,
    pub cwd: Option<PathBuf>,
    pub orphan: Duration,
    pub program: OsString,
    pub args: Vec<OsString>,
    pub token: String,
}

/// One client connection. `cut` is declared first, so it is dropped (its watchdog stopped) before the stream closes.
struct Conn {
    cut: platform::Cutter,
    stream: Stream,
}

/// The attached client: its generation, the queue its writer thread drains, the bytes in that queue, what it still
/// needs that is not in the queue, its connection.
struct Client {
    gen: u64,
    tx: Sender<Vec<u8>>,
    queued: Arc<AtomicUsize>,
    /// While this is set nothing is queued: the writer empties the queue, then sends from here.
    behind: Option<Behind>,
    conn: Arc<Conn>,
}

/// What a client gets once its queue is empty: the spool from `from`, the last `err` bytes of the stderr tail (as
/// many as are kept), then the exit.
struct Behind {
    from: u64,
    err: usize,
    exit: bool,
}

struct Shared {
    spool: Spool,
    err_tail: Vec<u8>,
    exited: Option<i32>,
    client: Option<Client>,
    next_gen: u64,
    /// Since when no client has been attached.
    detached_since: Option<Instant>,
    orphan: Duration,
    /// The client generation that was sent the exit frame.
    exit_seen_by: Option<u64>,
}

struct Holder {
    cfg: Config,
    endpoint: String,
    child_pid: u32,
    shared: Mutex<Shared>,
    stdin: Mutex<Option<ChildStdin>>,
}

pub fn ready_path(dir: &Path, id: &str) -> PathBuf { dir.join(format!("{id}.json")) }
pub fn error_path(dir: &Path, id: &str) -> PathBuf { dir.join(format!("{id}.err")) }
fn spool_path(dir: &Path, id: &str) -> PathBuf { dir.join(format!("{id}.spool")) }

/// Queue a frame for the attached client. Never waits while the lock is held: a client whose queue would pass
/// CLIENT_QUEUE_BYTES gets the rest from the spool (`catch_up`). It is cut off (both halves of its connection, so its
/// reader here lets go and the client sees the close) only when its writer has gone, or when the spool no longer has
/// what it needs next; it then comes back from the offset it last handled. The spool holds an OUT payload already.
fn push(sh: &mut Shared, kind: u8, payload: &[u8]) {
    let Some(c) = sh.client.as_mut() else { return };
    let mut gone = false;
    if c.behind.is_none() {
        let frame = proto::encode(kind, payload);
        let len = frame.len();
        if c.queued.load(Ordering::Acquire) + len <= CLIENT_QUEUE_BYTES {
            c.queued.fetch_add(len, Ordering::AcqRel);
            if c.tx.send(frame).is_ok() {
                return;
            }
            gone = true;
        }
        let new = if kind == OUT { payload.len() as u64 } else { 0 };
        c.behind = Some(Behind { from: sh.spool.end() - new, err: 0, exit: false });
    }
    if let Some(b) = c.behind.as_mut() {
        match kind {
            ERR => b.err += payload.len(),
            EXIT => b.exit = true,
            _ => {}
        }
        gone |= b.from < sh.spool.base();
    }
    if gone {
        c.conn.cut.cut();
        sh.client = None;
        sh.detached_since = Some(Instant::now());
    }
}

/// Stderr for the attached client, and for one that attaches later.
fn push_err(sh: &mut Shared, bytes: &[u8]) {
    sh.err_tail.extend_from_slice(bytes);
    if sh.err_tail.len() > ERR_TAIL {
        let cut = sh.err_tail.len() - ERR_TAIL;
        sh.err_tail.drain(..cut);
    }
    push(sh, ERR, bytes);
}

/// The next frames for a client that is behind, read under the lock: a spool file someone holds open cannot be
/// replaced on Windows, so the spool could neither be trimmed nor cut at its cap. `Ok(None)`: it is not behind, and
/// what comes next is in its queue. An error: this connection is over.
fn catch_up(sh: &mut Shared, gen: u64) -> io::Result<Option<Vec<u8>>> {
    let c = sh.client.as_mut().filter(|c| c.gen == gen).ok_or(io::ErrorKind::NotConnected)?;
    let Some(b) = c.behind.as_mut() else { return Ok(None) };
    let bytes = sh.spool.read_some(b.from, CATCH_UP_BYTES)?;
    b.from += bytes.len() as u64;
    let mut frames = Vec::with_capacity(bytes.len() + 5 * (bytes.len() / OUT_CHUNK + 1));
    for chunk in bytes.chunks(OUT_CHUNK) {
        proto::write_frame(&mut frames, OUT, chunk)?;
    }
    if b.from == sh.spool.end() {
        let tail = &sh.err_tail[sh.err_tail.len().saturating_sub(b.err)..];
        if !tail.is_empty() {
            proto::write_frame(&mut frames, ERR, tail)?;
        }
        if let (true, Some(code)) = (b.exit, sh.exited) {
            proto::write_frame(&mut frames, EXIT, &code.to_le_bytes())?;
            sh.exit_seen_by = Some(gen);
        }
        c.behind = None;
    }
    Ok(Some(frames))
}

/// End the agent's tree, remove every file this holder made, and exit.
fn shutdown(h: &Holder) -> ! {
    platform::end_tree(h.child_pid, &|| h.shared.lock().exited.is_some());
    let _ = fs::remove_file(ready_path(&h.cfg.dir, &h.cfg.id));
    let _ = fs::remove_file(spool_path(&h.cfg.dir, &h.cfg.id));
    if !cfg!(windows) {
        let _ = fs::remove_file(&h.endpoint);
    }
    std::process::exit(0);
}

fn write_ready(dir: &Path, id: &str, value: &Value) -> io::Result<()> {
    let tmp = dir.join(format!("{id}.json.tmp"));
    fs::write(&tmp, serde_json::to_vec(value)?)?;
    fs::rename(&tmp, ready_path(dir, id))
}

pub fn serve(cfg: Config) -> Result<(), String> {
    platform::own_tree().map_err(|e| format!("the agent's process tree cannot be owned: {e}"))?;
    let nonce = proto::random_hex(16).map_err(|e| format!("the OS random source: {e}"))?;
    let endpoint = platform::endpoint_for(&cfg.dir, &cfg.id, &nonce).map_err(|e| format!("endpoint: {e}"))?;
    if !cfg!(windows) {
        let _ = fs::remove_file(&endpoint); // a socket file left by a holder that died
    }
    let name = endpoint.as_str().to_fs_name::<GenericFilePath>().map_err(|e| format!("endpoint {endpoint}: {e}"))?;
    let listener = platform::private_endpoint(ListenerOptions::new().name(name))
        .and_then(|o| o.create_sync())
        .map_err(|e| format!("endpoint {endpoint}: {e}"))?;
    let spool = Spool::create(&spool_path(&cfg.dir, &cfg.id), SPOOL_CAP).map_err(|e| format!("spool: {e}"))?;

    let mut cmd = Command::new(&cfg.program);
    cmd.args(&cfg.args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(cwd) = &cfg.cwd {
        cmd.current_dir(cwd);
    }
    platform::prepare_child(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("the agent did not start: {e}"))?;
    let child_pid = child.id();
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let stdin = child.stdin.take();

    let h = Arc::new(Holder {
        endpoint: endpoint.clone(),
        child_pid,
        stdin: Mutex::new(stdin),
        shared: Mutex::new(Shared {
            spool,
            err_tail: Vec::new(),
            exited: None,
            client: None,
            next_gen: 1,
            detached_since: Some(Instant::now()),
            orphan: cfg.orphan,
            exit_seen_by: None,
        }),
        cfg,
    });

    let out_thread = {
        let h = h.clone();
        thread::spawn(move || pump_stdout(&h, stdout))
    };
    {
        let h = h.clone();
        thread::spawn(move || pump_stderr(&h, stderr));
    }
    {
        let h = h.clone();
        thread::spawn(move || {
            // LH-07: on POSIX the agent is not reaped here, so its pid (and its process group id) cannot be handed to
            // another process before shutdown's group kill; the holder's exit hands the zombie to init.
            let code = platform::wait_unreaped(&mut child);
            let _ = out_thread.join(); // every stdout byte reaches the spool before the exit is told
            let mut sh = h.shared.lock();
            sh.exited = Some(code);
            push(&mut sh, EXIT, &code.to_le_bytes());
            // A client that is behind has seen it once `catch_up` got there.
            let gen = sh.client.as_ref().filter(|c| c.behind.is_none()).map(|c| c.gen);
            if gen.is_some() {
                sh.exit_seen_by = gen;
            }
        });
    }
    {
        let h = h.clone();
        thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(stream) = conn else { continue };
                let h = h.clone();
                thread::spawn(move || attach(&h, stream));
            }
        });
    }

    write_ready(
        &h.cfg.dir,
        &h.cfg.id,
        &json!({ "v": 1, "id": h.cfg.id, "pid": std::process::id(), "childPid": child_pid, "endpoint": endpoint }),
    )
    .map_err(|e| format!("ready file: {e}"))?;

    loop {
        thread::sleep(Duration::from_millis(500));
        let gone_too_long = {
            let sh = h.shared.lock();
            sh.client.is_none() && sh.detached_since.map(|t| t.elapsed() >= sh.orphan).unwrap_or(false)
        };
        if gone_too_long {
            shutdown(&h);
        }
    }
}

fn pump_stdout(h: &Holder, mut out: impl Read) {
    let mut buf = vec![0u8; OUT_CHUNK];
    loop {
        let n = match out.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        let mut sh = h.shared.lock();
        // The spool is the record a returning client replays, so a write it refuses (disk full) cannot be
        // skipped: a gap would hand the client a broken JSON-RPC stream. The agent ends instead, visibly.
        if let Err(e) = sh.spool.append(&buf[..n]) {
            let why = format!("\nlucid-holder: the spool refused a write ({e}); the agent was ended\n");
            push_err(&mut sh, why.as_bytes());
            drop(sh);
            thread::sleep(Duration::from_millis(200)); // let the writer deliver the reason
            shutdown(h);
        }
        push(&mut sh, OUT, &buf[..n]);
    }
}

fn pump_stderr(h: &Holder, mut err: impl Read) {
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = match err.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        push_err(&mut h.shared.lock(), &buf[..n]);
    }
}

/// LH-08: where a replay asked for at `from` starts. A `from` inside what the cap dropped (below `capped`, which is
/// at most `base`) moves up to `base`; anything else stays as asked (and is refused if it is not kept).
fn replay_start(from: u64, base: u64, capped: u64) -> u64 {
    if from < capped { base } else { from }
}

fn read_line(r: &mut impl Read) -> Option<String> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while line.len() < HANDSHAKE_MAX {
        match r.read(&mut byte) {
            Ok(1) if byte[0] == b'\n' => return String::from_utf8(line).ok(),
            Ok(1) => line.push(byte[0]),
            _ => return None,
        }
    }
    None
}

fn reply(send: &mut impl Write, value: Value) -> io::Result<()> {
    let mut line = serde_json::to_vec(&value)?;
    line.push(b'\n');
    send.write_all(&line)?;
    send.flush()
}

fn refuse(send: &mut impl Write, why: &str) -> Option<u64> {
    let _ = reply(send, json!({ "v": proto::HANDSHAKE, "ok": false, "error": why }));
    None
}

/// Handshake v2 (proto.rs): the client's nonce; this holder's proof over it and a nonce of its own (`ours`); the
/// client's proof over that, and the offset to replay from. The token never crosses the endpoint, and nothing of the
/// agent's output goes to a client before it proved it holds the token. Returns the offset, or None once the client
/// was refused (or left).
fn handshake(token: &[u8], ours: &str, recv: &mut impl Read, send: &mut impl Write) -> Option<u64> {
    let hello: Value = serde_json::from_str(&read_line(recv)?).unwrap_or(Value::Null);
    if hello.get("v").and_then(Value::as_u64) != Some(proto::HANDSHAKE) {
        return refuse(send, &format!("this lucid-holder speaks handshake v{}; the client must come from the same build", proto::HANDSHAKE));
    }
    let Some(theirs) = hello.get("nonce").and_then(Value::as_str).filter(|n| proto::is_nonce(n)) else {
        return refuse(send, "a nonce is required");
    };
    reply(send, json!({ "v": proto::HANDSHAKE, "nonce": ours, "proof": proto::proof(token, "holder", theirs) })).ok()?;
    let answer: Value = serde_json::from_str(&read_line(recv)?).unwrap_or(Value::Null);
    let proof = answer.get("proof").and_then(Value::as_str).unwrap_or("");
    if !proto::same_secret(proof.as_bytes(), proto::proof(token, "engine", ours).as_bytes()) {
        return refuse(send, "refused");
    }
    let Some(from) = answer.get("from").and_then(Value::as_u64) else {
        return refuse(send, "from is required");
    };
    Some(from)
}

/// A client's writer thread: its hello (and what the cap dropped), then the kept bytes from its offset, the stderr tail
/// and the exit (it starts out behind), then its queue, and the spool again whenever it fell behind.
fn write_client(h: &Holder, gen: u64, conn: &Conn, rx: &Receiver<Vec<u8>>, queued: &AtomicUsize, hello: Value, marker: Option<String>) -> io::Result<()> {
    let mut send = &conn.stream;
    reply(&mut send, hello)?;
    if let Some(marker) = marker {
        proto::write_frame(&mut send, ERR, marker.as_bytes())?;
    }
    loop {
        // The queue holds what came before the bytes that are missing from it.
        let frame = match rx.try_recv() {
            Ok(frame) => frame,
            Err(TryRecvError::Disconnected) => return Ok(()),
            Err(TryRecvError::Empty) => {
                let behind = catch_up(&mut h.shared.lock(), gen)?;
                if let Some(frames) = behind {
                    send.write_all(&frames).and_then(|()| send.flush())?;
                    continue;
                }
                // It cannot fall behind while its queue is empty, so the next thing for it is a frame.
                let Ok(frame) = rx.recv() else { return Ok(()) };
                frame
            }
        };
        send.write_all(&frame).and_then(|()| send.flush())?;
        queued.fetch_sub(frame.len(), Ordering::AcqRel);
    }
}

/// One connection: the handshake (proofs, offset), the replay from that offset, then this client is THE client
/// (a newer attach replaces it) and its frames are read until it leaves.
fn attach(h: &Arc<Holder>, stream: Stream) {
    // The handshake gets 5 seconds (a receive timeout on Unix, a watchdog on Windows, whose pipes ignore receive
    // timeouts); the session itself may sit idle for hours. `&Stream` reads and writes, so one Arc serves this
    // reader and the writer thread (dropping either does not shut the connection; a cut does).
    let _ = stream.set_recv_timeout(Some(HANDSHAKE_TIME));
    let conn = Arc::new(Conn { cut: platform::Cutter::new(&stream), stream });
    // Declared after the connection, so it is dropped (and its watchdog stopped) before the stream can close.
    let deadline = platform::Deadline::arm(&conn.stream, HANDSHAKE_TIME);
    let mut recv = &conn.stream;
    let mut send = &conn.stream;
    let Ok(ours) = proto::random_hex(16) else {
        refuse(&mut send, "the holder has no random source");
        return;
    };
    let from = handshake(h.cfg.token.as_bytes(), &ours, &mut recv, &mut send);
    if !deadline.disarm() {
        return;
    }
    let Some(from) = from else { return };

    let gen = {
        let mut sh = h.shared.lock();
        // LH-08: bytes the spool cap dropped (not ones a client trimmed) are gone for good; a client that comes back
        // from before the cut gets the replay from the oldest kept byte, a line start, and is told what it missed.
        let asked = from;
        let from = replay_start(from, sh.spool.base(), sh.spool.capped());
        let dropped = from - asked;
        if from < sh.spool.base() || from > sh.spool.end() {
            let msg = format!("offset {from} is not kept (kept {} to {})", sh.spool.base(), sh.spool.end());
            let _ = reply(&mut send, json!({ "v": proto::HANDSHAKE, "ok": false, "error": msg, "base": sh.spool.base(), "end": sh.spool.end() }));
            return;
        }
        let hello_ok = json!({
            "v": proto::HANDSHAKE, "ok": true, "base": sh.spool.base(), "end": sh.spool.end(),
            "pid": std::process::id(), "childPid": h.child_pid, "exited": sh.exited,
            "from": from, "dropped": dropped,
        });
        let marker = (dropped > 0).then(|| {
            format!(
                "\nlucid-holder: this turn's output passed the spool cap of {} MiB; its bytes {asked} to {from} were dropped, and the replay starts at {from}\n",
                sh.spool.cap() / (1024 * 1024)
            )
        });
        // LH-05: under the lock the client is only registered, as one that is behind from its offset. Its writer thread
        // sends the kept bytes from there, the stderr tail and the exit, then the queue: nothing is lost or reordered,
        // and a client that stops reading stalls only its own thread, never the agent's output, KILL or the orphan
        // timer.
        let behind = Some(Behind { from, err: sh.err_tail.len(), exit: sh.exited.is_some() });
        let gen = sh.next_gen;
        sh.next_gen += 1;
        let (tx, rx) = channel::<Vec<u8>>();
        let queued = Arc::new(AtomicUsize::new(0));
        let (writer, out, drained) = (h.clone(), conn.clone(), queued.clone());
        thread::spawn(move || {
            if write_client(&writer, gen, &out, &rx, &drained, hello_ok, marker).is_err() {
                out.cut.cut(); // its reader here lets go, and the client comes back
            }
        });
        sh.client = Some(Client { gen, tx, queued, behind, conn: conn.clone() }); // a previous client's queue closes, and with it its writer
        sh.detached_since = None;
        gen
    };
    let _ = conn.stream.set_recv_timeout(None);

    loop {
        let frame = match proto::read_frame(&mut recv) {
            Ok(Some(f)) => f,
            _ => break,
        };
        // LH-05: the kill switch works from any connection that passed the handshake, current or not.
        if frame.0 == KILL {
            shutdown(h);
        }
        let current = h.shared.lock().client.as_ref().map(|c| c.gen) == Some(gen);
        if !current {
            return; // replaced by a newer attach: this connection no longer speaks for the engine
        }
        match frame {
            (STDIN, bytes) => {
                if let Some(stdin) = h.stdin.lock().as_mut() {
                    let _ = stdin.write_all(&bytes).and_then(|_| stdin.flush());
                }
            }
            (CLOSE_STDIN, _) => {
                h.stdin.lock().take();
            }
            (TRIM, p) => {
                if let Some(to) = proto::u64_of(&p) {
                    let _ = h.shared.lock().spool.trim(to);
                }
            }
            (ORPHAN, p) => {
                if let Some(ms) = proto::u64_of(&p) {
                    h.shared.lock().orphan = Duration::from_millis(ms);
                }
            }
            (KILL, _) => shutdown(h),
            _ => break, // an unknown frame: a client speaking another protocol
        }
    }

    let done = {
        let mut sh = h.shared.lock();
        if sh.client.as_ref().map(|c| c.gen) == Some(gen) {
            sh.client = None;
            sh.detached_since = Some(Instant::now());
        }
        sh.exited.is_some() && sh.exit_seen_by == Some(gen)
    };
    if done {
        shutdown(h); // the agent is gone and its client has seen why
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const OURS: &str = "ffeeddccbbaa99887766554433221100";
    const THEIRS: &str = "00112233445566778899aabbccddeeff";

    /// The handshake over in-memory streams: what it returned, and every line it sent.
    fn shake(client: &str) -> (Option<u64>, Vec<Value>) {
        let mut recv = client.as_bytes();
        let mut sent = Vec::new();
        let from = handshake(TOKEN.as_bytes(), OURS, &mut recv, &mut sent);
        let text = String::from_utf8(sent).unwrap();
        assert!(!text.contains(TOKEN), "the token never crosses the endpoint");
        (from, text.lines().map(|l| serde_json::from_str(l).unwrap()).collect())
    }

    #[test]
    fn only_bytes_the_cap_dropped_move_a_replay_forward() {
        assert_eq!(replay_start(10, 40, 40), 40, "inside the capped range: from the oldest kept byte");
        assert_eq!(replay_start(40, 40, 40), 40);
        assert_eq!(replay_start(45, 40, 40), 45, "kept: as asked");
        // A client trim moved base past the cap's cut: an offset it trimmed stays refused, not silently moved.
        assert_eq!(replay_start(50, 60, 40), 50);
        assert_eq!(replay_start(5, 60, 0), 5, "the cap never cut: as asked");
    }

    #[test]
    fn the_holder_proves_itself_first_and_takes_the_offset_only_from_a_client_that_proved_itself() {
        let engine = proto::proof(TOKEN.as_bytes(), "engine", OURS);
        let (from, sent) = shake(&format!("{}\n{}\n", json!({ "v": 2, "nonce": THEIRS }), json!({ "v": 2, "proof": engine, "from": 7 })));
        assert_eq!(from, Some(7));
        assert_eq!(sent.len(), 1, "the hello is sent by the caller, after the handshake");
        assert_eq!(sent[0]["nonce"], OURS);
        assert_eq!(sent[0]["proof"], proto::proof(TOKEN.as_bytes(), "holder", THEIRS));
    }

    #[test]
    fn a_client_that_cannot_prove_the_token_is_refused_after_the_challenge() {
        // A replayed holder proof is not an engine proof.
        let reflected = proto::proof(TOKEN.as_bytes(), "holder", OURS);
        let (from, sent) = shake(&format!("{}\n{}\n", json!({ "v": 2, "nonce": THEIRS }), json!({ "v": 2, "proof": reflected, "from": 0 })));
        assert_eq!(from, None);
        assert_eq!((sent.len(), &sent[1]["ok"], &sent[1]["error"]), (2, &json!(false), &json!("refused")));
    }

    #[test]
    fn a_client_of_another_handshake_or_without_a_nonce_is_refused_at_once() {
        let (from, sent) = shake(&format!("{}\n", json!({ "v": 1, "token": TOKEN, "from": 0 })));
        assert_eq!(from, None);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["ok"], json!(false));
        assert!(sent[0]["error"].as_str().unwrap().contains("handshake v2"));
        let (from, sent) = shake(&format!("{}\n", json!({ "v": 2, "nonce": "short" })));
        assert_eq!((from, &sent[0]["error"]), (None, &json!("a nonce is required")));
    }
}
