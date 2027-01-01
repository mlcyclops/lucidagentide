// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The release report read and marked beside `desktop/release_cleanup.ts` run by bun.

use std::process::Command;

use super::*;

const SCRIPT: &str = r#"
const { pendingReleaseCleanup, acknowledgeReleaseCleanup } = await import(process.env.REPO + "/desktop/release_cleanup.ts");
const { readFileSync } = await import("node:fs");
const dir = process.env.DIR;
const pending = pendingReleaseCleanup(dir);
const marked = acknowledgeReleaseCleanup(dir, new Date("2027-01-01T00:00:00.000Z"));
let after = null;
try { after = readFileSync(dir + "/release-cleanup.json", "utf8"); } catch {}
console.log(JSON.stringify({ pending, marked, after, then: pendingReleaseCleanup(dir) }));
"#;

const REPORTS: &[Option<&str>] = &[
    None,
    Some("not JSON"),
    Some("null"),
    Some("7"),
    Some(r#""text""#),
    Some("[1,2]"),
    Some("{}"),
    Some(r#"{"removed":[],"envIgnored":[]}"#),
    Some(r#"{"removed":{},"envIgnored":["A"]}"#),
    Some(r#"{"removed":[]}"#),
    Some(r#"{"from":"1.0.0-dev.1","removed":[{"id":"p"}],"envIgnored":[]}"#),
    Some(r#"{"removed":[],"envIgnored":["A"],"ackedAt":""}"#),
    Some(r#"{"removed":[],"envIgnored":["A"],"ackedAt":0}"#),
    Some(r#"{"removed":[],"envIgnored":["A"],"ackedAt":"2026-01-01"}"#),
    Some(r#"{"ackedAt":{},"removed":[1],"envIgnored":[]}"#),
];

#[test]
fn the_report_is_read_and_marked_as_the_engine_does() {
    let repo = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
    for (i, report) in REPORTS.iter().enumerate() {
        let [ours, theirs] = ["ours", "theirs"].map(|side| {
            let dir = std::env::temp_dir()
                .join(format!("lucid-notice-{}-{i}-{side}", std::process::id()));
            fs::create_dir_all(&dir).expect("a temporary folder");
            if let Some(text) = report {
                fs::write(dir.join("release-cleanup.json"), text).expect("written");
            }
            dir
        });
        let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
        let out = Command::new(bun)
            .args(["-e", SCRIPT])
            .env("REPO", repo)
            .env("DIR", &theirs)
            .output()
            .expect("bun runs");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let said: Value = serde_json::from_slice(&out.stdout).expect("JSON");

        let file = ours.join("release-cleanup.json");
        let before = pending(&file);
        let marked = acknowledge(&file).expect("marked");
        assert_eq!(json!(before), said["pending"], "report {i}");
        assert_eq!(json!(marked), said["marked"], "report {i}");
        assert_eq!(json!(pending(&file)), said["then"], "report {i}");
        // The same bytes but for the time of the mark.
        let after = fs::read_to_string(&file).ok().map(|text| {
            let at = read(&file).and_then(|v| v["ackedAt"].as_str().map(str::to_owned));
            match at {
                Some(at) if marked => text.replace(&at, "2027-01-01T00:00:00.000Z"),
                _ => text,
            }
        });
        assert_eq!(json!(after), said["after"], "report {i}");
        for dir in [ours, theirs] {
            fs::remove_dir_all(dir).expect("removed");
        }
    }
}
