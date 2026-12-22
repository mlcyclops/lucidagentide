// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use regex::Regex;
use std::sync::LazyLock;

/// A Claude model line (Anthropic's Models API `line`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClaudeLine {
    /// Claude Opus.
    Opus,
    /// Claude Sonnet.
    Sonnet,
    /// Claude Haiku.
    Haiku,
    /// Claude Fable.
    Fable,
    /// Claude Mythos.
    Mythos,
}

/// The line and version a Claude model id names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaudeVersion {
    /// Model line.
    pub line: ClaudeLine,
    /// Major version.
    pub major: u8,
    /// Minor version, 0 when the id has none.
    pub minor: u8,
}

/// One reviewed Claude release.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClaudeRelease {
    /// Line and version.
    pub version: ClaudeVersion,
    /// USD per million input tokens at the base rate.
    pub in_per_m: f64,
    /// USD per million output tokens at the base rate.
    pub out_per_m: f64,
    /// Context window in tokens.
    pub ctx: u32,
}

const fn row(
    line: ClaudeLine,
    major: u8,
    minor: u8,
    in_per_m: f64,
    out_per_m: f64,
) -> ClaudeRelease {
    ClaudeRelease {
        version: ClaudeVersion { line, major, minor },
        in_per_m,
        out_per_m,
        ctx: 1_000_000,
    }
}

/// The releases LUCID has reviewed. A line's first row is its floor: older ids match nothing here.
pub const CLAUDE_RELEASES: &[ClaudeRelease] = &[
    row(ClaudeLine::Opus, 5, 0, 5.0, 25.0),
    row(ClaudeLine::Opus, 5, 5, 4.0, 20.0),
    row(ClaudeLine::Opus, 5, 6, 4.0, 20.0),
    row(ClaudeLine::Sonnet, 5, 5, 2.0, 10.0),
    row(ClaudeLine::Sonnet, 5, 6, 2.0, 10.0),
    row(ClaudeLine::Haiku, 5, 5, 0.10, 0.50),
    row(ClaudeLine::Fable, 5, 0, 10.0, 50.0),
    row(ClaudeLine::Fable, 5, 1, 10.0, 50.0),
    row(ClaudeLine::Fable, 5, 2, 8.0, 40.0),
    row(ClaudeLine::Mythos, 5, 0, 10.0, 50.0),
    row(ClaudeLine::Mythos, 5, 1, 10.0, 50.0),
    row(ClaudeLine::Mythos, 5, 2, 8.0, 40.0),
];

// The TS pattern ends each number with `(?!\d)`, which this engine lacks, so digit runs are captured whole and one
// longer than two digits (a snapshot date) is not a version.
static ID_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[/.])claude-(opus|sonnet|haiku|fable|mythos)-?([0-9]+)(?:[-.]([0-9]+))?")
        .expect("static pattern")
});

/// The line and version a Claude model id names, or `None` when it is not a `claude-<line>-<version>` id.
pub fn parse_claude_version(id: &str) -> Option<ClaudeVersion> {
    let id = id.to_lowercase();
    ID_RE.captures_iter(&id).find_map(|c| {
        let number = |i: usize| {
            c.get(i)
                .filter(|m| m.len() <= 2)
                .and_then(|m| m.as_str().parse().ok())
        };
        Some(ClaudeVersion {
            line: match &c[1] {
                "opus" => ClaudeLine::Opus,
                "sonnet" => ClaudeLine::Sonnet,
                "haiku" => ClaudeLine::Haiku,
                "fable" => ClaudeLine::Fable,
                _ => ClaudeLine::Mythos,
            },
            major: number(2)?,
            minor: number(3).unwrap_or(0),
        })
    })
}

/// The reviewed release whose numbers apply to `id`: its own row, else the newest earlier row of its line, so a
/// release newer than the table inherits its line's latest numbers.
pub fn claude_release_for(id: &str) -> Option<ClaudeRelease> {
    let v = parse_claude_version(id)?;
    CLAUDE_RELEASES
        .iter()
        .filter(|r| {
            r.version.line == v.line && (r.version.major, r.version.minor) <= (v.major, v.minor)
        })
        .max_by_key(|r| (r.version.major, r.version.minor))
        .copied()
}
