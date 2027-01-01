// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A desktop of the test's own: a virtual screen (`Xvfb`), a message bus of its own, and the side of
//! the accessibility protocol a screen reader has. Finds what is on the screen by the app's
//! accessibility tree, and presses real keys and mouse buttons (`XTEST`).

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::sleep;
use std::time::Duration;

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, InputFocus, MapState, Window};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::{CURRENT_TIME, NONE};
use zbus::zvariant::OwnedObjectPath;

/// Size of the screen: larger than the app's first window (1320 x 860 at its zoom of 1.08).
pub(crate) const SCREEN: (u16, u16) = (1600, 1000);

/// Any failure of the desktop itself, as text.
pub(crate) type Res<T> = Result<T, String>;

/// `map_err` for errors that only need to be read.
pub(crate) fn text<E: std::fmt::Display>(what: &str) -> impl FnOnce(E) -> String + '_ {
    move |e| format!("{what}: {e}")
}

/// One object of the app's accessibility tree.
#[derive(Debug, Clone)]
pub(crate) struct Node {
    pub(crate) path: OwnedObjectPath,
    pub(crate) parent: OwnedObjectPath,
    pub(crate) role: u32,
    pub(crate) name: String,
    states: u64,
}

impl Node {
    /// AT-SPI role `PUSH_BUTTON` (43) or `TOGGLE_BUTTON` (62).
    pub(crate) fn is_button(&self) -> bool {
        matches!(self.role, 43 | 62)
    }
    /// AT-SPI role `SCROLL_BAR` (48).
    pub(crate) fn is_scroll_bar(&self) -> bool {
        self.role == 48
    }
    /// AT-SPI `ENABLED` (8) and `SENSITIVE` (24).
    pub(crate) fn enabled(&self) -> bool {
        self.states & (1 << 8) != 0 || self.states & (1 << 24) != 0
    }
    /// AT-SPI `EDITABLE` (7): a field the user can type into.
    pub(crate) fn editable(&self) -> bool {
        self.states & (1 << 7) != 0
    }
    /// AT-SPI `CHECKED` (4), `PRESSED` (20) or `SELECTED` (23).
    pub(crate) fn on(&self) -> bool {
        self.states & ((1 << 4) | (1 << 20) | (1 << 23)) != 0
    }
}

/// Where something is on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) w: i32,
    pub(crate) h: i32,
}

impl Place {
    pub(crate) fn center(self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
}

/// `org.a11y.Bus` and `org.a11y.Status`: tells the app that assistive technology runs, and where.
struct A11yStatus;

#[zbus::interface(name = "org.a11y.Status")]
impl A11yStatus {
    #[zbus(property)]
    fn is_enabled(&self) -> bool {
        let Self = self;
        true
    }
}

/// The registry an app announces its tree to; keeps the bus name of the last one.
struct Registry {
    // `me` is this connection as the bus numbers it: the app takes no other form.
    app: Arc<Mutex<Option<String>>>,
    me: Arc<Mutex<String>>,
}

#[zbus::interface(name = "org.a11y.atspi.Socket")]
impl Registry {
    // One value that is a pair, not two values.
    fn embed(&self, plug: Ref) -> (Ref,) {
        *self.app.lock().unwrap_or_else(PoisonError::into_inner) = Some(plug.0);
        ((
            self.me
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            OwnedObjectPath::try_from(ROOT).expect("a valid path"),
        ),)
    }
}

const ROOT: &str = "/org/a11y/atspi/accessible/root";
/// A `(so)` of AT-SPI.
type Ref = (String, OwnedObjectPath);
/// An item of `org.a11y.atspi.Cache.GetItems`.
type Item = (
    Ref,
    Ref,
    Ref,
    i32,
    i32,
    Vec<String>,
    String,
    u32,
    String,
    Vec<u32>,
);

/// Stops a helper process when dropped.
struct Helper(Child);

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts `cmd` and returns the first line it prints.
fn first_line(cmd: &mut Command) -> Res<(Helper, String)> {
    let what = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{what} does not start ({e}); is it installed?"))?;
    let out = child.stdout.take().ok_or("no output pipe")?;
    let child = Helper(child);
    let mut line = String::new();
    BufReader::new(out)
        .read_line(&mut line)
        .map_err(text(&what))?;
    match line.trim() {
        "" => Err(format!("{what} ended without a word")),
        l => Ok((child, l.to_owned())),
    }
}

/// The virtual desktop.
pub(crate) struct Desk {
    x: RustConnection,
    root: Window,
    keys: HashMap<u32, (u8, bool)>,
    bus: zbus::blocking::Connection,
    app: Arc<Mutex<Option<String>>>,
    display: String,
    address: String,
    // Dropped last: the connections above end first.
    _helpers: [Helper; 3],
}

impl Desk {
    /// Starts the screen, the bus and the keyring of the user whose home folder is `home`.
    pub(crate) fn start(run_dir: &Path, home: &Path) -> Res<Self> {
        let size = format!("{}x{}x24", SCREEN.0, SCREEN.1);
        let (screen, number) = first_line(helper("Xvfb").args([
            "-displayfd",
            "1",
            "-screen",
            "0",
            &size,
            "-nolisten",
            "tcp",
        ]))?;
        let display = format!(":{number}");
        // A bus that starts nothing by itself: this machine has other services, or none.
        let config = run_dir.join("bus.conf");
        let socket = run_dir.join("bus").display().to_string();
        std::fs::write(&config, BUS.replace("SOCKET", &socket)).map_err(text("the bus"))?;
        let (daemon, address) = first_line(
            helper("dbus-daemon")
                .args(["--nofork", "--print-address"])
                .arg(format!("--config-file={}", config.display())),
        )?;
        let keys_at_rest = keyring(home, run_dir, &address)?;
        let (x, at) = x11rb::connect(Some(&display)).map_err(text("the screen"))?;
        let root = x.setup().roots[at].root;
        let keys = keyboard(&x)?;
        let app = Arc::default();
        let me = Arc::new(Mutex::new(String::new()));
        let registry = Registry {
            app: Arc::clone(&app),
            me: Arc::clone(&me),
        };
        let bus = zbus::blocking::connection::Builder::address(address.as_str())
            .and_then(|b| b.name("org.a11y.Bus"))
            .and_then(|b| b.name("org.a11y.atspi.Registry"))
            .and_then(|b| b.serve_at("/org/a11y/bus", A11yStatus))
            .and_then(|b| b.serve_at(ROOT, registry))
            .and_then(zbus::blocking::connection::Builder::build)
            .map_err(text("the bus"))?;
        for _ in 0..100 {
            let known = bus.call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "NameHasOwner",
                &("org.freedesktop.secrets",),
            );
            if known.is_ok_and(|r| r.body().deserialize::<bool>().unwrap_or(false)) {
                break;
            }
            sleep(Duration::from_millis(50));
        }
        *me.lock().unwrap_or_else(PoisonError::into_inner) =
            bus.unique_name().ok_or("no name on the bus")?.to_string();
        Ok(Self {
            x,
            root,
            keys,
            bus,
            app,
            display,
            address,
            _helpers: [keys_at_rest, daemon, screen],
        })
    }

    /// What a program needs in its environment to appear on this desktop.
    pub(crate) fn env(&self) -> [(&'static str, String); 4] {
        [
            ("DISPLAY", self.display.clone()),
            ("DBUS_SESSION_BUS_ADDRESS", self.address.clone()),
            ("AT_SPI_BUS_ADDRESS", self.address.clone()),
            // No graphics card: the same drawing on every machine.
            ("LIBGL_ALWAYS_SOFTWARE", "1".to_owned()),
        ]
    }

    /// Forgets the app that ran before.
    pub(crate) fn forget_app(&self) {
        *self.app.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The app's window once it is mapped and drawn: more than one color in its middle.
    pub(crate) fn window(&self) -> Res<Option<Window>> {
        let tree = self
            .x
            .query_tree(self.root)
            .map_err(text("windows"))?
            .reply()
            .map_err(text("windows"))?;
        for w in tree.children {
            let Ok(Ok(a)) = self
                .x
                .get_window_attributes(w)
                .map(x11rb::cookie::Cookie::reply)
            else {
                continue;
            };
            let Ok(Ok(g)) = self.x.get_geometry(w).map(x11rb::cookie::Cookie::reply) else {
                continue;
            };
            if a.map_state != MapState::VIEWABLE || g.width < 300 || g.height < 300 {
                continue;
            }
            let y = i16::try_from(g.height / 2).unwrap_or(0);
            let Ok(Ok(p)) = self
                .x
                .get_image(ImageFormat::Z_PIXMAP, w, 0, y - 40, g.width, 80, !0)
                .map(x11rb::cookie::Cookie::reply)
            else {
                continue;
            };
            if p.data
                .as_chunks::<4>()
                .0
                .iter()
                .any(|c| c[..3] != p.data[..3])
            {
                return Ok(Some(w));
            }
        }
        Ok(None)
    }

    /// Gives `w` the keyboard, as a window manager does for a new window.
    pub(crate) fn focus(&self, w: Window) -> Res<()> {
        self.x
            .set_input_focus(InputFocus::PARENT, w, CURRENT_TIME)
            .map_err(text("focus"))?
            .check()
            .map_err(text("focus"))
    }

    fn app_name(&self) -> Res<String> {
        self.app
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or_else(|| "the app has not announced its accessibility tree".to_owned())
    }

    /// Everything on the screen, in the order of the tree.
    pub(crate) fn nodes(&self) -> Res<Vec<Node>> {
        let app = self.app_name()?;
        let reply = self
            .bus
            .call_method(
                Some(app.as_str()),
                "/org/a11y/atspi/cache",
                Some("org.a11y.atspi.Cache"),
                "GetItems",
                &(),
            )
            .map_err(text("the accessibility tree"))?;
        let items: Vec<Item> = reply
            .body()
            .deserialize()
            .map_err(text("the accessibility tree"))?;
        Ok(items
            .into_iter()
            .map(|i| Node {
                path: i.0.1,
                parent: i.2.1,
                role: i.7,
                name: i.6,
                states: i
                    .9
                    .iter()
                    .take(2)
                    .rev()
                    .fold(0, |a, w| (a << 32) | u64::from(*w)),
            })
            .collect())
    }

    /// Where `n` is on the screen.
    pub(crate) fn place(&self, node: &Node) -> Res<Place> {
        let app = self.app_name()?;
        let reply = self
            .bus
            .call_method(
                Some(app.as_str()),
                &node.path,
                Some("org.a11y.atspi.Component"),
                "GetExtents",
                &(1_u32,),
            )
            .map_err(text("a place"))?;
        let ((x, y, w, h),): ((i32, i32, i32, i32),) =
            reply.body().deserialize().map_err(text("a place"))?;
        Ok(Place { x, y, w, h })
    }

    /// What stands in the field `n`.
    pub(crate) fn typed(&self, n: &Node) -> Res<String> {
        let app = self.app_name()?;
        let reply = self
            .bus
            .call_method(
                Some(app.as_str()),
                &n.path,
                Some("org.a11y.atspi.Text"),
                "GetText",
                &(0_i32, -1_i32),
            )
            .map_err(text("a field"))?;
        reply.body().deserialize().map_err(text("a field"))
    }

    /// One event of a real input device (`XTEST`).
    fn input(&self, kind: u8, detail: u8, (x, y): (i32, i32)) -> Res<()> {
        let at = |v: i32| i16::try_from(v).map_err(text("a place off the screen"));
        self.x
            .xtest_fake_input(kind, detail, CURRENT_TIME, self.root, at(x)?, at(y)?, 0)
            .map_err(text("input"))?
            .check()
            .map_err(text("input"))
    }

    /// Moves the pointer to `at`.
    pub(crate) fn point(&self, at: (i32, i32)) -> Res<()> {
        self.input(MOVE, 0, at)?;
        sleep(Duration::from_millis(40));
        Ok(())
    }

    /// Points at `at` and presses the left button.
    pub(crate) fn click(&self, at: (i32, i32)) -> Res<()> {
        self.point(at)?;
        self.input(BUTTON_DOWN, 1, (0, 0))?;
        sleep(Duration::from_millis(40));
        self.input(BUTTON_UP, 1, (0, 0))?;
        sleep(Duration::from_millis(60));
        Ok(())
    }

    /// Turns the wheel over `at`, `steps` down (positive) or up.
    pub(crate) fn wheel(&self, at: (i32, i32), steps: i32) -> Res<()> {
        self.point(at)?;
        let button = if steps > 0 { 5 } else { 4 };
        for _ in 0..steps.unsigned_abs() {
            self.input(BUTTON_DOWN, button, (0, 0))?;
            self.input(BUTTON_UP, button, (0, 0))?;
            sleep(Duration::from_millis(15));
        }
        sleep(Duration::from_millis(120));
        Ok(())
    }

    /// Presses the key `sym` with `held` down.
    pub(crate) fn key(&self, held: &[u32], sym: u32) -> Res<()> {
        let code = |s: u32| {
            self.keys
                .get(&s)
                .copied()
                .ok_or_else(|| format!("no key on this keyboard makes {s:#x}"))
        };
        let (key, shift) = code(sym)?;
        let mut held = held
            .iter()
            .map(|s| code(*s).map(|k| k.0))
            .collect::<Res<Vec<_>>>()?;
        if shift {
            held.push(code(SHIFT)?.0);
        }
        for k in &held {
            self.input(KEY_DOWN, *k, (0, 0))?;
        }
        self.input(KEY_DOWN, key, (0, 0))?;
        self.input(KEY_UP, key, (0, 0))?;
        for k in held.iter().rev() {
            self.input(KEY_UP, *k, (0, 0))?;
        }
        sleep(Duration::from_millis(8));
        Ok(())
    }

    /// Types `s`, a key at a time. Printable ASCII only.
    pub(crate) fn type_text(&self, s: &str) -> Res<()> {
        for c in s.chars() {
            self.key(&[], u32::from(c))?;
        }
        Ok(())
    }

    /// Saves what the screen shows.
    pub(crate) fn picture(&self, to: &Path) -> Res<()> {
        let (w, h) = SCREEN;
        let image = self
            .x
            .get_image(ImageFormat::Z_PIXMAP, self.root, 0, 0, w, h, !0)
            .map_err(text("a picture"))?
            .reply()
            .map_err(text("a picture"))?;
        // BGRX to RGB.
        let rgb: Vec<u8> = image
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect();
        let file = std::fs::File::create(to).map_err(text("a picture"))?;
        let mut png = png::Encoder::new(file, u32::from(w), u32::from(h));
        png.set_color(png::ColorType::Rgb);
        png.write_header()
            .and_then(|mut p| p.write_image_data(&rgb))
            .map_err(text("a picture"))
    }
}

/// Event codes of `XTEST`, as in the core protocol.
const KEY_DOWN: u8 = 2;
const KEY_UP: u8 = 3;
const BUTTON_DOWN: u8 = 4;
const BUTTON_UP: u8 = 5;
const MOVE: u8 = 6;

/// Key symbols (`keysymdef.h`); a printable ASCII character is its own.
const SHIFT: u32 = 0xffe1;
pub(crate) const CTRL: u32 = 0xffe3;
pub(crate) const ENTER: u32 = 0xff0d;
pub(crate) const ESCAPE: u32 = 0xff1b;
pub(crate) const BACKSPACE: u32 = 0xff08;

/// Which key makes which symbol, and whether Shift is held for it.
fn keyboard(x: &RustConnection) -> Res<HashMap<u32, (u8, bool)>> {
    let setup = x.setup();
    let (from, to) = (setup.min_keycode, setup.max_keycode);
    let map = x
        .get_keyboard_mapping(from, to - from + 1)
        .map_err(text("the keyboard"))?
        .reply()
        .map_err(text("the keyboard"))?;
    let mut keys = HashMap::new();
    let per = usize::from(map.keysyms_per_keycode);
    for (code, syms) in (from..=to).zip(map.keysyms.chunks_exact(per)) {
        for (shift, sym) in [(false, syms.first()), (true, syms.get(1))] {
            if let Some(sym) = sym.filter(|s| **s != NONE) {
                keys.entry(*sym).or_insert((code, shift));
            }
        }
    }
    Ok(keys)
}

const BUS: &str = r#"<busconfig>
  <type>session</type>
  <listen>unix:path=SOCKET</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

/// A program that ends with this one, also when this one is killed.
fn helper(program: &str) -> Command {
    let mut c = Command::new("setpriv");
    c.args(["--pdeathsig", "KILL", "--", program]);
    c
}

/// The keyring every Linux desktop has, unlocked as after a login. LUCID keeps its keys in it.
fn keyring(home: &Path, run_dir: &Path, address: &str) -> Res<Helper> {
    let mut child = helper("gnome-keyring-daemon")
        .args(["--foreground", "--unlock", "--components=secrets"])
        .env("HOME", home)
        .env_remove("XDG_DATA_HOME")
        .env("XDG_RUNTIME_DIR", run_dir)
        .env("DBUS_SESSION_BUS_ADDRESS", address)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("gnome-keyring-daemon does not start ({e}); is it installed?"))?;
    let told = child.stdin.take().map(|mut i| i.write_all(b"smoke"));
    let child = Helper(child);
    match told {
        Some(Ok(())) => Ok(child),
        _ => Err("the keyring took no password".to_owned()),
    }
}
