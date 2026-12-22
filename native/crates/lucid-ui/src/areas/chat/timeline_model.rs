// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Timeline dock's pure parts (`desktop/renderer/timeline_dock.ts`): the engine's page shapes,
//! the filter, the day grouping and every label the dock prints. Dates format as the desktop's
//! en-US `toLocale*String` output in a fixed UTC offset (see [`Clock`]).

use std::fmt::Write as _;

use serde_json::Value;

/// Rows asked for per page (`PAGE`).
pub const PAGE: usize = 100;
/// Messages asked for per transcript read.
pub const TRANSCRIPT_LIMIT: usize = 40;
/// A transcript message is cut to this many characters (`msgHtml`).
pub const MSG_MAX_CHARS: usize = 4000;

/// Shown while the first list read is in flight.
pub const LOADING: &str = "Reading the session history on this machine\u{2026}";
/// The list read failed.
pub const UNAVAILABLE: &str = "Timeline unavailable - the engine did not answer.";
/// No session at all.
pub const NO_SESSIONS: &str =
    "No sessions recorded yet - chats and fleet lanes will appear here as they run.";
/// The detail pane with nothing selected.
pub const PICK: &str = "Pick a session on the left to read it here.";
/// The detail pane while a transcript loads.
pub const READING: &str = "Reading the transcript\u{2026}";
/// The transcript read failed.
pub const UNREADABLE: &str = "Could not read this transcript.";
/// The filter field's placeholder.
pub const FILTER_HINT: &str = "Filter by title, workspace, or lane";

/// A session's kind (`TimelineKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Kind {
    /// A master chat.
    Chat,
    /// A fleet lane session.
    Lane,
    /// A kg-ingest throwaway.
    Ingest,
}

impl Kind {
    /// The row badge (`KIND_LABEL`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Lane => "lane",
            Self::Ingest => "ingest",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "chat" => Some(Self::Chat),
            "lane" => Some(Self::Lane),
            "ingest" => Some(Self::Ingest),
            _ => None,
        }
    }
}

/// One session (`TimelineEntry`).
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Session id.
    pub session_id: String,
    /// Kind.
    pub kind: Kind,
    /// Title.
    pub title: String,
    /// Working folder, may be empty.
    pub cwd: String,
    /// Workspace name, may be empty.
    pub ws_name: String,
    /// Model name.
    pub model: String,
    /// Completed turns.
    pub turns: u64,
    /// Last update, epoch ms.
    pub updated_at: i64,
    /// Lane id from the ledger.
    pub lane_id: Option<String>,
    /// Lane name from the ledger.
    pub lane_name: Option<String>,
    /// Spawns the ledger recorded.
    pub lane_events: Option<u64>,
    /// An echo/demo self-test throwaway.
    pub self_test: bool,
}

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_owned()
}

impl Entry {
    fn parse(v: &Value) -> Option<Self> {
        Some(Self {
            session_id: v["sessionId"].as_str()?.to_owned(),
            kind: Kind::parse(v["kind"].as_str()?)?,
            title: s(v, "title"),
            cwd: s(v, "cwd"),
            ws_name: s(v, "wsName"),
            model: s(v, "model"),
            turns: v["turns"].as_u64().unwrap_or(0),
            // The engine sends `statSync().mtimeMs`, a fractional float; the fraction is
            // dropped as `Date` does for display (std has no checked f64-to-i64).
            updated_at: v["updatedAt"]
                .as_i64()
                .or_else(|| {
                    format!("{:.0}", v["updatedAt"].as_f64()?.trunc())
                        .parse()
                        .ok()
                })
                .unwrap_or(0),
            lane_id: v["laneId"].as_str().map(str::to_owned),
            lane_name: v["laneName"].as_str().map(str::to_owned),
            lane_events: v["laneEvents"].as_u64(),
            self_test: v["selfTest"] == Value::Bool(true),
        })
    }

    /// The badge: "self-test" for a throwaway, else the kind.
    pub fn badge(&self) -> &'static str {
        if self.self_test {
            "self-test"
        } else {
            self.kind.label()
        }
    }

    /// The lane name when this is a labeled lane row.
    pub fn lane(&self) -> Option<&str> {
        (self.kind == Kind::Lane)
            .then_some(self.lane_name.as_deref())
            .flatten()
            .filter(|n| !n.is_empty())
    }

    fn spawns(&self) -> Option<u64> {
        self.lane_events.filter(|n| *n > 1)
    }

    /// The workspace slot's text: the lane name on a lane row, else the workspace or "-".
    pub fn slot(&self) -> &str {
        match self.lane() {
            Some(l) => l,
            None if self.ws_name.is_empty() => "-",
            None => &self.ws_name,
        }
    }

    /// The workspace slot's tooltip.
    pub fn slot_tip(&self) -> String {
        if self.lane().is_none() {
            return if self.cwd.is_empty() {
                "no folder recorded".to_owned()
            } else {
                self.cwd.clone()
            };
        }
        let mut t = format!("Lane {}", self.lane_id.as_deref().unwrap_or_default());
        if let Some(n) = self.spawns() {
            let _ = write!(t, " \u{b7} {n} spawns");
        }
        let _ = write!(t, " \u{b7} {}", self.cwd);
        t
    }

    /// The turns column ("Nt").
    pub fn turns_label(&self) -> String {
        format!("{}t", self.turns)
    }

    /// The detail header's lane line, lane sessions only.
    pub fn lane_line(&self) -> Option<String> {
        let name = self.lane()?;
        Some(match self.spawns() {
            Some(n) => format!("Lane {name} ({n} spawns)"),
            None => format!("Lane {name}"),
        })
    }

    /// The detail header's folder line.
    pub fn folder_line(&self) -> &str {
        if self.cwd.is_empty() {
            "no folder recorded"
        } else {
            &self.cwd
        }
    }

    /// The detail header's `"<model> · N turn(s)"` line.
    pub fn model_line(&self) -> String {
        let t = self.turns;
        format!(
            "{} \u{b7} {t} turn{}",
            self.model,
            if t == 1 { "" } else { "s" }
        )
    }
}

/// One page of the list (`TimelinePage`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    /// Rows, newest first.
    pub entries: Vec<Entry>,
    /// Pageable rows in all.
    pub total: u64,
    /// Throwaways held back (or marked).
    pub self_test: u64,
}

/// The `data` of an `{ ok, data }` reply, as bridge.ts `getData`/`post`: `None` on anything else.
fn data(body: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(body).ok()?;
    match v.get("data") {
        Some(Value::Null) | None => None,
        Some(d) => Some(d.clone()),
    }
}

impl Page {
    /// Parses a `/api/timeline` reply; `None` is "the engine did not answer". A row with an
    /// unknown kind or no id is skipped.
    pub fn parse(body: &str) -> Option<Self> {
        let d = data(body)?;
        Some(Self {
            entries: d["entries"]
                .as_array()?
                .iter()
                .filter_map(Entry::parse)
                .collect(),
            total: d["total"].as_u64().unwrap_or(0),
            self_test: d["selfTest"].as_u64().unwrap_or(0),
        })
    }
}

/// One transcript message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Role as the engine sent it.
    pub role: String,
    /// Text, already cut to [`MSG_MAX_CHARS`].
    pub text: String,
}

impl Message {
    /// The gutter label (`ROLE_LABEL`, unknown roles keep up to 8 characters of their own name).
    pub fn label(&self) -> String {
        let role = self.role.to_lowercase();
        match role.as_str() {
            "user" => "you".to_owned(),
            "assistant" | "agent" => "agent".to_owned(),
            "tool" | "system" => role,
            _ => role.chars().take(8).collect(),
        }
    }
}

/// A tail-limited transcript (`/api/timeline/session`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Transcript {
    /// The newest messages.
    pub messages: Vec<Message>,
    /// Messages in the whole session.
    pub total: u64,
}

impl Transcript {
    /// Parses the reply; `None` is "Could not read this transcript."
    pub fn parse(body: &str) -> Option<Self> {
        let d = data(body)?;
        Some(Self {
            messages: d["messages"]
                .as_array()?
                .iter()
                .map(|m| Message {
                    role: s(m, "role"),
                    // JS slices UTF-16 units; chars keep a surrogate pair whole.
                    text: m["text"]
                        .as_str()
                        .unwrap_or_default()
                        .chars()
                        .take(MSG_MAX_CHARS)
                        .collect(),
                })
                .collect(),
            total: d["total"].as_u64().unwrap_or(0),
        })
    }

    /// "Showing the last N of M messages." when the read was clipped.
    pub fn clipped(&self) -> Option<String> {
        let n = u64::try_from(self.messages.len()).unwrap_or(u64::MAX);
        (n < self.total).then(|| format!("Showing the last {n} of {} messages.", self.total))
    }
}

/// Whether the repo's own echo/demo throwaways are in the list (hidden by default).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SelfTest {
    /// Held back by the engine.
    Hidden,
    /// Included and marked.
    Shown,
}

/// The `/api/timeline` path for the first page.
pub fn list_path(view: SelfTest) -> String {
    format!(
        "/api/timeline?limit={PAGE}&offset=0{}",
        if view == SelfTest::Shown {
            "&selfTest=1"
        } else {
            ""
        }
    )
}

/// The `/api/timeline/session` body.
pub fn session_body(id: &str) -> String {
    serde_json::json!({ "id": id, "limit": TRANSCRIPT_LIMIT }).to_string()
}

/// "N session(s)".
pub fn count_label(total: u64) -> String {
    format!("{total} session{}", if total == 1 { "" } else { "s" })
}

/// The self-test chip's text and tip; `None` hides it (no throwaways at all).
pub fn junk_chip(count: u64, view: SelfTest) -> Option<(String, &'static str)> {
    (count > 0).then(|| {
        if view == SelfTest::Shown {
            (
                format!("{count} self-test shown"),
                "Self-test sessions shown|Throwaway sessions from this repo's own echo and demo scripts are included. Click to hide them.",
            )
        } else {
            (
                format!("{count} self-test hidden"),
                "Self-test sessions hidden|Throwaway sessions from this repo's own echo and demo scripts are hidden. Click to show them.",
            )
        }
    })
}

/// The filter's needle: trimmed and lowercased, as the input handler stores it.
pub fn needle(raw: &str) -> String {
    raw.trim().to_lowercase()
}

/// Indices of the rows `needle` lets through (title, workspace, lane name).
pub fn visible(entries: &[Entry], needle: &str) -> Vec<usize> {
    (0..entries.len())
        .filter(|&i| {
            let e = &entries[i];
            needle.is_empty()
                || format!(
                    "{} {} {}",
                    e.title,
                    e.ws_name,
                    e.lane_name.as_deref().unwrap_or_default()
                )
                .to_lowercase()
                .contains(needle)
        })
        .collect()
}

/// Why the list is empty.
pub fn empty_why(needle: &str, self_test: u64, view: SelfTest) -> String {
    if !needle.is_empty() {
        format!("Nothing matches \"{needle}\".")
    } else if self_test > 0 && view == SelfTest::Hidden {
        format!(
            "Nothing here but self-test throwaways. {self_test} are hidden - use the header chip to show them."
        )
    } else {
        NO_SESSIONS.to_owned()
    }
}

/// The line under the rows: a filter's match count, else the paging note.
pub fn more_line(needle: &str, shown: usize, loaded: usize, total: u64) -> Option<String> {
    if !needle.is_empty() {
        Some(format!("{shown} of {loaded} loaded match."))
    } else if u64::try_from(loaded).unwrap_or(u64::MAX) < total {
        Some(format!("Showing the newest {loaded} of {total}."))
    } else {
        None
    }
}

/// A day of rows: its label and the row indices filed under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
    /// "Today", "Yesterday" or a date.
    pub label: String,
    /// Row indices into the entries.
    pub rows: Vec<usize>,
}

/// Groups `rows` (already newest first) into consecutive days.
pub fn group_days(entries: &[Entry], rows: &[usize], clock: Clock) -> Vec<Day> {
    let mut days: Vec<Day> = Vec::new();
    for &i in rows {
        let label = clock.day_label(entries[i].updated_at);
        match days.last_mut() {
            Some(d) if d.label == label => d.rows.push(i),
            _ => days.push(Day {
                label,
                rows: vec![i],
            }),
        }
    }
    days
}

/// A day's chat/lane/ingest mix, kinds with no rows left out, in that order.
pub fn day_mix(entries: &[Entry], rows: &[usize]) -> Vec<(Kind, usize)> {
    [Kind::Chat, Kind::Lane, Kind::Ingest]
        .into_iter()
        .map(|k| (k, rows.iter().filter(|&&i| entries[i].kind == k).count()))
        .filter(|(_, n)| *n > 0)
        .collect()
}

/// The strip's tooltip: "N chat, N lane, N ingest".
pub fn mix_tip(mix: &[(Kind, usize)]) -> String {
    mix.iter()
        .map(|(k, n)| format!("{n} {}", k.label()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A wall clock: now and the local UTC offset. Labels are the en-US forms the desktop prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    /// Now, epoch ms.
    pub now_ms: i64,
    /// Local offset from UTC in minutes (east positive).
    pub offset_min: i32,
}

const DAY_MS: i64 = 86_400_000;
const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Local civil time of an instant.
struct Civil {
    year: i64,
    month: usize,
    day: i64,
    weekday: usize,
    hour: i64,
    minute: i64,
    second: i64,
}

impl Clock {
    fn local_ms(self, ts: i64) -> i64 {
        ts + i64::from(self.offset_min) * 60_000
    }

    fn civil(self, ts: i64) -> Civil {
        let ms = self.local_ms(ts);
        let days = ms.div_euclid(DAY_MS);
        let secs = ms.rem_euclid(DAY_MS) / 1000;
        // Howard Hinnant's civil_from_days.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        Civil {
            year: yoe + era * 400 + i64::from(month <= 2),
            month: usize::try_from(month - 1).unwrap_or(0),
            day,
            weekday: usize::try_from((days + 4).rem_euclid(7)).unwrap_or(0),
            hour: secs / 3600,
            minute: secs % 3600 / 60,
            second: secs % 60,
        }
    }

    /// "Today", "Yesterday", or "Sat, Dec 19" (with ", 2025" outside this year).
    pub fn day_label(self, ts: i64) -> String {
        let today = self.local_ms(self.now_ms).div_euclid(DAY_MS);
        let day = self.local_ms(ts).div_euclid(DAY_MS);
        if day >= today {
            return "Today".to_owned();
        }
        if day == today - 1 {
            return "Yesterday".to_owned();
        }
        let c = self.civil(ts);
        let mut out = format!("{}, {} {}", WEEKDAYS[c.weekday], MONTHS[c.month], c.day);
        if c.year != self.civil(self.now_ms).year {
            let _ = write!(out, ", {}", c.year);
        }
        out
    }

    /// The row's "03:04 PM".
    pub fn row_time(self, ts: i64) -> String {
        let c = self.civil(ts);
        format!("{:02}:{:02} {}", h12(c.hour), c.minute, ampm(c.hour))
    }

    /// The detail header's "12/21/2026, 3:04:05 PM".
    pub fn when(self, ts: i64) -> String {
        let c = self.civil(ts);
        format!(
            "{}/{}/{}, {}:{:02}:{:02} {}",
            c.month + 1,
            c.day,
            c.year,
            h12(c.hour),
            c.minute,
            c.second,
            ampm(c.hour)
        )
    }
}

fn h12(h: i64) -> i64 {
    if h % 12 == 0 { 12 } else { h % 12 }
}

fn ampm(h: i64) -> &'static str {
    if h < 12 { "AM" } else { "PM" }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, kind: Kind, title: &str, ws: &str, ts: i64) -> Entry {
        Entry {
            session_id: id.to_owned(),
            kind,
            title: title.to_owned(),
            cwd: String::new(),
            ws_name: ws.to_owned(),
            model: "m".to_owned(),
            turns: 1,
            updated_at: ts,
            lane_id: None,
            lane_name: None,
            lane_events: None,
            self_test: false,
        }
    }

    #[test]
    fn dates_match_the_desktop_golden() {
        let g: Value = serde_json::from_str(include_str!(
            "../../../../../fixtures/lucid-ui/chat/timeline.json"
        ))
        .expect("golden JSON");
        let clock = Clock {
            now_ms: g["now"].as_i64().expect("now"),
            offset_min: i32::try_from(g["offsetMin"].as_i64().expect("offset")).expect("i32"),
        };
        for c in g["cases"].as_array().expect("cases") {
            let ts = c["ts"].as_i64().expect("ts");
            assert_eq!(clock.day_label(ts), c["day"], "{c}");
            assert_eq!(clock.row_time(ts), c["time"], "{c}");
            assert_eq!(clock.when(ts), c["when"], "{c}");
        }
    }

    #[test]
    fn filter_groups_and_mix() {
        let clock = Clock {
            now_ms: 3 * DAY_MS,
            offset_min: 0,
        };
        let mut lane = entry("c", Kind::Lane, "fix", "", DAY_MS + 5);
        lane.lane_name = Some("Alpha".to_owned());
        let es = vec![
            entry("a", Kind::Chat, "Hello", "repo", 3 * DAY_MS + 1),
            entry("b", Kind::Ingest, "kg", "other", 3 * DAY_MS),
            lane,
        ];
        let all = visible(&es, "");
        assert_eq!(all, [0, 1, 2]);
        assert_eq!(visible(&es, &needle("  ALPHA ")), [2]);
        assert_eq!(visible(&es, "repo"), [0]);
        let days = group_days(&es, &all, clock);
        assert_eq!(days.len(), 2);
        assert_eq!(days[0].label, "Today");
        assert_eq!(mix_tip(&day_mix(&es, &days[0].rows)), "1 chat, 1 ingest");
        assert_eq!(days[1].label, "Fri, Jan 2");
    }

    #[test]
    fn labels() {
        assert_eq!(count_label(1), "1 session");
        assert_eq!(count_label(0), "0 sessions");
        assert!(junk_chip(0, SelfTest::Hidden).is_none());
        assert_eq!(
            junk_chip(3, SelfTest::Hidden).map(|c| c.0).as_deref(),
            Some("3 self-test hidden")
        );
        assert_eq!(
            empty_why("x", 0, SelfTest::Hidden),
            "Nothing matches \"x\"."
        );
        assert_eq!(
            empty_why("", 4, SelfTest::Hidden),
            "Nothing here but self-test throwaways. 4 are hidden - use the header chip to show them."
        );
        assert_eq!(empty_why("", 4, SelfTest::Shown), NO_SESSIONS);
        assert_eq!(
            more_line("", 100, 100, 250).as_deref(),
            Some("Showing the newest 100 of 250.")
        );
        assert_eq!(more_line("", 3, 3, 3), None);
        assert_eq!(
            more_line("a", 2, 5, 5).as_deref(),
            Some("2 of 5 loaded match.")
        );
        let mut e = entry("x", Kind::Lane, "t", "", 0);
        assert_eq!(
            (e.slot(), e.slot_tip().as_str()),
            ("-", "no folder recorded")
        );
        e.lane_name = Some("L".to_owned());
        e.lane_id = Some("l1".to_owned());
        e.lane_events = Some(3);
        e.cwd = "/r".to_owned();
        assert_eq!(e.slot(), "L");
        assert_eq!(e.slot_tip(), "Lane l1 \u{b7} 3 spawns \u{b7} /r");
        assert_eq!(e.lane_line().as_deref(), Some("Lane L (3 spawns)"));
        assert_eq!(e.model_line(), "m \u{b7} 1 turn");
        for (r, l) in [
            ("User", "you"),
            ("assistant", "agent"),
            ("tool", "tool"),
            ("custom_role_x", "custom_r"),
        ] {
            let m = Message {
                role: r.to_owned(),
                text: String::new(),
            };
            assert_eq!(m.label(), l);
        }
    }

    #[test]
    fn parses_pages_and_rejects_failures() {
        let p = Page::parse(
            r#"{"ok":true,"data":{"entries":[{"sessionId":"s","kind":"chat","title":"T","updatedAt":1797883200123.456},{"sessionId":"z","kind":"weird"}],"total":9,"selfTest":2}}"#,
        )
        .expect("page");
        assert_eq!((p.entries.len(), p.total, p.self_test), (1, 9, 2));
        assert_eq!(
            p.entries[0].updated_at, 1_797_883_200_123,
            "fractional mtimeMs"
        );
        assert!(Page::parse(r#"{"ok":false,"error":"x"}"#).is_none());
        assert!(Page::parse("not json").is_none());
        let t = Transcript::parse(
            r#"{"ok":true,"data":{"messages":[{"role":"user","text":"hi"}],"total":3,"userTotal":1}}"#,
        )
        .expect("transcript");
        assert_eq!(
            t.clipped().as_deref(),
            Some("Showing the last 1 of 3 messages.")
        );
        assert!(Transcript::parse(r#"{"ok":true,"data":null}"#).is_none());
        assert_eq!(
            list_path(SelfTest::Shown),
            "/api/timeline?limit=100&offset=0&selfTest=1"
        );
    }
}
