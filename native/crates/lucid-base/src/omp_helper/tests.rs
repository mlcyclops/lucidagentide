// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::sync::{Arc, Mutex};

use super::*;
use crate::short_folder::ShortFolder;

const WAIT: Patience = Patience {
    looks: 20,
    limit: Duration::from_secs(60),
};
const LONG: Patience = Patience {
    looks: 2_000,
    limit: Duration::from_secs(60),
};

/// A token as omp makes one.
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A helper with a board of units, that serves one connection.
struct Fake {
    folder: ShortFolder,
    board: Arc<Mutex<Vec<Value>>>,
    /// The units it was asked to stop.
    stopped: Arc<Mutex<Vec<String>>>,
    /// How long it takes for an answer.
    slow: Arc<Mutex<Duration>>,
}

fn unit(id: &str, hold: &str, leases: u32) -> Value {
    json!({
        "id": id, "generation": format!("g-{id}"), "state": "ready", "leases": leases,
        "kind": "lsp", "policy": { "hold": hold, "idleMs": 300_000 },
    })
}

#[cfg(unix)]
fn listen(folder: &Path) -> impl FnOnce() -> Stream + Send + use<> {
    let at = endpoint(folder).expect("a name");
    let listener = std::os::unix::net::UnixListener::bind(at).expect("free");
    move || listener.accept().expect("a connection").0
}

#[cfg(windows)]
fn listen(folder: &Path) -> impl FnOnce() -> Stream + Send + use<> {
    use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
    use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
    use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW};
    let name = endpoint(folder).expect("a name");
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let (name, none) = (name.as_ptr(), std::ptr::null());
    // SAFETY: `name` ends with a NUL, and no attributes are given.
    let pipe = unsafe { CreateNamedPipeW(name, PIPE_ACCESS_DUPLEX, 0, 1, 65_536, 65_536, 0, none) };
    assert!(pipe.addr() != usize::MAX, "{}", io::Error::last_os_error());
    // SAFETY: the system just gave us this handle and nobody else owns it.
    let pipe = Stream::from(unsafe { OwnedHandle::from_raw_handle(pipe) });
    move || {
        // SAFETY: the pipe is open. A client that was faster is an error here and connected all the same.
        unsafe { ConnectNamedPipe(pipe.as_raw_handle(), std::ptr::null_mut()) };
        pipe
    }
}

impl Fake {
    fn new(board: Vec<Value>) -> Self {
        let folder = ShortFolder::new().expect("a folder");
        std::fs::write(folder.path().join("token"), format!("{TOKEN}\n")).expect("the token");
        let fake = Self {
            folder,
            board: Arc::new(Mutex::new(board)),
            stopped: Arc::default(),
            slow: Arc::default(),
        };
        let (board, stopped) = (Arc::clone(&fake.board), Arc::clone(&fake.stopped));
        let slow = Arc::clone(&fake.slow);
        let accept = listen(fake.folder.path());
        thread::spawn(move || serve(accept(), &board, &stopped, &slow));
        fake
    }

    fn leases(&self, id: &str, n: u32) {
        let mut board = self.board.lock().expect("the board");
        let unit = board.iter_mut().find(|u| u["id"] == id);
        unit.expect("on the board")["leases"] = json!(n);
    }

    fn hold(&self, id: &str, hold: &str) {
        let mut board = self.board.lock().expect("the board");
        let unit = board.iter_mut().find(|u| u["id"] == id);
        unit.expect("on the board")["policy"]["hold"] = json!(hold);
    }

    fn stopped(&self) -> Vec<String> {
        self.stopped.lock().expect("the list").clone()
    }

    fn look(&self) -> OmpHelpers {
        let seen = OmpHelpers::look(vec![self.folder.path().to_owned()]);
        assert_eq!(seen.0.len(), 1, "it answers");
        seen
    }
}

fn serve(
    stream: Stream,
    board: &Mutex<Vec<Value>>,
    stopped: &Mutex<Vec<String>>,
    slow: &Mutex<Duration>,
) {
    let mut link = Link {
        stream: BufReader::new(stream),
        asked: 0,
    };
    let hello = link.read().expect("a hello");
    assert_eq!((&hello["v"], &hello["token"]), (&json!(1), &json!(TOKEN)));
    link.write(&json!({ "v": 1, "daemon": { "pid": 1 }, "caps": {} }))
        .expect("sent");
    while let Ok(request) = link.read() {
        let wait = *slow.lock().expect("the time");
        thread::sleep(wait);
        let mut board = board.lock().expect("the board");
        // This one's user is away at every second look.
        for unit in board.iter_mut().filter(|u| u["id"] == "back-again") {
            unit["leases"] = json!(1 - unit["leases"].as_u64().expect("a number"));
        }
        let result = if request["op"] == "stop" {
            let id = request["unit"].as_str().expect("an id").to_owned();
            assert_eq!(request["generation"], format!("g-{id}"));
            board.retain(|u| u["id"] != *id);
            stopped.lock().expect("the list").push(id);
            json!({})
        } else {
            json!({ "units": *board })
        };
        let answer = json!({ "id": request["id"], "ok": true, "result": result });
        if link.write(&answer).is_err() {
            return;
        }
    }
}

#[test]
fn only_what_lost_its_last_user_in_the_close_is_stopped() {
    let board = vec![
        unit("ours", "leases", 2),
        unit("shared", "leases", 2),
        unit("back-again", "leases", 0),
        unit("idle-before", "leases", 0),
        unit("to-stay", "persist", 1),
        unit("service", "detached", 0),
    ];
    let fake = Fake::new(board);
    let seen = fake.look();
    fake.leases("ours", 0);
    fake.leases("shared", 1);
    fake.leases("to-stay", 0);
    let began = Instant::now();
    seen.settle(WAIT);
    let took = began.elapsed();
    assert!(took < Duration::from_secs(30), "{took:?} for somebody else");
    assert_eq!(fake.stopped(), ["ours"]);
}

#[test]
fn what_is_told_to_stay_during_the_close_stays() {
    let board = vec![
        unit("ours", "leases", 1),
        unit("kept", "leases", 1),
        unit("let-go", "leases", 1),
    ];
    let fake = Fake::new(board);
    let seen = fake.look();
    fake.hold("kept", "persist");
    fake.hold("let-go", "detached");
    for id in ["ours", "kept", "let-go"] {
        fake.leases(id, 0);
    }
    let began = Instant::now();
    seen.settle(LONG);
    let took = began.elapsed();
    assert_eq!(fake.stopped(), ["ours"]);
    assert!(took < Duration::from_secs(30), "{took:?} for what stays");
}

#[test]
fn a_user_that_leaves_late_is_waited_for_and_then_nothing_more() {
    let fake = Fake::new(vec![unit("ours", "leases", 1)]);
    let seen = fake.look();
    let began = Instant::now();
    thread::scope(|s| {
        s.spawn(|| {
            thread::sleep(Duration::from_millis(300));
            // Taken in the last moment, by the same agent.
            let new = unit("new", "leases", 1);
            fake.board.lock().expect("the board").push(new);
            thread::sleep(Duration::from_millis(300));
            fake.leases("ours", 0);
            thread::sleep(Duration::from_millis(300));
            fake.leases("new", 0);
        });
        seen.settle(LONG);
    });
    let took = began.elapsed();
    assert!(took < Duration::from_secs(30), "it ends when all is done");
    assert_eq!(fake.stopped(), ["ours", "new"]);
}

#[test]
fn a_slow_helper_gets_as_many_looks_as_a_quick_one() {
    let fake = Fake::new(vec![unit("ours", "leases", 1)]);
    let seen = fake.look();
    *fake.slow.lock().expect("the time") = Duration::from_millis(100);
    thread::scope(|s| {
        s.spawn(|| {
            thread::sleep(Duration::from_secs(1));
            fake.leases("ours", 0);
        });
        seen.settle(WAIT);
    });
    assert_eq!(fake.stopped(), ["ours"]);
}

#[test]
fn a_close_that_does_not_come_leaves_everything() {
    let fake = Fake::new(vec![unit("ours", "leases", 1)]);
    let seen = fake.look();
    fake.leases("ours", 0);
    drop(seen);
    thread::sleep(Duration::from_millis(200));
    assert_eq!(fake.stopped(), [""; 0]);
}

#[test]
fn nobody_there_or_nobody_answering_holds_up_no_close() {
    let short = ShortFolder::new().expect("a folder");
    let folder = short.path().join("daemon");
    let began = Instant::now();
    OmpHelpers::look(vec![folder.clone()]).settle(LONG);
    assert!(began.elapsed() < LOOK, "no helper, no wait");

    std::fs::create_dir_all(&folder).expect("a folder");
    std::fs::write(folder.join("token"), TOKEN).expect("the token");
    let accept = listen(&folder);
    let began = Instant::now();
    let seen = OmpHelpers::look(vec![folder]);
    let looked = began.elapsed();
    seen.settle(LONG);
    assert!(looked >= LOOK, "it was asked: {looked:?}");
    assert!(began.elapsed() < Duration::from_secs(20), "and given up");
    drop(accept);
}

/// omp's helper listens elsewhere when its folder's path is too long for a socket file.
#[cfg(unix)]
#[test]
fn a_folder_with_a_long_path_holds_up_no_close() {
    let short = ShortFolder::new().expect("a folder");
    let folder = short.path().join("d".repeat(SUN_PATH_MAX));
    std::fs::create_dir_all(&folder).expect("a folder");
    std::fs::write(folder.join("token"), TOKEN).expect("the token");
    let at = endpoint(&folder).expect("a name");
    assert!(at.len() < SUN_PATH_MAX, "{at}");
    let began = Instant::now();
    OmpHelpers::look(vec![folder]).settle(LONG);
    assert!(began.elapsed() < LOOK, "no helper, no wait");
}

/// The token is a regular file with 64 hexadecimal characters. Without one the helper is not connected to.
#[cfg(unix)]
#[test]
fn a_helper_is_asked_only_with_a_token_of_omps_form() {
    let short = ShortFolder::new().expect("a folder");
    let folder = short.path().to_owned();
    let listener = std::os::unix::net::UnixListener::bind(folder.join("daemon.sock"));
    let listener = listener.expect("free");
    listener.set_nonblocking(true).expect("it can be asked");
    let token = folder.join("token");
    let nobody_asks = |what: &str| {
        let began = Instant::now();
        let seen = OmpHelpers::look(vec![folder.clone()]);
        let took = began.elapsed();
        assert!(seen.0.is_empty(), "{what}");
        assert!(took < LOOK, "{what}: {took:?}");
        assert!(listener.accept().is_err(), "{what}");
        std::fs::remove_file(&token).expect("removed");
    };
    let words = "words ".repeat(20);
    for text in ["", &TOKEN[1..], &format!("{TOKEN}0"), &words, &words[..64]] {
        std::fs::write(&token, text).expect("written");
        nobody_asks(text);
    }
    std::fs::write(folder.join("other"), TOKEN).expect("written");
    for other in [folder.join("other"), "/dev/zero".into()] {
        std::os::unix::fs::symlink(&other, &token).expect("a link");
        nobody_asks(&other.display().to_string());
    }
    let made = std::process::Command::new("mkfifo").arg(&token).status();
    assert!(made.expect("mkfifo runs").success());
    nobody_asks("a pipe");
}

#[cfg(unix)]
#[test]
fn a_helper_belongs_to_the_same_user() {
    let folder = ShortFolder::new().expect("a folder");
    let at = endpoint(folder.path()).expect("a name");
    // Kept to the end: both connections wait in its queue, and a stand-in that serves one would be gone for the second.
    let _listener = std::os::unix::net::UnixListener::bind(&at).expect("free");
    let me = user();
    let other = connect(&at, me + 1).expect_err("another user's");
    assert_eq!(other.kind(), io::ErrorKind::PermissionDenied);
    connect(&at, me).expect("our own");
}

/// The agents have no orderly end on Windows yet.
#[cfg(windows)]
#[test]
fn no_helper_is_asked_on_windows() {
    let set = |_: &str| Some(OsString::from("somewhere"));
    assert_eq!(folders(set, Path::new("home")), Vec::<PathBuf>::new());
    assert_eq!(folders(|_| None, Path::new("home")), Vec::<PathBuf>::new());
}

#[cfg(unix)]
#[test]
fn the_folder_is_found_by_omps_rule() {
    let home = std::env::temp_dir().join(format!("omp-helper-home-{}", std::process::id()));
    let state = home.join("state");
    let find = |name: &str, value: &Path| {
        let get = |n: &str| (n == name).then(|| value.as_os_str().to_owned());
        folders(get, &home).swap_remove(0)
    };
    let below = |dir: PathBuf| dir.join("run").join("daemon");
    let usual = below(home.join(".omp"));
    assert_eq!(find("", Path::new("")), usual);
    assert_eq!(find("OMP_DAEMON_DIR", Path::new("")), usual);
    assert_eq!(find("OMP_DAEMON_DIR", &state), state);
    let pi = find("PI_CONFIG_DIR", Path::new(".pi"));
    assert_eq!(pi, below(home.join(".pi")));
    // Only a folder that is there counts.
    assert_eq!(find("XDG_STATE_HOME", &state), usual);
    std::fs::create_dir_all(state.join("omp")).expect("a folder");
    assert_eq!(find("XDG_STATE_HOME", &state), below(state.join("omp")));
    std::fs::remove_dir_all(home).expect("removed");
}

/// The same examples go through omp's own code in `desktop/omp_helper_endpoint.test.ts`.
#[test]
fn the_endpoint_is_the_one_omp_names() {
    let cases = include_str!("../../tests/fixtures/omp_endpoint.json");
    let cases: Value = serde_json::from_str(cases).expect("JSON");
    let text = |v: &Value| v.as_str().expect("text").to_owned();
    let each = |of: &str| cases[of].as_array().expect("a list").clone();
    for case in each("hash") {
        let hash = format!("{:016x}", xxh64(text(&case["text"]).as_bytes()));
        assert_eq!(hash, text(&case["hash"]), "{case}");
    }
    for case in each("win32") {
        assert_eq!(pipe_name(&text(&case["folder"])), text(&case["endpoint"]));
    }
    #[cfg(unix)]
    for case in each("unix") {
        let want = text(&case["endpoint"]).replace("<user>", "7");
        assert_eq!(socket_file(&text(&case["folder"]), 7), want);
    }
}
