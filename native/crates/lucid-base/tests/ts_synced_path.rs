// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/synced_path.test.ts`. The TS uses the host's node:path (`POSIX` on the CI hosts these run on);
//! paths here are written for `POSIX` hosts, so the suite is `POSIX`-only like the TS literals assume.
#![cfg(unix)]

use std::collections::HashMap;

use lucid_base::synced_path::{SyncedPathEnv, is_synced_path, synced_roots};

const HOME: &str = "/home/ada";

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn opts<'a>(env: &'a HashMap<String, String>, platform: &'a str) -> SyncedPathEnv<'a> {
    SyncedPathEnv {
        env,
        home: HOME,
        platform,
    }
}

#[test]
fn ts_synced_path_a_path_under_an_announced_one_drive_root_is_synced_a_sibling_is_not() {
    let e = env(&[("OneDrive", "/home/ada/Work Sync")]);
    let o = opts(&e, "win32");
    assert!(is_synced_path("/home/ada/Work Sync/keys/a.txt", &o));
    assert!(!is_synced_path("/home/ada/Work Sync Other/a.txt", &o));
}

#[test]
fn ts_synced_path_the_windows_roaming_profile_appdata_counts_as_synced_the_local_temp_dir_does_not()
{
    let e = env(&[
        ("APPDATA", "/home/ada/AppData/Roaming"),
        ("LOCALAPPDATA", "/home/ada/AppData/Local"),
    ]);
    let o = opts(&e, "win32");
    assert!(is_synced_path("/home/ada/AppData/Roaming/x", &o));
    assert!(!is_synced_path("/home/ada/AppData/Local/Temp/x", &o));
}

#[test]
fn ts_synced_path_client_folder_names_anywhere_in_the_path_are_synced_known_folder_move_business_team_mac_os_file_provider()
 {
    let e = env(&[]);
    let o = opts(&e, "linux");
    for p in [
        "/data/OneDrive - Contoso/Desktop/a.txt",
        "/data/Dropbox (Team)/a.txt",
        "/Users/ada/Library/Mobile Documents/com~apple~CloudDocs/a.txt",
        "/Users/ada/Library/CloudStorage/GoogleDrive-ada/a.txt",
        "/mnt/Google Drive/a.txt",
        "/mnt/My Drive/a.txt",
        "/srv/Box Sync/a.txt",
        "/srv/iCloudDrive/a.txt",
    ] {
        assert!(is_synced_path(p, &o), "{p}");
    }
    for p in [
        "/tmp/lucid-secret-x/a.txt",
        "/run/user/1000/a.txt",
        "/data/onedrive-notes-archive/a.txt",
    ] {
        assert!(!is_synced_path(p, &o), "{p}");
    }
}

#[test]
fn ts_synced_path_the_conventional_client_folders_under_home_are_roots_even_without_env_vars() {
    let e = env(&[]);
    let o = opts(&e, "darwin");
    let roots = synced_roots(&o);
    assert!(roots.contains(&"/home/ada/Dropbox".to_string()));
    assert!(roots.contains(&"/home/ada/Library/CloudStorage".to_string()));
    assert!(is_synced_path("/home/ada/Dropbox/a", &o));
}

#[test]
fn ts_synced_path_windows_and_mac_os_compare_case_insensitively() {
    let e = env(&[("OneDrive", "/home/ada/OneDrive")]);
    assert!(is_synced_path(
        &"/home/ada/ONEDRIVE/x".to_uppercase(),
        &opts(&e, "win32")
    ));
}
