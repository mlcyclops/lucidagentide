// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent's window with a real web view and real pages, on Linux, Windows and macOS.
//!
//! ```text
//! cargo test -p lucid-webview --test agent_window -- --ignored                       Windows, macOS
//! RUSTFLAGS="--cfg lucid_webkitgtk" xvfb-run cargo test -p lucid-webview --test agent_window -- --ignored
//! ```
//!
//! It needs a web view and a desktop session, so without `--ignored` it does nothing and `cargo test --workspace` stays
//! quick. It is a program of its own (`harness = false`), because `AppKit` needs the main thread; it reads libtest's
//! arguments, and each step is named as it starts and as it passes, so a run nobody watches says where it stopped.
#![expect(clippy::print_stdout, reason = "a test program talks to its caller")]

use std::process::ExitCode;

const NAME: &str = "the_agents_window";

fn main() -> ExitCode {
    let (mut run, mut list, mut terse, mut exact) = (false, false, false, false);
    let (mut filters, mut skips) = (Vec::new(), Vec::new());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--ignored" | "--include-ignored" => run = true,
            "--list" => list = true,
            "--exact" => exact = true,
            "--format" => terse = args.next().is_some_and(|f| f == "terse"),
            "--format=terse" => terse = true,
            "--skip" => skips.extend(args.next()),
            // Their values are no filters.
            "--test-threads" | "--color" | "--logfile" | "--shuffle-seed" | "-Z" => {
                args.next();
            }
            // `--nocapture` and the like: nothing is captured here.
            option if option.starts_with('-') => {}
            _ => filters.push(arg),
        }
    }
    let is = |filter: &String| {
        if exact {
            NAME == filter
        } else {
            NAME.contains(filter.as_str())
        }
    };
    let chosen = (filters.is_empty() || filters.iter().any(is)) && !skips.iter().any(is);
    if list {
        if chosen {
            println!("{NAME}: test");
        }
        if !terse {
            println!("\n{} tests, 0 benchmarks", u8::from(chosen));
        }
        return ExitCode::SUCCESS;
    }
    let count = u8::from(chosen);
    println!(
        "\nrunning {count} test{}",
        if count == 1 { "" } else { "s" }
    );
    let (passed, ignored) = match (chosen, run && cfg!(web_host)) {
        (false, _) => (0, 0),
        (true, false) => (0, skipped()),
        (true, true) => (the_agents_window(), 0),
    };
    let failed = count - passed - ignored;
    let word = if failed == 0 { "ok" } else { "FAILED" };
    println!("\ntest result: {word}. {passed} passed; {failed} failed; {ignored} ignored\n");
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(101)
    }
}

/// Says why it did not run, and counts it.
fn skipped() -> u8 {
    println!("test {NAME} ... ignored, needs a web view and a desktop session");
    1
}

/// 1 when it passed. Only a build with a web view asks.
fn the_agents_window() -> u8 {
    #[cfg(web_host)]
    let passed = std::panic::catch_unwind(window::all_of_it).is_ok();
    #[cfg(not(web_host))]
    let passed = false;
    println!("test {NAME} ... {}", if passed { "ok" } else { "FAILED" });
    u8::from(passed)
}

#[cfg(web_host)]
mod window {
    #![expect(
        clippy::missing_assert_message,
        reason = "a run that stops names its step and shows the page"
    )]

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

    /// How long one answer, or one thing a page should note, may take.
    const PATIENCE: Duration = Duration::from_secs(20);
    /// The key that selects all, with its modifier.
    const SELECT_ALL: Modifier = if cfg!(target_os = "macos") {
        Modifier::Meta
    } else {
        Modifier::Control
    };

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

    /// A small target near the right edge of a page that has a scroll bar.
    const FAR: &str = r#"<!doctype html><title>Far</title>
<style>body{margin:0;background:#fff;height:3000px}
#f{position:absolute;right:20px;top:1800px;width:12px;height:12px;background:#f0f}</style><div id=f></div>
<script>f.addEventListener("click", () => document.body.dataset.far = "hit");</script>"#;

    const POPUPS: &str = r#"<!doctype html><title>Popups</title>
<style>button{position:absolute;left:100px;width:200px;height:40px}</style>
<button style=top:50px onclick="window.open('about:blank')">blank</button>
<button style=top:110px onclick="window.open('data:text/html,x')">data</button>
<button style=top:170px onclick="window.open()">empty</button>
<script>document.addEventListener("click", () => document.body.dataset.n = +(document.body.dataset.n ?? 0) + 1, true);</script>"#;

    const PICK: &str = r#"<!doctype html><title>Pick</title>
<style>input,textarea,button{position:absolute;left:100px;width:300px;height:40px}</style>
<input type=file id=f style=top:50px><textarea id=t style=top:150px></textarea>
<button style=top:250px onclick="const i = document.createElement('input'); i.type = 'file'; i.click()">choose</button>"#;

    const PRINT: &str = r#"<!doctype html><title>Print</title>
<button style="position:absolute;left:100px;top:50px;width:200px;height:40px"
 onclick="window.print(); document.body.dataset.printed = 'yes'">print</button>"#;

    /// Asks the engine's port in every way a page can, and notes what came of it.
    fn reach(engine: u16) -> String {
        format!(
            r#"<title>Reach</title><body><script>
const at = "http://127.0.0.1:{engine}/";
const settled = (p) => p.then(() => "got", () => "no");
const image = (src) => new Promise((r) => {{
  const i = new Image(); i.onload = () => r("got"); i.onerror = () => r("no"); i.src = src; }});
const socket = new Promise((r) => {{
  const s = new WebSocket(at.replace("http", "ws") + "ws"); s.onopen = () => r("got"); s.onerror = () => r("no"); }});
const f = document.createElement("iframe"); f.src = at + "frame"; document.body.append(f);
Promise.all([
  settled(fetch(at + "fetch", {{mode: "no-cors"}})),
  settled(fetch("http://localhost:{engine}/name", {{mode: "no-cors"}})),
  image(at + "img"),
  socket,
  image("/to-engine?image"),
  settled(fetch("/to-engine?fetch", {{mode: "no-cors"}})),
]).then((t) => document.body.dataset.done = t.join());
const none = new Promise((r) => setTimeout(() => r("none: the worker did not answer"), 8000));
const worker = !navigator.serviceWorker ? Promise.resolve("none: the view has no service workers")
  : navigator.serviceWorker.register("/worker.js").then(() => navigator.serviceWorker.ready).then((reg) =>
      new Promise((r) => {{ navigator.serviceWorker.onmessage = (e) => r(e.data); reg.active.postMessage("go"); }}))
    .catch((e) => "none: " + e);
Promise.race([worker, none]).then((v) => document.body.dataset.worker = v);
</script>"#
        )
    }

    fn page(path: &str, elsewhere: u16) -> (String, String) {
        let html = |s: &str| ("200 OK\r\nContent-Type: text/html".to_owned(), s.to_owned());
        let to = |url: String| (format!("302 Found\r\nLocation: {url}"), String::new());
        match path.split('?').next().unwrap_or(path) {
            "/" => html(HOME),
            "/far" => html(FAR),
            "/popups" => html(POPUPS),
            "/pick" => html(PICK),
            "/print" => html(PRINT),
            "/reach" => html(&reach(elsewhere)),
            "/worker.js" => (
                "200 OK\r\nContent-Type: text/javascript".to_owned(),
                format!(
                    "onmessage = async (e) => {{ let r = 'got'; \
                     try {{ await fetch('http://127.0.0.1:{elsewhere}/worker', {{mode: 'no-cors'}}); }} \
                     catch {{ r = 'no'; }} e.source.postMessage(r); }};"
                ),
            ),
            "/to-engine" => to(format!("http://127.0.0.1:{elsewhere}/redirected")),
            "/auth" => (
                "401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"test\"\r\nContent-Type: text/html".to_owned(),
                "<title>Auth</title>needs a sign-in".to_owned(),
            ),
            "/form" => html(
                "<title>Form</title><form action=/next><input name=q autofocus style='position:absolute;left:10px;top:10px;width:300px;height:40px'></form>",
            ),
            "/choose" => html(
                "<title>Choose</title><select style='position:absolute;left:100px;top:50px;width:300px;height:40px'><option>one<option>two</select>",
            ),
            "/quiet" => html(
                "<title>Quiet</title><body><script>document.addEventListener('keydown', (e) => document.body.dataset.keys = (document.body.dataset.keys ?? '') + e.key + ';')</script>",
            ),
            "/next" => html("<title>Next</title>next"),
            "/app" => html("<title>App</title><body>app"),
            "/closes" => html(
                "<title>Closes</title><button style='position:absolute;left:100px;top:50px;width:200px;height:40px' onclick='setTimeout(() => window.close(), 300)'>close</button>",
            ),
            "/hop" => to("/next".to_owned()),
            "/js-hop" => html("<title>Hop</title><script>location.href = '/next'</script>"),
            "/far-hop" => to(format!("http://127.0.0.1:{elsewhere}/taken")),
            "/open" => html(
                "<title>Open</title><a style='position:absolute;left:0;top:0;width:200px;height:200px;background:#eee' target=_blank href=/next>new window</a>",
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
                </script>",
            ),
            _ => html("other"),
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

    fn answer(
        mut stream: TcpStream,
        elsewhere: u16,
        count: &AtomicUsize,
        list: &Mutex<Vec<String>>,
    ) {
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
        /// The step under way.
        at: &'static str,
    }

    /// A run that stops says where.
    impl Drop for Rig {
        fn drop(&mut self) {
            if std::thread::panicking() {
                println!("stopped in step \"{}\", page {:?}", self.at, self.page);
            }
        }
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
                at: "open",
            }
        }

        fn step(&mut self, name: &'static str, what: impl FnOnce(&mut Self)) {
            self.at = name;
            println!("step: {name}");
            what(self);
            println!("passed: {name}");
        }

        /// One turn of the app's window thread.
        fn turn(&mut self) -> Vec<(u64, Result<Value, String>)> {
            self.host.run(&NoWindow);
            desk::pump();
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

        /// Turns for a while, for what a page should not do.
        fn idle(&mut self, time: Duration) {
            let end = Instant::now() + time;
            while Instant::now() < end {
                self.turn();
            }
        }

        #[expect(
            clippy::panic_in_result_fn,
            reason = "the error is the window's answer; no answer fails the test"
        )]
        fn ask(&mut self, what: Do) -> Result<Value, String> {
            self.n += 1;
            let label = format!("{what:?}");
            self.view.ask(self.n, what);
            let until = Instant::now() + PATIENCE;
            while Instant::now() < until {
                for (n, result) in self.turn() {
                    if n == self.n {
                        return result;
                    }
                }
            }
            panic!("no answer to {label}");
        }

        fn load(&mut self, url: &str) -> Result<Value, String> {
            self.ask(Do::Load(url.to_owned()))
        }

        fn js(&mut self, js: &str) -> Value {
            self.ask(Do::Script(js.to_owned())).expect("a script")
        }

        /// What the page noted under `key`, once it is not empty.
        fn noted(&mut self, key: &str) -> String {
            let js = format!("String(document.body?.dataset.{key} ?? '')");
            let until = Instant::now() + PATIENCE;
            while Instant::now() < until {
                if let Some(v) = self.js(&js).as_str().filter(|v| !v.is_empty()) {
                    return v.to_owned();
                }
            }
            panic!("the page never noted {key}");
        }

        /// Input reaches the page a moment after it was given.
        fn becomes(&mut self, js: &str, want: &Value) {
            let until = Instant::now() + PATIENCE;
            let mut last = Value::Null;
            while Instant::now() < until {
                last = self.js(js);
                if last == *want {
                    return;
                }
            }
            panic!("{js} is {last}, not {want}");
        }

        fn wait(&mut self, what: &str, until: impl Fn(&Self) -> bool) {
            let end = Instant::now() + PATIENCE;
            while !until(self) {
                assert!(Instant::now() < end, "never: {what}");
                self.turn();
            }
        }

        fn key(&mut self, key: &str, held: &[Modifier]) {
            self.ask(Do::Key(key.to_owned(), held.to_vec()))
                .expect("a key");
        }

        fn text(&mut self, text: &str) {
            self.ask(Do::Text(text.to_owned())).expect("typed");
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

        fn shot(&mut self) -> Shot {
            let shot = self.ask(Do::Shot(1100)).expect("a picture");
            serde_json::from_value(shot).expect("a shot")
        }

        fn size(&mut self) -> (f64, f64) {
            let size = self.ask(Do::Size).expect("a size");
            (
                size[0].as_f64().expect("a width"),
                size[1].as_f64().expect("a height"),
            )
        }
    }

    fn skip(name: &str, why: &str) {
        println!("skipped: {name}: {why}");
    }

    /// One window goes through all of it.
    pub(super) fn all_of_it() {
        desk::start();
        let store = std::env::temp_dir().join(format!("lucid-agent-window-{}", std::process::id()));
        let engine = site(0);
        let web = site(engine.port);
        let at = |path: &str| format!("http://127.0.0.1:{}{path}", web.port);
        let mut rig = Rig::open(engine.port, &store);
        let unreached = || {
            assert_eq!(
                engine.asked.load(Ordering::SeqCst),
                0,
                "the engine was asked: {:?}",
                engine.paths.lock()
            );
        };

        look_and_touch(&mut rig, &at);
        aim(&mut rig, &at);
        keyboard(&mut rig, &at);
        scripts(&mut rig);
        drag_and_drop(&mut rig);
        addresses(&mut rig, &at);

        rig.step("no request of a page reaches the engine", |rig| {
            rig.load(&at("/reach")).expect("loads");
            assert_eq!(rig.noted("done"), "no,no,no,no,no,no");
            let worker = rig.noted("worker");
            match worker.strip_prefix("none: ") {
                // WebKitGTK has them, so there it has to be tried.
                Some(why) if !cfg!(target_os = "linux") => skip("a service worker's request", why),
                _ => assert_eq!(worker, "no", "a service worker's request"),
            }
            rig.idle(Duration::from_millis(500));
            unreached();
            assert_eq!(
                rig.load(&format!("http://127.0.0.1:{}/", engine.port)),
                Err("LUCID's own address is not opened".to_owned())
            );
        });

        outside_the_page(&mut rig, &at);
        for_one_system(&mut rig, &at);

        rig.step("the user's X", |rig| {
            rig.load(&at("/next")).expect("loads");
            rig.idle(Duration::from_millis(100));
            // The window says whose page it shows.
            desk::press_x(&format!(
                "LUCID agent browser: http://127.0.0.1:{}",
                web.port
            ));
            rig.wait("the end", |r| r.closed);
        });
        drop(rig);
        let mut rig = Rig::open(engine.port, &store);
        rig.step("a page closes its window", |rig| {
            rig.load(&at("/closes")).expect("loads");
            rig.click(200.0, 70.0);
            rig.wait("the end", |r| r.closed);
        });
        unreached();
        drop(rig);
        let _ = std::fs::remove_dir_all(store);
    }

    fn look_and_touch(rig: &mut Rig, at: &dyn Fn(&str) -> String) {
        rig.step("a page loads", |rig| {
            rig.load(&at("/")).expect("the page loads");
            rig.wait("title", |r| r.page.title == "Home");
            assert_eq!(rig.page.url, at("/"));
            assert!(rig.size().0 >= 1100.0, "{:?}", rig.size());
        });
        rig.step("a picture, no wider than asked", |rig| {
            let shot = rig.shot();
            assert_eq!(shot.width, 1100);
            assert!(shot.png.starts_with("iVBOR"), "PNG");
            if let Some(to) = std::env::var_os("LUCID_TEST_SHOT") {
                std::fs::write(to, &shot.png).expect("saved");
            }
        });
        rig.step("the mouse, as a user's", |rig| {
            rig.click(200.0, 130.0);
            assert_eq!(rig.noted("clicks"), "true:0:1;");
            assert_eq!(rig.noted("hover"), "yes");
            rig.mouse(Mouse::RightDown, 200.0, 130.0);
            rig.mouse(Mouse::RightUp, 200.0, 130.0);
            assert_eq!(rig.noted("menus"), "true;");
        });
        rig.step("a canvas and a slider are dragged", |rig| {
            rig.drag((150.0, 430.0), (450.0, 430.0));
            rig.becomes("document.body.dataset.moves.endsWith('u')", &json!(true));
            let moves = rig.noted("moves");
            assert!(moves.starts_with('d') && moves.ends_with('u'), "{moves}");
            assert!(moves.matches('m').count() >= 5, "{moves}");
            rig.drag((108.0, 330.0), (400.0, 330.0));
            rig.becomes("document.getElementById('r').value > 50", &json!(true));
        });
    }

    /// The app aims in the pixels of its picture: `Hands::point` in `lucid-app/src/agent_browser.rs`.
    fn aim(rig: &mut Rig, at: &dyn Fn(&str) -> String) {
        rig.step("a click aimed in the picture, far right, with a scroll bar", |rig| {
            rig.load(&at("/far")).expect("loads");
            rig.js("void window.scrollTo(0, 1500)");
            rig.idle(Duration::from_millis(300));
            let shot = rig.shot();
            // The middle of the pure colour in the picture, read by the page's own engine.
            let found = rig.js(&format!(
                r#"(async () => {{
  const i = new Image(); i.src = "data:image/png;base64,{}"; await i.decode();
  const c = document.createElement("canvas"); c.width = i.width; c.height = i.height;
  const cx = c.getContext("2d"); cx.drawImage(i, 0, 0);
  const d = cx.getImageData(0, 0, c.width, c.height).data;
  let x = 0, y = 0, n = 0;
  for (let p = 0; p < d.length; p += 4) {{
    if (d[p] > 200 && d[p + 1] < 100 && d[p + 2] > 200) {{ x += (p / 4) % c.width; y += Math.floor(p / 4 / c.width); n++; }}
  }}
  return n ? [x / n + 0.5, y / n + 0.5] : null;
}})()"#,
                shot.png
            ));
            let (x, y) = (found[0].as_f64(), found[1].as_f64());
            let (x, y) = x.zip(y).expect("the target is in the picture");
            let ratio = rig.size().0 / f64::from(shot.width);
            rig.click((x * ratio).round(), (y * ratio).round());
            assert_eq!(rig.noted("far"), "hit");
        });
    }

    fn keyboard(rig: &mut Rig, at: &dyn Fn(&str) -> String) {
        const VALUE: &str = "document.getElementById('t').value";
        let text = "aB7/ \u{fc}\u{20ac}\u{1f600}\nend";
        rig.step("typing", |rig| {
            rig.load(&at("/")).expect("loads");
            rig.click(200.0, 240.0);
            rig.text(text);
            rig.becomes(VALUE, &json!(text));
        });
        rig.step("a long text", |rig| {
            let long = "0123456789\n".repeat(180);
            rig.text(&format!("{long}end"));
            // On Linux it goes in as one, and is there with the answer.
            if cfg!(target_os = "linux") {
                assert_eq!(rig.js(VALUE), json!(format!("{text}{long}end")));
            } else {
                rig.becomes(VALUE, &json!(format!("{text}{long}end")));
            }
        });
        rig.step("select all, then typing replaces all", |rig| {
            rig.key("a", &[SELECT_ALL]);
            rig.text("new");
            rig.becomes(VALUE, &json!("new"));
        });
        rig.step("a field is filled", |rig| {
            rig.ask(Do::Fill("filled \u{1f600}".to_owned()))
                .expect("filled");
            rig.becomes(VALUE, &json!("filled \u{1f600}"));
        });
        rig.step("named keys", |rig| {
            rig.js("void (document.body.dataset.keys = '')");
            rig.key("Escape", &[]);
            rig.key("F5", &[]);
            rig.key("PageDown", &[]);
            rig.key("Tab", &[Modifier::Shift]);
            rig.becomes(
                "document.body.dataset.keys",
                &json!("Escape;F5;PageDown;S+Tab;"),
            );
        });
    }

    fn scripts(rig: &mut Rig) {
        rig.step("our scripts live in a world of their own", |rig| {
            rig.js("void window.scrollBy(0, 500)");
            assert!(rig.js("scrollY").as_f64() > Some(0.0));
            assert_eq!(rig.js("document.body.dataset.stolen ?? ''"), json!(""));
            assert_eq!(
                rig.js("new Promise((r) => setTimeout(() => r({a: 1}), 50))"),
                json!({"a": 1})
            );
            assert!(rig.ask(Do::Script("nothing.here".into())).is_err());
        });
        rig.step("what one script keeps, the next one finds", |rig| {
            rig.js("void (globalThis.kept = {n: 7})");
            rig.idle(Duration::from_millis(300));
            assert_eq!(rig.js("globalThis.kept?.n ?? 0"), json!(7));
        });
    }

    fn drag_and_drop(rig: &mut Rig) {
        rig.js("void window.scrollTo(0, 0)");
        if cfg!(target_os = "macos") {
            skip("drag and drop between elements", "it is not done on macOS");
            rig.step(
                "a drag of something draggable is answered with why",
                |rig| {
                    rig.mouse(Mouse::LeftDown, 650.0, 130.0);
                    let why = rig
                        .ask(Do::Mouse(Mouse::Drag, 900.0, 160.0))
                        .expect_err("not dragged");
                    assert!(why.contains("drag and drop is not done"), "{why}");
                    rig.mouse(Mouse::LeftUp, 650.0, 130.0);
                },
            );
        } else {
            rig.step("drag and drop between elements", |rig| {
                for n in 0..5 {
                    rig.js("void (document.body.dataset.drop = '')");
                    rig.drag((650.0, 130.0), (900.0, 160.0));
                    rig.becomes("document.body.dataset.drop", &json!("card"));
                    assert!(!rig.closed, "drag {n}");
                }
            });
        }
        rig.step("the mouse still works after it", |rig| {
            rig.js("void (document.body.dataset.clicks = '')");
            rig.idle(Duration::from_millis(600));
            rig.click(200.0, 130.0);
            assert!(rig.noted("clicks").starts_with("true:0:"), "after a drag");
        });
    }

    fn addresses(rig: &mut Rig, at: &dyn Fn(&str) -> String) {
        rig.step("the page's own redirects go on", |rig| {
            rig.load(&at("/hop")).expect("a redirect");
            assert_eq!(rig.page.url, at("/next"));
            rig.load(&at("/js-hop")).expect("a redirect by the page");
            rig.wait("the second page", |r| r.page.url == at("/next"));
        });
        rig.step("a place on the page that is shown, twice", |rig| {
            rig.load(&at("/")).expect("loads");
            for _ in 0..2 {
                let asked = Instant::now();
                rig.load(&at("/#place")).expect("a place on the same page");
                assert!(
                    asked.elapsed() < Duration::from_secs(2),
                    "{:?}",
                    asked.elapsed()
                );
                assert_eq!(rig.page.url, at("/#place"));
            }
        });
        // As an app of one page does it: no load, and another address.
        rig.step("a place on a page that moved on by itself", |rig| {
            rig.load(&at("/app#/inbox")).expect("loads");
            rig.js("void history.pushState(null, '', '#/sent')");
            rig.idle(Duration::from_millis(200));
            let asked = Instant::now();
            rig.load(&at("/app#/inbox")).expect("back to the place");
            let took = asked.elapsed();
            assert!(took < Duration::from_secs(2), "{took:?}");
            assert_eq!(rig.js("location.hash"), json!("#/inbox"));
            rig.js("void history.pushState(null, '', '/elsewhere')");
            rig.wait("its new address", |r| r.page.url == at("/elsewhere"));
            // The same page as before by its address, but another one now: it is loaded.
            rig.js("void (document.body.dataset.old = 'yes')");
            rig.load(&at("/app#/inbox")).expect("loads");
            assert_eq!(rig.page.url, at("/app#/inbox"));
            assert_eq!(rig.js("document.body.dataset.old ?? ''"), json!(""));
        });
        rig.step("a redirect to the engine is stopped", |rig| {
            let far = rig.load(&at("/far-hop")).expect_err("the engine");
            assert!(far.contains("LUCID stopped a redirect"), "{far}");
        });
        // A page that goes elsewhere by itself: a picture of it comes all the same, and the next load is answered by its
        // own page and not by the end of that one.
        rig.step("a load while the page goes elsewhere", |rig| {
            for wait in 0..12 {
                rig.load(&at("/form")).expect("loads");
                rig.click(100.0, 30.0);
                rig.text("red\n");
                std::thread::sleep(Duration::from_millis(wait * 5));
                if wait % 2 == 0 {
                    rig.shot();
                }
                rig.load(&at("/open")).expect("loads");
                assert_eq!(rig.page.url, at("/open"), "after {} ms", wait * 5);
            }
        });
        rig.step("a new window opens in this one", |rig| {
            rig.load(&at("/open")).expect("loads");
            rig.click(100.0, 100.0);
            rig.wait("the link", |r| r.page.url == at("/next"));
        });
    }

    /// What would leave the page: windows, files, dialogs, permissions.
    fn outside_the_page(rig: &mut Rig, at: &dyn Fn(&str) -> String) {
        rig.step(
            "an empty window or a document of its own is not opened",
            |rig| {
                rig.load(&at("/popups")).expect("loads");
                for y in [70.0, 130.0, 190.0] {
                    rig.click(200.0, y);
                }
                rig.becomes("document.body.dataset.n", &json!("3"));
                rig.idle(Duration::from_millis(500));
                assert_eq!(rig.page.url, at("/popups"));
                assert_eq!(rig.page.stopped, None);
            },
        );
        rig.step("a file field gets no file", |rig| {
            rig.load(&at("/pick")).expect("loads");
            rig.mouse(Mouse::Move, 200.0, 70.0);
            let pressed = rig.ask(Do::Mouse(Mouse::LeftDown, 200.0, 70.0));
            if cfg!(target_os = "macos") {
                let why = pressed.expect_err("not pressed");
                assert!(why.contains("uploads no files"), "{why}");
            } else {
                pressed.expect("pressed");
                rig.mouse(Mouse::LeftUp, 200.0, 70.0);
                rig.wait("told of the chooser", |r| {
                    r.page.stopped.as_deref() == Some("a file chooser")
                });
            }
            rig.idle(Duration::from_millis(500));
            assert_eq!(
                rig.js("document.getElementById('f').files.length"),
                json!(0)
            );
            rig.click(200.0, 170.0);
            rig.text("after");
            rig.becomes("document.getElementById('t').value", &json!("after"));
        });
        rig.step(
            "a file chooser the page opens by script is canceled",
            |rig| {
                rig.load(&at("/next")).expect("loads");
                rig.load(&at("/pick")).expect("loads");
                rig.click(200.0, 270.0);
                rig.wait("told of the chooser", |r| {
                    r.page.stopped.as_deref() == Some("a file chooser")
                });
                rig.click(200.0, 170.0);
                rig.text("after");
                rig.becomes("document.getElementById('t').value", &json!("after"));
            },
        );
        rig.step("window.print() returns", |rig| {
            rig.load(&at("/print")).expect("loads");
            rig.click(200.0, 70.0);
            assert_eq!(rig.noted("printed"), "yes");
        });
        rig.step(
            "a page that wants a sign-in loads without a dialog",
            |rig| {
                rig.load(&at("/auth")).expect("loads");
                rig.load(&at("/next")).expect("and the window still works");
            },
        );
        rig.step("nothing is saved", |rig| {
            let file = rig.load(&at("/file")).expect_err("a download");
            assert!(file.contains("saves no files"), "{file}");
            let downloads = std::env::home_dir().expect("home").join("Downloads");
            assert!(!downloads.join("lucid-agent-test.bin").exists(), "saved");
        });
        rig.step("nothing is granted", |rig| {
            rig.load(&at("/ask")).expect("loads");
            assert_eq!(rig.noted("bridge"), "undefined,undefined,undefined");
            assert_eq!(rig.noted("place"), "refused");
            assert_eq!(rig.noted("mic"), "refused");
        });
        rig.step("what cannot be loaded says so", |rig| {
            let gone = rig
                .load("http://no-such-host.invalid/")
                .expect_err("no host");
            assert!(!gone.is_empty(), "a reason");
            rig.load(&at("/next")).expect("and the window still works");
        });
    }

    #[cfg(not(target_os = "macos"))]
    fn for_one_system(_: &mut Rig, _: &dyn Fn(&str) -> String) {
        skip(
            "a select is not opened",
            "macOS only: elsewhere its list is part of the window",
        );
        skip("keys the page ignores stay in its window", "macOS only");
    }

    #[cfg(target_os = "macos")]
    fn for_one_system(rig: &mut Rig, at: &dyn Fn(&str) -> String) {
        rig.step("a select is not opened", |rig| {
            rig.load(&at("/choose")).expect("loads");
            let why = rig
                .ask(Do::Mouse(Mouse::LeftDown, 200.0, 70.0))
                .expect_err("not pressed");
            assert!(why.contains("browser_run"), "{why}");
            rig.js("void document.querySelector('select').focus()");
            for key in ["Down", "Space"] {
                let why = rig
                    .ask(Do::Key(key.to_owned(), Vec::new()))
                    .expect_err("not pressed");
                assert!(why.contains("browser_run"), "{why}");
            }
        });
        // `WebKit` gives a key the page does not take to the app again. It must not reach the window the user types in.
        rig.step("keys the page ignores stay in its window", |rig| {
            rig.load(&at("/quiet")).expect("loads");
            let other = desk::Other::open();
            rig.idle(Duration::from_millis(500));
            assert!(other.is_key(), "the other window has the keyboard");
            rig.key("Return", &[]);
            rig.text("xyz");
            rig.key("Return", &[]);
            rig.becomes(
                "document.body.dataset.keys ?? ''",
                &json!("Enter;x;y;z;Enter;"),
            );
            rig.idle(Duration::from_millis(500));
            assert!(other.is_key(), "the other window still has the keyboard");
            assert_eq!(other.text(), "");
        });
    }

    /// The system's part of the test: its message loop and its X.
    #[cfg(target_os = "linux")]
    mod desk {
        use x11rb::connection::Connection as _;
        use x11rb::protocol::xproto::{
            AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask,
        };

        /// GTK starts with the window, and `Host::run` pumps it.
        pub(super) fn start() {}

        pub(super) fn pump() {}

        /// Asks the window of this name to close, as its X does.
        pub(super) fn press_x(name: &str) {
            let (x, screen) = x11rb::connect(None).expect("the screen");
            let atom = |name: &[u8]| {
                let asked = x.intern_atom(false, name).expect("asked");
                asked.reply().expect("an atom").atom
            };
            let (protocols, delete) = (atom(b"WM_PROTOCOLS"), atom(b"WM_DELETE_WINDOW"));
            let mut windows = vec![x.setup().roots[screen].root];
            while let Some(window) = windows.pop() {
                let title =
                    x.get_property(false, window, AtomEnum::WM_NAME, AtomEnum::ANY, 0, 1000);
                let title = title.expect("asked").reply().map(|r| r.value);
                if title.is_ok_and(|t| t == name.as_bytes()) {
                    let event =
                        ClientMessageEvent::new(32, window, protocols, [delete, 0, 0, 0, 0]);
                    x.send_event(false, window, EventMask::NO_EVENT, event)
                        .expect("sent");
                    // A round trip: the server may drop what a client sent just before it left.
                    x.get_input_focus().expect("asked").reply().expect("there");
                    return;
                }
                let inside = x.query_tree(window).expect("asked").reply();
                windows.extend(inside.map(|r| r.children).unwrap_or_default());
            }
            panic!("no window named {name}");
        }
    }

    #[cfg(windows)]
    mod desk {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, FindWindowW, MSG, PM_REMOVE, PeekMessageW, PostMessageW,
            TranslateMessage, WM_CLOSE,
        };
        use windows::core::{HSTRING, PCWSTR};

        /// As the app is: each screen's own scale.
        pub(super) fn start() {
            // SAFETY: before the first window. It fails when the program's manifest has said it.
            let _ = unsafe {
                SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
            };
        }

        /// The message loop of the thread that made the window.
        pub(super) fn pump() {
            let mut message = MSG::default();
            // SAFETY: a message of ours to fill.
            while unsafe { PeekMessageW(&raw mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                // SAFETY: the message just taken.
                let _ = unsafe { TranslateMessage(&raw const message) };
                // SAFETY: as above.
                unsafe { DispatchMessageW(&raw const message) };
            }
        }

        pub(super) fn press_x(name: &str) {
            // SAFETY: the string lives during the call.
            let window = unsafe { FindWindowW(PCWSTR::null(), &HSTRING::from(name)) }
                .expect("the window of this name");
            // SAFETY: a message to a window of this program.
            unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) }.expect("sent");
        }
    }

    #[cfg(target_os = "macos")]
    mod desk {
        use objc2::rc::Retained;
        use objc2::{MainThreadMarker, MainThreadOnly as _};
        use objc2_app_kit::{
            NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEventMask,
            NSTextField, NSWindow, NSWindowStyleMask,
        };
        use objc2_foundation::{
            NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSSize, NSString, ns_string,
        };

        fn app() -> (MainThreadMarker, Retained<NSApplication>) {
            let mtm = MainThreadMarker::new().expect("the main thread");
            (mtm, NSApplication::sharedApplication(mtm))
        }

        pub(super) fn start() {
            let (_, app) = app();
            app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
            app.finishLaunching();
        }

        /// The app's own loop, for a moment.
        pub(super) fn pump() {
            let (_, app) = app();
            let until = NSDate::dateWithTimeIntervalSinceNow(0.005);
            // SAFETY: a constant of Foundation's.
            let mode = unsafe { NSDefaultRunLoopMode };
            while let Some(event) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                Some(&until),
                mode,
                true,
            ) {
                app.sendEvent(&event);
            }
        }

        pub(super) fn press_x(name: &str) {
            let (_, app) = app();
            let window = app
                .windows()
                .iter()
                .find(|w| w.title().to_string() == name)
                .expect("the window of this name");
            window.performClose(None);
        }

        /// A window of the test's own that has the keyboard, with a text field, as LUCID's message box.
        pub(super) struct Other {
            window: Retained<NSWindow>,
            field: Retained<NSTextField>,
        }

        impl Other {
            pub(super) fn open() -> Self {
                let (mtm, app) = app();
                let frame = NSRect::new(NSPoint::new(20.0, 20.0), NSSize::new(300.0, 80.0));
                // SAFETY: the designated initializer, on the main thread.
                let window = unsafe {
                    NSWindow::initWithContentRect_styleMask_backing_defer(
                        NSWindow::alloc(mtm),
                        frame,
                        NSWindowStyleMask::Titled,
                        NSBackingStoreType::Buffered,
                        false,
                    )
                };
                // SAFETY: we hold it, so closing it must not release it.
                unsafe { window.setReleasedWhenClosed(false) };
                window.setTitle(&NSString::from_str("the user types here"));
                let field = NSTextField::textFieldWithString(ns_string!(""), mtm);
                field.setFrame(NSRect::new(
                    NSPoint::new(10.0, 10.0),
                    NSSize::new(280.0, 30.0),
                ));
                window.contentView().expect("a view").addSubview(&field);
                #[expect(deprecated, reason = "macOS 13 has no `activate`")]
                app.activateIgnoringOtherApps(true);
                window.makeKeyAndOrderFront(None);
                window.makeFirstResponder(Some(&field));
                Self { window, field }
            }

            pub(super) fn is_key(&self) -> bool {
                self.window.isKeyWindow()
            }

            pub(super) fn text(&self) -> String {
                self.field.stringValue().to_string()
            }
        }

        impl Drop for Other {
            fn drop(&mut self) {
                self.window.close();
            }
        }
    }
}
