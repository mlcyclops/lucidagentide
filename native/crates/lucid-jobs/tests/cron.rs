//! Ports of desktop/cron.test.ts (`ts_`) plus characterization tests (`char_`).
use jiff::tz::TimeZone;
use jiff::{Zoned, civil};
use lucid_jobs::cron::*;
use std::collections::BTreeSet;

fn utc() -> TimeZone {
    TimeZone::UTC
}
fn ny() -> TimeZone {
    TimeZone::get("America/New_York").expect("bundled tzdb has America/New_York")
}
fn at(tz: TimeZone, y: i16, mo: i8, d: i8, h: i8, mi: i8) -> Zoned {
    civil::date(y, mo, d)
        .at(h, mi, 0, 0)
        .to_zoned(tz)
        .expect("unambiguous local time")
}
fn wall(d: Option<Zoned>) -> Option<String> {
    d.map(|d| d.strftime("%Y-%m-%d %H:%M").to_string())
}
fn v(s: &BTreeSet<u32>) -> Vec<u32> {
    s.iter().copied().collect()
}

#[test]
fn ts_cron_parse_cron_accepts_lists_ranges_steps_and_macros_sunday_is_0_or_7() {
    let f = parse_cron("*/15 9-17 1,15 * 1-5").unwrap();
    assert_eq!(v(&f.minute), [0, 15, 30, 45]);
    assert_eq!(v(&f.hour), (9..=17).collect::<Vec<_>>());
    assert_eq!(v(&f.dom), [1, 15]);
    assert!(!f.dom_any);
    assert!(!f.dow_any);
    assert_eq!(v(&parse_cron("0 0 * * 7").unwrap().dow), [0]);
    assert_eq!(parse_cron("@daily"), parse_cron("0 0 * * *"));
    assert_eq!(parse_cron("@hourly"), parse_cron("0 * * * *"));
}
#[test]
fn ts_cron_parse_cron_refuses_malformed_input() {
    for bad in [
        "",
        "* * * *",
        "60 * * * *",
        "0 24 * * *",
        "0 0 0 * *",
        "0 0 * 13 *",
        "0 0 * * 8",
        "a b c d e",
        "0 0 * * 1-",
        "*/0 * * * *",
        "5-1 * * * *",
        "0 0 L * *",
        "0 0 * * mon",
    ] {
        assert!(parse_cron(bad).is_none(), "{bad:?} must not parse");
    }
}
#[test]
fn ts_cron_next_fire_weekdays_at_0200_friday_then_monday_and_no_refire_at_the_minute() {
    let fri = at(utc(), 2026, 10, 9, 2, 0);
    assert_eq!(
        wall(next_fire("0 2 * * 1-5", &at(utc(), 2026, 10, 9, 1, 59))).as_deref(),
        Some("2026-10-09 02:00")
    );
    assert_eq!(
        wall(next_fire("0 2 * * 1-5", &fri)).as_deref(),
        Some("2026-10-12 02:00")
    );
}
#[test]
fn ts_cron_next_fire_quarter_hours_inside_9_to_17_roll_to_next_day() {
    assert_eq!(
        wall(next_fire(
            "*/15 9-17 * * *",
            &at(utc(), 2026, 10, 8, 17, 45)
        ))
        .as_deref(),
        Some("2026-10-09 09:00")
    );
    assert_eq!(
        wall(next_fire("*/15 9-17 * * *", &at(utc(), 2026, 10, 8, 9, 7))).as_deref(),
        Some("2026-10-08 09:15")
    );
}
#[test]
fn ts_cron_next_fire_month_ends_leap_year_and_impossible_feb_30() {
    assert_eq!(
        wall(next_fire("0 9 31 * *", &at(utc(), 2026, 4, 1, 0, 0))).as_deref(),
        Some("2026-05-31 09:00")
    );
    assert_eq!(
        wall(next_fire("0 9 29 2 *", &at(utc(), 2026, 3, 1, 0, 0))).as_deref(),
        Some("2028-02-29 09:00")
    );
    assert!(next_fire("0 9 30 2 *", &at(utc(), 2026, 1, 1, 0, 0)).is_none());
}
#[test]
fn ts_cron_next_fire_dom_or_dow_when_both_restricted() {
    assert_eq!(
        wall(next_fire("0 12 13 * 5", &at(utc(), 2026, 10, 8, 13, 0))).as_deref(),
        Some("2026-10-09 12:00")
    );
    assert_eq!(
        wall(next_fire("0 12 13 * 5", &at(utc(), 2026, 10, 9, 13, 0))).as_deref(),
        Some("2026-10-13 12:00")
    );
}

fn per_day(expr: &str, from: &Zoned, to: &Zoned) -> Vec<usize> {
    let mut days: Vec<(String, usize)> = vec![];
    for d in fires_between(expr, from, to, DEFAULT_FIRES_LIMIT) {
        let k = wall(Some(d)).expect("fire has a wall-clock form")[..10].to_string();
        match days.last_mut() {
            Some((last, n)) if *last == k => *n += 1,
            _ => days.push((k, 1)),
        }
    }
    days.into_iter().map(|(_, n)| n).collect()
}

#[test]
fn ts_cron_dst_nights_spring_forward_0230_job_fires_once_at_next_existing_minute() {
    assert_eq!(
        per_day(
            "30 2 * * *",
            &at(ny(), 2026, 3, 6, 12, 0),
            &at(ny(), 2026, 3, 10, 12, 0)
        ),
        [1, 1, 1, 1]
    );
    let fire = next_fire("30 2 * * *", &at(ny(), 2026, 3, 8, 0, 0));
    assert_eq!(wall(fire).as_deref(), Some("2026-03-08 03:30"));
}
#[test]
fn ts_cron_dst_nights_fall_back_0130_job_fires_once_and_next_is_a_day_later() {
    assert_eq!(
        per_day(
            "30 1 * * *",
            &at(ny(), 2026, 10, 30, 12, 0),
            &at(ny(), 2026, 11, 3, 12, 0)
        ),
        [1, 1, 1, 1]
    );
    let first = next_fire("30 1 * * *", &at(ny(), 2026, 11, 1, 0, 0)).unwrap();
    let second = next_fire("30 1 * * *", &first).unwrap();
    assert!(
        second.timestamp().as_millisecond() - first.timestamp().as_millisecond() > 20 * 3_600_000
    );
}
#[test]
fn ts_cron_dst_nights_hourly_across_both_nights() {
    let n = |a, b| fires_between("0 * * * *", &a, &b, DEFAULT_FIRES_LIMIT).len();
    assert_eq!(
        n(at(ny(), 2026, 3, 8, 0, 0), at(ny(), 2026, 3, 9, 0, 0)),
        23
    );
    assert_eq!(
        n(at(ny(), 2026, 11, 1, 0, 0), at(ny(), 2026, 11, 2, 0, 0)),
        24
    );
}
#[test]
fn ts_cron_describe_cron_names_builder_shapes_and_falls_back_to_expression() {
    assert_eq!(describe_cron("0 2 * * *"), "every day at 02:00");
    assert_eq!(describe_cron("30 18 * * 1-5"), "weekdays at 18:30");
    assert_eq!(describe_cron("0 9 * * 0,6"), "weekends at 09:00");
    assert_eq!(describe_cron("15 7 * * 1,3"), "Mon, Wed at 07:15");
    assert_eq!(describe_cron("0 * * * *"), "every hour");
    assert_eq!(describe_cron("*/15 9-17 * * 1-5"), "*/15 9-17 * * 1-5");
    assert_eq!(describe_cron("nope"), "invalid schedule");
}

#[test]
fn char_cron_default_fires_limit_is_500() {
    assert_eq!(DEFAULT_FIRES_LIMIT, 500);
}
#[test]
fn char_cron_start_with_step_runs_to_the_field_maximum() {
    assert_eq!(
        v(&parse_cron("5/15 * * * *").unwrap().minute),
        [5, 20, 35, 50]
    );
    assert_eq!(v(&parse_cron("59/10 * * * *").unwrap().minute), [59]);
}
#[test]
fn char_cron_zero_step_and_bad_step_text_rejected() {
    for bad in ["1-5/0 * * * *", "*/0 * * * *", "*/-1 * * * *", "*/ * * * *"] {
        assert!(parse_cron(bad).is_none(), "{bad:?}");
    }
}
#[test]
fn char_cron_extra_slash_segments_are_ignored() {
    // JS destructures only the first two `split("/")` parts, so `*/5/2` parses as `*/5`.
    assert_eq!(parse_cron("*/5/2 * * * *"), parse_cron("*/5 * * * *"));
}
#[test]
fn char_cron_whitespace_is_trimmed_and_collapsed_and_macros_are_exact() {
    assert_eq!(parse_cron("  0   0 * *   *  "), parse_cron("0 0 * * *"));
    assert_eq!(parse_cron("0\t0\t*\t*\t*"), parse_cron("0 0 * * *"));
    assert_eq!(parse_cron(" @daily "), parse_cron("0 0 * * *"));
    assert!(parse_cron("@DAILY").is_none());
    assert!(parse_cron("@monthly").is_none());
}
#[test]
fn char_cron_digit_strings_are_plain_ascii_numbers() {
    assert_eq!(v(&parse_cron("007 * * * *").unwrap().minute), [7]);
    assert!(parse_cron("\u{663} * * * *").is_none());
    assert!(parse_cron("99999999999999999999 * * * *").is_none());
    assert_eq!(
        v(&parse_cron("*/99999999999999999999 * * * *").unwrap().minute),
        [0]
    );
    assert!(parse_cron("1,,2 * * * *").is_none());
    assert!(parse_cron("1e1 * * * *").is_none());
}
#[test]
fn char_cron_any_flags_unrestricted_star_and_step_one_only() {
    assert!(parse_cron("0 0 */1 * *").unwrap().dom_any);
    assert!(!parse_cron("0 0 */2 * *").unwrap().dom_any);
    assert!(!parse_cron("0 0 1-31 * *").unwrap().dom_any);
    assert!(parse_cron("0 0 * * */1").unwrap().dow_any);
}
#[test]
fn char_cron_sunday_seven_merges_into_zero() {
    assert_eq!(
        v(&parse_cron("0 0 * * 0-7").unwrap().dow),
        [0, 1, 2, 3, 4, 5, 6]
    );
    assert_eq!(v(&parse_cron("0 0 * * 5-7").unwrap().dow), [0, 5, 6]);
}
#[test]
fn char_cron_next_fire_is_strictly_after_even_inside_the_minute() {
    let after = civil::date(2026, 10, 9)
        .at(2, 0, 30, 0)
        .to_zoned(utc())
        .unwrap();
    assert_eq!(
        wall(next_fire("0 2 * * *", &after)).as_deref(),
        Some("2026-10-10 02:00")
    );
    assert_eq!(
        wall(next_fire("* * * * *", &after)).as_deref(),
        Some("2026-10-09 02:01")
    );
}
#[test]
fn char_cron_five_year_horizon_makes_far_leap_day_unreachable() {
    assert!(next_fire("0 0 29 2 *", &at(utc(), 2096, 3, 1, 0, 0)).is_none());
    assert_eq!(
        wall(next_fire("0 0 29 2 *", &at(utc(), 2024, 3, 1, 0, 0))).as_deref(),
        Some("2028-02-29 00:00")
    );
}
#[test]
fn char_cron_fires_between_is_exclusive_of_from_inclusive_of_to_and_honours_limit() {
    let (a, b) = (at(utc(), 2026, 6, 1, 0, 0), at(utc(), 2026, 6, 4, 0, 0));
    assert_eq!(fires_between("@daily", &a, &b, 500).len(), 3);
    assert_eq!(fires_between("@daily", &a, &b, 2).len(), 2);
    assert_eq!(fires_between("@daily", &a, &b, 0).len(), 0);
    assert!(
        fires_between("@daily", &b, &a, 500).is_empty(),
        "reversed range yields no fires"
    );
    assert!(
        fires_between("nope", &a, &b, 500).is_empty(),
        "invalid expression yields no fires"
    );
}
#[test]
fn char_cron_describe_trims_the_fallback_and_ignores_month_restricted_shapes() {
    assert_eq!(describe_cron(" 0 2 * 1-11 * "), "0 2 * 1-11 *");
    assert_eq!(describe_cron("30 * * * *"), "every hour at :30");
    assert_eq!(describe_cron("0 9 * * 7"), "Sun at 09:00");
    assert_eq!(describe_cron(""), "invalid schedule");
}
