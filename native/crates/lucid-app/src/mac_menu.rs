// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! macOS: winit's menu stays (Hide, Hide Others, Show All), but its Quit item ends the app with
//! `terminate:`, which asks the window nothing. The item, and with it Cmd+Q, is pointed at this
//! app instead, which asks for a close like any other. Not run on macOS from this tree.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, mutability, sel};
use objc2_app_kit::NSApplication;
use objc2_foundation::{MainThreadMarker, NSObject};

/// What the Quit item does.
type Ask = Box<dyn Fn()>;

declare_class!(
    struct Quit;

    // SAFETY: NSObject asks nothing of a subclass, and `Quit` has no `Drop`.
    unsafe impl ClassType for Quit {
        type Super = NSObject;
        type Mutability = mutability::MainThreadOnly;
        const NAME: &'static str = "LucidQuit";
    }

    impl DeclaredClass for Quit {
        type Ivars = Ask;
    }

    unsafe impl Quit {
        #[method(lucidQuit:)]
        fn quit(&self, _sender: Option<&AnyObject>) {
            (self.ivars())();
        }
    }
);

/// Makes the menu's Quit call `ask`. Call it on the main thread once the menu is there; without
/// one, nothing changes.
pub(crate) fn quit_asks(ask: impl Fn() + 'static) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: read on the main thread, which `mtm` proves.
    let Some(bar) = (unsafe { NSApplication::sharedApplication(mtm).mainMenu() }) else {
        return;
    };
    let ask: Ask = Box::new(ask);
    let this = mtm.alloc::<Quit>().set_ivars(ask);
    // SAFETY: `init` of NSObject on a freshly allocated object.
    let target: Retained<Quit> = unsafe { msg_send_id![super(this), init] };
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
        // SAFETY: the target outlives the menu (forgotten below) and answers the action set next.
        unsafe { item.setTarget(Some(&target)) };
        // SAFETY: `lucidQuit:` is declared on the target with an action's signature.
        unsafe { item.setAction(Some(sel!(lucidQuit:))) };
    }
    // A menu item does not keep its target alive.
    std::mem::forget(target);
}
