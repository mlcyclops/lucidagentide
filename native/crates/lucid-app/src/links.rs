// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid://auth` links, the answer of the hosted sign-in (ADR-0206). `desktop/main.ts` passes one on from the first
//! start's arguments, from a later start and, on macOS, from `open-url`; `handleAuthCallback` of the old window then
//! hands the sign-in to the engine. Here every way ends in one queue, which [`serve`] empties once the engine is up.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use lucid_api::providers::TokenRecord;
use lucid_shell::os::deep_link::{AUTH_PROTOCOL, first_auth_url};
use lucid_ui::areas::skills_plugins::market::parse_auth_callback;
use lucid_ui::areas::{Engine as _, EngineCall};
use lucid_ui::engine::ApiEngine;

/// How often a waiting thread looks whether the run is ending.
const LOOK: Duration = Duration::from_millis(200);

/// What became of a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The engine holds the sign-in.
    SignedIn,
    /// The engine did not take it.
    Refused,
}

/// Queues the link among a start's arguments, when there is one.
pub(crate) fn queue(args: &[String], links: &Sender<String>) {
    if let Some(url) = first_auth_url(args, AUTH_PROTOCOL) {
        // The queue lives as long as the run.
        let _ = links.send(url.to_owned());
    }
}

/// The call that hands the sign-in of `url` to the engine's custody (`marketAuthPut`); `None` for a link that is no
/// sign-in with a token.
fn custody(url: &str, now_ms: f64) -> Option<EngineCall> {
    let link = parse_auth_callback(url, now_ms)?;
    let mut record = TokenRecord::new(link.id_token, link.expires_at);
    record.email = link.email;
    record.refresh_token = link.refresh_token;
    record.drive_token = link.drive_token;
    record.drive_expires_at = link.drive_expires_at;
    Some(EngineCall::post(
        "/api/market/auth",
        serde_json::json!({ "record": record }).to_string(),
    ))
}

/// Hands each queued link to `engine` and tells `done` what became of it, until `ending`.
pub(crate) fn serve(
    links: &Receiver<String>,
    engine: &ApiEngine,
    ending: &Arc<AtomicBool>,
    done: impl Fn(Outcome),
) {
    while !ending.load(Ordering::SeqCst) {
        let url = match links.recv_timeout(LOOK) {
            Ok(url) => url,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
        let Some(call) = custody(&url, now) else {
            continue;
        };
        // A link can arrive while the engine starts again.
        while !engine.is_running() && !ending.load(Ordering::SeqCst) {
            std::thread::sleep(LOOK);
        }
        let taken = engine.ask(call).is_ok_and(|reply| {
            serde_json::from_str::<serde_json::Value>(&reply)
                .is_ok_and(|reply| !reply["data"].is_null())
        });
        done(if taken {
            Outcome::SignedIn
        } else {
            Outcome::Refused
        });
    }
}

/// macOS gives a link to the running app as an Apple event, not as an argument. Never run on macOS.
#[cfg(target_os = "macos")]
pub(crate) mod apple {
    use std::sync::mpsc::Sender;

    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{ClassType, DeclaredClass, declare_class, msg_send, msg_send_id, mutability, sel};
    use objc2_app_kit::NSApplicationWillFinishLaunchingNotification;
    use objc2_foundation::{
        MainThreadMarker, NSNotification, NSNotificationCenter, NSObject, NSString,
    };

    /// `kInternetEventClass` and `kAEGetURL`, both `'GURL'`.
    const GET_URL: u32 = u32::from_be_bytes(*b"GURL");
    /// `keyDirectObject`, `'----'`.
    const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

    declare_class!(
        struct Opener;

        // SAFETY: NSObject asks nothing of a subclass, and `Opener` has no `Drop`.
        unsafe impl ClassType for Opener {
            type Super = NSObject;
            type Mutability = mutability::MainThreadOnly;
            const NAME: &'static str = "LucidOpener";
        }

        impl DeclaredClass for Opener {
            type Ivars = Sender<String>;
        }

        unsafe impl Opener {
            /// The system installs its own handler while the app finishes launching; this one goes in just before.
            #[method(lucidWillLaunch:)]
            fn will_launch(&self, _note: &NSNotification) {
                // SAFETY: the class method takes nothing and answers the one manager of the process.
                let manager: Retained<AnyObject> = unsafe {
                    msg_send_id![
                        objc2::class!(NSAppleEventManager),
                        sharedAppleEventManager
                    ]
                };
                let handler: &AnyObject = self;
                // SAFETY: the manager's documented registration; `self` lives as long as the run.
                unsafe {
                    let () = msg_send![
                        &manager,
                        setEventHandler: handler,
                        andSelector: sel!(lucidOpen:reply:),
                        forEventClass: GET_URL,
                        andEventID: GET_URL,
                    ];
                }
            }

            #[method(lucidOpen:reply:)]
            fn open(&self, event: &AnyObject, _reply: &AnyObject) {
                // SAFETY: `event` is the NSAppleEventDescriptor of a GetURL event.
                let direct: Option<Retained<AnyObject>> =
                    unsafe { msg_send_id![event, paramDescriptorForKeyword: DIRECT_OBJECT] };
                // SAFETY: the parameter is an NSAppleEventDescriptor too; `stringValue` may be nil.
                let url: Option<Retained<NSString>> =
                    direct.and_then(|d| unsafe { msg_send_id![&d, stringValue] });
                if let Some(url) = url {
                    super::queue(&[url.to_string()], self.ivars());
                }
            }
        }
    );

    /// Queues the links the system gives this app. Call once on the main thread, before the window's event loop.
    pub(crate) fn watch(links: Sender<String>) {
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        let opener = main.alloc::<Opener>().set_ivars(links);
        // SAFETY: `init` of NSObject.
        let opener: Retained<Opener> = unsafe { msg_send_id![super(opener), init] };
        // SAFETY: a constant string of AppKit, there from the app's start to its end.
        let launching = unsafe { NSApplicationWillFinishLaunchingNotification };
        // SAFETY: the class method takes nothing and answers the one center of the process.
        let center = unsafe { NSNotificationCenter::defaultCenter() };
        // SAFETY: the selector is the method above, which takes the notification.
        unsafe {
            center.addObserver_selector_name_object(
                &opener,
                sel!(lucidWillLaunch:),
                Some(launching),
                None,
            );
        }
        // The system calls it until the app ends.
        std::mem::forget(opener);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_among_the_arguments_is_queued_and_a_sign_in_goes_to_custody() {
        let (tx, rx) = std::sync::mpsc::channel();
        queue(&["/opt/app".to_owned(), "--x".to_owned()], &tx);
        assert!(rx.try_recv().is_err(), "no link, nothing queued");
        queue(
            &[
                "/opt/app".to_owned(),
                "lucid://auth?token=t&exp=100".to_owned(),
            ],
            &tx,
        );
        let url = rx.try_recv().expect("queued");
        let call = custody(&url, 0.0).expect("a sign-in");
        assert_eq!(
            (call.method, call.path.as_str()),
            (lucid_ui::areas::Method::Post, "/api/market/auth")
        );
        let body: serde_json::Value =
            serde_json::from_str(call.body.as_deref().expect("body")).expect("json");
        assert_eq!(body["record"]["idToken"], "t");
        assert_eq!(body["record"]["expiresAt"], 100_000.0);
        assert!(custody("lucid://auth?email=a", 0.0).is_none(), "no token");
    }
}
