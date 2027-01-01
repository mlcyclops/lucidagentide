// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Skill Studio's draft as a new skill only, and the verdict that goes with content, not with a name.

mod host;

use std::fs;
use std::path::{Path, PathBuf};

use lucid_skills::directory::Directory;
use lucid_skills::gov::TrustLabel;
use lucid_skills::host::DiscoveredSkill;
use lucid_skills::import::Import;
use lucid_skills::lock::Locks;
use lucid_skills::scan_log::ScanLog;
use lucid_skills::studio::Candidate;

use host::{Host, TempDir, locked};

fn draft(name: &str, body: &str, workspace: &Path, host: &Host) -> Import {
    Candidate::new(name, "what it does", body)
        .expect("one line")
        .codify(workspace, &Locks::of_home(&workspace.join("home")), host)
}

/// omp's row for the skill `name` in `folder`.
fn skill(name: &str, folder: PathBuf) -> DiscoveredSkill {
    DiscoveredSkill {
        name: name.into(),
        file_path: folder.join("SKILL.md"),
        base_dir: folder,
        ..DiscoveredSkill::default()
    }
}

fn saved(workspace: &Path, slug: &str) -> Option<String> {
    fs::read_to_string(workspace.join(".omp/skills").join(slug).join("SKILL.md")).ok()
}

fn assert_refused(import: &Import) {
    assert!(!import.ok, "{import:?}");
    assert!(
        import
            .reason
            .as_deref()
            .is_some_and(|r| r.starts_with("a skill named \"notes\" already exists")),
        "{import:?}"
    );
}

#[test]
fn a_draft_writes_its_slug_as_the_name() {
    let dir = TempDir::new();
    let host = Host::default();
    for (given, slug) in [("notes #x", "notes-x"), (r#""no\u0074es""#, "no-u0074es")] {
        assert!(draft(given, "body", &dir.0, &host).ok, "{given}");
        let text = saved(&dir.0, slug).expect("written");
        assert!(text.starts_with(&format!("---\nname: {slug}\n")), "{text}");
    }
}

#[test]
fn a_name_omp_already_has_is_refused_in_any_folder() {
    let dir = TempDir::new();
    let host = Host::default();
    for name in ["notes", "native/notes", "native/notes~2"] {
        *locked(&host.skills) = vec![skill(name, dir.0.join("home/.omp/agent/skills/zz"))];
        assert_refused(&draft("notes", "body", &dir.0, &host));
        assert_eq!(saved(&dir.0, "notes"), None, "{name}");
    }
    assert!(locked(&host.scanned).is_empty());
}

#[test]
fn a_hidden_skill_holds_its_name_and_no_answer_frees_none() {
    let dir = TempDir::new();
    let host = Host::default();
    *locked(&host.hidden) = vec!["native/notes".into()];
    assert_refused(&draft("notes", "body", &dir.0, &host));
    let blind = Host {
        blind: true,
        ..Host::default()
    };
    let refused = draft("notes", "body", &dir.0, &blind);
    assert_eq!(
        refused.reason.as_deref(),
        Some("cannot tell whether the name is free: discovery failed")
    );
    assert_eq!(saved(&dir.0, "notes"), None);
    assert!(locked(&blind.scanned).is_empty() && locked(&host.scanned).is_empty());
}

#[test]
fn a_file_in_place_of_the_folder_stays() {
    let dir = TempDir::new();
    let skills = dir.0.join(".omp/skills");
    fs::create_dir_all(&skills).expect("folders");
    fs::write(skills.join("notes"), "mine").expect("file");
    assert_refused(&draft("notes", "body", &dir.0, &Host::default()));
    assert_eq!(
        fs::read_to_string(skills.join("notes")).expect("file"),
        "mine"
    );
}

#[cfg(unix)]
#[test]
fn a_link_in_place_of_the_folder_is_not_followed() {
    let dir = TempDir::new();
    let skills = dir.0.join(".omp/skills");
    let outside = dir.0.join("outside");
    fs::create_dir_all(&skills).expect("folders");
    for target in [outside.clone(), dir.0.join("nowhere")] {
        fs::create_dir_all(&outside).expect("folder");
        std::os::unix::fs::symlink(&target, skills.join("notes")).expect("link");
        assert_refused(&draft("notes", "body", &dir.0, &Host::default()));
        assert_eq!(fs::read_dir(&outside).expect("folder").count(), 0);
        assert!(!dir.0.join("nowhere").exists());
        fs::remove_file(skills.join("notes")).expect("unlink");
    }
}

#[test]
fn of_two_drafts_at_once_one_is_saved() {
    let dir = TempDir::new();
    let host = Host::default();
    for round in 0..20 {
        let name = format!("notes-{round}");
        let results: Vec<(bool, String)> = std::thread::scope(|s| {
            let threads: Vec<_> = (0..4)
                .map(|n| {
                    let (name, dir, host) = (&name, &dir.0, &host);
                    let body = format!("draft {n}");
                    s.spawn(move || (draft(name, &body, dir, host).ok, body))
                })
                .collect();
            threads
                .into_iter()
                .map(|t| t.join().expect("thread"))
                .collect()
        });
        let winners: Vec<&String> = results.iter().filter(|r| r.0).map(|r| &r.1).collect();
        let text = saved(&dir.0, &name).expect("written");
        assert_eq!(winners.len(), 1, "{results:?}");
        assert!(text.ends_with(&format!("\n{}\n", winners[0])), "{text}");
    }
}

#[test]
fn a_trusted_verdict_stays_with_the_content_it_was_given_to() {
    let dir = TempDir::new();
    let host = Host::default();
    let ledger = dir.0.join("home/scans.jsonl");
    let verdicts = ScanLog::new(ledger.clone(), Locks::of_home(&dir.0.join("home")));
    let directory = Directory {
        workspace: &dir.0,
        home: &dir.0.join("home"),
        builtin_dir: &dir.0.join("builtin"),
        verdicts: &verdicts,
    };
    let folder = dir.0.join(".omp/skills/notes");
    *locked(&host.skills) = vec![skill("notes", folder.clone())];
    let trust = || {
        let row = directory.list(&host).remove(0);
        assert_eq!(directory.inspect("notes", &host).trust, Some(row.trust));
        (row.trust, row.scanned.is_some())
    };
    fs::create_dir_all(&folder).expect("folder");
    fs::write(folder.join("SKILL.md"), "first").expect("skill");
    assert_eq!(
        directory.rescan("notes", &host).trust,
        Some(TrustLabel::Trusted)
    );
    assert_eq!(trust(), (TrustLabel::Trusted, true));

    // Removed and made anew, as a draft or an import would: other bytes, no verdict.
    assert!(directory.remove("notes", &host).ok);
    locked(&host.skills).clear();
    assert!(draft("notes", "second", &dir.0, &host).ok);
    *locked(&host.skills) = vec![skill("notes", folder)];
    assert_eq!(trust(), (TrustLabel::Untrusted, false));

    // A line that names no content, as the TypeScript engine writes it, trusts none, but still restricts.
    fs::create_dir_all(ledger.parent().expect("parent")).expect("folder");
    let line = |trust: &str| {
        format!(
            "{{\"key\":\"project:notes\",\"trust\":\"{trust}\",\"findings\":0,\"at\":\"2030-01-01T00:00:00.000Z\"}}\n"
        )
    };
    for (label, want) in [
        ("trusted", (TrustLabel::Untrusted, false)),
        ("quarantined", (TrustLabel::Quarantined, true)),
    ] {
        fs::write(&ledger, line(label)).expect("ledger");
        let fresh = ScanLog::new(ledger.clone(), Locks::of_home(&dir.0.join("home")));
        let directory = Directory {
            verdicts: &fresh,
            ..directory
        };
        let row = directory.list(&host).remove(0);
        assert_eq!((row.trust, row.scanned.is_some()), want, "{label}");
    }
}
