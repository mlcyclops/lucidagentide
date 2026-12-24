// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! When a process started, as a text that tells it from every other process with its pid. Every engine writes
//! and reads the same text for the same process:
//!
//! - Linux: `<boot id>:<start in clock ticks since boot>`, from `/proc`.
//! - Windows: the creation time in 100 ns ticks since 1601, in decimal.
//! - macOS: what `ps -o lstart=` prints in the C locale and in UTC, so that two engines with different
//!   settings print the same: `Wed Dec 23 21:40:01 2026`, the day of the month padded with a blank. This side
//!   asks the system for the start time (`lucid_base::leftover_reaper`) and writes that text itself, so it
//!   also works where `ps` may not run.
//!
//! Two marks of one form are the same process when they are no further apart than the form can tell: a second
//! on macOS, a millisecond on Windows, nothing on Linux. Marks of two forms, or a text that is no mark, say
//! nothing ([`told`]).

use std::sync::OnceLock;

/// The start mark of this process. A read that failed is not kept: the next lock asks again.
pub(super) fn own_start_mark() -> Option<&'static str> {
    static OWN: OnceLock<String> = OnceLock::new();
    remembered(&OWN, || start_mark(i64::from(std::process::id())))
}

/// What is in `cell`, or what `read` gives now, which is kept when it is a mark.
fn remembered(cell: &OnceLock<String>, read: impl FnOnce() -> Option<String>) -> Option<&str> {
    match cell.get() {
        Some(mark) => Some(mark),
        None => read().map(|mark| cell.get_or_init(|| mark).as_str()),
    }
}

/// What two start marks say about the processes they were read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Told {
    /// One process, as far as the form can tell.
    Same,
    /// Two processes.
    Other,
    /// Nothing: they have two forms, or one is no mark.
    Nothing,
}

/// A start mark as the number its form counts in.
enum Mark<'a> {
    /// The boot, and clock ticks since it.
    Linux(&'a str, u64),
    /// 100 ns ticks since 1601.
    Windows(u64),
    /// Seconds since 1970.
    Mac(u64),
}

impl<'a> Mark<'a> {
    fn read(text: &'a str) -> Option<Mark<'a>> {
        if let Some(seconds) = lstart_seconds(text) {
            return Some(Mark::Mac(seconds));
        }
        if let Some((boot, ticks)) = text.rsplit_once(':') {
            // A boot id is a UUID.
            let id = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
            let is_boot = !boot.is_empty() && boot.bytes().all(id);
            let ticks = decimal(ticks).filter(|_| is_boot)?;
            return Some(Mark::Linux(boot, ticks));
        }
        decimal(text).map(Mark::Windows)
    }
}

/// A number of digits only, as every engine writes one.
fn decimal(text: &str) -> Option<u64> {
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| text.parse().ok()).flatten()
}

/// Compares the mark a lock holds with the one read now for the same pid.
pub(super) fn told(then: &str, now: &str) -> Told {
    let near = |a: u64, b: u64, most: u64| {
        if a.abs_diff(b) <= most {
            Told::Same
        } else {
            Told::Other
        }
    };
    match (Mark::read(then), Mark::read(now)) {
        _ if then == now => Told::Same,
        // Whole seconds: one writer may cut where another rounds.
        (Some(Mark::Mac(a)), Some(Mark::Mac(b))) => near(a, b, 1),
        // A millisecond, the most a listing of processes keeps.
        (Some(Mark::Windows(a)), Some(Mark::Windows(b))) => near(a, b, 10_000),
        (Some(Mark::Linux(boot, a)), Some(Mark::Linux(other, b))) if boot == other => near(a, b, 0),
        (Some(Mark::Linux(..)), Some(Mark::Linux(..))) => Told::Other,
        _ => Told::Nothing,
    }
}

/// The seconds since 1970 of a start time as `lstart_text` writes it. The weekday is not looked at.
fn lstart_seconds(text: &str) -> Option<u64> {
    const MONTHS: &str = "JanFebMarAprMayJunJulAugSepOctNovDec";
    let mut parts = text.split_ascii_whitespace();
    let (_weekday, month, day, time, year) = (
        parts.next()?,
        parts.next()?,
        decimal(parts.next()?)?,
        parts.next()?,
        decimal(parts.next()?)?,
    );
    let month = (0..12).find(|m| MONTHS.get(m * 3..m * 3 + 3) == Some(month))?;
    let mut clock = time.split(':').map(decimal);
    let (hour, minute, second) = (clock.next()??, clock.next()??, clock.next()??);
    let in_range = parts.next().is_none()
        && clock.next().is_none()
        && (1..=31).contains(&day)
        && (1970..=9999).contains(&year)
        && hour < 24
        && minute < 60
        && second < 61;
    if !in_range {
        return None;
    }
    // The day count of a civil date (Howard Hinnant's `days_from_civil`), the year starting in March.
    let (year, month) = if month < 2 {
        (year - 1, month + 10)
    } else {
        (year, month - 2)
    };
    let (era, year_of_era) = (year / 400, year % 400);
    let day_of_year = (153 * u64::try_from(month).ok()? + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = (era * 146_097 + day_of_era).checked_sub(719_468)?;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// The start mark of a process, `None` where it cannot be read.
#[cfg(target_os = "linux")]
pub(super) fn start_mark(pid: i64) -> Option<String> {
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    let stat = String::from_utf8_lossy(&stat);
    // Field 22; the program's name before it stands in brackets and may hold anything.
    let ticks = stat.rsplit_once(") ")?.1.split(' ').nth(19)?;
    Some(format!("{}:{ticks}", boot.trim()))
}

/// The start mark of a process, `None` where it cannot be read.
#[cfg(windows)]
pub(super) fn start_mark(pid: i64) -> Option<String> {
    use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let pid = u32::try_from(pid).ok()?;
    // SAFETY: takes no pointers.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    // SAFETY: the system just gave us this open handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: an open handle and four writable FILETIMEs.
    let read = unsafe {
        GetProcessTimes(
            handle.as_raw_handle(),
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    };
    let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    (read != 0).then(|| ticks.to_string())
}

/// The start mark of a process, `None` where it cannot be read.
#[cfg(target_os = "macos")]
pub(super) fn start_mark(pid: i64) -> Option<String> {
    listed_start(pid)
}

/// When the system's process table says `pid` started, as `ps -o lstart=` prints it in the C locale and in UTC.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn listed_start(pid: i64) -> Option<String> {
    use lucid_base::leftover_reaper::{ProcessOps as _, SystemProcesses};
    let pid = u32::try_from(pid).ok()?;
    let rows = SystemProcesses::new()
        .list(
            std::num::NonZeroU32::new(pid),
            std::time::Duration::from_secs(2),
        )
        .ok()?;
    let started = rows.iter().find(|row| row.pid == pid)?.started_at?;
    // Whole seconds, as the table has them.
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "epoch milliseconds of a start time: not negative, and far below 2^53"
    )]
    let seconds = (started / 1000.0) as u64;
    (started >= 0.0).then(|| lstart_text(seconds))
}

/// `seconds` since 1970 as `ps -o lstart=` prints a start time in the C locale and in UTC (`%c`): weekday, month, the
/// day of the month padded with a blank, the time, the year.
#[cfg(any(target_os = "macos", test))]
fn lstart_text(seconds: u64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // The civil date of a day count since 1970-01-01 (Howard Hinnant's `civil_from_days`), for years from 1970 on.
    let shifted = days + 719_468;
    let (era, day_of_era) = (shifted / 146_097, shifted % 146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    let name = |names: &[&'static str], at: u64| {
        usize::try_from(at)
            .ok()
            .and_then(|at| names.get(at).copied())
            .unwrap_or("???")
    };
    format!(
        "{} {} {day:>2} {:02}:{:02}:{:02} {year}",
        name(&DAYS, days % 7),
        name(&MONTHS, month - 1),
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
    )
}

/// The start mark of a process, `None` where it cannot be read.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(super) fn start_mark(_: i64) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;

    use super::{Told, lstart_seconds, lstart_text, remembered, told};

    #[test]
    fn a_start_of_this_process_that_could_not_be_read_is_asked_for_again() {
        let cell = OnceLock::new();
        assert_eq!(remembered(&cell, || None), None);
        let read = || Some("b:100".to_owned());
        assert_eq!(remembered(&cell, read), Some("b:100"));
        // Read once: it does not change.
        assert_eq!(remembered(&cell, || None), Some("b:100"));
        assert_eq!(
            remembered(&cell, || Some("b:101".to_owned())),
            Some("b:100")
        );
    }

    #[test]
    fn a_start_time_reads_as_ps_prints_it_in_the_c_locale_and_utc() {
        for (seconds, text) in [
            (0, "Thu Jan  1 00:00:00 1970"),
            (1_798_062_001, "Wed Dec 23 21:40:01 2026"),
            // The day of the month is padded with a blank, not with a zero.
            (1_796_601_599, "Sun Dec  6 23:59:59 2026"),
            (1_796_601_600, "Mon Dec  7 00:00:00 2026"),
            // The last day of February in a leap year, and the day after it; a century that is one.
            (1_709_164_800, "Thu Feb 29 00:00:00 2024"),
            (1_709_251_200, "Fri Mar  1 00:00:00 2024"),
            (951_782_400, "Tue Feb 29 00:00:00 2000"),
            (4_107_542_399, "Sun Feb 28 23:59:59 2100"),
            (4_107_542_400, "Mon Mar  1 00:00:00 2100"),
        ] {
            assert_eq!(lstart_text(seconds), text, "{seconds}");
            assert_eq!(lstart_seconds(text), Some(seconds), "{text}");
        }
    }

    #[test]
    fn a_text_that_is_no_start_mark_says_nothing() {
        let real = [
            "Wed Dec 23 21:40:01 2026",
            "134000000000000000",
            "6f1b2c3d-0000-4000-8000-000000000000:218101431",
        ];
        for text in [
            "",
            "another start",
            "Wed Dec 23 21:40:01",
            "Wed Dec 32 21:40:01 2026",
            "Wed Dez 23 21:40:01 2026",
            "Wed Dec 23 24:00:00 2026",
            "Wed Dec 23 21:40:01 2026 UTC",
            "Wed Dec 23 21:40 2026",
            "+12",
            "12.5",
            "99999999999999999999999",
            ":12",
            "boot:",
            "boot:-1",
        ] {
            for mark in real {
                assert_eq!(told(text, mark), Told::Nothing, "{text:?} / {mark}");
                assert_eq!(told(mark, text), Told::Nothing, "{mark} / {text:?}");
            }
        }
        // The same text is the same process, whatever it is.
        assert_eq!(told("another start", "another start"), Told::Same);
    }

    /// The text made from the system's own answer is the one `ps` prints. Where `ps` cannot run (a sandbox that
    /// refuses it) there is nothing to compare with.
    #[cfg(unix)]
    #[test]
    fn the_start_of_this_process_reads_as_ps_prints_it() {
        let pid = std::process::id();
        let ours = super::listed_start(i64::from(pid)).expect("this process is in the table");
        let ps = ["/bin/ps", "/usr/bin/ps"]
            .iter()
            .find(|ps| std::path::Path::new(ps).exists());
        let printed = ps.and_then(|ps| {
            let out = std::process::Command::new(ps)
                .args(["-o", "lstart=", "-p", &pid.to_string()])
                .envs([("LC_ALL", "C"), ("TZ", "UTC")])
                .output()
                .ok()?;
            let text = String::from_utf8(out.stdout).ok()?;
            (out.status.success() && !text.trim().is_empty()).then(|| text.trim().to_owned())
        });
        let Some(printed) = printed else {
            // Its form, at least: five parts, the third a day of the month.
            let parts: Vec<&str> = ours.split_whitespace().collect();
            assert_eq!(parts.len(), 5, "{ours}");
            assert!(
                parts[2].parse::<u8>().is_ok_and(|d| (1..=31).contains(&d)),
                "{ours}"
            );
            return;
        };
        assert_eq!(ours, printed);
    }
}
