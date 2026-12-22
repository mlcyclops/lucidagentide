// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/fs_browse.test.ts` (P-FS.1, ADR-0103).

use lucid_attach::fs_browse::{COMPUTER, FsDeps, FsListing, Platform, list_dir};
use std::fs;
use std::path::{Path, PathBuf};

fn host() -> Platform {
    if cfg!(windows) {
        Platform::Win32
    } else {
        Platform::Posix
    }
}

/// <tmp>/root/{home/{proj/.git, afile.txt}, sibling, .hidden}, removed on drop.
struct Tree {
    tmp: PathBuf,
    root: String,
    home: String,
}

impl Tree {
    fn new(tag: &str) -> Tree {
        let tmp = std::env::temp_dir().join(format!("fsbrowse-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let root = tmp.join("root");
        let home = root.join("home");
        fs::create_dir_all(home.join("proj").join(".git")).expect("mkdir proj/.git");
        fs::create_dir_all(root.join("sibling")).expect("mkdir sibling");
        fs::create_dir_all(root.join(".hidden")).expect("mkdir .hidden");
        fs::write(home.join("afile.txt"), "x").expect("write afile");
        Tree {
            tmp,
            root: s(&root),
            home: s(&home),
        }
    }
    fn tmp(&self) -> String {
        s(&self.tmp)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.tmp);
    }
}

fn s(p: &Path) -> String {
    p.to_str().expect("utf8 temp path").to_string()
}

fn join(a: &str, b: &str) -> String {
    s(&Path::new(a).join(b))
}

fn real(home: &str, allowed: Option<Vec<String>>) -> FsDeps<'static> {
    FsDeps {
        platform: Some(host()),
        home: Some(home.to_string()),
        allowed_roots: allowed,
        ..FsDeps::default()
    }
}

fn names(d: &FsListing) -> Vec<&str> {
    d.dirs.iter().map(|x| x.name.as_str()).collect()
}

#[test]
fn ts_fs_browse_null_path_lands_on_home_and_lists_only_sub_directories_no_files_no_dotfiles() {
    let t = Tree::new("a");
    let d = list_dir(None, &real(&t.home, None));
    assert_eq!(d.path, t.home);
    assert_eq!(names(&d), ["proj"]);
    assert!(d.dirs[0].is_git);
    assert_eq!(d.parent.as_deref(), Some(t.root.as_str()));
}

#[test]
fn ts_fs_browse_can_browse_above_home_up_toward_the_filesystem_root() {
    let t = Tree::new("b");
    let at_root = list_dir(Some(&t.root), &real(&t.home, None));
    let mut n = names(&at_root);
    n.sort_unstable();
    assert_eq!(n, ["home", "sibling"]);
    assert_eq!(at_root.parent.as_deref(), Some(t.tmp().as_str()));
}

#[test]
fn ts_fs_browse_parent_of_the_filesystem_root_is_null_top_of_the_tree() {
    let yes = |_: &str| true;
    let none = |_: &str| Vec::new();
    let deps = FsDeps {
        platform: Some(Platform::Posix),
        home: Some("/home/u".to_string()),
        exists: Some(&yes),
        is_dir: Some(&yes),
        readdir: Some(&none),
        ..FsDeps::default()
    };
    assert_eq!(list_dir(Some("/"), &deps).parent, None);
}

#[test]
fn ts_fs_browse_a_non_existent_unreadable_target_falls_back_to_home_never_throws() {
    let t = Tree::new("c");
    let d = list_dir(
        Some(&join(&t.root, "nope-does-not-exist")),
        &real(&t.home, None),
    );
    assert_eq!(d.path, t.home);
}

#[test]
fn ts_fs_browse_a_target_outside_the_allowed_roots_snaps_back_into_the_root() {
    let t = Tree::new("d");
    let outside = if cfg!(windows) { "C:\\Windows" } else { "/etc" };
    let d = list_dir(Some(outside), &real(&t.home, Some(vec![t.home.clone()])));
    assert_eq!(d.path, t.home);
}

#[test]
fn ts_fs_browse_never_offers_a_parent_above_an_allowed_root() {
    let t = Tree::new("e");
    let d = list_dir(Some(&t.home), &real(&t.home, Some(vec![t.home.clone()])));
    assert_eq!(d.parent, None);
}

#[test]
fn ts_fs_browse_navigation_within_an_allowed_root_still_works() {
    let t = Tree::new("f");
    let proj = join(&t.home, "proj");
    let d = list_dir(Some(&proj), &real(&t.home, Some(vec![t.home.clone()])));
    assert_eq!(d.path, proj);
    assert_eq!(d.parent.as_deref(), Some(t.home.as_str()));
}

fn win_exists(p: &str) -> bool {
    p == "C:\\" || p == "D:\\" || !p.ends_with("\\.git")
}

#[test]
fn ts_fs_browse_computer_sentinel_enumerates_drives_with_no_parent() {
    let drives = || vec!["C:\\".to_string(), "D:\\".to_string()];
    let exists = |p: &str| win_exists(p);
    let is_dir = |_: &str| true;
    let readdir = |_: &str| Vec::new();
    let deps = FsDeps {
        platform: Some(Platform::Win32),
        home: Some("C:\\Users\\me".to_string()),
        drives: Some(&drives),
        exists: Some(&exists),
        is_dir: Some(&is_dir),
        readdir: Some(&readdir),
        ..FsDeps::default()
    };
    let d = list_dir(Some(COMPUTER), &deps);
    assert_eq!(d.path, COMPUTER);
    let mut paths: Vec<&str> = d.dirs.iter().map(|x| x.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["C:\\", "D:\\"]);
    assert_eq!(d.parent, None);
}

#[test]
fn ts_fs_browse_a_drive_roots_parent_is_the_computer_level_so_up_reaches_the_drive_list() {
    let drives = || vec!["C:\\".to_string(), "D:\\".to_string()];
    let exists = |p: &str| win_exists(p);
    let is_dir = |p: &str| p == "C:\\";
    let readdir = |_: &str| Vec::new();
    let deps = FsDeps {
        platform: Some(Platform::Win32),
        home: Some("C:\\Users\\me".to_string()),
        drives: Some(&drives),
        exists: Some(&exists),
        is_dir: Some(&is_dir),
        readdir: Some(&readdir),
        ..FsDeps::default()
    };
    let d = list_dir(Some("C:\\"), &deps);
    assert_eq!(d.parent.as_deref(), Some(COMPUTER));
}
