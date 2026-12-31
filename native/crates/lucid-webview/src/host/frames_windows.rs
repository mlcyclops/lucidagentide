// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Asks about the navigations of frames, which `WebView2` tells about in an event of their own.

use webview2_com::{NavigationStartingEventHandler, take_pwstr};
use windows::core::PWSTR;
use wry::{WebView, WebViewExtWindows as _};

/// Ask `may_go` before any frame of `web` loads an address.
pub(super) fn guard(web: &WebView, may_go: impl Fn(&str) -> bool + 'static) -> Result<(), String> {
    let mut token = 0;
    let handler = NavigationStartingEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut uri = PWSTR::null();
        // SAFETY: `args` is alive for the call, and `uri` is a place for one string.
        unsafe { args.Uri(&raw mut uri) }?;
        let ok = may_go(&take_pwstr(uri));
        // SAFETY: `args` is alive for the call.
        unsafe { args.SetCancel(!ok) }
    }));
    // SAFETY: called on the thread that made the view; WebView2 keeps the handler alive.
    unsafe {
        web.webview()
            .add_FrameNavigationStarting(&handler, &raw mut token)
    }
    .map_err(|e| e.to_string())
}
