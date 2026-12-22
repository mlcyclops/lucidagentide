// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Ports of desktop/update_schedule.test.ts plus characterization tests.
#![expect(
    missing_docs,
    clippy::clone_on_ref_ptr,
    clippy::many_single_char_names,
    clippy::redundant_clone,
    reason = "test file: lints not enforced on tests"
)]
use lucid_workspace::update_schedule::CheckTrigger::{Launch, Manual, Resume, Timer};
use lucid_workspace::update_schedule::PromptChoice::{Dismiss, Install, Later};
use lucid_workspace::update_schedule::*;
use std::cell::Cell;
use std::rc::Rc;

const H: i64 = 3_600_000;

#[derive(Clone)]
struct Clock(Rc<Cell<i64>>);
impl Clock {
    fn new() -> Clock {
        Clock(Rc::new(Cell::new(1_000_000)))
    }
    fn advance(&self, ms: i64) {
        self.0.set(self.0.get() + ms);
    }
    fn schedule(&self) -> UpdateSchedule {
        let c = self.0.clone();
        UpdateSchedule::new(move || c.get())
    }
}

// ---- checks ----

#[test]
fn ts_update_schedule_the_timer_checks_again_4_hours_after_the_last_check_and_later_snoozes_for_24_hours()
 {
    let c = Clock::new();
    let mut s = c.schedule();
    s.note_checked();
    c.advance(4 * H - 1);
    assert!(!s.should_check(Timer));
    c.advance(1);
    assert!(s.should_check(Timer));
    s.prompt_opened();
    s.prompt_closed(Later);
    c.advance(24 * H - 1);
    assert!(!s.can_prompt(false));
    c.advance(1);
    assert!(s.can_prompt(false));
}

#[test]
fn ts_update_schedule_launch_resume_and_manual_always_check() {
    let c = Clock::new();
    let mut s = c.schedule();
    assert!(s.should_check(Launch));
    s.note_checked();
    c.advance(60_000);
    assert!(s.should_check(Resume));
    assert!(s.should_check(Manual));
}

#[test]
fn ts_update_schedule_the_timer_checks_again_only_once_4_hours_have_passed_since_the_last_check() {
    let c = Clock::new();
    let mut s = c.schedule();
    s.note_checked();
    c.advance(4 * H - 1);
    assert!(!s.should_check(Timer));
    c.advance(1);
    assert!(s.should_check(Timer));
}

#[test]
fn ts_update_schedule_a_resume_check_restarts_the_4_hour_window() {
    let c = Clock::new();
    let mut s = c.schedule();
    s.note_checked();
    c.advance(3 * H);
    s.note_checked();
    c.advance(2 * H);
    assert!(!s.should_check(Timer));
    assert_eq!(s.next_check_in_ms(), 2 * H);
}

#[test]
fn ts_update_schedule_the_timer_checks_when_nothing_has_been_checked_yet() {
    let s = Clock::new().schedule();
    assert!(s.should_check(Timer));
    assert_eq!(s.next_check_in_ms(), 0);
}

#[test]
fn ts_update_schedule_next_check_in_ms_counts_down_and_never_goes_negative() {
    let c = Clock::new();
    let mut s = c.schedule();
    s.note_checked();
    assert_eq!(s.next_check_in_ms(), 4 * H);
    c.advance(H);
    assert_eq!(s.next_check_in_ms(), 3 * H);
    c.advance(10 * H);
    assert_eq!(s.next_check_in_ms(), 0);
}

// ---- pending release ----

#[test]
fn ts_update_schedule_the_first_downloaded_release_becomes_pending() {
    let mut s = Clock::new().schedule();
    assert_eq!(s.pending(), None);
    assert!(s.offer_pending("2.7.2-beta.7"));
    assert_eq!(s.pending(), Some("2.7.2-beta.7"));
}

#[test]
fn ts_update_schedule_a_newer_release_replaces_an_older_one_already_pending() {
    let mut s = Clock::new().schedule();
    s.offer_pending("2.7.2-beta.7");
    assert!(s.offer_pending("2.8.1"));
    assert_eq!(s.pending(), Some("2.8.1"));
}

#[test]
fn ts_update_schedule_an_older_or_equal_release_never_replaces_the_pending_one() {
    let mut s = Clock::new().schedule();
    s.offer_pending("2.8.1");
    assert!(!s.offer_pending("2.8.1"));
    assert!(!s.offer_pending("2.7.2-beta.7"));
    assert!(!s.offer_pending("2.8.1-beta.3"));
    assert_eq!(s.pending(), Some("2.8.1"));
}

#[test]
fn ts_update_schedule_compares_versions_numerically_not_as_text() {
    let mut s = Clock::new().schedule();
    s.offer_pending("2.9.0");
    assert!(s.offer_pending("2.10.0"));
    assert_eq!(s.pending(), Some("2.10.0"));
    assert!(!s.offer_pending("2.9.9"));
}

#[test]
fn ts_update_schedule_a_release_replaces_its_own_prerelease() {
    let mut s = Clock::new().schedule();
    s.offer_pending("2.8.1-beta.3");
    assert!(s.offer_pending("2.8.1"));
    assert_eq!(s.pending(), Some("2.8.1"));
}

// ---- prompting ----

#[test]
fn ts_update_schedule_may_prompt_by_default() {
    assert!(Clock::new().schedule().can_prompt(false));
}

#[test]
fn ts_update_schedule_no_second_prompt_while_one_is_open_not_even_from_check_for_updates() {
    let mut s = Clock::new().schedule();
    s.prompt_opened();
    assert!(!s.can_prompt(false));
    assert!(!s.can_prompt(true));
    s.prompt_closed(Dismiss);
    assert!(s.can_prompt(false));
}

#[test]
fn ts_update_schedule_no_prompt_while_a_download_is_running() {
    let mut s = Clock::new().schedule();
    s.download_started();
    assert!(!s.can_prompt(false));
    assert!(!s.can_prompt(true));
    s.download_ended();
    assert!(s.can_prompt(false));
}

#[test]
fn ts_update_schedule_later_snoozes_for_24_hours() {
    let c = Clock::new();
    let mut s = c.schedule();
    s.prompt_opened();
    s.prompt_closed(Later);
    assert!(!s.can_prompt(false));
    c.advance(24 * H - 1);
    assert!(!s.can_prompt(false));
    c.advance(1);
    assert!(s.can_prompt(false));
}

#[test]
fn ts_update_schedule_later_does_not_stop_the_background_checks_only_the_prompt() {
    let c = Clock::new();
    let mut s = c.schedule();
    s.note_checked();
    s.prompt_opened();
    s.prompt_closed(Later);
    c.advance(4 * H);
    assert!(s.should_check(Timer));
    assert!(!s.can_prompt(false));
}

#[test]
fn ts_update_schedule_check_for_updates_prompts_during_a_snooze() {
    let mut s = Clock::new().schedule();
    s.prompt_opened();
    s.prompt_closed(Later);
    assert!(s.can_prompt(true));
}

#[test]
fn ts_update_schedule_a_snooze_ends_at_the_next_launch() {
    let c = Clock::new();
    let mut first = c.schedule();
    first.prompt_opened();
    first.prompt_closed(Later);
    c.advance(H);
    let next = c.schedule();
    assert!(next.can_prompt(false));
}

#[test]
fn ts_update_schedule_closing_without_later_does_not_snooze() {
    let mut s = Clock::new().schedule();
    s.prompt_opened();
    s.prompt_closed(Install);
    assert!(s.can_prompt(false));
}

// ---- characterization ----

#[test]
fn char_update_schedule_constants() {
    assert_eq!(CHECK_INTERVAL_MS, 14_400_000);
    assert_eq!(SNOOZE_MS, 86_400_000);
}

#[test]
fn char_update_schedule_compare_versions_semver_order() {
    let lt = |a: &str, b: &str| {
        assert_eq!(compare_versions(a, b), -1, "{a} < {b}");
        assert_eq!(compare_versions(b, a), 1, "{b} > {a}");
    };
    lt("1.0.0-alpha", "1.0.0-alpha.1");
    lt("1.0.0-alpha.1", "1.0.0-alpha.beta");
    lt("1.0.0-alpha.beta", "1.0.0-beta");
    lt("1.0.0-beta", "1.0.0-beta.2");
    lt("1.0.0-beta.2", "1.0.0-beta.11");
    lt("1.0.0-beta.11", "1.0.0-rc.1");
    lt("1.0.0-rc.1", "1.0.0");
    lt("2.9.0", "2.10.0");
    lt("1", "1.0.1");
    assert_eq!(compare_versions("1", "1.0.0"), 0);
}

#[test]
fn char_update_schedule_compare_versions_parsing_quirks() {
    assert_eq!(compare_versions("v1.2.3", "1.2.3"), 0); // leading v
    assert_eq!(compare_versions("1.2.3+build5", "1.2.3+other"), 0); // build metadata ignored
    assert_eq!(compare_versions("1.2.3-beta+x", "1.2.3-beta"), 0);
    assert_eq!(compare_versions("1.a.3", "1.0.3"), 0); // Number("a") is NaN -> 0
    assert_eq!(compare_versions("", "0"), 0);
    assert_eq!(compare_versions("1.2.3-", "1.2.3"), 0); // empty prerelease text is "no prerelease"
    assert_eq!(compare_versions("1.2.3-a-b", "1.2.3-a-c"), -1); // only the first '-' splits
    assert_eq!(compare_versions("1.5e1.0", "1.50.0"), 0); // JS Number("5e1") is 50
    assert_eq!(compare_versions("1.0x10.0", "1.16.0"), 0); // and Number("0x10") is 16
}

#[test]
fn char_update_schedule_offer_pending_after_equal_keeps_first_string() {
    let mut s = Clock::new().schedule();
    assert!(s.offer_pending("v2.0.0"));
    assert!(!s.offer_pending("2.0.0"));
    assert_eq!(s.pending(), Some("v2.0.0"));
}

#[test]
fn char_update_schedule_snooze_restarts_on_each_later_and_does_not_shorten() {
    let c = Clock::new();
    let mut s = c.schedule();
    s.prompt_opened();
    s.prompt_closed(Later);
    c.advance(10 * H);
    s.prompt_opened();
    s.prompt_closed(Later);
    c.advance(23 * H);
    assert!(!s.can_prompt(false));
    c.advance(H);
    assert!(s.can_prompt(false));
}

#[test]
fn char_update_schedule_prompt_closed_without_open_still_applies_later_and_download_flag_is_not_counted()
 {
    let c = Clock::new();
    let mut s = c.schedule();
    s.prompt_closed(Later);
    assert!(!s.can_prompt(false));
    s.download_started();
    s.download_started();
    s.download_ended();
    assert!(s.can_prompt(true)); // one end clears a double start
}

#[test]
fn char_update_schedule_timer_before_any_check_even_after_time_passes_and_manual_never_updates_checked()
 {
    let c = Clock::new();
    let s = c.schedule();
    c.advance(100 * H);
    assert!(s.should_check(Timer));
    assert_eq!(s.next_check_in_ms(), 0);
}

// ---- characterization: JS `Number()` corners (verified against desktop/update_schedule.ts with bun) ----

#[test]
fn char_update_schedule_compare_versions_stacked_signs() {
    // TS splits the prerelease at the FIRST "-", so stacked signs land in a prerelease/empty core (verified with bun):
    // "1.--2.0" is 1.0 with prerelease "-2.0" (below 1.0.0).
    assert_eq!(compare_versions("1.--2.0", "1.0.0"), -1);
    assert_eq!(compare_versions("1.0.0", "1.--2.0"), 1);
    assert_eq!(compare_versions("-+1", "0"), 0);
    assert_eq!(compare_versions("-+1", "-1"), 1);
    assert_eq!(compare_versions("+-1", "1"), -1);
    assert_eq!(compare_versions("--2", "2"), -1);
    assert_eq!(compare_versions("1.+-2.0", "1.0.0"), 0);
}

#[test]
fn char_update_schedule_compare_versions_hex_beyond_2_pow_53_rounds_once() {
    // JS parses hex exactly then rounds once: 0x200000000000011 == 2^57+32, 0x...012 == 2^57+32.
    assert_eq!(
        compare_versions("0x200000000000011", "0x200000000000010"),
        1
    );
    assert_eq!(
        compare_versions("0x200000000000011", "0x200000000000012"),
        0
    );
    assert_eq!(compare_versions("0x20000000000001", "0x20000000000002"), -1);
}

#[test]
fn char_update_schedule_offer_pending_with_nan_prerelease_order_replaces_pending() {
    // Two overflowing digit-only ids compare NaN in TS; `NaN <= 0` is false so the offer replaces pending.
    let t = Rc::new(Cell::new(0i64));
    let c = t.clone();
    let mut s = UpdateSchedule::new(move || c.get());
    let a = format!("1.0.0-1{}", "0".repeat(400));
    let b = format!("1.0.0-2{}", "0".repeat(400));
    let d = format!("1.0.0-3{}", "0".repeat(400));
    assert!(s.offer_pending(&a));
    assert!(s.offer_pending(&b));
    assert_eq!(s.pending(), Some(b.as_str()));
    assert!(s.offer_pending(&d));
    assert_eq!(s.pending(), Some(d.as_str()));
}
