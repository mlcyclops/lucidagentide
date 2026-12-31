// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent's window on Windows: a window of our own with a `WebView2` in it, driven by the `DevTools` protocol.
//! Run by `tests/agent_window.rs` on a Windows machine; the list to try by hand is in `PORTING.md`.
//!
//! The engine is kept out of the pages' reach by a host rule of the browser itself, `MAP *:port ^NOTFOUND`, which
//! holds for every request of the network stack: frames of other sites, workers and `WebSockets` too.
//! `Network.setBlockedURLs` alone holds only for the page's own target.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::num::NonZeroIsize;
use std::rc::Rc;

use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use serde_json::{Value, json};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
    COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED, COREWEBVIEW2_WEB_ERROR_STATUS,
    COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT,
    COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_COMMON_NAME_IS_INCORRECT,
    COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_EXPIRED,
    COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID,
    COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_REVOKED,
    COREWEBVIEW2_WEB_ERROR_STATUS_CLIENT_CERTIFICATE_CONTAINS_ERRORS,
    COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED,
    COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET, COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED,
    COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED,
    COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED,
    COREWEBVIEW2_WEB_ERROR_STATUS_REDIRECT_FAILED,
    COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE, COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT,
    COREWEBVIEW2_WEB_ERROR_STATUS_VALID_AUTHENTICATION_CREDENTIALS_REQUIRED,
    COREWEBVIEW2_WEB_ERROR_STATUS_VALID_PROXY_AUTHENTICATION_REQUIRED, ICoreWebView2,
    ICoreWebView2_10, ICoreWebView2NavigationCompletedEventArgs,
    ICoreWebView2NavigationCompletedEventArgs2,
};
use webview2_com::{
    BasicAuthenticationRequestedEventHandler, CallDevToolsProtocolMethodCompletedHandler,
    ContentLoadingEventHandler, DevToolsProtocolEventReceivedEventHandler,
    NavigationCompletedEventHandler, NavigationStartingEventHandler, ProcessFailedEventHandler,
    WindowCloseRequestedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, GetSysColorBrush};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA,
    GetWindowLongPtrW, IDC_ARROW, IsIconic, IsWindowVisible, KillTimer, LoadCursorW, PostMessageW,
    RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW,
    ShowWindow, WINDOW_EX_STYLE, WM_CLOSE, WM_DPICHANGED, WM_TIMER, WNDCLASSEXW, WS_CLIPCHILDREN,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::{BOOL, HSTRING, Interface as _, PCWSTR, PWSTR, w};
use wry::{WebView, WebViewBuilder, WebViewBuilderExtWindows as _, WebViewExtWindows as _};

use super::agent::{Answer, Told};
use crate::agent::{AgentWindow, Modifier, Mouse, WINDOW_SIZE, WINDOW_TITLE};

/// The script world the page cannot reach (`BROWSER_POLICY_WORLD` in the old app).
const WORLD: &str = "lucid-agent";
const CLASS: PCWSTR = w!("LUCID_AGENT_BROWSER");
/// The protocol's modifier bits.
const ALT: u8 = 1;
const CONTROL: u8 = 2;
const META: u8 = 4;
const SHIFT: u8 = 8;
/// The window's timer for a navigation that ended with nothing after it.
const STALLED: usize = 1;
/// How long another navigation has to start after one was canceled, in milliseconds.
const STALL_MS: u32 = 1000;

/// What the window's procedure knows.
struct State {
    told: Rc<Told>,
    /// The X tells once.
    closed: Cell<bool>,
}
/// What waits for the script world's number.
type Job = Box<dyn FnOnce(Result<i64, String>)>;

/// The script world of the page. A new one is made for every call of `Page.createIsolatedWorld`, so it is kept.
#[derive(Default)]
enum World {
    #[default]
    None,
    Making(Vec<Job>),
    /// Of the document with this count.
    Made {
        page: u64,
        id: i64,
    },
}

/// A drag the page started. The browser tells of it instead of starting one of the system's, which would follow the
/// user's own mouse and could drop the page's data into another program.
#[derive(Default)]
enum Drag {
    #[default]
    No,
    /// Its target has not been told.
    Begun(Value),
    Over(Value),
}

pub(super) struct Window {
    /// First, so the view goes before the window it is in.
    web: WebView,
    core: ICoreWebView2,
    frame: Frame,
    told: Rc<Told>,
    world: Rc<RefCell<World>>,
    /// How many documents the window has had.
    pages: Rc<Cell<u64>>,
    drag: Rc<RefCell<Drag>>,
    title: RefCell<String>,
}

impl Window {
    pub(super) fn open(
        a: &AgentWindow,
        rules: WebViewBuilder<'_>,
        told: &Rc<Told>,
    ) -> Result<Self, String> {
        let frame = Frame::new(told).map_err(|e| format!("no window: {e}"))?;
        // These replace wry's own arguments. SmartScreen stays on: these are real sites. A covered window still
        // draws, for the photograph.
        let arguments = format!(
            "--disable-features=msWebOOUI,msPdfOOUI,CalculateNativeWinOcclusion \
             --host-resolver-rules=\"MAP *:{} ^NOTFOUND\"",
            a.engine_port
        );
        let saves = Rc::clone(told);
        let web = rules
            .with_additional_browser_args(arguments)
            .with_default_context_menus(false)
            .with_browser_accelerator_keys(false)
            // The print preview holds the page's scripts until someone closes it, and no picture shows it.
            .with_initialization_script_for_main_only("window.print = () => {}", false)
            // In place of `agent::rules`'s: wry does not say which navigation it tells of, see `listen` and `ended`.
            .with_on_page_load_handler(|_, _| ())
            .with_download_started_handler(move |_, _| {
                saves.failed("it is a download, and the agent browser saves no files");
                false
            })
            .build(&frame)
            .map_err(|e| format!("the system web view could not start: {e}"))?;
        let asks = Rc::clone(told);
        super::frames_windows::guard(&web, move |to| asks.may_go(to))?;
        let window = Self {
            core: web.webview(),
            web,
            frame,
            told: Rc::clone(told),
            world: Rc::default(),
            pages: Rc::default(),
            drag: Rc::default(),
            title: RefCell::new(WINDOW_TITLE.to_owned()),
        };
        window
            .listen()
            .map_err(|e| format!("the system web view could not be watched: {e}"))?;
        // The page behaves as the one in front while another window is.
        window.send(
            "Emulation.setFocusEmulationEnabled",
            &json!({ "enabled": true }),
        );
        window.send("Input.setInterceptDrags", &json!({ "enabled": true }));
        // A file field opens no dialog: the browser tells of it instead, and it gets no file.
        window.send("Page.enable", &json!({}));
        window.send(
            "Page.setInterceptFileChooserDialog",
            &json!({ "enabled": true, "cancel": true }),
        );
        // SAFETY: the window is ours.
        let _ = unsafe { ShowWindow(window.frame.0, SW_SHOWNORMAL) };
        // SAFETY: as above.
        let _ = unsafe { SetForegroundWindow(window.frame.0) };
        Ok(window)
    }

    /// The events wry does not pass on. `WebView2` keeps each handler until the view is closed.
    fn listen(&self) -> windows::core::Result<()> {
        let mut token = 0;
        let window = self.frame.0;
        // The number of the navigation that started last. A redirect keeps its number.
        let latest = Rc::new(Cell::new(0));
        // The number of the load that was asked for, until its page is there or it has ended.
        let ours = Rc::new(Cell::new(None));
        let (started, told, asked) = (Rc::clone(&latest), Rc::clone(&self.told), Rc::clone(&ours));
        let starting = NavigationStartingEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut id = 0;
            // SAFETY: `args` is alive for the call.
            unsafe { args.NavigationId(&raw mut id) }?;
            started.set(id);
            // wry's handler was added first, so the gate has seen the address.
            if told.started() {
                asked.set(Some(id));
            }
            // SAFETY: the window is ours; without such a timer this only fails.
            let _ = unsafe { KillTimer(Some(window), STALLED) };
            Ok(())
        }));
        // SAFETY: called on the thread that made the view, as all of these.
        unsafe { self.core.add_NavigationStarting(&starting, &raw mut token) }?;

        let (told, asked) = (Rc::clone(&self.told), Rc::clone(&ours));
        let completed = NavigationCompletedEventHandler::create(Box::new(move |_, args| {
            args.map_or(Ok(()), |args| {
                ended(&told, &args, latest.get(), &asked, window)
            })
        }));
        // SAFETY: as above.
        unsafe {
            self.core
                .add_NavigationCompleted(&completed, &raw mut token)
        }?;

        let (told, pages) = (Rc::clone(&self.told), Rc::clone(&self.pages));
        let loading = ContentLoadingEventHandler::create(Box::new(move |core, args| {
            pages.set(pages.get() + 1);
            let (Some(core), Some(args)) = (core, args) else {
                return Ok(());
            };
            let mut id = 0;
            // SAFETY: `args` is alive for the call.
            unsafe { args.NavigationId(&raw mut id) }?;
            if ours.get() == Some(id) {
                ours.set(None);
                told.came();
            }
            told.moved(source(&core)?);
            Ok(())
        }));
        // SAFETY: as above.
        unsafe { self.core.add_ContentLoading(&loading, &raw mut token) }?;

        let told = Rc::clone(&self.told);
        let failed = ProcessFailedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            // SAFETY: `args` is alive for the call.
            unsafe { args.ProcessFailedKind(&raw mut kind) }?;
            if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
                told.failed("the page crashed");
            } else if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED {
                // Nothing of this window works any more. The other processes restart by themselves.
                told.failed("the web view ended");
                told.closed();
            }
            Ok(())
        }));
        // SAFETY: as above.
        unsafe { self.core.add_ProcessFailed(&failed, &raw mut token) }?;

        let closes = WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
            // The page's `window.close()` ends as the user's X does.
            // SAFETY: a message to a window of this thread; a destroyed one only makes it fail.
            unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) }
        }));
        // SAFETY: as above.
        unsafe { self.core.add_WindowCloseRequested(&closes, &raw mut token) }?;

        // No dialog asks for a sign-in: "cancel" here goes on without a credential, and the server's 401 page loads.
        let signs_in = BasicAuthenticationRequestedEventHandler::create(Box::new(|_, args| {
            // SAFETY: `args` is alive for the call.
            args.map_or(Ok(()), |args| unsafe { args.SetCancel(true) })
        }));
        let core = self.core.cast::<ICoreWebView2_10>()?;
        // SAFETY: as above.
        unsafe { core.add_BasicAuthenticationRequested(&signs_in, &raw mut token) }?;

        let told = Rc::clone(&self.told);
        self.hear("Page.fileChooserOpened", move |_| {
            told.not_opened("a file chooser".to_owned());
        })?;
        let drag = Rc::clone(&self.drag);
        self.hear("Input.dragIntercepted", move |mut event| {
            drag.replace(Drag::Begun(event["data"].take()));
        })
    }

    /// Hears one event of the protocol.
    fn hear(
        &self,
        event: &str,
        mut then: impl FnMut(Value) + 'static,
    ) -> windows::core::Result<()> {
        let mut token = 0;
        let handler =
            DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut text = PWSTR::null();
                // SAFETY: `args` is alive for the call, and `text` is a place for one string.
                unsafe { args.ParameterObjectAsJson(&raw mut text) }?;
                if let Ok(event) = lucid_base::json::parse(&take_pwstr(text)) {
                    then(event);
                }
                Ok(())
            }));
        let event = HSTRING::from(event);
        // SAFETY: called on the thread that made the view; the string lives during the call.
        let receiver = unsafe { self.core.GetDevToolsProtocolEventReceiver(&event) }?;
        // SAFETY: as above.
        unsafe { receiver.add_DevToolsProtocolEventReceived(&handler, &raw mut token) }
    }

    /// Keeps every request of the pages from the engine's port. The host rule of `open` does it; here it is proved,
    /// because a policy or the environment may change the browser's arguments. The second guard,
    /// `Network.setBlockedURLs`, holds the page's own requests to the port, also for a name that a proxy of this
    /// computer would resolve.
    pub(super) fn keep_from(&self, a: &AgentWindow, done: Answer) {
        let port = a.engine_port;
        let core = self.core.clone();
        call(&self.core, "Network.enable", &json!({}), move |enabled| {
            if let Err(e) = enabled {
                return done(Err(e));
            }
            let next = core.clone();
            main_frame(&core, move |frame| match frame {
                Ok(frame) => probe(&next, &frame, port, done),
                Err(e) => done(Err(e)),
            });
        });
    }

    #[expect(clippy::unused_self, reason = "macOS looks after its page here")]
    pub(super) fn turn(&self, _: &Told) {}

    pub(super) fn set_title(&self, title: &str) {
        if *self.title.borrow() == title {
            return;
        }
        // SAFETY: the window is ours, and the string lives during the call.
        if unsafe { SetWindowTextW(self.frame.0, &HSTRING::from(title)) }.is_ok() {
            title.clone_into(&mut self.title.borrow_mut());
        }
    }

    pub(super) fn load(&self, url: &str) {
        if let Err(e) = self.web.load_url(url) {
            self.told.failed(&e.to_string());
        }
    }

    /// The address of the page that is there.
    pub(super) fn address(&self) -> Option<String> {
        source(&self.core).ok()
    }

    pub(super) fn size(&self) -> (f64, f64) {
        // The view's own bounds, which stay while the window is minimized.
        self.web.bounds().map_or((0.0, 0.0), |b| {
            let size = b.size.to_logical::<f64>(self.frame.scale());
            (size.width, size.height)
        })
    }

    pub(super) fn mouse(&self, mouse: Mouse, x: f64, y: f64, done: Answer) {
        done(self.pointer(mouse, x, y).map(|()| Value::Null));
    }

    pub(super) fn key(&self, key: &str, held: &[Modifier], done: Answer) {
        done(self.stroke(key, held).map(|()| Value::Null));
    }

    /// Gives the page one mouse event.
    fn pointer(&self, mouse: Mouse, x: f64, y: f64) -> Result<(), String> {
        self.shown()?;
        let (kind, button, buttons, clicks) = match mouse {
            Mouse::Move => ("mouseMoved", "none", 0, 0),
            Mouse::Drag => ("mouseMoved", "left", 1, 0),
            Mouse::LeftDown => ("mousePressed", "left", 1, 1),
            Mouse::LeftUp => ("mouseReleased", "left", 0, 1),
            Mouse::RightDown => ("mousePressed", "right", 2, 1),
            Mouse::RightUp => ("mouseReleased", "right", 0, 1),
        };
        match (mouse, self.drag.take()) {
            // A drag of the page's: its targets are told in place of the mouse.
            (Mouse::Drag, Drag::Begun(data)) => {
                self.drag_event("dragEnter", x, y, &data);
                self.drag_event("dragOver", x, y, &data);
                self.drag.replace(Drag::Over(data));
                return Ok(());
            }
            (Mouse::Drag, Drag::Over(data)) => {
                self.drag_event("dragOver", x, y, &data);
                self.drag.replace(Drag::Over(data));
                return Ok(());
            }
            (Mouse::LeftUp, Drag::Begun(data)) => {
                self.drag_event("dragEnter", x, y, &data);
                self.drag_event("dragOver", x, y, &data);
                self.drag_event("drop", x, y, &data);
            }
            (Mouse::LeftUp, Drag::Over(data)) => {
                self.drag_event("dragOver", x, y, &data);
                self.drag_event("drop", x, y, &data);
            }
            _ => {}
        }
        self.send(
            "Input.dispatchMouseEvent",
            &json!({ "type": kind, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": clicks }),
        );
        Ok(())
    }

    fn stroke(&self, key: &str, held: &[Modifier]) -> Result<(), String> {
        let stroke = Stroke::named(key).ok_or_else(|| format!("no key {key}"))?;
        self.shown()?;
        self.press(&stroke, held);
        Ok(())
    }

    pub(super) fn text(&self, text: &str, done: Answer) {
        if let Err(e) = self.shown() {
            return done(Err(e));
        }
        let mut keys = 0_u32;
        for c in text.chars() {
            let stroke = match c {
                '\n' | '\r' => Stroke::named("Return"),
                '\t' => Stroke::named("Tab"),
                c => Stroke::on_keyboard(c),
            };
            match stroke {
                Some(stroke) => {
                    keys += 1;
                    self.press(&stroke, &[]);
                }
                // No key of a US keyboard has it.
                None => self.send("Input.insertText", &json!({ "text": c })),
            }
        }
        done(Ok(keys.into()));
    }

    pub(super) fn fill(&self, text: &str, done: Answer) {
        if let Err(e) = self.shown() {
            return done(Err(e));
        }
        // Ctrl+A goes to what has the focus, in a frame too.
        if let Some(a) = Stroke::on_keyboard('a') {
            self.press(&a, &[Modifier::Control]);
        }
        if text.is_empty() {
            if let Some(delete) = Stroke::named("Delete") {
                self.press(&delete, &[]);
            }
            return done(Ok(Value::Null));
        }
        call(
            &self.core,
            "Input.insertText",
            &json!({ "text": text }),
            move |r| {
                done(r.map(|_| Value::Null));
            },
        );
    }

    pub(super) fn script(&self, js: &str, done: Answer) {
        let expression = format!("(async () => JSON.stringify(await (\n{js}\n)) ?? null)()");
        let core = self.core.clone();
        self.in_world(Box::new(move |context| {
            let context = match context {
                Ok(context) => context,
                Err(e) => return done(Err(e)),
            };
            let evaluate = json!({
                "expression": expression,
                "contextId": context,
                "awaitPromise": true,
                "returnByValue": true,
            });
            call(&core, "Runtime.evaluate", &evaluate, move |reply| {
                done(reply.and_then(|r| value_of(&r)));
            });
        }));
    }

    pub(super) fn shot(&self, widest: u32, done: Answer) {
        // SAFETY: the window is ours.
        if unsafe { IsIconic(self.frame.0) }.as_bool() {
            // A minimized window draws no frame, and the call would wait for one.
            // SAFETY: as above.
            let _ = unsafe { ShowWindow(self.frame.0, SW_SHOWNOACTIVATE) };
        }
        let scale = self.frame.scale();
        // The whole view, its scroll bars included: a point of the picture is aimed at with the view's size.
        let (width, height) = self.size();
        let core = self.core.clone();
        call(
            &self.core,
            "Page.getLayoutMetrics",
            &json!({}),
            move |reply| {
                let view = reply.and_then(|r| {
                    let of = |name: &str| {
                        r["cssVisualViewport"][name]
                            .as_f64()
                            .ok_or_else(|| format!("the page has no {name}"))
                    };
                    Ok((of("pageX")?, of("pageY")?))
                });
                let (x, y) = match view {
                    Ok(view) => view,
                    Err(e) => return done(Err(e)),
                };
                let by = (f64::from(widest) / (width * scale)).min(1.0);
                let clip = json!({ "x": x, "y": y, "width": width, "height": height, "scale": by });
                let params = json!({ "format": "png", "clip": clip });
                call(&core, "Page.captureScreenshot", &params, move |reply| {
                    done(reply.and_then(|mut r| {
                        let png = r["data"].take();
                        let width = png.as_str().and_then(png_width).ok_or("no picture")?;
                        let mut shot = json!({ "width": width });
                        shot["png"] = png;
                        Ok(shot)
                    }));
                });
            },
        );
    }

    fn shown(&self) -> Result<(), String> {
        // SAFETY: the window is ours.
        if unsafe { IsWindowVisible(self.frame.0) }.as_bool() {
            Ok(())
        } else {
            Err("the window is not shown".to_owned())
        }
    }

    /// A call nothing waits for.
    fn send(&self, method: &str, params: &Value) {
        call(&self.core, method, params, |_| ());
    }

    fn drag_event(&self, kind: &str, x: f64, y: f64, data: &Value) {
        self.send(
            "Input.dispatchDragEvent",
            &json!({ "type": kind, "x": x, "y": y, "data": data }),
        );
    }

    fn press(&self, stroke: &Stroke, held: &[Modifier]) {
        let modifiers = held
            .iter()
            .fold(if stroke.shift { SHIFT } else { 0 }, |all, m| {
                all | match m {
                    Modifier::Control => CONTROL,
                    Modifier::Alt => ALT,
                    Modifier::Shift => SHIFT,
                    Modifier::Meta => META,
                }
            });
        let mut event = json!({
            "type": "rawKeyDown",
            "modifiers": modifiers,
            "key": stroke.key,
            "code": stroke.code,
            "windowsVirtualKeyCode": stroke.virtual_key,
        });
        // With Control, Alt or Meta it is a shortcut and types nothing.
        if let Some(text) = stroke.text.as_deref().filter(|_| modifiers & !SHIFT == 0) {
            event["type"] = "keyDown".into();
            event["text"] = text.into();
            event["unmodifiedText"] = text.into();
        }
        self.send("Input.dispatchKeyEvent", &event);
        event["type"] = "keyUp".into();
        self.send("Input.dispatchKeyEvent", &event);
    }

    /// Gives `job` the script world of the page that is there now.
    fn in_world(&self, job: Job) {
        let page = self.pages.get();
        {
            let mut world = self.world.borrow_mut();
            match &mut *world {
                World::Made { page: of, id } if *of == page => {
                    let id = *id;
                    drop(world);
                    return job(Ok(id));
                }
                World::Making(waiting) => return waiting.push(job),
                _ => *world = World::Making(vec![job]),
            }
        }
        let made = Rc::clone(&self.world);
        let done = move |id: Result<i64, String>| {
            let next = id
                .as_ref()
                .map_or(World::None, |&id| World::Made { page, id });
            if let World::Making(waiting) = made.replace(next) {
                for job in waiting {
                    job(id.clone());
                }
            }
        };
        let core = self.core.clone();
        main_frame(&self.core, move |frame| match frame {
            Ok(frame) => {
                let params = json!({ "frameId": frame, "worldName": WORLD });
                call(&core, "Page.createIsolatedWorld", &params, move |reply| {
                    done(reply.and_then(|r| {
                        r["executionContextId"]
                            .as_i64()
                            .ok_or_else(|| "no script world".to_owned())
                    }));
                });
            }
            Err(e) => done(Err(e)),
        });
    }
}

/// Calls a method of the `DevTools` protocol.
fn call(
    core: &ICoreWebView2,
    method: &str,
    params: &Value,
    done: impl FnOnce(Result<Value, String>) + 'static,
) {
    // Shared, so that a call that could not be made is answered too.
    let done = Rc::new(Cell::new(Some(done)));
    let answered = Rc::clone(&done);
    let handler =
        CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, text| {
            if let Some(done) = answered.take() {
                let reply = lucid_base::json::parse(&text);
                done(match status {
                    Ok(()) => reply.map_err(|e| e.to_string()),
                    Err(e) => Err(reply
                        .ok()
                        .and_then(|r| r["message"].as_str().map(str::to_owned))
                        .unwrap_or_else(|| e.to_string())),
                });
            }
            Ok(())
        }));
    let (method, params) = (HSTRING::from(method), HSTRING::from(params.to_string()));
    // SAFETY: called on the view's thread; the strings live during the call, and WebView2 keeps the handler.
    let called = unsafe { core.CallDevToolsProtocolMethod(&method, &params, &handler) };
    if let Err(e) = called
        && let Some(done) = done.take()
    {
        done(Err(e.to_string()));
    }
}

/// The protocol's number of the window's top frame.
fn main_frame(core: &ICoreWebView2, done: impl FnOnce(Result<String, String>) + 'static) {
    call(core, "Page.getFrameTree", &json!({}), move |tree| {
        done(tree.and_then(|t| {
            t["frameTree"]["frame"]["id"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| "the window has no frame".to_owned())
        }));
    });
}

/// Asks for the engine's port as a page would, but with no page, and blocks the port once the host rule has refused.
fn probe(core: &ICoreWebView2, frame: &str, port: u16, done: Answer) {
    let request = json!({
        "frameId": frame,
        "url": format!("http://127.0.0.1:{port}/"),
        "options": { "disableCache": true, "includeCredentials": false },
    });
    let next = core.clone();
    call(
        core,
        "Network.loadNetworkResource",
        &request,
        move |reply| {
            let reply = match reply {
                Ok(reply) => reply,
                Err(e) => return done(Err(e)),
            };
            let error = &reply["resource"]["netErrorName"];
            if error.as_str() != Some("net::ERR_NAME_NOT_RESOLVED") {
                return done(Err(format!(
                    "the browser's host rule is not in force ({error})"
                )));
            }
            let urls = json!({ "urls": [format!("*:{port}/*")] });
            call(&next, "Network.setBlockedURLs", &urls, move |r| {
                done(r.map(|_| Value::Null));
            });
        },
    );
}

/// The address of the page that is there.
fn source(core: &ICoreWebView2) -> windows::core::Result<String> {
    let mut url = PWSTR::null();
    // SAFETY: called on the view's thread, and `url` is a place for one string.
    unsafe { core.Source(&raw mut url) }?;
    Ok(take_pwstr(url))
}

/// The end of one navigation of the window. `latest` is the number of the one that started last, `ours` that of the load
/// that was asked for while its page is not there.
///
/// `WebView2` ends each navigation once, also one the page left for another, and `Do::Load` is answered once: by the end
/// of the load that was asked for, or once its page was there, of what that page went on to.
fn ended(
    told: &Told,
    args: &ICoreWebView2NavigationCompletedEventArgs,
    latest: u64,
    ours: &Cell<Option<u64>>,
    window: HWND,
) -> windows::core::Result<()> {
    let mut id = 0;
    // SAFETY: `args` is alive for the call, as below.
    unsafe { args.NavigationId(&raw mut id) }?;
    if ours.get().is_some_and(|ours| ours != id) {
        // The page before has loaded, or was left. Ours is on its way, and its end answers.
        return Ok(());
    }
    ours.set(None);
    let mut success = BOOL::default();
    // SAFETY: as above.
    unsafe { args.IsSuccess(&raw mut success) }?;
    if success.as_bool() {
        told.loaded();
        return Ok(());
    }
    if id != latest {
        // Another is on its way: its end answers, or has the load asked for again that it took the place of.
        if told.awaits() {
            told.went_on();
            told.loaded();
        }
        return Ok(());
    }
    let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
    // SAFETY: as above.
    unsafe { args.WebErrorStatus(&raw mut status) }?;
    let mut code = 0;
    if let Ok(args) = args.cast::<ICoreWebView2NavigationCompletedEventArgs2>() {
        // SAFETY: as above.
        unsafe { args.HttpStatusCode(&raw mut code) }?;
    }
    if code >= 400 {
        // The server's own error page is a page, also one whose sign-in was cancelled.
        told.loaded();
    } else if status == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED
        || status == COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED
    {
        // We stopped it, it turned into a download, or the page went on and its next navigation has not started
        // yet. `went_on` fails the load at once if we stopped it. Otherwise it swallows the next `loaded`, which
        // WebKit sends for a page that was left and WebView2 does not, so that is sent here. If no navigation
        // starts, the timer fails the load.
        told.went_on();
        told.loaded();
        // SAFETY: the window is ours. Without the timer a load with no other end would wait, so it fails now.
        if unsafe { SetTimer(Some(window), STALLED, STALL_MS, None) } == 0 {
            told.failed(STOPPED);
        }
    } else {
        told.failed(words(status));
    }
    Ok(())
}

const STOPPED: &str =
    "the page stopped loading, or it is a download, and the agent browser saves no files";

fn words(status: COREWEBVIEW2_WEB_ERROR_STATUS) -> &'static str {
    match status {
        COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED => "no such host",
        COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT
        | COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE => "the server could not be reached",
        COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT => "the server did not answer in time",
        COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET
        | COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED => "the connection was lost",
        COREWEBVIEW2_WEB_ERROR_STATUS_REDIRECT_FAILED => "a redirect failed",
        COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_COMMON_NAME_IS_INCORRECT
        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_EXPIRED
        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID
        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_REVOKED
        | COREWEBVIEW2_WEB_ERROR_STATUS_CLIENT_CERTIFICATE_CONTAINS_ERRORS => {
            "its certificate is not accepted"
        }
        COREWEBVIEW2_WEB_ERROR_STATUS_VALID_AUTHENTICATION_CREDENTIALS_REQUIRED
        | COREWEBVIEW2_WEB_ERROR_STATUS_VALID_PROXY_AUTHENTICATION_REQUIRED => {
            "it asks for a sign-in"
        }
        _ => "the page could not be loaded",
    }
}

/// One key of a US keyboard, as the protocol names it.
struct Stroke {
    key: Cow<'static, str>,
    code: Cow<'static, str>,
    virtual_key: u32,
    /// What it types.
    text: Option<Cow<'static, str>>,
    /// Typed with Shift.
    shift: bool,
}

impl Stroke {
    /// The key of an Electron key name or a character.
    fn named(name: &str) -> Option<Self> {
        let mut chars = name.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            return Some(Self::on_keyboard(c).unwrap_or_else(|| Self {
                key: c.to_string().into(),
                code: "".into(),
                virtual_key: 0,
                text: Some(c.to_string().into()),
                shift: false,
            }));
        }
        let (key, virtual_key, text) = match name {
            "Backspace" => ("Backspace", 8, None),
            "Tab" => ("Tab", 9, None),
            "Return" | "Enter" => ("Enter", 13, Some("\r")),
            "Escape" => ("Escape", 27, None),
            "Space" => return Self::on_keyboard(' '),
            "PageUp" => ("PageUp", 33, None),
            "PageDown" => ("PageDown", 34, None),
            "End" => ("End", 35, None),
            "Home" => ("Home", 36, None),
            "Left" => ("ArrowLeft", 37, None),
            "Up" => ("ArrowUp", 38, None),
            "Right" => ("ArrowRight", 39, None),
            "Down" => ("ArrowDown", 40, None),
            "Insert" => ("Insert", 45, None),
            "Delete" => ("Delete", 46, None),
            f => {
                let n: u32 = f.strip_prefix('F')?.parse().ok()?;
                return (1..=24).contains(&n).then(|| Self {
                    key: f.to_owned().into(),
                    code: f.to_owned().into(),
                    virtual_key: 111 + n,
                    text: None,
                    shift: false,
                });
            }
        };
        Some(Self {
            key: key.into(),
            code: key.into(),
            virtual_key,
            text: text.map(Cow::Borrowed),
            shift: false,
        })
    }

    /// The key that types `c` on a US keyboard.
    fn on_keyboard(c: char) -> Option<Self> {
        /// Without Shift, with Shift, virtual key, code.
        const KEYS: [(char, char, u32, &str); 22] = [
            (' ', ' ', 32, "Space"),
            ('0', ')', 48, "Digit0"),
            ('1', '!', 49, "Digit1"),
            ('2', '@', 50, "Digit2"),
            ('3', '#', 51, "Digit3"),
            ('4', '$', 52, "Digit4"),
            ('5', '%', 53, "Digit5"),
            ('6', '^', 54, "Digit6"),
            ('7', '&', 55, "Digit7"),
            ('8', '*', 56, "Digit8"),
            ('9', '(', 57, "Digit9"),
            (';', ':', 186, "Semicolon"),
            ('=', '+', 187, "Equal"),
            (',', '<', 188, "Comma"),
            ('-', '_', 189, "Minus"),
            ('.', '>', 190, "Period"),
            ('/', '?', 191, "Slash"),
            ('`', '~', 192, "Backquote"),
            ('[', '{', 219, "BracketLeft"),
            ('\\', '|', 220, "Backslash"),
            (']', '}', 221, "BracketRight"),
            ('\'', '"', 222, "Quote"),
        ];
        let (virtual_key, code, shift) = if c.is_ascii_alphabetic() {
            let upper = c.to_ascii_uppercase();
            (u32::from(upper), format!("Key{upper}").into(), c == upper)
        } else {
            let &(plain, _, virtual_key, code) = KEYS.iter().find(|k| k.0 == c || k.1 == c)?;
            (virtual_key, Cow::Borrowed(code), c != plain)
        };
        let typed: Cow<'static, str> = c.to_string().into();
        Some(Self {
            key: typed.clone(),
            code,
            virtual_key,
            text: Some(typed),
            shift,
        })
    }
}

/// The value of a `Runtime.evaluate` reply, whose expression answers with JSON text.
fn value_of(reply: &Value) -> Result<Value, String> {
    if let Some(thrown) = reply.get("exceptionDetails") {
        let exception = &thrown["exception"];
        let why = exception["description"]
            .as_str()
            .or_else(|| exception["value"].as_str())
            .or_else(|| thrown["text"].as_str())
            .unwrap_or("the script failed");
        return Err(why.lines().next().unwrap_or(why).to_owned());
    }
    match reply["result"]["value"].as_str() {
        Some(text) => lucid_base::json::parse(text).map_err(|e| e.to_string()),
        None => Ok(Value::Null),
    }
}

/// The width of a PNG in base64. It is bytes 16 to 19 of the file; characters 20 to 27 hold bytes 15 to 20.
fn png_width(png: &str) -> Option<u32> {
    let bits = png.get(20..28)?.bytes().try_fold(0_u64, |bits, c| {
        let six = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        Some(bits << 6 | u64::from(six))
    })?;
    u32::try_from(bits >> 8 & u64::from(u32::MAX)).ok()
}

/// The window itself.
struct Frame(HWND);

impl Frame {
    /// A hidden window of the agent browser's size.
    fn new(told: &Rc<Told>) -> windows::core::Result<Self> {
        // SAFETY: asks for this program's own module.
        let module = unsafe { GetModuleHandleW(None) }?;
        // SAFETY: a cursor of the system's.
        let cursor = unsafe { LoadCursorW(None, IDC_ARROW) }?;
        // SAFETY: a brush of the system's, which nobody deletes.
        let background = unsafe { GetSysColorBrush(COLOR_WINDOW) };
        let class = WNDCLASSEXW {
            cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap_or_default(),
            lpfnWndProc: Some(procedure),
            hInstance: module.into(),
            hCursor: cursor,
            hbrBackground: background,
            lpszClassName: CLASS,
            ..WNDCLASSEXW::default()
        };
        // It fails for a second window, which uses the class of the first.
        // SAFETY: the class's name and procedure live as long as the program.
        unsafe { RegisterClassExW(&raw const class) };
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        // SAFETY: the class is registered, and the strings live during the call.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                &HSTRING::from(WINDOW_TITLE),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                None,
                None,
                Some(module.into()),
                None,
            )
        }?;
        let frame = Self(window);
        let state = Box::into_raw(Box::new(State {
            told: Rc::clone(told),
            closed: Cell::new(false),
        }));
        // SAFETY: the window is ours, and `Frame::drop` takes the box back.
        unsafe {
            SetWindowLongPtrW(
                window,
                GWLP_USERDATA,
                state.expose_provenance().cast_signed(),
            )
        };
        // SAFETY: as above.
        let dpi = unsafe { GetDpiForWindow(window) };
        let pixels = |points: i32| points * i32::try_from(dpi).unwrap_or(96) / 96;
        let mut outer = RECT {
            right: pixels(WINDOW_SIZE.0),
            bottom: pixels(WINDOW_SIZE.1),
            ..RECT::default()
        };
        // SAFETY: `outer` is a rectangle of ours.
        unsafe {
            AdjustWindowRectExForDpi(
                &raw mut outer,
                style,
                false,
                WINDOW_EX_STYLE::default(),
                dpi,
            )
        }?;
        // SAFETY: the window is ours.
        unsafe {
            SetWindowPos(
                window,
                None,
                0,
                0,
                outer.right - outer.left,
                outer.bottom - outer.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        }?;
        Ok(frame)
    }

    /// Physical pixels in one point of the screen the window is on.
    fn scale(&self) -> f64 {
        // SAFETY: the window is ours.
        f64::from(unsafe { GetDpiForWindow(self.0) }) / 96.0
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        // SAFETY: the window is ours.
        let state = unsafe { SetWindowLongPtrW(self.0, GWLP_USERDATA, 0) };
        // SAFETY: the window is ours, and nothing uses it after this.
        let _ = unsafe { DestroyWindow(self.0) };
        if state != 0 {
            let state = std::ptr::with_exposed_provenance_mut::<State>(state.cast_unsigned());
            // SAFETY: `new` made it with `Box::into_raw`, and the window has it no more.
            drop(unsafe { Box::from_raw(state) });
        }
    }
}

impl HasWindowHandle for Frame {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let window = NonZeroIsize::new(self.0.0.expose_provenance().cast_signed())
            .ok_or(HandleError::Unavailable)?;
        let raw = RawWindowHandle::Win32(Win32WindowHandle::new(window));
        // SAFETY: the window lives as long as `self`.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

/// The window's procedure. Its messages come through the app's own loop, which is of this thread.
unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the window is alive: it has the message.
    let state = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) };
    let state = std::ptr::with_exposed_provenance::<State>(state.cast_unsigned());
    // SAFETY: zero, or the box of `Frame::new`, which lives until `Frame::drop` has taken it from the window.
    let state = unsafe { state.as_ref() };
    match message {
        WM_CLOSE => {
            // Gone at once; the web view goes with the next turn.
            // SAFETY: the window is alive.
            let _ = unsafe { ShowWindow(window, SW_HIDE) };
            if let Some(state) = state.filter(|s| !s.closed.replace(true)) {
                state.told.closed();
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == STALLED => {
            // SAFETY: the window is alive.
            let _ = unsafe { KillTimer(Some(window), STALLED) };
            if let Some(state) = state {
                state.told.failed(STOPPED);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let suggested = std::ptr::with_exposed_provenance::<RECT>(lparam.0.cast_unsigned());
            // SAFETY: with this message `lparam` points to the rectangle Windows suggests.
            let to = unsafe { *suggested };
            // SAFETY: the window is alive.
            let _ = unsafe {
                SetWindowPos(
                    window,
                    None,
                    to.left,
                    to.top,
                    to.right - to.left,
                    to.bottom - to.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
            LRESULT(0)
        }
        // SAFETY: the arguments are the ones Windows gave.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_picture_widths() {
        let at = |name| Stroke::named(name).map(|s| (s.code, s.virtual_key, s.shift));
        assert_eq!(at("A"), Some(("KeyA".into(), 65, true)));
        assert_eq!(at("?"), Some(("Slash".into(), 191, true)));
        assert_eq!(at("F24"), Some(("F24".into(), 135, false)));
        assert_eq!(at("F25"), None);
        assert_eq!(at("Nothing"), None);
        // The start of a PNG 1100 pixels wide and 700 high.
        assert_eq!(
            png_width("iVBORw0KGgoAAAANSUhEUgAABEwAAAK8CA=="),
            Some(1100)
        );
    }
}
