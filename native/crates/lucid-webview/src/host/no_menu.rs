// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The system web view's own right-press menu is off in every view, as the Electron app shows none of
//! Chromium's. The page's `contextmenu` event still runs, so a menu a page draws itself keeps working.

use wry::{WebView, WebViewBuilder};

/// Before the view is built: `WebView2` has a setting for it.
pub(super) fn builder(builder: WebViewBuilder<'_>) -> WebViewBuilder<'_> {
    #[cfg(windows)]
    let builder = wry::WebViewBuilderExtWindows::with_default_context_menus(builder, false);
    builder
}

/// Once the view is built, for the systems without that setting.
pub(super) fn view(web: &WebView) {
    #[cfg(target_os = "linux")]
    {
        use webkit2gtk::WebViewExt as _;
        use wry::WebViewExtUnix as _;
        // `true` says the signal is handled, so WebKitGTK draws nothing.
        web.webview().connect_context_menu(|_, _, _, _| true);
    }
    #[cfg(target_os = "macos")]
    empty_the_menu();
    // Only Linux asks the view itself.
    #[cfg(not(target_os = "linux"))]
    let _ = web;
}

/// `WKWebView` has no setting for this on macOS. `AppKit` asks the view right before a menu opens, and a menu
/// with no entries does not open. wry's view class has no method of that name, so it gets one, once.
#[cfg(target_os = "macos")]
fn empty_the_menu() {
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{ClassType as _, msg_send, sel};

    type WillOpen = extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &AnyObject);

    extern "C-unwind" fn will_open(_: &AnyObject, _: Sel, menu: &AnyObject, _: &AnyObject) {
        // SAFETY: AppKit sends `willOpenMenu:withEvent:` an `NSMenu`, which takes `removeAllItems`.
        let () = unsafe { msg_send![menu, removeAllItems] };
    }

    let class: *const AnyClass = wry::WryWebView::class();
    // SAFETY: the runtime keeps a method as an untyped function and calls it with the arguments its type
    // string names, which are those of `WillOpen`.
    let imp = unsafe { std::mem::transmute::<WillOpen, Imp>(will_open) };
    // SAFETY: `class` is a registered class, the selector's signature is `v@:@@` as `imp` has it, and the call
    // changes nothing when the class already has the method.
    let _ = unsafe {
        objc2::ffi::class_addMethod(
            class.cast_mut(),
            sel!(willOpenMenu:withEvent:),
            imp,
            c"v@:@@".as_ptr(),
        )
    };
}
