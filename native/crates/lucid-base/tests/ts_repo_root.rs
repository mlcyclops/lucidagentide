// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/repo_root.test.ts`.
#![expect(
    clippy::fn_params_excessive_bools,
    reason = "test helper mirrors the TS flag parameters"
)]
#![expect(
    clippy::missing_assert_message,
    reason = "the asserted expression is the failure message"
)]
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

use std::path::Path;

use lucid_base::repo_root::{
    KEYSTONE, RepoCandidateInput, RepoResolution, gate_path, gate_refusal, repo_asset,
    repo_candidates, resolve_repo, resolved_repo,
};

// ---------------------------------------------------------------------------------------------
// node:path stand-ins for the injected join/dirname (posix and win32 flavors), enough for these inputs.

fn normalize(parts: &[&str], win: bool) -> String {
    let sep = if win { '\\' } else { '/' };
    let joined = parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(&sep.to_string());
    let is_sep = |c: char| c == '/' || (win && c == '\\');
    let absolute = joined.starts_with(is_sep);
    let mut out: Vec<&str> = Vec::new();
    for seg in joined.split(is_sep) {
        match seg {
            "" | "." => {}
            ".." => {
                if matches!(out.last(), Some(s) if *s != ".." && !s.ends_with(':')) {
                    out.pop();
                } else if !absolute {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let body = out.join(&sep.to_string());
    if absolute {
        format!("{sep}{body}")
    } else if body.is_empty() {
        ".".into()
    } else {
        body
    }
}

fn posix_join(parts: &[&str]) -> String {
    normalize(parts, false)
}

fn win32_join(parts: &[&str]) -> String {
    normalize(parts, true)
}

fn posix_dirname(p: &str) -> String {
    match p.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => p[..i].into(),
        None => ".".into(),
    }
}

fn win32_dirname(p: &str) -> String {
    match p.rfind(['/', '\\']) {
        Some(i) => p[..i].into(),
        None => ".".into(),
    }
}

fn keystone_under(root: &str, join: fn(&[&str]) -> String) -> String {
    let mut parts = vec![root];
    parts.extend(KEYSTONE);
    join(&parts)
}

// The shape Bun gives a compiled binary: a virtual root on no filesystem.
fn win_virtual() -> RepoCandidateInput {
    RepoCandidateInput {
        source_dir: "B:\\~BUN\\desktop".into(),
        exec_path: "C:\\app\\resources\\repo\\bin\\lucid-engine.exe".into(),
        join: win32_join,
        dirname: win32_dirname,
    }
}

fn posix_virtual() -> RepoCandidateInput {
    RepoCandidateInput {
        source_dir: "/$bunfs/root/desktop".into(),
        exec_path: "/opt/lucid/resources/repo/bin/lucid-engine".into(),
        join: posix_join,
        dirname: posix_dirname,
    }
}

fn desktop_dir() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../desktop"))
}

/// Source with comments removed (the TS `code` helper: `/* ... */` then `// ...` to end of line).
fn code(file: &str) -> String {
    let src = std::fs::read_to_string(desktop_dir().join(file)).unwrap();
    let mut no_block = String::new();
    let mut rest = src.as_str();
    while let Some(i) = rest.find("/*") {
        no_block.push_str(&rest[..i]);
        if let Some(j) = rest[i + 2..].find("*/") {
            no_block.push(' ');
            rest = &rest[i + 2 + j + 2..];
        } else {
            no_block.push_str(&rest[i..]);
            rest = "";
        }
    }
    no_block.push_str(rest);
    let mut out = String::new();
    let mut rest = no_block.as_str();
    while let Some(i) = rest.find("//") {
        out.push_str(&rest[..i]);
        out.push(' ');
        let tail = &rest[i..];
        let end = tail
            .find(['\n', '\r', '\u{2028}', '\u{2029}'])
            .unwrap_or(tail.len());
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// Does `src` contain `pieces` in order with only whitespace (`\s*`) between consecutive pieces?
fn has_seq(src: &str, pieces: &[&str]) -> bool {
    let (first, rest) = pieces.split_first().unwrap();
    src.match_indices(first).any(|(i, _)| {
        let mut at = &src[i + first.len()..];
        for p in rest {
            at = at.trim_start();
            match at.strip_prefix(p) {
                Some(r) => at = r,
                None => return false,
            }
        }
        true
    })
}

const CROSS_PROCESS: [&str; 4] = [
    "acp_backend.ts",
    "agent_run.ts",
    "addon_seam.ts",
    "../harness/launcher/lucid_acp.ts",
];

fn derives_no_repo_root_from_import_meta(file: &str) {
    let src = code(file);
    assert!(!has_seq(&src, &["join(", "import.meta.dir", ",", "\"..\""]));
    assert!(!has_seq(
        &src,
        &["join(", "HERE", ",", "\"..\"", ",", "\"..\""]
    ));
}

fn resolves_its_paths_through_repo_root(file: &str) {
    let src = code(file);
    assert!(
        src.contains("from \"./repo_root.ts\"")
            || src.contains("from \"../../desktop/repo_root.ts\""),
        "{file}"
    );
}

// ---------------------------------------------------------------------------------------------
// repoCandidates

#[test]
fn ts_repo_root_source_relative_is_tried_before_the_binarys_own_location() {
    assert_eq!(
        repo_candidates(&posix_virtual()),
        ["/$bunfs/root", "/opt/lucid/resources/repo"]
    );
}

// ---------------------------------------------------------------------------------------------
// resolveRepo

#[test]
fn ts_repo_root_the_regression_windows_shape_a_virtualized_source_dir_falls_through_to_the_on_disk_binary()
 {
    let real = keystone_under("C:\\app\\resources\\repo", win32_join);
    let r = resolve_repo(&win_virtual(), |p: &str| Ok(p == real));
    assert_eq!(
        r,
        RepoResolution {
            root: "C:\\app\\resources\\repo".into(),
            proven: true,
            rejected: vec![keystone_under("B:\\~BUN", win32_join)],
        }
    );
    assert_eq!(
        r.rejected,
        ["B:\\~BUN\\harness\\omp\\security_extension.ts"]
    );
}

#[test]
fn ts_repo_root_same_fall_through_on_a_posix_compiled_binary() {
    let real = keystone_under("/opt/lucid/resources/repo", posix_join);
    let r = resolve_repo(&posix_virtual(), |p: &str| Ok(p == real));
    assert_eq!(r.root, "/opt/lucid/resources/repo");
    assert!(r.proven);
}

#[test]
fn ts_repo_root_a_dev_checkout_is_answered_by_the_source_relative_candidate_binary_never_consulted()
{
    let mut probed: Vec<String> = Vec::new();
    let input = RepoCandidateInput {
        source_dir: "/repo/desktop".into(),
        exec_path: "/home/u/.bun/bin/bun".into(),
        join: posix_join,
        dirname: posix_dirname,
    };
    let want = keystone_under("/repo", posix_join);
    let r = resolve_repo(&input, |p: &str| {
        probed.push(p.to_string());
        Ok(p == want)
    });
    assert_eq!(r.root, "/repo");
    assert!(r.proven);
    // short-circuits: the bun-install candidate is never probed
    assert_eq!(probed, [want]);
}

#[test]
fn ts_repo_root_the_probe_is_handed_the_keystone_path_never_the_bare_root() {
    let mut seen: Vec<String> = Vec::new();
    resolve_repo(&posix_virtual(), |p: &str| {
        seen.push(p.to_string());
        Ok(false)
    });
    assert_eq!(
        seen,
        [
            keystone_under("/$bunfs/root", posix_join),
            keystone_under("/opt/lucid/resources/repo", posix_join)
        ]
    );
    for p in &seen {
        assert!(p.ends_with(&posix_join(&KEYSTONE)));
    }
}

#[test]
fn ts_repo_root_a_throwing_probe_is_a_failed_probe_not_a_crash_and_not_an_accepted_candidate() {
    let r = resolve_repo(&posix_virtual(), |p: &str| {
        if p.starts_with("/$bunfs") {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "EPERM",
            ))
        } else {
            Ok(true)
        }
    });
    assert_eq!(r.root, "/opt/lucid/resources/repo");
    assert!(r.proven);
}

#[test]
fn ts_repo_root_nothing_carries_the_gate_unproven_both_probed_paths_named_root_still_nameable() {
    let r = resolve_repo(&posix_virtual(), |_: &str| Ok(false));
    assert!(!r.proven);
    assert_eq!(
        r.rejected,
        [
            keystone_under("/$bunfs/root", posix_join),
            keystone_under("/opt/lucid/resources/repo", posix_join)
        ]
    );
    assert_eq!(r.root, "/$bunfs/root"); // never empty: the caller has to NAME something while refusing
}

// ---------------------------------------------------------------------------------------------
// the gate contract

#[test]
fn ts_repo_root_gate_path_resolves_to_a_file_that_is_actually_on_disk_in_this_checkout() {
    let gate = gate_path().expect("gate path");
    assert!(Path::new(&gate).exists());
}

#[test]
fn ts_repo_root_every_extension_file_a_session_starts_with_is_on_disk_under_the_resolved_root() {
    // The list of what a session starts with lives in harness/launcher/omp_start.ts. Every quoted name there that
    // names an extension is a file of harness/omp, and so is the settings file that comes last.
    let src =
        std::fs::read_to_string(desktop_dir().join("../harness/launcher/omp_start.ts")).unwrap();
    let mut named: Vec<&str> = src
        .split('"')
        .filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                && (s.ends_with("_extension")
                    || s.ends_with("_extensions")
                    || *s == "mcp_result_gate")
        })
        .collect();
    named.sort_unstable();
    named.dedup();
    // a session carries more than twenty; a matcher matching nothing must not pass
    assert!(named.len() >= 10, "{named:?}");
    for name in named {
        let file = format!("{name}.ts");
        assert!(
            Path::new(&repo_asset(&["harness", "omp", &file])).exists(),
            "{file}"
        );
    }
    assert!(Path::new(&repo_asset(&["harness", "omp", "session_config.yml"])).exists());
}

#[test]
fn ts_repo_root_repo_asset_builds_under_the_resolved_root() {
    let want = Path::new(&resolved_repo().root)
        .join("harness")
        .join("omp")
        .join("security_extension.ts");
    assert_eq!(
        repo_asset(&["harness", "omp", "security_extension.ts"]),
        want.to_str().unwrap()
    );
}

#[test]
fn ts_repo_root_the_refusal_names_every_path_it_probed_so_a_broken_install_is_diagnosable_from_the_message()
 {
    let unproven = resolve_repo(&posix_virtual(), |_: &str| Ok(false));
    let msg = gate_refusal(&unproven);
    assert!(msg.contains("fail-closed"));
    for probed in &unproven.rejected {
        assert!(msg.contains(probed.as_str()));
    }
    assert_eq!(
        msg,
        "refusing to start the agent: the security gate extension is not on disk, so the session cannot be gated (invariant 3, fail-closed). Probed: /$bunfs/root/harness/omp/security_extension.ts, /opt/lucid/resources/repo/harness/omp/security_extension.ts"
    );
}

// ---------------------------------------------------------------------------------------------
// the forbidden expression cannot come back (guards on the TS sources, kept as in the original)

#[test]
fn ts_repo_root_acp_backend_ts_derives_no_repo_root_from_import_meta() {
    derives_no_repo_root_from_import_meta(CROSS_PROCESS[0]);
}

#[test]
fn ts_repo_root_agent_run_ts_derives_no_repo_root_from_import_meta() {
    derives_no_repo_root_from_import_meta(CROSS_PROCESS[1]);
}

#[test]
fn ts_repo_root_addon_seam_ts_derives_no_repo_root_from_import_meta() {
    derives_no_repo_root_from_import_meta(CROSS_PROCESS[2]);
}

#[test]
fn ts_repo_root_harness_launcher_lucid_acp_ts_derives_no_repo_root_from_import_meta() {
    derives_no_repo_root_from_import_meta(CROSS_PROCESS[3]);
}

#[test]
fn ts_repo_root_the_comment_stripper_does_not_simply_blank_the_file_the_guard_must_still_be_looking_at_code()
 {
    for file in CROSS_PROCESS {
        let src = code(file);
        assert!(src.contains("import"), "{file}");
        assert!(src.encode_utf16().count() > 500, "{file}");
    }
    // And it really does remove the quoting comments that broke the first run.
    assert!(!code("acp_backend.ts").contains("VIRTUAL embedded root"));
}

#[test]
fn ts_repo_root_acp_backend_ts_resolves_its_paths_through_repo_root_ts() {
    resolves_its_paths_through_repo_root(CROSS_PROCESS[0]);
}

#[test]
fn ts_repo_root_agent_run_ts_resolves_its_paths_through_repo_root_ts() {
    resolves_its_paths_through_repo_root(CROSS_PROCESS[1]);
}

#[test]
fn ts_repo_root_addon_seam_ts_resolves_its_paths_through_repo_root_ts() {
    resolves_its_paths_through_repo_root(CROSS_PROCESS[2]);
}

#[test]
fn ts_repo_root_harness_launcher_lucid_acp_ts_resolves_its_paths_through_repo_root_ts() {
    resolves_its_paths_through_repo_root(CROSS_PROCESS[3]);
}

#[test]
fn ts_repo_root_repo_root_ts_is_the_only_production_module_allowed_to_read_import_meta_dir_for_the_root()
 {
    assert!(code("repo_root.ts").contains("sourceDir: import.meta.dir"));
}
