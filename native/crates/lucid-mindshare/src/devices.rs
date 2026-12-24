// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The machines list: every certified device of the Mind Share, from the public files in the folder only (no
//! knowledge graph unlock), as a text table, JSON, or a self-contained dark HTML page.

use std::cmp::Ordering;
use std::fmt::Write as _;

use ed25519_dalek::VerifyingKey;
use serde::Serialize;

use crate::error::Result;
use crate::journal::{Chain, Cursor, Folder};
use crate::util::parse_iso_ms;

/// One machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Row {
    pub(crate) this_device: bool,
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) os: String,
    pub(crate) arch: String,
    pub(crate) device: String,
    pub(crate) enrolled: String,
    pub(crate) last_sync: Option<String>,
    pub(crate) segments: u64,
    pub(crate) facts: Option<u64>,
    pub(crate) status: String,
}

/// The list and the warnings about files that were ignored.
#[derive(Debug, Clone, Default)]
pub(crate) struct Listing {
    pub(crate) rows: Vec<Row>,
    pub(crate) warnings: Vec<String>,
}

fn later(first: Option<String>, second: Option<String>) -> Option<String> {
    match (first, second) {
        (Some(first), Some(second)) => {
            let order = match (parse_iso_ms(&first), parse_iso_ms(&second)) {
                (Some(first_ms), Some(second_ms)) => first_ms.cmp(&second_ms),
                _ => first.cmp(&second),
            };
            Some(if order == Ordering::Less { second } else { first })
        }
        (first, second) => first.or(second),
    }
}

/// Lists the devices of `folder` whose certificates verify under `root_pub`.
///
/// # Errors
/// A folder that exists but cannot be listed.
pub(crate) fn list(folder: &Folder, root_pub: &VerifyingKey, this_device: &str) -> Result<Listing> {
    let mut listing = Listing::default();
    for id in folder.cert_ids()? {
        let (cert, device_pub) = match folder.read_cert(&id, root_pub) {
            Ok(found) => found,
            Err(e) => {
                listing.warnings.push(format!("ignored devices/{id}.json: {e}"));
                continue;
            }
        };
        let revoked = match folder.revocation(&id, root_pub) {
            Ok(cut) => cut.is_some(),
            Err(e) => {
                listing.warnings.push(e.to_string());
                false
            }
        };
        let dir = folder.journal_dir(&id);
        let walk = Chain {
            dir: &dir,
            user: &cert.user,
            device: &id,
            device_pub: &device_pub,
        }
        .walk(&Cursor::default(), None)?;
        let status = folder.read_status(&id, &cert.user, &device_pub);
        let newest = walk.segments.last().map(|v| v.segment.created.clone());
        let state = if revoked {
            "revoked"
        } else if walk.hold.is_some() {
            "chain-held"
        } else {
            "active"
        };
        listing.rows.push(Row {
            this_device: id == this_device,
            name: cert.name,
            kind: cert.device_kind,
            os: cert.os,
            arch: cert.arch,
            enrolled: cert.created,
            last_sync: later(newest, status.as_ref().map(|s| s.last_seen.clone())),
            segments: u64::try_from(walk.segments.len()).unwrap_or(u64::MAX),
            facts: status.map(|s| s.facts),
            status: state.to_owned(),
            device: id,
        });
    }
    listing
        .rows
        .sort_by(|a, b| b.this_device.cmp(&a.this_device).then_with(|| a.enrolled.cmp(&b.enrolled)));
    Ok(listing)
}

const HEADERS: [&str; 10] = [
    "", "Name", "Kind", "OS/arch", "Device id", "Enrolled", "Last sync", "Segments", "Facts", "Status",
];

fn cells(row: &Row) -> [String; 10] {
    [
        if row.this_device { "*".to_owned() } else { String::new() },
        row.name.clone(),
        row.kind.clone(),
        format!("{}/{}", row.os, row.arch),
        row.device.clone(),
        row.enrolled.clone(),
        row.last_sync.clone().unwrap_or_else(|| "never".to_owned()),
        row.segments.to_string(),
        row.facts.map_or_else(|| "-".to_owned(), |n| n.to_string()),
        row.status.clone(),
    ]
}

/// A plain-text table; `*` marks this machine.
pub(crate) fn table(rows: &[Row]) -> String {
    let body: Vec<[String; 10]> = rows.iter().map(cells).collect();
    let mut widths = HEADERS.map(|h| h.chars().count());
    for line in &body {
        for (width, cell) in widths.iter_mut().zip(line) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let mut out = String::new();
    let render = |out: &mut String, line: &[String]| {
        let padded: Vec<String> = line
            .iter()
            .zip(widths)
            .map(|(cell, width)| format!("{cell:<width$}"))
            .collect();
        out.push_str(padded.join("  ").trim_end());
        out.push('\n');
    };
    render(&mut out, &HEADERS.map(str::to_owned));
    for line in &body {
        render(&mut out, line);
    }
    out
}

/// Escapes text for HTML element content and attribute values.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

const STYLE: &str = "
:root { color-scheme: dark; }
body { margin: 0; padding: 32px; background: #0f1115; color: #e6e8ee;
  font: 14px/1.5 -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto, Helvetica, Arial, sans-serif; }
h1 { font-size: 22px; font-weight: 600; margin: 0 0 4px; }
p.meta { color: #9aa3b2; margin: 0 0 24px; }
table { border-collapse: collapse; width: 100%; background: #161a21; border-radius: 10px; overflow: hidden; }
th, td { text-align: left; padding: 10px 14px; border-bottom: 1px solid #232a35; white-space: nowrap; }
th { background: #1c222c; color: #9aa3b2; font-weight: 500; font-size: 12px; text-transform: uppercase; letter-spacing: .04em; }
tr:last-child td { border-bottom: none; }
tr.me td { background: #18202d; }
td.id, td.time { font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; font-size: 12px; color: #c3c9d4; }
td.num { text-align: right; font-variant-numeric: tabular-nums; }
.badge { display: inline-block; padding: 2px 8px; border-radius: 999px; font-size: 12px; font-weight: 500; }
.active { background: #12351f; color: #6ee7a0; }
.revoked { background: #3a1518; color: #f39b9b; }
.chain-held { background: #3a2e12; color: #f2cf73; }
.me-mark { color: #7aa7ff; font-weight: 700; }
footer { margin-top: 20px; color: #6b7383; font-size: 12px; }
";

/// The self-contained machines page: inline styles, no scripts, no network assets.
pub(crate) fn html(rows: &[Row], user: &str, folder: &str, generated: &str) -> String {
    let mut body = String::new();
    for row in rows {
        let class = if row.this_device { " class=\"me\"" } else { "" };
        let mark = if row.this_device {
            "<span class=\"me-mark\" title=\"this machine\">&#9679;</span>"
        } else {
            ""
        };
        let _ = writeln!(
            body,
            "<tr{class}><td>{mark}</td><td>{}</td><td>{}</td><td>{}/{}</td><td class=\"id\">{}</td>\
             <td class=\"time\">{}</td><td class=\"time\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td>\
             <td><span class=\"badge {}\">{}</span></td></tr>",
            escape(&row.name),
            escape(&row.kind),
            escape(&row.os),
            escape(&row.arch),
            escape(&row.device),
            escape(&row.enrolled),
            escape(row.last_sync.as_deref().unwrap_or("never")),
            row.segments,
            row.facts.map_or_else(|| "-".to_owned(), |n| n.to_string()),
            escape(&row.status),
            escape(&row.status),
        );
    }
    let count = rows.len();
    let plural = if count == 1 { "machine" } else { "machines" };
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>Lucid Mind Share: machines</title>\n<style>{STYLE}</style>\n</head>\n<body>\n\
         <h1>Lucid Mind Share: machines</h1>\n\
         <p class=\"meta\">{count} {plural} &middot; user {} &middot; folder {}</p>\n\
         <table>\n<thead><tr><th></th><th>Name</th><th>Kind</th><th>OS/arch</th><th>Device id</th><th>Enrolled</th>\
         <th>Last sync</th><th>Segments</th><th>Facts</th><th>Status</th></tr></thead>\n<tbody>\n{body}</tbody>\n</table>\n\
         <footer>Generated {} by lucid-mindshare {}.</footer>\n</body>\n</html>\n",
        escape(user),
        escape(folder),
        escape(generated),
        env!("CARGO_PKG_VERSION"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str) -> Row {
        Row {
            this_device: false,
            name: name.to_owned(),
            kind: "laptop".to_owned(),
            os: "macos".to_owned(),
            arch: "aarch64".to_owned(),
            device: "0123456789abcdef".to_owned(),
            enrolled: "2026-12-23T00:00:00.000Z".to_owned(),
            last_sync: None,
            segments: 2,
            facts: Some(5),
            status: "active".to_owned(),
        }
    }

    #[test]
    fn html_is_self_contained_and_escapes_names() {
        let page = html(&[Row { this_device: true, ..row("Mac <b>") }, row("FastPC")], "aaaa", "/tmp/x", "now");
        assert!(page.contains("Mac &lt;b&gt;"));
        assert!(page.contains("FastPC"));
        assert!(page.contains("2 machines"));
        assert!(!page.contains("http://") && !page.contains("https://") && !page.contains("<script"));
    }

    #[test]
    fn table_marks_this_machine() {
        let text = table(&[Row { this_device: true, ..row("Mac") }, row("FastPC")]);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[1].starts_with('*'));
        assert!(lines[2].contains("FastPC"));
        assert_eq!(later(Some("2026-01-01T00:00:00Z".to_owned()), Some("2026-02-01T00:00:00.000Z".to_owned())).as_deref(), Some("2026-02-01T00:00:00.000Z"));
    }
}
