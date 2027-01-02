// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! An owner and its senders in processes of their own, in Rust and in TypeScript (`peer.ts`, which uses the engine's
//! own `desktop/settings_store.ts`). The tests with TypeScript need `bun` and the packages of the repository
//! (`bun install` there and in `desktop/`), so they are ignored here and run in `.github/workflows/settings-path.yml`:
//! `cargo test -p lucid-settings --test two_languages -- --include-ignored`
#![expect(
    clippy::missing_assert_message,
    reason = "several tests share one function"
)]

mod common;

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use common::*;
use lucid_base::origin_guard::req_shape;
use lucid_settings::clock::{Clock, SystemClock};
use lucid_settings::owner::{MAX_BODY, Owner, ROUTE, Request, TOKEN_HEADER};
use lucid_settings::sender::{Delivery, Sender, Transport};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq)]
enum In {
    Rust,
    TypeScript,
}
use In::{Rust, TypeScript};

// ── the Rust process ──────────────────────────────────────────────────────────────────────────────────

/// The clock of the machine, moved by what a file says, so that a test can set it for every process at once.
struct Moved(SystemClock, PathBuf);

impl Clock for Moved {
    fn wall_ms(&self) -> i64 {
        let by = std::fs::read_to_string(&self.1).map_or(0, |text| text.parse().expect("a number"));
        self.0.wall_ms() + by
    }
    fn monotonic(&self) -> Duration {
        self.0.monotonic()
    }
    fn sleep(&self, time: Duration) {
        self.0.sleep(time);
    }
}

/// First line, headers, body.
type Http = (String, Vec<(String, String)>, Vec<u8>);

/// The head of an HTTP message up to the empty line, and its body.
fn read_http(stream: &mut BufReader<TcpStream>) -> std::io::Result<Http> {
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line)? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        match line.trim_end() {
            "" => break,
            line => lines.push(line.to_owned()),
        }
    }
    let headers: Vec<(String, String)> = lines[1..]
        .iter()
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.to_owned(), value.trim().to_owned()))
        .collect();
    let len = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"));
    let len: usize = len.map_or(0, |(_, len)| len.parse().expect("a length"));
    let mut body = vec![0; len.min(MAX_BODY + 1)];
    stream.read_exact(&mut body)?;
    Ok((lines.swap_remove(0), headers, body))
}

fn serve(owner: &Owner, port: u16, stream: TcpStream) -> std::io::Result<()> {
    let mut stream = BufReader::new(stream);
    let (first, headers, body) = read_http(&mut stream)?;
    let headers: Vec<(&str, &str)> = headers
        .iter()
        .map(|(n, v)| (n.as_str(), v.as_str()))
        .collect();
    if !first.starts_with(&format!("POST {ROUTE} ")) {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let answer = owner.handle(&Request {
        shape: &req_shape("POST", &headers),
        port,
        token: headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(TOKEN_HEADER))
            .map(|(_, v)| *v),
        body: &body,
    });
    let text = format!(
        "HTTP/1.1 {} -\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
        answer.status,
        answer.body.len(),
        answer.body
    );
    stream.get_mut().write_all(text.as_bytes())
}

struct Direct(SocketAddr);

impl Transport for Direct {
    fn send(&self, body: &str, timeout: Duration) -> Delivery {
        let until = Instant::now() + timeout;
        let Ok(mut stream) = TcpStream::connect_timeout(&self.0, timeout) else {
            return Delivery::NotReached;
        };
        let mut ask = || {
            let left = until
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1));
            stream.set_read_timeout(Some(left))?;
            stream.set_write_timeout(Some(left))?;
            let head = format!(
                "POST {ROUTE} HTTP/1.1\r\nhost: {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n{TOKEN_HEADER}: {TOKEN}\r\nconnection: close\r\n\r\n",
                self.0,
                body.len()
            );
            stream.write_all(head.as_bytes())?;
            stream.write_all(body.as_bytes())?;
            read_http(&mut BufReader::new(stream.try_clone()?))
        };
        match ask() {
            Ok((first, _, body)) => Delivery::Answer {
                status: first
                    .split(' ')
                    .nth(1)
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0),
                body,
            },
            Err(_) => Delivery::NoAnswer,
        }
    }
}

enum Part {
    Owner(Arc<Owner>),
    Sender(Sender),
}

impl Part {
    fn get(&self, key: &str) -> Option<Value> {
        let settings = match self {
            Self::Owner(owner) => owner.load(),
            Self::Sender(sender) => sender.load(),
        };
        settings.expect("loaded").values.get(key).cloned()
    }

    /// Sets a value that comes from the old one.
    fn set(&self, key: &str, value: impl Fn(Option<&Value>) -> Value) -> Result<(), String> {
        match self {
            Self::Owner(owner) => owner
                .update(|settings| {
                    let value = value(settings.values.get(key));
                    settings.values.insert(key.to_owned(), value);
                })
                .map_err(|e| e.to_string()),
            Self::Sender(sender) => {
                let mut settings = sender.load().map_err(|e| e.to_string())?;
                let value = value(settings.values.get(key));
                settings.values.insert(key.to_owned(), value);
                let saving = sender.save(settings).map_err(|e| e.to_string())?;
                saving.wait().map_err(|e| e.to_string())
            }
        }
    }
}

/// Not a test: the process that the tests below start.
#[test]
fn peer() {
    let Some(file) = std::env::var_os("PEER_RUST") else {
        return;
    };
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    let port: u16 = var("PEER_PORT").parse().expect("a port");
    let clock = Arc::new(Moved(SystemClock::default(), var("PEER_CLOCK").into()));
    let vault = MemoryVault::with(&[]);
    let me = if var("PEER") == "owner" {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).expect("the port");
        let port = listener.local_addr().expect("an address").port();
        let log = Lines::default().log();
        let owner = Owner::open(
            file,
            TOKEN,
            clock,
            vault,
            Box::new(Followed::default()),
            log,
        );
        let owner = Arc::new(owner.expect("an owner"));
        let answers = Arc::clone(&owner);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let owner = Arc::clone(&answers);
                std::thread::spawn(move || serve(&owner, port, stream));
            }
        });
        println!("@ {port}");
        Part::Owner(owner)
    } else {
        let transport = Box::new(Direct((Ipv4Addr::LOCALHOST, port).into()));
        let sender = Sender::open(
            file,
            clock,
            vault,
            transport,
            Box::new(|| {}),
            Lines::default().log(),
        );
        println!("@ ready");
        Part::Sender(sender.expect("a sender"))
    };
    for line in std::io::stdin().lines() {
        let line = line.expect("a command");
        let words: Vec<&str> = line.split(' ').collect();
        let n: u32 = words.last().and_then(|n| n.parse().ok()).expect("a number");
        let (mut i, mut again, mut error) = (0, 0, String::new());
        while i < n {
            let result = if words[0] == "write" {
                let key = format!("{}{i}", words[1]);
                let result = me.set(&key, |_| json!(i));
                assert_eq!(
                    me.get(&key),
                    result.is_ok().then(|| json!(i)),
                    "{key}: {result:?}"
                );
                result
            } else {
                me.set("list", |old| {
                    let mut list = old.and_then(Value::as_array).cloned().unwrap_or_default();
                    list.push(json!(format!("{}{i}", words[1])));
                    json!(list)
                })
            };
            match result {
                Ok(()) => i += 1,
                Err(why) => {
                    again += 1;
                    error = why;
                }
            }
            if words.contains(&"once") {
                break;
            }
        }
        println!("@ {again} {error}");
    }
}

// ── the tests ─────────────────────────────────────────────────────────────────────────────────────────

struct Peer {
    process: Child,
    input: ChildStdin,
    output: Receiver<String>,
}

impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Peer {
    /// `small_disk`: no file of this process can be larger than about two kilobytes.
    fn start(language: In, role: &str, scratch: &Scratch, port: u16, small_disk: Disk) -> Self {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let program: Vec<String> = match language {
            Rust => {
                let me = std::env::current_exe().expect("this program");
                [me.to_str().expect("text"), "--exact", "peer", "--nocapture"]
                    .map(str::to_owned)
                    .into()
            }
            TypeScript => {
                let script = here.join("tests/peer.ts");
                vec!["bun".to_owned(), script.to_str().expect("text").to_owned()]
            }
        };
        let mut command = if small_disk == Disk::Small {
            let mut sh = Command::new("bash");
            sh.args(["-c", "trap '' XFSZ; ulimit -f 2; exec \"$@\"", "bash"])
                .args(&program);
            sh
        } else {
            let mut command = Command::new(&program[0]);
            command.args(&program[1..]);
            command
        };
        command
            .env("LUCID_GUI_SETTINGS_FILE", scratch.file())
            .env("LUCID_ENGINE_VAULT_DIR", scratch.0.join("vault"))
            .env("PEER", role)
            .env("PEER_PORT", port.to_string())
            .env("PEER_TOKEN", TOKEN)
            .env("PEER_CLOCK", scratch.0.join("clock"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if language == Rust {
            command.env("PEER_RUST", scratch.file());
        }
        let mut process = command.spawn().expect("the process starts");
        let input = process.stdin.take().expect("its input");
        let lines = BufReader::new(process.stdout.take().expect("its output")).lines();
        let (to_test, output) = channel();
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                // The test runner of a Rust process writes lines too, and none of its own ends before ours.
                if let Some((_, line)) = line.split_once("@ ") {
                    let _ = to_test.send(line.to_owned());
                }
            }
        });
        Self {
            process,
            input,
            output,
        }
    }

    fn owner(language: In, scratch: &Scratch, port: u16, disk: Disk) -> (Self, u16) {
        let peer = Self::start(language, "owner", scratch, port, disk);
        let port = peer.hear().parse().expect("a port");
        (peer, port)
    }

    fn sender(language: In, scratch: &Scratch, port: u16) -> Self {
        let peer = Self::start(language, "sender", scratch, port, Disk::Large);
        assert_eq!(peer.hear(), "ready");
        peer
    }

    fn hear(&self) -> String {
        self.output
            .recv_timeout(Duration::from_secs(300))
            .expect("an answer")
    }

    fn say(&mut self, what: &str) {
        writeln!(self.input, "{what}").expect("the process listens");
    }

    /// How many changes were not saved at the first try, and the last reason.
    fn result(&self) -> (i32, String) {
        let answer = self.hear();
        let (again, error) = answer.split_once(' ').expect("two parts");
        (again.parse().expect("a number"), error.to_owned())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Disk {
    Large,
    Small,
}

/// The file, whole at every moment.
fn on_disk(scratch: &Scratch) -> Value {
    let read = || lucid_base::atomic_file::with_retry(|| std::fs::read_to_string(scratch.file()));
    // On Windows the name can be gone for a moment while a rename replaces the file.
    let mut text = read();
    for _ in 0..5 {
        if text.is_err() && cfg!(windows) {
            std::thread::sleep(Duration::from_millis(5));
            text = read();
        }
    }
    serde_json::from_str(&text.expect("the file")).expect("a whole file")
}

fn holds(settings: &Value, name: &str, n: u32) {
    for i in 0..n {
        assert_eq!(settings[format!("{name}{i}")], json!(i), "{name}{i}");
    }
}

fn a_thousand_changes_from_each_side(owner: In, sender: In) {
    let scratch = Scratch::new();
    scratch.put(r#"{"kept":"yes"}"#);
    let (mut owner, port) = Peer::owner(owner, &scratch, 0, Disk::Large);
    let mut sender = Peer::sender(sender, &scratch, port);
    owner.say("write own 1000");
    sender.say("write sent 1000");
    // On a loaded machine one of the thousand can outlast the sender's five seconds. It then says so and the process
    // tries again, which is right; a sender that does that often is not.
    let (again, error) = sender.result();
    assert!((0..=5).contains(&again), "{again}: {error}");
    assert_eq!(owner.result(), (0, String::new()));
    let settings = on_disk(&scratch);
    assert_eq!(settings.as_object().expect("an object").len(), 2001);
    assert_eq!(settings["kept"], "yes");
    holds(&settings, "own", 1000);
    holds(&settings, "sent", 1000);
    assert_eq!(scratch.others(), [""; 0]);
}

/// A sender may give up while the owner is away (its five seconds), and says so; it then tries again. What it was
/// told is always what the file holds: the process checks that itself after each change.
fn the_owner_is_killed_again_and_again(language: In, sender: In) {
    let scratch = Scratch::new();
    scratch.put(r#"{"kept":"yes"}"#);
    let (mut owner, port) = Peer::owner(language, &scratch, 0, Disk::Large);
    let mut sender = Peer::sender(sender, &scratch, port);
    sender.say("write sent 1000");
    let count = |scratch: &Scratch| on_disk(scratch).as_object().expect("an object").len();
    for kill in 0..8 {
        let from = count(&scratch);
        until("the changes go on", || count(&scratch) >= from + 50);
        // At another point of a write each time.
        std::thread::sleep(Duration::from_micros(700 * kill));
        owner.process.kill().expect("killed");
        owner.process.wait().expect("ended");
        assert_eq!(on_disk(&scratch)["kept"], "yes");
        owner = Peer::owner(language, &scratch, port, Disk::Large).0;
    }
    let (again, error) = sender.result();
    assert!(again >= 0, "{error}");
    holds(&on_disk(&scratch), "sent", 1000);
}

fn the_clock_of_the_machine_is_set(owner: In, sender: In) {
    let scratch = Scratch::new();
    let set = |by: i32| {
        std::fs::write(scratch.0.join("clock.new"), by.to_string()).expect("written");
        let done = lucid_base::atomic_file::with_retry(|| {
            std::fs::rename(scratch.0.join("clock.new"), scratch.0.join("clock"))
        });
        done.expect("the clock is set");
    };
    set(0);
    let (_owner, port) = Peer::owner(owner, &scratch, 0, Disk::Large);
    let mut sender = Peer::sender(sender, &scratch, port);
    sender.say("write sent 300");
    for by in [
        -3_600_000,
        0,
        3_600_000,
        -86_400_000,
        86_400_000,
        0,
        -1000,
        7000,
    ]
    .into_iter()
    .cycle()
    {
        if let Ok(answer) = sender.output.recv_timeout(Duration::from_millis(40)) {
            // As in the thousand changes above: a loaded machine may cost a try or two, a wrong clock would cost many.
            let (again, error) = answer.split_once(' ').expect("two parts");
            let again: i32 = again.parse().expect("a number");
            assert!((0..=5).contains(&again), "{again}: {error}");
            break;
        }
        set(by);
    }
    holds(&on_disk(&scratch), "sent", 300);
}

/// Every process adds entries of its own to the same list. None is lost: a change that builds on an old value is
/// refused. (With a number two sides could mean the same new value, and the protocol calls that done.)
fn the_same_setting_from_every_side(owner: In, senders: &[In]) {
    let scratch = Scratch::new();
    let (mut owner, port) = Peer::owner(owner, &scratch, 0, Disk::Large);
    let mut peers: Vec<Peer> = senders
        .iter()
        .map(|sender| Peer::sender(*sender, &scratch, port))
        .collect();
    for (i, peer) in peers.iter_mut().enumerate() {
        peer.say(&format!("add sender{i}: 200"));
    }
    owner.say("add owner: 200");
    let refused: i32 = peers.iter().map(|peer| peer.result().0).sum();
    owner.result();
    assert!(refused > 0, "they never met");
    let mut list: Vec<String> =
        serde_json::from_value(on_disk(&scratch)["list"].clone()).expect("a list");
    assert_eq!(list.len(), 200 * (senders.len() + 1));
    list.sort();
    list.dedup();
    assert_eq!(list.len(), 200 * (senders.len() + 1));
}

/// The file grows until there is no room. From then on every change fails, and says for certain that it did.
#[cfg(unix)]
fn the_disk_is_full(language: In, sender: In) {
    let scratch = Scratch::new();
    let room = "x".repeat(1900);
    scratch.put(&json!({"theme": room}).to_string());
    let (owner, port) = Peer::owner(language, &scratch, 0, Disk::Small);
    let mut sender = Peer::sender(sender, &scratch, port);
    sender.say("write a 1");
    assert_eq!(sender.result(), (0, String::new()));
    // A loaded owner can be too slow to answer before there is any lack of room: such a change may or may not be in
    // the file. A full disk has to be said for certain.
    let unconfirmed = lucid_settings::sender::NotSaved::Unconfirmed.to_string();
    let (mut saved, mut unsure) = (0, 0);
    loop {
        sender.say(&format!("write once{} once 1", saved + unsure));
        let (again, error) = sender.result();
        if again == 0 {
            saved += 1;
        } else if error == unconfirmed {
            unsure += 1;
            assert!(unsure <= 5, "a full disk is not said for certain");
        } else {
            break;
        }
        assert!(saved < 200, "the disk is never full");
    }
    let settings = on_disk(&scratch);
    assert_eq!(settings["theme"], json!(room));
    let kept = settings.as_object().expect("an object").len();
    assert!(
        (2 + saved..=2 + saved + unsure).contains(&kept),
        "{kept} {saved} {unsure}"
    );
    // The temporary files are gone, and with room again it goes on.
    assert_eq!(scratch.others(), [""; 0]);
    drop(owner);
    let _owner = Peer::owner(language, &scratch, port, Disk::Large);
    sender.say("write later 5");
    assert_eq!(sender.result(), (0, String::new()));
    holds(&on_disk(&scratch), "later", 5);
}

macro_rules! pairs {
    ($($(#[$attribute:meta])* $name:ident),* $(,)?) => {
        mod rust_owner_rust_sender { $($(#[$attribute])* #[test] fn $name() { super::$name(super::Rust, super::Rust); })* }
        mod rust_owner_typescript_sender { $($(#[$attribute])* #[test] #[ignore = "needs bun"] fn $name() { super::$name(super::Rust, super::TypeScript); })* }
        mod typescript_owner_rust_sender { $($(#[$attribute])* #[test] #[ignore = "needs bun"] fn $name() { super::$name(super::TypeScript, super::Rust); })* }
    };
}
pairs!(
    a_thousand_changes_from_each_side,
    the_owner_is_killed_again_and_again,
    the_clock_of_the_machine_is_set,
    #[cfg(unix)]
    the_disk_is_full,
);

#[test]
fn the_same_setting_from_every_side_in_rust() {
    the_same_setting_from_every_side(Rust, &[Rust, Rust]);
}

#[test]
#[ignore = "needs bun"]
fn the_same_setting_from_every_side_in_both_languages() {
    for owner in [Rust, TypeScript] {
        the_same_setting_from_every_side(owner, &[Rust, TypeScript]);
    }
}

/// Two LUCIDs that both write the file themselves, as two installed versions on one data folder do.
fn two_writers(a: In, b: In) {
    let scratch = Scratch::new();
    let (mut a, _) = Peer::owner(a, &scratch, 0, Disk::Large);
    let (mut b, _) = Peer::owner(b, &scratch, 0, Disk::Large);
    a.say("write a 300");
    b.say("write b 300");
    // As in the thousand changes: each saves again the moment the other lets go, and the lock has no queue, so on a
    // loaded machine a save can outlast its five seconds. It says so and the process tries again, which is right.
    for writer in [a, b] {
        let (again, error) = writer.result();
        assert!((0..=5).contains(&again), "{again}: {error}");
    }
    let settings = on_disk(&scratch);
    holds(&settings, "a", 300);
    holds(&settings, "b", 300);
}

#[test]
fn two_writers_in_rust() {
    two_writers(Rust, Rust);
}

#[test]
#[ignore = "needs bun"]
fn two_writers_in_both_languages() {
    two_writers(Rust, TypeScript);
}
