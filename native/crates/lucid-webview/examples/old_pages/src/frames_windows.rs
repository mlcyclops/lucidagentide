// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Asks the gate about the navigations of frames, which `WebView2` tells about in an event of their own.

#![expect(unsafe_code, reason = "WebView2 has no safe interface")]

use std::rc::Rc;

use webview2_com::{NavigationStartingEventHandler, take_pwstr};
use windows::core::PWSTR;
use wry::{WebView, WebViewExtWindows as _};

use crate::gate::WindowGate;

/// Ask `gate` before any frame of `web` loads an address.
pub fn guard(web: &WebView, gate: Rc<WindowGate>) -> Result<(), String> {
    let mut token = 0;
    let handler = NavigationStartingEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut uri = PWSTR::null();
        // SAFETY: `args` is alive for the call, and `take_pwstr` frees the string WebView2 allocated.
        let to = unsafe {
            args.Uri(&raw mut uri)?;
            take_pwstr(uri)
        };
        let ok = gate.navigate(&to);
        crate::ev(
            "frame",
            serde_json::json!({ "ok": ok, "to": crate::shown_address(&to) }),
        );
        // SAFETY: as above.
        unsafe { args.SetCancel(!ok) }
    }));
    // SAFETY: called on the thread that made the view; WebView2 keeps the handler alive.
    unsafe {
        web.webview()
            .add_FrameNavigationStarting(&handler, &raw mut token)
    }
    .map_err(|e| e.to_string())
}
