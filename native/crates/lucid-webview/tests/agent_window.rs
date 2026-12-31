// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent's window with a real web view and real pages. It needs `WebKitGTK` and a screen, so it is built only with
//! `--cfg lucid_webkitgtk` and runs by hand or in a job that has both:
//! `RUSTFLAGS="--cfg lucid_webkitgtk" xvfb-run cargo test -p lucid-webview --test agent_window -- --ignored`.
#![cfg(all(web_host, target_os = "linux"))]

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lucid_webview::agent::{AgentWindow, Do, Modifier, Mouse, Page, Said, Shot};
use lucid_webview::host::Host;
use lucid_webview::views::{Event, Source, View, Views};
use raw_window_handle::{HandleError, HasWindowHandle, WindowHandle};
use serde_json::{Value, json};

/// The agent's window is one of its own: LUCID's is not asked.
struct NoWindow;

impl HasWindowHandle for NoWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}

/// A web server with a few pages. `asked` counts what reached it.
struct Site {
    port: u16,
    asked: Arc<AtomicUsize>,
    paths: Arc<Mutex<Vec<String>>>,
}

const HOME: &str = r#"<!doctype html><title>Home</title>
<style>body{margin:0;background:#fff;height:4000px} *{box-sizing:border-box}
#b{position:absolute;left:100px;top:100px;width:200px;height:60px}
#t{position:absolute;left:100px;top:200px;width:400px;height:80px}
#r{position:absolute;left:100px;top:320px;width:400px}
#c{position:absolute;left:100px;top:380px;width:400px;height:100px;background:#cde}
#d{position:absolute;left:600px;top:100px;width:100px;height:60px;background:#fc8}
#e{position:absolute;left:800px;top:100px;width:200px;height:120px;background:#8cf}</style>
<button id=b>Go</button><textarea id=t></textarea><input id=r type=range min=0 max=100 value=0><div id=c></div>
<div id=d draggable=true>drag</div><div id=e></div>
<script>
const log = document.body.dataset;
log.clicks = log.menus = log.moves = log.keys = log.drop = "";
b.addEventListener("click", (e) => log.clicks += `${e.isTrusted}:${e.button}:${e.detail};`);
b.addEventListener("mouseenter", () => log.hover = "yes");
document.addEventListener("contextmenu", (e) => { log.menus += `${e.isTrusted};`; });
c.addEventListener("mousedown", (e) => log.moves += "d");
c.addEventListener("mousemove", (e) => { if (e.buttons === 1) log.moves += "m"; });
c.addEventListener("mouseup", (e) => log.moves += "u");
document.addEventListener("keydown", (e) => log.keys += `${e.ctrlKey ? "C+" : ""}${e.shiftKey ? "S+" : ""}${e.key};`);
d.addEventListener("dragstart", (e) => e.dataTransfer.setData("text/plain", "card"));
e.addEventListener("dragover", (e) => e.preventDefault());
e.addEventListener("drop", (e) => { e.preventDefault(); log.drop = e.dataTransfer.getData("text/plain"); });
// A hostile page: nothing of this may reach our scripts.
window.scrollBy = () => { log.stolen = "yes"; };
JSON.stringify = () => '"stolen"';
</script>"#;

fn page(path: &str, elsewhere: u16) -> (String, String) {
    let html = |s: String| ("200 OK\r\nContent-Type: text/html".to_owned(), s);
    let to = |url: String| (format!("302 Found\r\nLocation: {url}"), String::new());
    match path {
        "/" => html(HOME.to_owned()),
        "/form" => html(
            "<title>Form</title><form action=/next><input name=q autofocus style='position:absolute;left:10px;top:10px;width:300px;height:40px'></form>".to_owned(),
        ),
        "/next" => html("<title>Next</title>next".to_owned()),
        "/hop" => to("/next".to_owned()),
        "/js-hop" => html("<title>Hop</title><script>location.href = '/next'</script>".to_owned()),
        "/far-hop" => to(format!("http://127.0.0.1:{elsewhere}/taken")),
        "/reach" => html(format!(
            "<title>Reach</title><body><script>
            const at = 'http://127.0.0.1:{elsewhere}/';
            const tries = [fetch(at + 'fetch', {{mode: 'no-cors'}}).then(() => 'got', () => 'no'),
              fetch('http://localhost:{elsewhere}/name', {{mode: 'no-cors'}}).then(() => 'got', () => 'no'),
              new Promise((r) => {{ const i = new Image(); i.onload = i.onerror = r; i.src = at + 'img'; }}),
              new Promise((r) => {{ const s = new WebSocket(at.replace('http', 'ws') + 'ws'); s.onerror = s.onopen = r; }})];
            const f = document.createElement('iframe'); f.src = at + 'frame'; document.body.append(f);
            Promise.all(tries).then((t) => document.body.dataset.done = t.slice(0, 2).join());
            </script>"
        )),
        "/open" => html(
            "<title>Open</title><a style='position:absolute;left:0;top:0;width:200px;height:200px;background:#eee' target=_blank href=/next>new window</a>"
                .to_owned(),
        ),
        "/file" => (
            "200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=lucid-agent-test.bin"
                .to_owned(),
            "data".to_owned(),
        ),
        "/ask" => html(
            "<title>Ask</title><body><script>
            const say = (k, v) => document.body.dataset[k] = v;
            navigator.geolocation.getCurrentPosition(() => say('place', 'given'), (e) => say('place', 'refused'));
            (navigator.mediaDevices ? navigator.mediaDevices.getUserMedia({audio: true}) : Promise.reject())
              .then(() => say('mic', 'given'), () => say('mic', 'refused'));
            say('bridge', [typeof window.ipc, typeof window.lucid, typeof globalThis.__lucidJev].join());
            </script>"
                .to_owned(),
        ),
        _ => html("other".to_owned()),
    }
}

fn site(elsewhere: u16) -> Site {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("address").port();
    let (asked, paths) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::<Mutex<Vec<String>>>::default(),
    );
    let (count, list) = (Arc::clone(&asked), Arc::clone(&paths));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (count, list) = (Arc::clone(&count), Arc::clone(&list));
            std::thread::spawn(move || answer(stream, elsewhere, &count, &list));
        }
    });
    Site { port, asked, paths }
}

fn answer(mut stream: TcpStream, elsewhere: u16, count: &AtomicUsize, list: &Mutex<Vec<String>>) {
    let mut buf = [0; 8192];
    let Ok(n) = stream.read(&mut buf) else { return };
    let text = String::from_utf8_lossy(&buf[..n]).into_owned();
    let Some(path) = text.split(' ').nth(1).map(str::to_owned) else {
        return;
    };
    if path == "/favicon.ico" {
        return;
    }
    count.fetch_add(1, Ordering::SeqCst);
    list.lock().expect("list").push(path.clone());
    let (head, body) = page(&path, elsewhere);
    let _ = write!(
        stream,
        "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

struct Rig {
    host: Host,
    view: View,
    n: u64,
    page: Page,
    closed: bool,
}

impl Rig {
    fn open(engine: u16, store: &std::path::Path) -> Self {
        let views = Views::default();
        let host = Host::new(views.clone(), Arc::new(|| ())).expect("a web view");
        let view = views.open(Source::Agent(AgentWindow {
            engine_port: engine,
            store: store.to_owned(),
        }));
        Self {
            host,
            view,
            n: 0,
            page: Page::default(),
            closed: false,
        }
    }

    /// One turn of the app's window thread.
    fn turn(&mut self) -> Vec<(u64, Result<Value, String>)> {
        self.host.run(&NoWindow);
        std::thread::sleep(Duration::from_millis(5));
        let mut done = Vec::new();
        for event in self.view.events() {
            match event {
                Event::Message(m) => match Said::from_message(m).expect("a message of ours") {
                    Said::Done(d) => {
                        self.page = d.page;
                        done.push((d.n, d.result));
                    }
                    Said::Page(p) => self.page = p,
                    other => panic!("{other:?}"),
                },
                Event::Closed => self.closed = true,
                other => panic!("{other:?}"),
            }
        }
        done
    }

    #[expect(
        clippy::panic_in_result_fn,
        reason = "the error is the window's answer; no answer fails the test"
    )]
    fn ask(&mut self, what: Do) -> Result<Value, String> {
        self.n += 1;
        let label = format!("{what:?}");
        self.view.ask(self.n, what);
        let until = Instant::now() + Duration::from_secs(20);
        while Instant::now() < until {
            for (n, result) in self.turn() {
                if n == self.n {
                    return result;
                }
            }
        }
        panic!("no answer to {label}, page {:?}", self.page);
    }

    fn load(&mut self, url: &str) -> Result<Value, String> {
        self.ask(Do::Load(url.to_owned()))
    }

    fn js(&mut self, js: &str) -> Value {
        self.ask(Do::Script(js.to_owned())).expect("a script")
    }

    /// What the page noted under `key`, once it is not empty.
    fn noted(&mut self, key: &str) -> String {
        let js = format!("document.body?.dataset.{key} ?? ''");
        for _ in 0..200 {
            if let Some(v) = self.js(&js).as_str().filter(|v| !v.is_empty()) {
                return v.to_owned();
            }
        }
        panic!("the page never noted {key}");
    }

    /// Input reaches the page a moment after it was given.
    fn becomes(&mut self, js: &str, want: &Value) {
        let mut last = Value::Null;
        for _ in 0..200 {
            last = self.js(js);
            if last == *want {
                return;
            }
        }
        panic!("{js} is {last}, not {want}");
    }

    fn wait(&mut self, what: &str, until: impl Fn(&Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !until(self) {
            assert!(Instant::now() < end, "never: {what}, page {:?}", self.page);
            self.turn();
        }
    }

    fn mouse(&mut self, what: Mouse, x: f64, y: f64) {
        self.ask(Do::Mouse(what, x, y)).expect("the mouse");
    }

    fn click(&mut self, x: f64, y: f64) {
        self.mouse(Mouse::Move, x, y);
        self.mouse(Mouse::LeftDown, x, y);
        self.mouse(Mouse::LeftUp, x, y);
    }

    fn drag(&mut self, from: (f64, f64), to: (f64, f64)) {
        self.mouse(Mouse::Move, from.0, from.1);
        self.mouse(Mouse::LeftDown, from.0, from.1);
        for i in 1..=10 {
            let part = f64::from(i) / 10.0;
            let at = |a: f64, b: f64| a + (b - a) * part;
            self.mouse(Mouse::Drag, at(from.0, to.0), at(from.1, to.1));
            std::thread::sleep(Duration::from_millis(16));
        }
        // As the app does it: a drop needs the target's answer to the last move.
        for _ in 0..3 {
            self.mouse(Mouse::Drag, to.0, to.1);
            std::thread::sleep(Duration::from_millis(50));
        }
        self.mouse(Mouse::LeftUp, to.0, to.1);
    }
}

/// Asks the window of this name to close, as its X does.
fn press_x(name: &str) {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask};
    let (x, screen) = x11rb::connect(None).expect("the screen");
    let atom = |name: &[u8]| {
        let asked = x.intern_atom(false, name).expect("asked");
        asked.reply().expect("an atom").atom
    };
    let (protocols, delete) = (atom(b"WM_PROTOCOLS"), atom(b"WM_DELETE_WINDOW"));
    let mut windows = vec![x.setup().roots[screen].root];
    while let Some(window) = windows.pop() {
        let title = x.get_property(false, window, AtomEnum::WM_NAME, AtomEnum::ANY, 0, 1000);
        let title = title.expect("asked").reply().map(|r| r.value);
        if title.is_ok_and(|t| t == name.as_bytes()) {
            let event = ClientMessageEvent::new(32, window, protocols, [delete, 0, 0, 0, 0]);
            x.send_event(false, window, EventMask::NO_EVENT, event)
                .expect("sent");
            x.flush().expect("sent");
            return;
        }
        let inside = x.query_tree(window).expect("asked").reply();
        windows.extend(inside.map(|r| r.children).unwrap_or_default());
    }
    panic!("no window named {name}");
}

/// GTK lives on one thread, so all of it is one test.
#[test]
#[ignore = "needs WebKitGTK and a screen"]
#[expect(clippy::too_many_lines, reason = "one window goes through all of it")]
fn the_agents_window() {
    let store = std::env::temp_dir().join(format!("lucid-agent-window-{}", std::process::id()));
    let engine = site(0);
    let web = site(engine.port);
    let at = |path: &str| format!("http://127.0.0.1:{}{path}", web.port);
    let mut rig = Rig::open(engine.port, &store);

    // Open, and what the tools read of it.
    rig.load(&at("/")).expect("the page loads");
    rig.wait("title", |r| r.page.title == "Home");
    assert_eq!(rig.page.url, at("/"));
    let size = rig.ask(Do::Size).expect("a size");
    assert!(size[0].as_f64() >= Some(1100.0), "{size}");

    // A picture, no wider than asked, with the page in it.
    let shot = rig.ask(Do::Shot(1100)).expect("a picture");
    let shot: Shot = serde_json::from_value(shot).expect("a shot");
    assert_eq!(shot.width, 1100);
    assert!(shot.png.starts_with("iVBOR"), "PNG");
    if let Some(to) = std::env::var_os("LUCID_TEST_SHOT") {
        std::fs::write(to, &shot.png).expect("saved");
    }

    // The mouse, as a user's.
    rig.click(200.0, 130.0);
    assert_eq!(rig.noted("clicks"), "true:0:1;");
    assert_eq!(rig.noted("hover"), "yes");
    rig.mouse(Mouse::RightDown, 200.0, 130.0);
    rig.mouse(Mouse::RightUp, 200.0, 130.0);
    assert_eq!(rig.noted("menus"), "true;");
    rig.drag((150.0, 430.0), (450.0, 430.0));
    rig.becomes("document.body.dataset.moves.endsWith('u')", &json!(true));
    let moves = rig.noted("moves");
    assert!(moves.starts_with('d') && moves.ends_with('u'), "{moves}");
    assert!(moves.matches('m').count() >= 5, "{moves}");
    rig.drag((108.0, 330.0), (400.0, 330.0));
    rig.becomes("document.getElementById('r').value > 50", &json!(true));

    // The keyboard.
    rig.click(200.0, 240.0);
    let text = "aB7/ \u{fc}\u{20ac}\u{1f600}\nend";
    rig.ask(Do::Text(text.to_owned())).expect("typed");
    let value = "document.getElementById('t').value";
    rig.becomes(value, &json!(text));
    // A long text is there at once, its lines included, and in the order it was given.
    let long = "0123456789\n".repeat(180);
    rig.ask(Do::Text(format!("{long}end"))).expect("typed");
    assert_eq!(rig.js(value), json!(format!("{text}{long}end")));
    rig.ask(Do::Key("a".into(), vec![Modifier::Control]))
        .expect("select all");
    rig.ask(Do::Text("new".to_owned())).expect("typed");
    rig.becomes(value, &json!("new"));
    rig.ask(Do::Fill("filled \u{1f600}".to_owned()))
        .expect("filled");
    rig.becomes(value, &json!("filled \u{1f600}"));
    rig.js("void (document.body.dataset.keys = '')");
    for (key, held) in [
        ("Escape", vec![]),
        ("F5", vec![]),
        ("PageDown", vec![]),
        ("Tab", vec![Modifier::Shift]),
    ] {
        rig.ask(Do::Key(key.into(), held)).expect(key);
    }
    let keys = "document.body.dataset.keys";
    rig.becomes(keys, &json!("Escape;F5;PageDown;S+Tab;"));

    // Our scripts live in a world of their own.
    rig.js("void window.scrollBy(0, 500)");
    assert!(rig.js("scrollY").as_f64() > Some(0.0));
    assert_eq!(rig.js("document.body.dataset.stolen ?? ''"), json!(""));
    assert_eq!(
        rig.js("new Promise((r) => setTimeout(() => r({a: 1}), 50))"),
        json!({"a": 1})
    );
    assert!(rig.ask(Do::Script("nothing.here".into())).is_err());
    // What one of them keeps, the next one finds, and the page does not.
    rig.js("void (globalThis.kept = {n: 7})");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(rig.js("globalThis.kept?.n ?? 0"), json!(7));

    // Drag and drop between elements.
    rig.js("void window.scrollTo(0, 0)");
    for n in 0..5 {
        rig.js("void (document.body.dataset.drop = '')");
        rig.drag((650.0, 130.0), (900.0, 160.0));
        rig.becomes("document.body.dataset.drop", &json!("card"));
        assert!(!rig.closed, "drag {n}");
    }
    // The window still answers to the mouse after it.
    rig.js("void (document.body.dataset.clicks = '')");
    std::thread::sleep(Duration::from_millis(600));
    rig.click(200.0, 130.0);
    assert!(rig.noted("clicks").starts_with("true:0:"), "after a drag");

    // Redirects: its own go on, one to the engine does not.
    rig.load(&at("/hop")).expect("a redirect");
    assert_eq!(rig.page.url, at("/next"));
    rig.load(&at("/js-hop")).expect("a redirect by the page");
    rig.wait("the second page", |r| r.page.url == at("/next"));
    // A place on the page that is there already.
    rig.load(&at("/")).expect("loads");
    rig.load(&at("/#below")).expect("a place on the same page");
    assert_eq!(rig.page.url, at("/#below"));
    let far = rig.load(&at("/far-hop")).expect_err("the engine");
    assert!(far.contains("LUCID stopped a redirect"), "{far}");

    // No request of a page reaches the engine, whatever it uses.
    rig.load(&at("/reach")).expect("loads");
    assert_eq!(rig.noted("done"), "no,no");
    assert_eq!(
        engine.asked.load(Ordering::SeqCst),
        0,
        "{:?}",
        engine.paths.lock()
    );
    assert_eq!(
        rig.load(&format!("http://127.0.0.1:{}/", engine.port)),
        Err("LUCID's own address is not opened".to_owned())
    );

    // A page that goes elsewhere by itself: a picture of it comes all the same, and the next load is answered by its own
    // page and not by the end of that one.
    for wait in 0..12 {
        rig.load(&at("/form")).expect("loads");
        rig.click(100.0, 30.0);
        rig.ask(Do::Text("red\n".to_owned())).expect("typed");
        std::thread::sleep(Duration::from_millis(wait * 5));
        if wait % 2 == 0 {
            rig.ask(Do::Shot(1100)).expect("a picture");
        }
        rig.load(&at("/open")).expect("loads");
        assert_eq!(rig.page.url, at("/open"), "after {} ms", wait * 5);
    }

    // A new window opens in this one.
    rig.load(&at("/open")).expect("loads");
    rig.click(100.0, 100.0);
    rig.wait("the link", |r| r.page.url == at("/next"));

    // Nothing is saved, nothing is granted.
    let file = rig.load(&at("/file")).expect_err("a download");
    assert!(file.contains("saves no files"), "{file}");
    let downloads = std::env::home_dir().expect("home").join("Downloads");
    assert!(!downloads.join("lucid-agent-test.bin").exists(), "saved");
    rig.load(&at("/ask")).expect("loads");
    assert_eq!(rig.noted("bridge"), "undefined,undefined,undefined");
    assert_eq!(rig.noted("place"), "refused");
    assert_eq!(rig.noted("mic"), "refused");

    // What cannot be loaded says so.
    let gone = rig
        .load("http://no-such-host.invalid/")
        .expect_err("no host");
    assert!(!gone.is_empty(), "a reason");
    rig.load(&at("/next")).expect("and the window still works");

    for _ in 0..5 {
        rig.turn();
    }
    // The user's X. The window says whose page it shows.
    press_x(&format!(
        "LUCID agent browser: http://127.0.0.1:{}",
        web.port
    ));
    rig.wait("the end", |r| r.closed);
    drop(rig);
    let _ = std::fs::remove_dir_all(store);
}
