// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/browser_control.test.ts` (P-BROWSER.1) plus expiry and drop edges. A TS promise is a
//! [`BrowserControl::wait_result`] handle here: registered at once, waited on later.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lucid_features::browser_control::{
    BrowserButton, BrowserCommand, BrowserCommandResult, BrowserControl, BrowserOp, BrowserStatus,
    BrowserStatusPatch, PENDING_TTL_MS,
};
use serde_json::json;

const SECOND: Duration = Duration::from_secs(1);

fn command(id: &str, op: BrowserOp) -> BrowserCommand {
    BrowserCommand::new(id, op)
}

fn ok() -> BrowserCommandResult {
    BrowserCommandResult {
        ok: true,
        ..BrowserCommandResult::default()
    }
}

fn ids(commands: &[BrowserCommand]) -> Vec<&str> {
    commands.iter().map(|c| c.id.as_str()).collect()
}

#[test]
fn ts_queue_drains_in_order_and_clears() {
    let c = BrowserControl::default();
    c.enqueue(BrowserCommand {
        url: Some("https://one.test".to_owned()),
        ..command("a", BrowserOp::Open)
    });
    c.enqueue(command("b", BrowserOp::Capture));
    c.enqueue(BrowserCommand {
        dy: Some(800.0),
        ..command("c", BrowserOp::Scroll)
    });
    assert_eq!(ids(&c.drain()), ["a", "b", "c"]);
    assert_eq!(c.drain().len(), 0);
}

#[test]
fn ts_queue_input_ops_carry_their_fields_through_the_drain() {
    let c = BrowserControl::default();
    c.enqueue(BrowserCommand {
        x: Some(412.0),
        y: Some(96.0),
        button: Some(BrowserButton::Right),
        ..command("k1", BrowserOp::Click)
    });
    c.enqueue(BrowserCommand {
        text: Some("hello world".to_owned()),
        press_enter: Some(true),
        ..command("k2", BrowserOp::Type)
    });
    c.enqueue(BrowserCommand {
        x: Some(10.0),
        y: Some(20.0),
        to_x: Some(300.0),
        to_y: Some(25.0),
        ..command("k5", BrowserOp::Drag)
    });
    c.enqueue(BrowserCommand {
        keys: Some("Control+a".to_owned()),
        ..command("k6", BrowserOp::Keys)
    });
    // The executor reads them as the TS wrote them.
    assert_eq!(
        serde_json::to_value(c.drain()).unwrap(),
        json!([
            { "id": "k1", "op": "click", "x": 412, "y": 96, "button": "right" },
            { "id": "k2", "op": "type", "text": "hello world", "pressEnter": true },
            { "id": "k5", "op": "drag", "x": 10, "y": 20, "toX": 300, "toY": 25 },
            { "id": "k6", "op": "keys", "keys": "Control+a" },
        ])
    );
}

#[test]
fn ts_queue_a_click_settles_through_the_mailbox() {
    let c = BrowserControl::default();
    c.enqueue(command("k3", BrowserOp::Click));
    c.drain();
    let settled = c.wait_result("k3");
    c.complete(
        "k3",
        BrowserCommandResult {
            url: Some("https://one.test/next".to_owned()),
            ..ok()
        },
    );
    let r = settled.wait(SECOND);
    assert!(r.ok);
    assert_eq!(r.url.as_deref(), Some("https://one.test/next"));
}

#[test]
fn ts_queue_the_kill_switch_fails_a_queued_type_command() {
    let c = BrowserControl::default();
    c.enqueue(command("k4", BrowserOp::Type));
    c.drain();
    let settled = c.wait_result("k4");
    c.fail_all("browser closed by user");
    let r = settled.wait(SECOND);
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("browser closed by user"));
}

#[test]
fn ts_queue_a_close_stays_queued_through_the_kill_switch() {
    let c = BrowserControl::default();
    c.enqueue(command("x1", BrowserOp::Capture));
    c.enqueue(command("x2", BrowserOp::Close));
    c.fail_all("browser window closed");
    assert_eq!(ids(&c.drain()), ["x2"]);
}

#[test]
fn ts_queue_wait_before_complete_gets_the_executors_result() {
    let c = Arc::new(BrowserControl::default());
    c.enqueue(command("w1", BrowserOp::Capture));
    c.drain();
    let settled = c.wait_result("w1");
    let other = c.wait_result("w1");
    let executor = {
        let c = Arc::clone(&c);
        std::thread::spawn(move || {
            c.complete(
                "w1",
                BrowserCommandResult {
                    title: Some("Page".to_owned()),
                    ..ok()
                },
            );
        })
    };
    let r = settled.wait(Duration::from_secs(30));
    assert!(r.ok);
    assert_eq!(r.title.as_deref(), Some("Page"));
    // Every waiter is woken.
    assert_eq!(other.wait(Duration::from_secs(30)), r);
    executor.join().unwrap();
}

#[test]
fn ts_queue_complete_before_wait_parks_the_result() {
    let c = BrowserControl::default();
    c.enqueue(command("w2", BrowserOp::Open));
    c.complete(
        "w2",
        BrowserCommandResult {
            error: Some("load failed".to_owned()),
            ..BrowserCommandResult::default()
        },
    );
    let r = c.wait_result("w2").wait(SECOND);
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("load failed"));
    // Consumed: the next waiter times out.
    let again = c.wait_result("w2").wait(Duration::from_millis(1));
    assert!(!again.ok);
}

#[test]
fn ts_queue_times_out_cleanly_and_a_late_complete_is_parked() {
    let c = BrowserControl::default();
    c.enqueue(command("slow", BrowserOp::Capture));
    let r = c.wait_result("slow").wait(Duration::from_millis(20));
    assert!(!r.ok);
    assert_eq!(
        r.error.as_deref(),
        Some("timed out waiting for the browser window")
    );
    c.complete("slow", ok());
    assert!(c.wait_result("slow").wait(SECOND).ok);
}

#[test]
fn ts_queue_a_command_nobody_answered_in_time_is_not_handed_out_later() {
    let c = BrowserControl::default();
    c.enqueue(command("slow", BrowserOp::Click));
    c.enqueue(command("shut", BrowserOp::Close));
    for id in ["slow", "shut"] {
        assert!(!c.wait_result(id).wait(Duration::from_millis(1)).ok);
    }
    // A close stays: a window that was too busy to take it must still get it.
    assert_eq!(ids(&c.drain()), ["shut"]);
}

#[test]
fn ts_queue_the_kill_switch_fails_every_waiter_and_drops_the_queue() {
    let c = BrowserControl::default();
    c.enqueue(command("k1", BrowserOp::Capture));
    c.enqueue(command("k2", BrowserOp::Scroll));
    let (w1, w2) = (c.wait_result("k1"), c.wait_result("k2"));
    c.fail_all("browser closed by user");
    for w in [w1, w2] {
        assert_eq!(
            w.wait(SECOND).error.as_deref(),
            Some("browser closed by user")
        );
    }
    assert_eq!(c.drain().len(), 0);
}

#[test]
fn an_abandoned_waiter_does_not_take_a_later_result() {
    let c = BrowserControl::default();
    c.enqueue(command("a", BrowserOp::Capture));
    drop(c.wait_result("a"));
    c.complete("a", ok());
    assert!(c.wait_result("a").wait(SECOND).ok);
}

#[test]
fn an_unclaimed_result_expires() {
    let now = Arc::new(AtomicU64::new(1000));
    let clock = Arc::clone(&now);
    let c = BrowserControl::with_clock(Box::new(move || {
        u32::try_from(clock.load(Ordering::Relaxed))
            .map(f64::from)
            .unwrap()
    }));
    c.enqueue(command("old", BrowserOp::Capture));
    c.complete("old", ok());
    now.store(1000 + u64::from(PENDING_TTL_MS), Ordering::Relaxed);
    c.enqueue(command("new", BrowserOp::Capture));
    assert!(c.wait_result("old").wait(SECOND).ok, "not past its time");
    c.complete("old", ok());
    now.store(2000 + 2 * u64::from(PENDING_TTL_MS), Ordering::Relaxed);
    c.enqueue(command("newer", BrowserOp::Capture));
    assert!(!c.wait_result("old").wait(Duration::from_millis(1)).ok);
}

#[test]
fn ts_status_starts_inactive_and_patches_merge() {
    let c = BrowserControl::default();
    assert_eq!(c.status(), BrowserStatus::default());
    assert!(!c.status().active && c.status().started_at.is_none());
    c.set_status(BrowserStatusPatch {
        active: Some(true),
        title: Some("Example".to_owned()),
        url: Some("https://example.test".to_owned()),
        started_at: Some(Some(123.0)),
        shots: Some(0),
    });
    assert!(c.status().active);
    c.set_status(BrowserStatusPatch {
        shots: Some(c.status().shots + 1),
        ..BrowserStatusPatch::default()
    });
    assert_eq!(c.status().shots, 1);
    assert_eq!(c.status().title, "Example");
    c.set_status(BrowserStatusPatch {
        active: Some(false),
        ..BrowserStatusPatch::default()
    });
    assert!(!c.status().active);
    assert_eq!(c.status().url, "https://example.test");
}

#[test]
fn ts_status_is_a_copy() {
    let c = BrowserControl::default();
    let mut copy = c.status();
    copy.active = true;
    copy.shots = 99;
    assert_eq!(c.status(), BrowserStatus::default());
    assert_eq!(
        serde_json::to_value(c.status()).unwrap(),
        json!({ "active": false, "title": "", "url": "", "startedAt": null, "shots": 0 })
    );
}

#[test]
fn ts_status_latest_shot_is_kept_and_cleared() {
    let c = BrowserControl::default();
    assert_eq!(c.latest_shot(), None);
    c.set_latest_shot(Some("data:image/png;base64,QQ==".to_owned()));
    assert_eq!(
        c.latest_shot().as_deref(),
        Some("data:image/png;base64,QQ==")
    );
    c.set_latest_shot(None);
    assert_eq!(c.latest_shot(), None);
}

#[test]
fn ts_status_activity_advances_on_queue_traffic() {
    let c = BrowserControl::default();
    assert_eq!(c.last_activity_at().to_bits(), 0.0_f64.to_bits());
    let before = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
        * 1000.0;
    c.enqueue(command("t", BrowserOp::Close));
    assert!(c.last_activity_at() >= before.floor());
}

#[test]
fn debug_output_does_not_print_typed_text_addresses_or_pictures() {
    let c = BrowserControl::default();
    let typed = BrowserCommand {
        text: Some("SECRET".to_owned()),
        url: Some("https://x.test/?t=SECRET".to_owned()),
        keys: Some("SECRET".to_owned()),
        ..command("a", BrowserOp::Type)
    };
    let result = BrowserCommandResult {
        png: Some("SECRET".to_owned()),
        url: Some("SECRET".to_owned()),
        title: Some("SECRET".to_owned()),
        error: Some("SECRET".to_owned()),
        ..ok()
    };
    c.set_status(BrowserStatusPatch {
        url: Some("SECRET".to_owned()),
        title: Some("SECRET".to_owned()),
        ..BrowserStatusPatch::default()
    });
    c.set_latest_shot(Some("SECRET".to_owned()));
    c.enqueue(typed.clone());
    let patch = BrowserStatusPatch {
        url: Some("SECRET".to_owned()),
        ..BrowserStatusPatch::default()
    };
    let shown = format!("{typed:?} {result:?} {:?} {patch:?} {c:?}", c.status());
    assert!(!shown.contains("SECRET"), "{shown}");
}
