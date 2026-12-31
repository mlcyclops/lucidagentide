// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! macOS: winit's menu stays (Hide, Hide Others, Show All), but its Quit item ends the app with
//! `terminate:`, which asks the window nothing. The item, and with it Cmd+Q, is pointed at this
//! app instead, which asks for a close like any other. The Dock's Quit, a logout and a shutdown
//! still `terminate:`, which never returns to `main`: the run is ended when the app says it will
//! terminate. Never run on macOS.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, mutability, sel};
use objc2_app_kit::{NSApplication, NSApplicationWillTerminateNotification};
use objc2_foundation::{MainThreadMarker, NSNotification, NSNotificationCenter, NSObject};

/// What the two messages do.
struct Asks {
    /// The menu's Quit.
    quit: Box<dyn Fn()>,
    /// The app is about to terminate.
    end: Box<dyn Fn()>,
}

declare_class!(
    struct Quit;

    // SAFETY: NSObject asks nothing of a subclass, and `Quit` has no `Drop`.
    unsafe impl ClassType for Quit {
        type Super = NSObject;
        type Mutability = mutability::MainThreadOnly;
        const NAME: &'static str = "LucidQuit";
    }

    impl DeclaredClass for Quit {
        type Ivars = Asks;
    }

    unsafe impl Quit {
        #[method(lucidQuit:)]
        fn quit(&self, _sender: Option<&AnyObject>) {
            (self.ivars().quit)();
        }

        #[method(lucidEnd:)]
        fn end(&self, _note: &NSNotification) {
            (self.ivars().end)();
        }
    }
);

/// Makes the menu's Quit call `quit`, and calls `end` when the app is about to terminate. Call
/// it on the main thread once the menu is there.
pub(crate) fn heed(quit: impl Fn() + 'static, end: impl Fn() + 'static) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let this = mtm.alloc::<Quit>().set_ivars(Asks {
        quit: Box::new(quit),
        end: Box::new(end),
    });
    // SAFETY: `init` of NSObject on a freshly allocated object.
    let target: Retained<Quit> = unsafe { msg_send_id![super(this), init] };
    // Neither a menu item nor the notification center keeps its target alive.
    let target: &'static Quit = Box::leak(Box::new(target));
    // SAFETY: a constant AppKit sets before the app runs.
    let terminating = unsafe { NSApplicationWillTerminateNotification };
    // SAFETY: the process's own notification center.
    let center = unsafe { NSNotificationCenter::defaultCenter() };
    // SAFETY: the observer lives for good and `lucidEnd:` takes a notification.
    unsafe {
        center.addObserver_selector_name_object(target, sel!(lucidEnd:), Some(terminating), None);
    }
    // SAFETY: read on the main thread, which `mtm` proves.
    let Some(bar) = (unsafe { NSApplication::sharedApplication(mtm).mainMenu() }) else {
        return;
    };
    // SAFETY: the app's own menu, on the main thread; the first item holds the app menu.
    let Some(first) = (unsafe { bar.itemAtIndex(0) }) else {
        return;
    };
    // SAFETY: as above.
    let Some(menu) = (unsafe { first.submenu() }) else {
        return;
    };
    // SAFETY: as above.
    let count = unsafe { menu.numberOfItems() };
    for at in 0..count {
        // SAFETY: `at` is below the menu's item count.
        let Some(item) = (unsafe { menu.itemAtIndex(at) }) else {
            continue;
        };
        // SAFETY: a read on the main thread.
        if unsafe { item.action() } != Some(sel!(terminate:)) {
            continue;
        }
        // SAFETY: the target lives for good and answers the action set next.
        unsafe { item.setTarget(Some(target)) };
        // SAFETY: `lucidQuit:` is declared on the target with an action's signature.
        unsafe { item.setAction(Some(sel!(lucidQuit:))) };
    }
}
