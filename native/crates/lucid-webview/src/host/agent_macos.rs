// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent's window on macOS: an `NSWindow` with a `WKWebView` in it. Input is given to the view as `AppKit` events.
//! Not run yet: it was written from Apple's and `WebKit`'s documents and sources, and only compiled.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AllocAnyThread as _, MainThreadMarker, MainThreadOnly as _, msg_send, sel};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBackingStoreType, NSBitmapImageFileType, NSBitmapImageRep,
    NSDeviceRGBColorSpace, NSEvent, NSEventModifierFlags, NSEventType, NSGraphicsContext, NSImage,
    NSView, NSWindow, NSWindowStyleMask, NSWindowWillCloseNotification,
};
use objc2_foundation::{
    NSDataBase64EncodingOptions, NSDictionary, NSError, NSNotFound, NSNotification,
    NSNotificationCenter, NSNumber, NSObjectProtocol, NSPoint, NSProcessInfo, NSRange, NSRect,
    NSSize, NSString, NSTimer, NSURL, ns_string,
};
use objc2_web_kit::{WKContentRuleList, WKContentRuleListStore, WKContentWorld, WKWebView};
use raw_window_handle::{
    AppKitWindowHandle, HandleError, HasWindowHandle, RawWindowHandle, WindowHandle,
};
use serde_json::{Value, json};
use wry::{
    PageLoadEvent, WebView, WebViewBuilder, WebViewBuilderExtDarwin as _, WebViewExtMacOS as _,
};

use super::agent::{Answer, Told};
use crate::agent::{AgentWindow, Modifier, Mouse, WINDOW_SIZE, WINDOW_TITLE, port_rule};

/// Keeps the system's own menu shut, which no picture shows and which stops the app until it is closed. The page's own
/// menus still open.
const NO_MENU: &str = r#"addEventListener("contextmenu", (e) => e.preventDefault(), true)"#;
/// How often a load is looked at, in seconds.
const LOOK: f64 = 0.25;

/// The load that is under way, watched because wry tells of no load that failed.
#[derive(Default)]
struct Load {
    waiting: Cell<bool>,
    /// How often it was seen at rest.
    idle: Cell<u8>,
}

pub(super) struct Window {
    web: WebView,
    view: Retained<WKWebView>,
    native: Retained<NSWindow>,
    mtm: MainThreadMarker,
    /// Held as long as the window: `WebKit` forgets a named script world with its last holder, and our scripts keep what
    /// they know of the page there between two calls.
    world: Retained<WKContentWorld>,
    told: Rc<Told>,
    load: Rc<Load>,
    watch: Retained<NSTimer>,
    closing: Retained<ProtocolObject<dyn NSObjectProtocol>>,
    title: RefCell<String>,
    /// The number of the last mouse event.
    events: Cell<isize>,
}

impl Drop for Window {
    fn drop(&mut self) {
        self.watch.invalidate();
        // First, so that closing the window here tells nobody.
        // SAFETY: the object `addObserverForName` gave.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver((*self.closing).as_ref()) };
        self.native.close();
    }
}

/// The window's view, for wry to build in.
struct Parent(Retained<NSView>);

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let view = NonNull::from(&*self.0).cast::<c_void>();
        let raw = RawWindowHandle::AppKit(AppKitWindowHandle::new(view));
        // SAFETY: the view lives as long as `self`.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

impl Window {
    pub(super) fn open(
        a: &AgentWindow,
        rules: WebViewBuilder<'_>,
        told: &Rc<Told>,
    ) -> Result<Self, String> {
        let mtm = MainThreadMarker::new().ok_or("the window needs the main thread")?;
        let native = new_window(mtm);
        let content = native.contentView().ok_or("the window has no view")?;
        // A data store of our own needs macOS 14; before it, nothing is kept.
        let old = NSProcessInfo::processInfo()
            .operatingSystemVersion()
            .majorVersion
            < 14;
        let load = Rc::<Load>::default();
        let (moves, saves, crashed) = (Rc::clone(told), Rc::clone(told), Rc::clone(told));
        let finished = Rc::clone(&load);
        let web = rules
            .with_data_store_identifier(digest(a.store.as_os_str().as_encoded_bytes()))
            .with_incognito(old)
            .with_initialization_script_for_main_only(NO_MENU, false)
            // In place of `agent::rules`'s, to see the finish for `look`.
            .with_on_page_load_handler(move |event, url| match event {
                PageLoadEvent::Started => moves.moved(url),
                PageLoadEvent::Finished => {
                    finished.waiting.set(false);
                    moves.loaded();
                }
            })
            .with_download_started_handler(move |_, _| {
                saves.failed("it is a download, and the agent browser saves no files");
                false
            })
            .with_on_web_content_process_terminate_handler(move || {
                crashed.failed("the page crashed");
            })
            .build(&Parent(content))
            .map_err(|e| format!("the system web view could not start: {e}"))?;
        let view: Retained<WKWebView> = web.webview().into_super();
        fill_parent(&view);
        no_full_screen(&view);
        let closing = on_close(&native, told);
        let watch = watch(&view, &load, told);
        native.makeKeyAndOrderFront(None);
        native.makeFirstResponder(Some(&view));
        Ok(Self {
            web,
            view,
            native,
            mtm,
            // SAFETY: on the main thread.
            world: unsafe { WKContentWorld::worldWithName(ns_string!("lucid-agent"), mtm) },
            told: Rc::clone(told),
            load,
            watch,
            closing,
            title: RefCell::new(WINDOW_TITLE.to_owned()),
            events: Cell::default(),
        })
    }

    /// Keeps every request of the pages from the engine's port.
    pub(super) fn keep_from(&self, a: &AgentWindow, done: Answer) {
        let folder = a.store.join("filters");
        if let Err(e) = std::fs::create_dir_all(&folder) {
            return done(Err(e.to_string()));
        }
        let folder = NSURL::fileURLWithPath(&NSString::from_str(&folder.to_string_lossy()));
        // SAFETY: on the main thread, with a file URL.
        let store = unsafe { WKContentRuleListStore::storeWithURL(Some(&folder), self.mtm) };
        let Some(store) = store else {
            return done(Err("the view has no content rules".to_owned()));
        };
        // SAFETY: a getter, on the main thread.
        let configuration = unsafe { self.view.configuration() };
        // SAFETY: as above. The controller is the view's own, not a copy.
        let controller = unsafe { configuration.userContentController() };
        let rule = NSString::from_str(&port_rule(a.engine_port));
        let done = Cell::new(Some(done));
        let ruled = RcBlock::new(move |list: *mut WKContentRuleList, error: *mut NSError| {
            let Some(done) = done.take() else { return };
            // SAFETY: WebKit gives a live list or null.
            let Some(list) = (unsafe { list.as_ref() }) else {
                return done(Err(said(error)));
            };
            // SAFETY: both are live, on the main thread.
            unsafe { controller.addContentRuleList(list) };
            done(Ok(Value::Null));
        });
        // SAFETY: WebKit copies the block and calls it on the main thread.
        unsafe {
            store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                Some(ns_string!("lucid-engine")),
                Some(&rule),
                Some(&ruled),
            );
        }
    }

    /// Nothing: a turn comes only with a frame of the app's, so the loads are watched by a timer.
    #[expect(clippy::unused_self, reason = "the other systems have the same method")]
    pub(super) fn turn(&self, _: &Told) {}

    pub(super) fn set_title(&self, title: &str) {
        if *self.title.borrow() != title {
            self.native.setTitle(&NSString::from_str(title));
            title.clone_into(&mut self.title.borrow_mut());
        }
    }

    pub(super) fn load(&self, url: &str) {
        self.load.idle.set(0);
        self.load.waiting.set(true);
        if let Err(e) = self.web.load_url(url) {
            self.load.waiting.set(false);
            self.told.failed(&e.to_string());
        }
    }

    pub(super) fn size(&self) -> (f64, f64) {
        let size = self.view.bounds().size;
        (size.width, size.height)
    }

    pub(super) fn mouse(&self, mouse: Mouse, x: f64, y: f64) -> Result<(), String> {
        self.shown()?;
        let (kind, clicks, pressure) = match mouse {
            Mouse::Move => (NSEventType::MouseMoved, 0, 0.0),
            Mouse::Drag => (NSEventType::LeftMouseDragged, 0, 1.0),
            Mouse::LeftDown => (NSEventType::LeftMouseDown, 1, 1.0),
            Mouse::LeftUp => (NSEventType::LeftMouseUp, 1, 0.0),
            Mouse::RightDown => (NSEventType::RightMouseDown, 1, 1.0),
            Mouse::RightUp => (NSEventType::RightMouseUp, 1, 0.0),
        };
        // `AppKit` counts from the bottom, unless the view says otherwise.
        let y = if self.view.isFlipped() {
            y
        } else {
            self.view.bounds().size.height - y
        };
        let at = self.view.convertPoint_toView(NSPoint::new(x, y), None);
        self.events.set(self.events.get().wrapping_add(1));
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            at,
            NSEventModifierFlags::empty(),
            NSProcessInfo::processInfo().systemUptime(),
            self.native.windowNumber(),
            None,
            self.events.get(),
            clicks,
            pressure,
        )
        .ok_or("the event could not be made")?;
        match mouse {
            Mouse::Move => self.view.mouseMoved(&event),
            Mouse::Drag => self.view.mouseDragged(&event),
            Mouse::LeftDown => self.view.mouseDown(&event),
            Mouse::LeftUp => self.view.mouseUp(&event),
            Mouse::RightDown => self.view.rightMouseDown(&event),
            Mouse::RightUp => self.view.rightMouseUp(&event),
        }
        Ok(())
    }

    pub(super) fn key(&self, key: &str, held: &[Modifier]) -> Result<(), String> {
        let stroke = Stroke::named(key).ok_or_else(|| format!("no key {key}"))?;
        // A key the page does not take goes on to the app's menu, and these there quit or hide LUCID itself.
        if held.contains(&Modifier::Meta)
            && matches!(stroke.typed.to_ascii_lowercase(), 'q' | 'h' | 'm' | 'w')
        {
            return Err("macOS keeps this shortcut for the app itself".to_owned());
        }
        self.shown()?;
        self.press(&stroke, held)
    }

    pub(super) fn text(&self, text: &str, done: Answer) {
        let typed = self.shown().and_then(|()| {
            text.chars().try_for_each(|c| {
                let stroke = match c {
                    '\n' | '\r' => Stroke::RETURN,
                    '\t' => Stroke::TAB,
                    c => Stroke::on_keyboard(c),
                };
                self.press(&stroke, &[])
            })
        });
        done(typed.map(|()| text.chars().count().into()));
    }

    pub(super) fn fill(&self, text: &str, done: Answer) {
        if let Err(e) = self.shown() {
            return done(Err(e));
        }
        // SAFETY: `WKWebView` implements this editing command; the sender may be nil.
        let () = unsafe { msg_send![&*self.view, selectAll: None::<&AnyObject>] };
        if text.is_empty() {
            return done(self.press(&Stroke::BACKSPACE, &[]).map(|()| Value::Null));
        }
        let text = NSString::from_str(text);
        // No marked text and no range of our own: what is selected is replaced.
        let range = NSRange::new(NSNotFound.cast_unsigned(), 0);
        // SAFETY: `WKWebView` is an `NSTextInputClient`, whose method takes a string and a range.
        let () = unsafe { msg_send![&*self.view, insertText: &*text, replacementRange: range] };
        done(Ok(Value::Null));
    }

    pub(super) fn script(&self, js: &str, done: Answer) {
        let body = NSString::from_str(&format!("return JSON.stringify(await (\n{js}\n)) ?? null;"));
        let done = Cell::new(Some(done));
        let ran = RcBlock::new(move |value: *mut AnyObject, error: *mut NSError| {
            let Some(done) = done.take() else { return };
            // SAFETY: WebKit gives a live error or null.
            if let Some(error) = unsafe { error.as_ref() } {
                return done(Err(thrown(error)));
            }
            // SAFETY: a live value or null.
            let value = unsafe { value.as_ref() };
            done(match value.and_then(|v| v.downcast_ref::<NSString>()) {
                Some(text) => lucid_base::json::parse(&text.to_string()).map_err(|e| e.to_string()),
                None => Ok(Value::Null),
            });
        });
        // SAFETY: no arguments, the main frame, and WebKit copies the block.
        unsafe {
            self.view
                .callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                    &body,
                    None,
                    None,
                    &self.world,
                    Some(&ran),
                );
        }
    }

    pub(super) fn shot(&self, widest: u32, done: Answer) {
        let points = self.view.bounds().size;
        let scale = self.native.backingScaleFactor();
        let pixels = NSSize::new(points.width * scale, points.height * scale);
        let done = Cell::new(Some(done));
        let taken = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
            let Some(done) = done.take() else { return };
            // SAFETY: WebKit gives a live picture or null.
            done(match unsafe { image.as_ref() } {
                Some(image) => picture(image, pixels, widest),
                None => Err(said(error)),
            });
        });
        // SAFETY: the default configuration is what is shown; WebKit copies the block.
        unsafe {
            self.view
                .takeSnapshotWithConfiguration_completionHandler(None, &taken);
        }
    }

    fn shown(&self) -> Result<(), String> {
        if self.native.isVisible() || self.native.isMiniaturized() {
            Ok(())
        } else {
            Err("the window is not shown".to_owned())
        }
    }

    /// Presses and releases a key.
    fn press(&self, stroke: &Stroke, held: &[Modifier]) -> Result<(), String> {
        let flags = held.iter().fold(stroke.flags, |all, m| {
            all | match m {
                Modifier::Control => NSEventModifierFlags::Control,
                Modifier::Alt => NSEventModifierFlags::Option,
                Modifier::Shift => NSEventModifierFlags::Shift,
                Modifier::Meta => NSEventModifierFlags::Command,
            }
        });
        // What `AppKit` puts in `characters` for these two.
        let characters = match u8::try_from(stroke.typed) {
            Ok(b'\t') if flags.contains(NSEventModifierFlags::Shift) => '\u{19}',
            Ok(c) if c.is_ascii_alphabetic() && flags.contains(NSEventModifierFlags::Control) => {
                char::from(c & 0x1f)
            }
            _ => stroke.typed,
        };
        let characters = NSString::from_str(characters.encode_utf8(&mut [0; 4]));
        let plain = NSString::from_str(stroke.typed.encode_utf8(&mut [0; 4]));
        self.native.makeFirstResponder(Some(&self.view));
        for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
            let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                kind,
                NSPoint::new(0.0, 0.0),
                flags,
                NSProcessInfo::processInfo().systemUptime(),
                self.native.windowNumber(),
                None,
                &characters,
                &plain,
                false,
                stroke.code,
            )
            .ok_or("the event could not be made")?;
            if kind == NSEventType::KeyDown {
                self.view.keyDown(&event);
            } else {
                self.view.keyUp(&event);
            }
        }
        Ok(())
    }
}

/// The window, not yet shown, of the agent browser's size in points.
fn new_window(mtm: MainThreadMarker) -> Retained<NSWindow> {
    let size = NSSize::new(f64::from(WINDOW_SIZE.0), f64::from(WINDOW_SIZE.1));
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable;
    // SAFETY: the designated initializer, on the main thread.
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), size),
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    // SAFETY: we hold it, so closing it must not release it.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&NSString::from_str(WINDOW_TITLE));
    window.setAcceptsMouseMovedEvents(true);
    window.center();
    window
}

/// wry puts a view of its own between the window's and the web view.
fn fill_parent(view: &WKWebView) {
    // SAFETY: a getter, on the main thread.
    if let Some(parent) = unsafe { view.superview() } {
        view.setFrame(parent.bounds());
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
    }
}

/// A page over the whole screen could look like anything. wry turns it on.
fn no_full_screen(view: &WKWebView) {
    // SAFETY: a getter, on the main thread.
    let configuration = unsafe { view.configuration() };
    // SAFETY: as above. The preferences are the view's own, not a copy.
    let preferences = unsafe { configuration.preferences() };
    if preferences.respondsToSelector(sel!(setElementFullscreenEnabled:)) {
        // SAFETY: the system has the setter (macOS 12.3).
        unsafe { preferences.setElementFullscreenEnabled(false) };
    }
}

/// Tells once when the window is closed. It gives what `Drop` takes back.
fn on_close(window: &NSWindow, told: &Rc<Told>) -> Retained<ProtocolObject<dyn NSObjectProtocol>> {
    let told = Cell::new(Some(Rc::clone(told)));
    let closed = RcBlock::new(move |_: NonNull<NSNotification>| {
        if let Some(told) = told.take() {
            told.closed();
        }
    });
    // SAFETY: a constant of AppKit's.
    let name = unsafe { NSWindowWillCloseNotification };
    // SAFETY: with no queue the block runs on the thread that posts, which for a window is the main one.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(name),
            Some(window.as_ref()),
            None,
            &closed,
        )
    }
}

/// Looks at the load again and again, until `invalidate`.
fn watch(view: &Retained<WKWebView>, load: &Rc<Load>, told: &Rc<Told>) -> Retained<NSTimer> {
    let (view, load, told) = (view.clone(), Rc::clone(load), Rc::clone(told));
    let look = RcBlock::new(move |_: NonNull<NSTimer>| {
        if !load.waiting.get() {
            return;
        }
        // SAFETY: a getter; the timer runs on the main thread.
        if unsafe { view.isLoading() } {
            load.idle.set(0);
        } else if load.idle.replace(1) != 0 {
            // At rest twice: a finish or a download would have been told by now.
            load.waiting.set(false);
            told.failed("the page could not be loaded");
        }
    });
    // SAFETY: the block is run by the run loop of this thread, the main one, which winit runs.
    unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(LOOK, true, &look) }
}

/// The words of an error that may be null.
fn said(error: *mut NSError) -> String {
    // SAFETY: WebKit gives a live error or null.
    unsafe { error.as_ref() }.map_or_else(
        || "WebKit gave no reason".to_owned(),
        |e| e.localizedDescription().to_string(),
    )
}

/// What a script threw.
fn thrown(error: &NSError) -> String {
    error
        .userInfo()
        .objectForKey(ns_string!("WKJavaScriptExceptionMessage"))
        .and_then(|m| m.downcast::<NSString>().ok())
        .map_or_else(
            || error.localizedDescription().to_string(),
            |m| m.to_string(),
        )
}

/// The snapshot as PNG, at most `widest` pixels wide. `pixels` is its own size on the screen.
fn picture(image: &NSImage, pixels: NSSize, widest: u32) -> Result<Value, String> {
    let whole = |v: f64| NSNumber::new_f64(v).integerValue();
    let width = whole(pixels.width.min(f64::from(widest)).round());
    let height =
        whole((pixels.height * pixels.width.min(f64::from(widest)) / pixels.width).round());
    if width <= 0 || height <= 0 {
        return Err("an empty picture".to_owned());
    }
    // SAFETY: a constant of AppKit's.
    let colors = unsafe { NSDeviceRGBColorSpace };
    // SAFETY: with no planes the bitmap makes its own memory, for the 4 samples of 8 bits said here.
    let bitmap = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            width,
            height,
            8,
            4,
            true,
            false,
            colors,
            0,
            0,
        )
    }
    .ok_or("no bitmap")?;
    let context =
        NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap).ok_or("no drawing")?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    // A new bitmap has a point for each pixel.
    image.drawInRect(NSRect::new(NSPoint::new(0.0, 0.0), bitmap.size()));
    NSGraphicsContext::restoreGraphicsState_class();
    // SAFETY: PNG takes no properties.
    let png = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }
    .ok_or("no PNG")?;
    let png = png.base64EncodedStringWithOptions(NSDataBase64EncodingOptions::empty());
    Ok(json!({ "png": png.to_string(), "width": width }))
}

/// FNV-1a of 128 bits: the same for one path at every start, which is all a data store's name needs.
fn digest(bytes: &[u8]) -> [u8; 16] {
    bytes
        .iter()
        .fold(
            0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128,
            |hash, &b| {
                (hash ^ u128::from(b)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b)
            },
        )
        .to_be_bytes()
}

/// A key of a US keyboard, as `AppKit` names it.
struct Stroke {
    /// The character, or `AppKit`'s own for a key without one.
    typed: char,
    /// The key's number on a Mac.
    code: u16,
    flags: NSEventModifierFlags,
}

/// No key: a character no US keyboard has.
const NO_KEY: u16 = 0x7f;

impl Stroke {
    const BACKSPACE: Self = Self::plain('\u{7f}', 51);
    const RETURN: Self = Self::plain('\r', 36);
    const TAB: Self = Self::plain('\t', 48);

    const fn plain(typed: char, code: u16) -> Self {
        Self {
            typed,
            code,
            flags: NSEventModifierFlags::empty(),
        }
    }

    /// The key of an Electron key name or a character.
    fn named(name: &str) -> Option<Self> {
        /// The numbers of F1 to F20; no Mac keyboard has more.
        const F: [u16; 20] = [
            122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80,
            90,
        ];
        let mut chars = name.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            return Some(Self::on_keyboard(c));
        }
        // The characters of the keys without one are AppKit's `NS...FunctionKey`.
        let function = |typed, code| Self {
            typed,
            code,
            flags: NSEventModifierFlags::Function,
        };
        let arrow = |typed, code| Self {
            typed,
            code,
            flags: NSEventModifierFlags::Function | NSEventModifierFlags::NumericPad,
        };
        Some(match name {
            "Backspace" => Self::BACKSPACE,
            "Tab" => Self::TAB,
            "Return" | "Enter" => Self::RETURN,
            "Escape" => Self::plain('\u{1b}', 53),
            "Space" => Self::on_keyboard(' '),
            "PageUp" => function('\u{f72c}', 116),
            "PageDown" => function('\u{f72d}', 121),
            "End" => function('\u{f72b}', 119),
            "Home" => function('\u{f729}', 115),
            "Left" => arrow('\u{f702}', 123),
            "Right" => arrow('\u{f703}', 124),
            "Down" => arrow('\u{f701}', 125),
            "Up" => arrow('\u{f700}', 126),
            "Insert" => function('\u{f727}', 114),
            "Delete" => function('\u{f728}', 117),
            f => {
                let n: usize = f.strip_prefix('F')?.parse().ok()?;
                let code = *F.get(n.checked_sub(1)?)?;
                function(char::from_u32(0xf703 + u32::try_from(n).ok()?)?, code)
            }
        })
    }

    /// The key that types `c` on a US keyboard.
    fn on_keyboard(c: char) -> Self {
        /// Without Shift, with Shift, the key's number.
        const KEYS: [(char, char, u16); 48] = [
            ('a', 'A', 0),
            ('s', 'S', 1),
            ('d', 'D', 2),
            ('f', 'F', 3),
            ('h', 'H', 4),
            ('g', 'G', 5),
            ('z', 'Z', 6),
            ('x', 'X', 7),
            ('c', 'C', 8),
            ('v', 'V', 9),
            ('b', 'B', 11),
            ('q', 'Q', 12),
            ('w', 'W', 13),
            ('e', 'E', 14),
            ('r', 'R', 15),
            ('y', 'Y', 16),
            ('t', 'T', 17),
            ('1', '!', 18),
            ('2', '@', 19),
            ('3', '#', 20),
            ('4', '$', 21),
            ('6', '^', 22),
            ('5', '%', 23),
            ('=', '+', 24),
            ('9', '(', 25),
            ('7', '&', 26),
            ('-', '_', 27),
            ('8', '*', 28),
            ('0', ')', 29),
            (']', '}', 30),
            ('o', 'O', 31),
            ('u', 'U', 32),
            ('[', '{', 33),
            ('i', 'I', 34),
            ('p', 'P', 35),
            ('l', 'L', 37),
            ('j', 'J', 38),
            ('\'', '"', 39),
            ('k', 'K', 40),
            (';', ':', 41),
            ('\\', '|', 42),
            (',', '<', 43),
            ('/', '?', 44),
            ('n', 'N', 45),
            ('m', 'M', 46),
            ('.', '>', 47),
            (' ', ' ', 49),
            ('`', '~', 50),
        ];
        let Some(&(plain, _, code)) = KEYS.iter().find(|k| k.0 == c || k.1 == c) else {
            return Self::plain(c, NO_KEY);
        };
        let flags = if c == plain {
            NSEventModifierFlags::empty()
        } else {
            NSEventModifierFlags::Shift
        };
        Self {
            typed: c,
            code,
            flags,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_store_names() {
        let at = |name| Stroke::named(name).map(|s| (s.typed, s.code));
        assert_eq!(at("?"), Some(('?', 44)));
        assert_eq!(at("F1"), Some(('\u{f704}', 122)));
        assert_eq!(at("F21"), None);
        assert_eq!(at("F0"), None);
        // FNV-1a's published value for "a".
        assert_eq!(
            digest(b"a"),
            0xd228_cb69_6f1a_8caf_7891_2b70_4e4a_8964_u128.to_be_bytes()
        );
    }
}
