// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The app under test on its desktop: starting and closing it, and finding, pressing and filling
//! what the user sees.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::desk::{BACKSPACE, CTRL, Desk, ENTER, ESCAPE, Node, Place, Res, SCREEN, text};
use crate::model::Model;
use crate::procs;

/// How often the screen is read while waiting for something.
const LOOK_EVERY: Duration = Duration::from_millis(30);

/// `secs` on this computer: `LUCID_SMOKE_SLOW=3` gives every wait three times as long, for a slow one.
/// A wait ends as soon as what it waits for is there, so a fast computer loses nothing.
pub(crate) fn patient(secs: u64) -> Duration {
    static SLOW: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let slow = SLOW.get_or_init(|| {
        let set = std::env::var("LUCID_SMOKE_SLOW").ok();
        set.and_then(|s| s.parse().ok())
            .map_or(1, |n: u64| n.clamp(1, 10))
    });
    Duration::from_secs(secs * slow)
}

/// One start of the app, as measured.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Start {
    /// To the first drawn window.
    pub(crate) window: Duration,
    /// To the message box.
    pub(crate) ready: Option<Duration>,
}

/// The running app.
#[derive(Debug)]
pub(crate) struct App {
    child: Child,
    began: Instant,
}

/// Everything a step works with.
pub(crate) struct World {
    pub(crate) desk: Desk,
    pub(crate) model: Model,
    /// The app's program.
    program: PathBuf,
    /// The package's `resources`; `None` for an app built from a checkout.
    package: Option<PathBuf>,
    /// Home, project and records of this run.
    pub(crate) dir: PathBuf,
    /// A folder with a short path, for what holds sockets: their paths may have about 100 characters.
    short: PathBuf,
    pub(crate) mark: String,
    port: u16,
    pub(crate) app: Option<App>,
    pub(crate) starts: Vec<Start>,
    /// Fields that did not keep what was typed the first time.
    pub(crate) lost: std::cell::RefCell<Vec<String>>,
}

/// Has a button with exactly this name.
pub(crate) fn button(nodes: &[Node], name: &str) -> bool {
    nodes.iter().any(|n| n.is_button() && n.name == name)
}

/// Something on the screen holds `words`.
pub(crate) fn says(nodes: &[Node], words: &str) -> bool {
    nodes.iter().any(|n| n.name.contains(words))
}

/// The programs planted at the front of the PATH.
const PLANTED: [&str; 5] = ["bun", "omp", "python3", "python", "node"];

/// The two models the steps choose, and the one omp takes by itself for a new agent. Named one by one: a changed address alone is not taken for models omp
/// knows itself.
const MODELS: &str = "providers:
  xai:
    baseUrl: ADDRESS
    api: openai-completions
    apiKey: XAI_API_KEY
    models:
      - { id: grok-4.3, name: Grok 4.3, contextWindow: 200000, maxTokens: 8000 }
      - { id: grok-4.5, name: Grok 4.5, contextWindow: 200000, maxTokens: 8000 }
      - { id: grok-4.6, name: Grok 4.6, contextWindow: 200000, maxTokens: 8000 }
";

/// The recorder of requests. omp and its helpers inherit the option that loads it, so it is where they
/// can read it; they do nothing with it.
const RECORDER: &str = ".omp/agent/core-smoke-record.js";

/// The user's own command, as LUCID keeps it in the project.
const GREET: &str = r#"{"name":"greet","description":"Greets","body":"Please greet the gardener named $ARGS","mode":"send","spec_version":1,"created_at":1,"updated_at":1}"#;

impl World {
    pub(crate) fn new(
        desk: Desk,
        model: Model,
        program: PathBuf,
        dir: PathBuf,
        short: PathBuf,
    ) -> Res<Self> {
        let package = program
            .parent()
            .and_then(|d| d.join("resources").canonicalize().ok())
            .filter(|d| d.join("repo").is_dir());
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let repo = package.is_none().then_some(checkout.as_path());
        for d in ["home/.omp/agent", "home/projects/garden/.omp/commands"] {
            fs::create_dir_all(dir.join(d)).map_err(text("the run's folder"))?;
        }
        // xAI's address leads to the offline provider; everything else is omp's own.
        let models = MODELS.replace("ADDRESS", &model.url);
        fs::write(dir.join("home/.omp/agent/models.yml"), models).map_err(text("models.yml"))?;
        fs::write(dir.join("home").join(RECORDER), include_str!("record.js"))
            .map_err(text("the recorder"))?;
        fs::write(dir.join("home/projects/garden/README.md"), "# Garden\n")
            .and_then(|()| {
                fs::write(
                    dir.join("home/projects/garden/.omp/commands/greet.json"),
                    GREET,
                )
            })
            .map_err(text("the project"))?;
        // As the installer of bun leaves it: a file of its own, not a link.
        if repo.is_some() {
            let bun = on_path("bun").ok_or("bun is not on the PATH")?;
            let to = dir.join("home/.bun/bin");
            fs::create_dir_all(&to)
                .and_then(|()| fs::copy(bun, to.join("bun")))
                .map_err(text("bun"))?;
        }
        if let Some(repo) = repo {
            // The pinned omp, installed for the user: `bun add -g` without the network.
            let to = dir.join("home/.bun/install/global");
            fs::create_dir_all(&to).map_err(text("omp"))?;
            let copied = Command::new("cp")
                .args(["-a", "--reflink=auto"])
                .arg(repo.join("node_modules"))
                .arg(&to)
                .status()
                .map_err(text("omp"))?;
            if !copied.success() {
                return Err("omp could not be copied; did you run `bun install`?".to_owned());
            }
        }
        if package.is_some() {
            // The scripts end at once and leave their mark in the home folder.
            let decoys = dir.join("decoys");
            fs::create_dir_all(&decoys).map_err(text("the planted programs"))?;
            for name in PLANTED {
                let mark = dir.join("home").join(format!("planted-{name}-ran"));
                let to = decoys.join(name);
                fs::write(
                    &to,
                    format!("#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n", mark.display()),
                )
                .and_then(|()| {
                    use std::os::unix::fs::PermissionsExt as _;
                    fs::set_permissions(&to, fs::Permissions::from_mode(0o755))
                })
                .map_err(text("the planted programs"))?;
            }
        }
        let port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .and_then(|l| l.local_addr())
            .map_err(text("a free port"))?
            .port();
        Ok(Self {
            desk,
            model,
            program,
            package,
            mark: format!("{}-{port}", std::process::id()),
            dir,
            short,
            port,
            app: None,
            starts: Vec::new(),
            lost: std::cell::RefCell::default(),
        })
    }

    pub(crate) fn home(&self) -> PathBuf {
        self.dir.join("home")
    }

    /// The folder the user works in.
    pub(crate) fn project(&self) -> PathBuf {
        self.home().join("projects/garden")
    }

    /// Where the engine's requests are written down.
    pub(crate) fn routes(&self) -> PathBuf {
        self.dir.join("routes.log")
    }

    /// The app's environment: nothing of the caller's but the program path, and no way to the
    /// network but loopback.
    fn command(&self) -> Command {
        let mut c = Command::new(&self.program);
        c.env_clear();
        for k in ["LANG", "LD_LIBRARY_PATH"] {
            if let Some(v) = std::env::var_os(k) {
                c.env(k, v);
            }
        }
        let mut path = std::env::var_os("PATH").unwrap_or_default();
        if self.package.is_some() {
            // As from a menu, with other programs of the same names first.
            path = self.dir.join("decoys").into_os_string();
            path.push(":/usr/local/bin:/usr/bin:/bin");
        }
        c.env("PATH", path);
        let away = "http://127.0.0.1:9";
        let mut preload = OsString::from("--preload=");
        preload.push(self.home().join(RECORDER));
        c.envs(self.desk.env())
            .env("HOME", self.home())
            .env("XDG_RUNTIME_DIR", &self.short)
            .env("LUCID_PORT", self.port.to_string())
            // No entries in the machine's task scheduler.
            .env("LUCID_JOB_OS_TASKS", "0")
            .env("HTTP_PROXY", away)
            .env("HTTPS_PROXY", away)
            .env("NO_PROXY", "127.0.0.1,localhost")
            .env("CORE_SMOKE_ROUTES", self.routes())
            .env("BUN_OPTIONS", preload)
            .env(procs::MARK, &self.mark);
        if self.package.is_none() {
            // A package brings its own.
            let omp = ".bun/install/global/node_modules/.bin/omp";
            c.env("LUCID_OMP_BIN", self.home().join(omp));
        }
        c
    }

    /// Starts the app and waits for its window. The message box is [`World::wait_ready`]'s.
    pub(crate) fn start(&mut self) -> Res<()> {
        self.desk.forget_app();
        let log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("app.log"))
            .map_err(text("app.log"))?;
        let began = Instant::now();
        let child = self
            .command()
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(text("app.log"))?)
            .stderr(log)
            .spawn()
            .map_err(text("the app does not start"))?;
        self.app = Some(App { child, began });
        loop {
            if let Some(w) = self.desk.window()? {
                let window = began.elapsed();
                self.starts.push(Start {
                    window,
                    ready: None,
                });
                return self.desk.focus(w);
            }
            if let Some(end) = self.ended()? {
                return Err(format!("the app ended before it showed a window ({end})"));
            }
            if began.elapsed() > patient(30) {
                return Err("no window in time".to_owned());
            }
            sleep(Duration::from_millis(5));
        }
    }

    /// How the app ended, if it did.
    pub(crate) fn ended(&mut self) -> Res<Option<std::process::ExitStatus>> {
        match &mut self.app {
            Some(a) => a.child.try_wait().map_err(text("the app")),
            None => Ok(None),
        }
    }

    /// Waits for the message box, and notes how long the start took.
    pub(crate) fn wait_ready(&mut self) -> Res<()> {
        self.wait("the message box", 60, |w, n| {
            // The screen of a failed start: its reason stands under its title.
            let title = n.iter().position(|n| n.name.contains("did not start"));
            if let Some(reason) = title.and_then(|i| n.get(i + 1)) {
                return Some(Err(format!("the window says: {}", reason.name)));
            }
            w.message_box(n).map(|_| Ok(()))
        })??;
        if let (Some(a), Some(s)) = (&self.app, self.starts.last_mut())
            && s.ready.is_none()
        {
            s.ready = Some(a.began.elapsed());
        }
        Ok(())
    }

    /// The app is running and shows its message box, after a fresh start if it was not.
    pub(crate) fn be_ready(&mut self) -> Res<()> {
        if self.app.is_none() || self.ended()?.is_some() {
            self.start_over()?;
        }
        self.wait_ready()?;
        // A step begins at the conversation: what the last one left open is closed.
        for _ in 0..3 {
            let open = self.nodes()?.into_iter().find(|n| {
                n.is_button() && n.name.starts_with("Close ") && n.name != "Close window"
            });
            match open {
                Some(n) => self.press(&n.name)?,
                None => break,
            }
            sleep(Duration::from_millis(300));
        }
        Ok(())
    }

    /// Ends whatever is left of the app and starts it again.
    pub(crate) fn start_over(&mut self) -> Res<()> {
        self.end();
        self.start()?;
        self.wait_ready()
    }

    /// Ends the app without asking it.
    pub(crate) fn end(&mut self) {
        procs::end_all(&self.mark);
        if let Some(mut a) = self.app.take() {
            let _ = a.child.wait();
        }
    }

    /// Closes the window as the user does. Returns how long the app took to end.
    pub(crate) fn close(&mut self) -> Res<Duration> {
        self.press("Close window")?;
        let at = Instant::now();
        while at.elapsed() < patient(45) {
            if self.ended()?.is_some() {
                self.app = None;
                return Ok(at.elapsed());
            }
            sleep(Duration::from_millis(20));
        }
        Err("the app still runs 45 s after its window was closed".to_owned())
    }

    pub(crate) fn nodes(&self) -> Res<Vec<Node>> {
        self.desk.nodes()
    }

    /// Reads the screen until `f` finds what it wants.
    pub(crate) fn wait<T>(
        &self,
        what: &str,
        secs: u64,
        f: impl Fn(&Self, &[Node]) -> Option<T>,
    ) -> Res<T> {
        let limit = patient(secs);
        let until = Instant::now() + limit;
        let mut last = String::new();
        loop {
            match self.nodes() {
                Ok(n) => {
                    if let Some(t) = f(self, &n) {
                        return Ok(t);
                    }
                    last.clear();
                }
                Err(e) => last = format!(" ({e})"),
            }
            if Instant::now() > until {
                let secs = limit.as_secs();
                return Err(format!("not on the screen after {secs} s: {what}{last}"));
            }
            sleep(LOOK_EVERY);
        }
    }

    /// Waits for words anywhere on the screen.
    pub(crate) fn see(&self, words: &str, secs: u64) -> Res<()> {
        self.wait(&format!("\"{words}\""), secs, |_, n| {
            says(n, words).then_some(())
        })
    }

    /// The window's own message box: the lowest field on the screen.
    pub(crate) fn message_box(&self, nodes: &[Node]) -> Option<(Node, Place)> {
        nodes
            .iter()
            .filter(|n| n.editable())
            .filter_map(|n| self.desk.place(n).ok().map(|p| (n.clone(), p)))
            .filter(|(_, p)| p.w > 300)
            .max_by_key(|(_, p)| p.y)
    }

    /// Presses the button `name`, turning the wheel until it is in sight.
    pub(crate) fn press(&self, name: &str) -> Res<()> {
        self.press_if(&format!("the button \"{name}\""), |n| {
            n.is_button() && n.name == name
        })
    }

    /// Presses the first thing `f` picks that can be pressed.
    pub(crate) fn press_if(&self, what: &str, f: impl Fn(&Node) -> bool) -> Res<()> {
        let at = self.steady(what, |n| n.iter().find(|n| f(n) && n.enabled()).cloned())?;
        self.desk.click(at.center())
    }

    /// Presses the first button `name` that follows the thing `after` picks: the card above may have a
    /// button of the same name.
    pub(crate) fn press_after(&self, name: &str, after: impl Fn(&Node) -> bool) -> Res<()> {
        let at = self.steady(&format!("the button \"{name}\""), |n| {
            let from = n.iter().position(&after)?;
            n[from..]
                .iter()
                .find(|n| n.is_button() && n.name == name && n.enabled())
                .cloned()
        })?;
        self.desk.click(at.center())
    }

    /// Where the thing `f` picks is once it is in sight and stands still: a list moves after a search,
    /// a card while it opens.
    fn steady(&self, what: &str, f: impl Fn(&[Node]) -> Option<Node>) -> Res<Place> {
        let n = self.wait(what, 15, |_, n| f(n))?;
        let mut at = self.in_sight(&n, what)?;
        for _ in 0..20 {
            sleep(Duration::from_millis(150));
            let now = self.wait(what, 5, |w, n| w.desk.place(&f(n)?).ok())?;
            if now == at {
                break;
            }
            at = now;
        }
        Ok(at)
    }

    /// From where to where the list right around `at` shows its rows: as far as its scroll bar goes.
    fn shown_rows(&self, at: Place) -> Res<std::ops::Range<i32>> {
        let bar = self
            .nodes()?
            .iter()
            .filter(|n| n.is_scroll_bar())
            .filter_map(|n| self.desk.place(n).ok())
            .filter(|b| b.h > b.w && b.x >= at.x + at.w / 2)
            .min_by_key(|b| b.x);
        Ok(bar.map_or(0..i32::from(SCREEN.1), |b| b.y..b.y + b.h))
    }

    /// Where `node` is, after turning the wheel over its column until its list shows it. What the wheel
    /// does not move is in no list, and is taken where it is.
    fn in_sight(&self, node: &Node, what: &str) -> Res<Place> {
        let mut place = self.desk.place(node)?;
        for _ in 0..60 {
            let rows = self.shown_rows(place)?;
            let (x, y) = place.center();
            if place.w > 0 && rows.contains(&(y - 10)) && rows.contains(&(y + 10)) {
                return Ok(place);
            }
            let middle = i32::midpoint(rows.start, rows.end);
            let step = if y > middle { 1 } else { -1 };
            self.desk.wheel((x, middle), step)?;
            let now = self.desk.place(node)?;
            if now == place {
                return Ok(place);
            }
            place = now;
        }
        Err(format!("{what} does not come into sight"))
    }

    /// Clicks the field `name` and types `s` over what is there. Text that does not stay is typed once
    /// more, as a user does, and the field is noted in [`World::lost`].
    pub(crate) fn fill(&self, name: &str, s: &str) -> Res<()> {
        let first = self.type_into(name, s);
        if first.is_ok() {
            return first;
        }
        self.lost.borrow_mut().push(name.to_owned());
        self.type_into(name, s)
    }

    fn type_into(&self, name: &str, s: &str) -> Res<()> {
        // The last: an account's own field for the key comes before the plain one.
        let field = |n: &[Node]| {
            n.iter()
                .rfind(|n| n.editable() && n.enabled() && n.name == name)
                .cloned()
        };
        let what = format!("the field \"{name}\"");
        let at = self.steady(&what, field)?;
        self.desk.click(at.center())?;
        self.desk.key(&[CTRL], u32::from('a'))?;
        self.desk.key(&[], BACKSPACE)?;
        self.desk.type_text(s)?;
        // A field for keys shows dots, so only the length is compared.
        self.wait(&format!("what was typed in {what}"), 3, |w, n| {
            let typed = w.desk.typed(&field(n)?).ok()?;
            (typed.chars().count() == s.chars().count()).then_some(())
        })
    }

    /// Clicks the message box and types `s`.
    pub(crate) fn write(&self, s: &str) -> Res<()> {
        let (_, at) = self.wait("the message box", 15, Self::message_box)?;
        self.desk.click((at.x + 60, at.y + at.h / 2))?;
        self.desk.type_text(s)
    }

    /// Types a message and sends it. Returns when Enter was pressed.
    pub(crate) fn send(&self, s: &str) -> Res<Instant> {
        let asked = || {
            let log = fs::read_to_string(self.routes()).unwrap_or_default();
            log.lines()
                .filter(|l| l.ends_with("POST /api/chat"))
                .count()
        };
        let before = asked();
        let mut sent = self.type_and_enter(s)?;
        // Text that vanished, as it can right after a start, is typed once more, as a user does. It
        // is neither at the engine nor on the screen then.
        let until = sent + patient(3);
        while asked() == before
            && !self.nodes()?.iter().any(|n| n.name.contains(s))
            && !self.box_has(s)?
        {
            if Instant::now() > until {
                self.lost
                    .borrow_mut()
                    .push(format!("the message box: \"{s}\""));
                sent = self.type_and_enter(s)?;
                break;
            }
            sleep(Duration::from_millis(100));
        }
        Ok(sent)
    }

    fn type_and_enter(&self, s: &str) -> Res<Instant> {
        self.write(s)?;
        self.desk.key(&[], ENTER)?;
        Ok(Instant::now())
    }

    fn box_has(&self, s: &str) -> Res<bool> {
        let n = self.nodes()?;
        let field = self.message_box(&n).map(|(field, _)| field);
        Ok(field.is_some_and(|f| self.desk.typed(&f).is_ok_and(|t| t.contains(s))))
    }

    pub(crate) fn escape(&self) -> Res<()> {
        self.desk.key(&[], ESCAPE)?;
        sleep(Duration::from_millis(150));
        Ok(())
    }

    /// The accessibility tree as text, for the record of a failure.
    pub(crate) fn tree(&self) -> String {
        use std::fmt::Write as _;
        let nodes = match self.nodes() {
            Ok(n) => n,
            Err(e) => return e,
        };
        let mut depth = std::collections::HashMap::new();
        let mut out = String::new();
        for n in &nodes {
            let d = depth.get(&n.parent).map_or(0, |d| d + 1);
            depth.insert(n.path.clone(), d);
            let p = self.desk.place(n).map_or_else(
                |_| "?".to_owned(),
                |p| format!("{},{} {}x{}", p.x, p.y, p.w, p.h),
            );
            let flags = format!(
                "{}{}{}",
                if n.enabled() { "" } else { " off" },
                if n.on() { " on" } else { "" },
                if n.editable() { " field" } else { "" }
            );
            let _ = writeln!(
                out,
                "{:d$}{} {:?} [{p}]{flags}",
                "",
                n.role,
                n.name,
                d = d * 2
            );
        }
        out
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.end();
    }
}

/// The program `name` of the caller's PATH.
fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// The program file and the script of an omp that serves the app, from its command line: `<omp> acp`,
/// `<bun> <omp> acp`, or `<bun> [options] <.../pi-coding-agent/dist/cli.js> acp`. `None` for any other
/// process.
pub(crate) fn omp_of(line: &str) -> Option<(&str, &str)> {
    let (before, _) = line.split_once(" acp")?;
    let program = before.split(' ').next()?;
    let script = before.rsplit(' ').next()?;
    (script.ends_with("/omp") || script.ends_with("/pi-coding-agent/dist/cli.js"))
        .then_some((program, script))
}

/// True for an omp whose program file or script lies outside `inside` (the package's folder, with its
/// slash).
fn foreign_omp(inside: &str, line: &str) -> bool {
    omp_of(line).is_some_and(|(program, script)| {
        !program.starts_with(inside) || !script.starts_with(inside)
    })
}

/// The two rules above on the command lines seen so far and on ones that must be refused.
pub(crate) fn omp_rules() -> Res<()> {
    let cli = "node_modules/@oh-my-pi/pi-coding-agent/dist/cli.js";
    // The line, whether it is an omp, whether it is one from outside `/p/`.
    let cases = [
        ("/p/bin/omp acp --cwd /w".to_owned(), true, false),
        (
            "/p/bun /p/repo/node_modules/.bin/omp acp".to_owned(),
            true,
            false,
        ),
        (
            format!(
                "/p/bun --config=/home/x/bunfig.toml --preload /p/pre.ts /p/repo/{cli} acp -e /p/a.ts"
            ),
            true,
            false,
        ),
        ("/usr/bin/omp acp".to_owned(), true, true),
        ("/p/bun /usr/lib/omp acp".to_owned(), true, true),
        (format!("/usr/bin/bun /p/repo/{cli} acp"), true, true),
        (
            format!("/p/bun --preload /p/pre.ts /tmp/{cli} acp"),
            true,
            true,
        ),
        (format!("/p/bun /p/repo/{cli} --version"), false, false),
        (
            "/p/bun /p/repo/node_modules/.bin/omp config list --json".to_owned(),
            false,
            false,
        ),
        ("/p/bun run desktop/dev.ts".to_owned(), false, false),
    ];
    for (line, omp, foreign) in cases {
        if omp_of(&line).is_some() != omp || foreign_omp("/p/", &line) != foreign {
            return Err(format!("the omp rules judge this line wrongly: {line}"));
        }
    }
    Ok(())
}

impl World {
    /// The bun, omp and Python processes of the run: program file and what it runs.
    pub(crate) fn programs(&self) -> Vec<String> {
        procs::of_run(&self.mark)
            .iter()
            .filter(|p| !p.what.starts_with("bwrap"))
            .map(|p| p.line.clone())
            .filter(|c| ["bun", "omp", "python"].iter().any(|n| c.contains(n)))
            .collect()
    }

    /// What the omp among `programs` says to `--version`, started as it runs.
    pub(crate) fn omp_version(&self, programs: &BTreeSet<String>) -> Res<String> {
        let (program, script) = programs
            .iter()
            .find_map(|p| omp_of(p))
            .ok_or("no omp runs")?;
        let mut ask = Command::new(program);
        if script != program {
            ask.arg(script);
        }
        let out = ask
            .arg("--version")
            .env("HOME", self.home())
            .output()
            .map_err(text("omp --version"))?;
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    /// The planted programs that were started, with what they were asked.
    fn planted_that_ran(&self) -> Vec<String> {
        PLANTED
            .iter()
            .filter_map(|n| {
                let asked =
                    fs::read_to_string(self.home().join(format!("planted-{n}-ran"))).ok()?;
                Some(format!(
                    "{n} ({})",
                    asked.lines().collect::<Vec<_>>().join("; ")
                ))
            })
            .collect()
    }

    /// Checks what ran against the package. `None`: a checkout has no programs of its own.
    pub(crate) fn own_programs(
        &self,
        programs: &BTreeSet<String>,
        omp: &Res<String>,
    ) -> Option<Res<()>> {
        let package = self.package.as_ref()?;
        Some(self.judge(package, programs, omp))
    }

    fn judge(&self, package: &Path, programs: &BTreeSet<String>, omp: &Res<String>) -> Res<()> {
        let ran = self.planted_that_ran();
        if !ran.is_empty() {
            return Err(format!("programs from the PATH ran: {}", ran.join(", ")));
        }
        for want in ["/bun", "/python"] {
            if !programs.iter().any(|p| p.contains(want)) {
                return Err(format!("{want} was never seen running"));
            }
        }
        if !programs.iter().any(|p| omp_of(p).is_some()) {
            return Err("omp was never seen running".to_owned());
        }
        // The program file and the script, both inside.
        let inside = format!("{}/", package.display());
        if let Some(p) = programs.iter().find(|p| !p.starts_with(&inside)) {
            return Err(format!("not the package's own: {p}"));
        }
        if let Some(p) = programs.iter().find(|p| foreign_omp(&inside, p)) {
            return Err(format!("not the package's own omp: {p}"));
        }
        let manifest = package.join("repo/node_modules/@oh-my-pi/pi-coding-agent/package.json");
        let manifest = fs::read_to_string(manifest).map_err(text("the package's omp"))?;
        let manifest: serde_json::Value =
            serde_json::from_str(&manifest).map_err(text("the package's omp"))?;
        let want = manifest["version"].as_str().unwrap_or_default();
        let got = omp.as_ref().map_err(Clone::clone)?;
        if !want.is_empty() && got.ends_with(want) {
            Ok(())
        } else {
            Err(format!("omp says {got:?}, the package has {want}"))
        }
    }
}
