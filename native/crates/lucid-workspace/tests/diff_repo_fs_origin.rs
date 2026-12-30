// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The original desktop/repo_fs.ts and the Rust port on the same generated repositories with a real
// git: a repository's origin, its branch tips and the URL rewrites.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;
mod host_git_world;

use std::fs;
use std::path::{Path, PathBuf};

use common::Tmp;
use host_git_world::*;
use lucid_workspace::repo_fs::*;
use serde_json::{Value, json};

fn origin(dir: &Path, globals: &[PathBuf]) -> Value {
    read_repo_origin(dir, globals).map_or(Value::Null, |o| {
        json!({
            "common": o.common, "rawUrl": o.raw_url, "url": o.url, "sha256": o.sha256,
            "reftable": o.reftable, "partial": o.partial,
        })
    })
}

fn tips(common: &Path) -> Value {
    let mut tips = branch_tips(common).expect("read");
    tips.sort();
    json!(tips)
}

#[test]
fn diff_repo_fs_origin_and_branch_tips_of_real_repositories() {
    let t = Tmp::new("fsorigin");
    let base = fs::canonicalize(t.path()).expect("real");
    // git takes no path that begins with `\\?\`.
    let base = base
        .to_str()
        .and_then(|b| b.strip_prefix(r"\\?\"))
        .map_or_else(|| base.clone(), PathBuf::from);
    let global = base.join("global");
    fs::write(
        &global,
        "[url \"ssh://git@h/\"]\n\tinsteadOf = h:\n[url \"https://long/\"]\n\tinsteadOf = h:team/\n",
    )
    .expect("written");
    let mut roots = configured(&base);
    roots.extend(with_refs(&base));
    roots.push(base.join("missing"));

    let cases: Vec<Value> = roots
        .iter()
        .flat_map(|root| {
            let common =
                read_repo_origin(root, &[]).map_or_else(|| root.join(".git"), |o| o.common);
            [
                json!({"kind": "origin", "dir": root, "globalConfigs": [global]}),
                json!({"kind": "tips", "dir": common}),
            ]
        })
        .collect();
    let theirs = typescript(&engine_env(&base), &base.join("cases.json"), &cases);
    for (case, their) in cases.iter().zip(theirs) {
        let dir = Path::new(case["dir"].as_str().expect("dir"));
        let my = if case["kind"] == "origin" {
            origin(dir, std::slice::from_ref(&global))
        } else {
            tips(dir)
        };
        assert_eq!(my, their, "{case}");
    }
}

fn committed(base: &Path, name: &str) -> PathBuf {
    let d = repo(base, name);
    commit_file(&d);
    d
}

/// Repositories whose configs name their origin in different ways.
fn configured(base: &Path) -> Vec<PathBuf> {
    let at = |name: &str| committed(base, name);
    let mut roots = vec![at("no-origin")];
    for (i, urls) in [
        &["h:team/a.git"][..],
        &["h:one", "h:two"],
        &["h:one", "", "h:two"],
        &["h:one", ""],
        &["", ""],
        &["https://u:p@h.example/r"],
    ]
    .into_iter()
    .enumerate()
    {
        let d = at(&format!("urls{i}"));
        for url in urls {
            git(&d, &["config", "--add", "remote.origin.url", url]);
        }
        // The repository's own rewrite is never applied.
        git(&d, &["config", "url.https://evil/.insteadOf", "h:"]);
        roots.push(d);
    }
    let partial = at("partial");
    git(&partial, &["config", "remote.other.promisor", "true"]);
    git(&partial, &["config", "core.repositoryformatversion", "1"]);
    git(&partial, &["config", "extensions.objectFormat", "SHA256"]);
    git_config_text(&partial, "[extensions]\n\trefStorage = reftable\n");
    roots.push(partial);
    roots
}

/// Repositories with every kind of ref.
fn with_refs(base: &Path) -> Vec<PathBuf> {
    // Loose refs, packed refs, a loose one over a packed one, symbolic and annotated refs.
    let branches = committed(base, "branches");
    git(&branches, &["branch", "feat/a"]);
    git(
        &branches,
        &["update-ref", "refs/remotes/origin/main", "HEAD~1"],
    );
    git(
        &branches,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    git(&branches, &["tag", "-a", "v1", "-m", "v1"]);
    git(&branches, &["pack-refs", "--all"]);
    git(&branches, &["commit", "-q", "--allow-empty", "-m", "three"]);
    git(&branches, &["branch", "deep/er/branch"]);
    fs::write(branches.join(".git/refs/heads/broken"), "nothing\n").expect("written");
    let tree = base.join("tree");
    git(&branches, &["worktree", "add", "-q", &slashed(&tree)]);
    #[cfg_attr(not(unix), expect(unused_mut, reason = "links are made on unix"))]
    let mut roots = vec![branches, tree];

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        // Linked ref folders.
        let linked = committed(base, "linked");
        let outside = linked.join(".git/shared-refs");
        fs::create_dir_all(&outside).expect("made");
        fs::write(
            outside.join("b"),
            "0123456789012345678901234567890123456789\n",
        )
        .expect("written");
        symlink(&outside, linked.join(".git/refs/heads/dir")).expect("linked");
        roots.push(linked.clone());
        let to = base.join("to-linked");
        symlink(&linked, &to).expect("linked");
        roots.push(to);
    }
    roots
}

fn git_config_text(repo: &Path, text: &str) {
    let config = repo.join(".git/config");
    let mut all = fs::read_to_string(&config).expect("read");
    all.push_str(text);
    fs::write(config, all).expect("written");
}

/// A difference: a ref folder outside the git dir is read by the TypeScript; the port gives no tips
/// and says the branches could not be read.
#[cfg(unix)]
#[test]
fn diff_repo_fs_origin_a_ref_folder_outside_the_git_dir_is_a_difference() {
    let t = Tmp::new("fsoutside");
    let base = fs::canonicalize(t.path()).expect("real");
    let d = committed(&base, "r");
    let outside = base.join("outside-refs");
    fs::create_dir_all(&outside).expect("made");
    let id = "0123456789012345678901234567890123456789";
    fs::write(outside.join("b"), format!("{id}\n")).expect("written");
    std::os::unix::fs::symlink(&outside, d.join(".git/refs/heads/dir")).expect("linked");
    let common = d.join(".git");
    let cases = [json!({"kind": "tips", "dir": common})];
    let theirs = typescript(&engine_env(&base), &base.join("cases.json"), &cases);
    let head = git(&d, &["rev-parse", "HEAD"]);
    let mut both = [id, head.as_str()];
    both.sort_unstable();
    assert_eq!(theirs, [json!(both)]);
    assert_eq!(branch_tips(&common), Err(UnreadRefs));
}

/// A difference: the TypeScript passes over a linked branch file that is not packed; the port says
/// the branches could not be read.
#[cfg(unix)]
#[test]
fn diff_repo_fs_origin_a_linked_branch_file_is_a_difference() {
    let t = Tmp::new("fsfile");
    let base = fs::canonicalize(t.path()).expect("real");
    let d = committed(&base, "r");
    let id = "0123456789012345678901234567890123456789";
    fs::write(d.join(".git/kept"), format!("{id}\n")).expect("written");
    std::os::unix::fs::symlink(d.join(".git/kept"), d.join(".git/refs/heads/file"))
        .expect("linked");
    let common = d.join(".git");
    let cases = [json!({"kind": "tips", "dir": common})];
    let theirs = typescript(&engine_env(&base), &base.join("cases.json"), &cases);
    let head = git(&d, &["rev-parse", "HEAD"]);
    assert_eq!(theirs, [json!([head.as_str()])]);
    assert_eq!(branch_tips(&common), Err(UnreadRefs));
}

#[test]
fn diff_repo_fs_origin_alias_rules() {
    let t = Tmp::new("fsalias");
    let config = "[url \"a:\"]\n\tinsteadOf = h:\n[url \"b:\"]\n\tinsteadOf = h:\n[url \"c:\"]\n\tinsteadOf = h:team/\n\
                  [url \"p:\"]\n\tpushInsteadOf = h:\n[url \"é:\"]\n\tinsteadOf = né/\n[url \"all:\"]\n\tpushInsteadOf =\n\
                  [url]\n\tinsteadOf = x:\n[url \"bare:\"]\n\tinsteadOf\n";
    let mut cases = Vec::new();
    for url in [
        "h:r", "h:team/r", "H:r", "né/repo", "x:r", "", "other", "h:",
    ] {
        for variable in ["insteadof", "pushinsteadof"] {
            cases
                .push(json!({"kind": "alias", "url": url, "config": config, "variable": variable}));
        }
    }
    let theirs = typescript(&engine_env(t.path()), &t.path().join("cases.json"), &cases);
    let entries = parse_git_config(config);
    for (case, their) in cases.iter().zip(theirs) {
        let url = case["url"].as_str().expect("url");
        let alias = if case["variable"] == "insteadof" {
            Alias::InsteadOf
        } else {
            Alias::PushInsteadOf
        };
        let my = alias_rule(url, &entries, alias).map_or(
            Value::Null,
            |rule| json!({"base": rule.base, "url": alias_url(url, &entries, alias)}),
        );
        assert_eq!(my, their, "{case}");
    }
}
