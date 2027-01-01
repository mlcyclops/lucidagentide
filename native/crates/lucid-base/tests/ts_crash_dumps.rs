// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ports of `desktop/crash_dumps.test.ts` and `desktop/crash_dumps_installer.test.ts`.
#![expect(
    clippy::as_conversions,
    reason = "test fixture numbers and indices are small and exact"
)]
#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBe(0)); kept 1:1 in the port test"
)]
#![expect(
    clippy::cast_possible_truncation,
    reason = "test fixture numbers and indices are small and exact"
)]
#![expect(
    clippy::cast_precision_loss,
    reason = "test fixture numbers and indices are far below 2^52"
)]
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lucid_base::crash_dumps::{
    CRASH_DUMP_DIR_NAME, CRASH_DUMP_KEEP, CRASH_DUMP_MAX_AGE_MS, DumpFile, PruneOptions, RegData,
    crash_dump_dir_for, is_main_process_dump, plan_dump_prune, prune_crash_dumps,
    reported_crash_dump_dir, wer_local_dumps,
};

// ---------------------------------------------------------------------------------------------
// helpers

/// A unique scratch folder removed on drop (the TS afterEach rmSync).
struct Scratch(PathBuf);

impl Scratch {
    fn new(prefix: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let d = std::env::temp_dir().join(format!("{prefix}{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Scratch(d)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn set_mtime_secs(path: &Path, secs: f64) {
    let t = UNIX_EPOCH + Duration::from_secs_f64(secs);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

/// The TS `put`: create parents, write "MDMP", set mtime to now minus `age_seconds`.
fn put(path: &Path, age_seconds: f64) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "MDMP").unwrap();
    set_mtime_secs(path, now_secs() - age_seconds);
}

/// The TS test `str`: u32 LE length, the bytes, and one trailing NUL.
fn md_str(t: &str) -> Vec<u8> {
    let mut b = (t.len() as u32).to_le_bytes().to_vec();
    b.extend_from_slice(t.as_bytes());
    b.push(0);
    b
}

fn dump_bytes(ptype: &str) -> Vec<u8> {
    let mut b = b"MDMP".to_vec();
    b.extend(md_str("ptype"));
    b.extend(md_str(ptype));
    b
}

fn dmp(name: &str, mtime_ms: f64) -> DumpFile {
    DumpFile {
        path: format!("/dumps/{name}"),
        mtime_ms,
        main: false,
    }
}

fn opts(keep: Option<usize>, max_age_ms: Option<f64>, now: Option<f64>) -> PruneOptions {
    PruneOptions {
        keep,
        max_age_ms,
        now,
    }
}

fn set<T: std::hash::Hash + Eq + Clone>(v: &[T]) -> HashSet<T> {
    v.iter().cloned().collect()
}

fn ps(paths: &[PathBuf]) -> HashSet<PathBuf> {
    set(paths)
}

/// A tiny backtracking matcher for the handful of regexes the installer test uses.
#[derive(Clone, Copy)]
enum Tok<'a> {
    /// Literal text.
    L(&'a str),
    /// `\s+`
    Ws,
    /// `[\s\S]*?` (or greedy `[\s\S]*`: same answer for "is there a match")
    Any,
    /// `(?:#[^\n]*\s+)?`
    OptComment,
}

fn is_js_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn match_at(h: &[u8], i: usize, toks: &[Tok<'_>]) -> bool {
    let Some((first, rest)) = toks.split_first() else {
        return true;
    };
    match *first {
        Tok::L(s) => h[i..].starts_with(s.as_bytes()) && match_at(h, i + s.len(), rest),
        Tok::Ws => {
            let mut j = i;
            while j < h.len() && is_js_ws(h[j]) {
                j += 1;
                if match_at(h, j, rest) {
                    return true;
                }
            }
            false
        }
        Tok::Any => (i..=h.len()).any(|j| match_at(h, j, rest)),
        Tok::OptComment => {
            if match_at(h, i, rest) {
                return true;
            }
            if h.get(i) != Some(&b'#') {
                return false;
            }
            let mut j = i + 1;
            while j < h.len() && h[j] != b'\n' {
                j += 1;
            }
            // `[^\n]*` may also stop early; try every split point before the newline.
            (i + 1..=j).any(|k| match_at(h, k, &[&[Tok::Ws][..], rest].concat()))
        }
    }
}

fn re_match(hay: &str, toks: &[Tok<'_>]) -> bool {
    let h = hay.as_bytes();
    (0..=h.len()).any(|i| match_at(h, i, toks))
}

fn nsh() -> String {
    let p = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../desktop/build/installer.nsh"
    );
    fs::read_to_string(p).unwrap()
}

const PREFIX: &str = "HKLM\\SOFTWARE\\Microsoft\\Windows\\Windows Error Reporting\\LocalDumps\\";
const ROOT: &str = "%LOCALAPPDATA%\\LucidAgentIDE";
const NSH_ROOT: &str = "%LOCALAPPDATA%\\${LUCID_DATA_DIR_NAME}";

fn nsh_line_for(name: &str) -> String {
    let w = wer_local_dumps("X.exe", NSH_ROOT).unwrap();
    let v = w.values.iter().find(|v| v.name == name).unwrap();
    match &v.data {
        RegData::Dword(n) => {
            format!(
                "WriteRegDWORD HKLM \"${{LUCID_WER_KEY}}\" \"{}\" {n}",
                v.name
            )
        }
        RegData::ExpandSz(s) => format!(
            "WriteRegExpandStr HKLM \"${{LUCID_WER_KEY}}\" \"{}\" \"{s}\"",
            v.name
        ),
    }
}

// ---------------------------------------------------------------------------------------------
// crash_dumps.test.ts: planDumpPrune

#[test]
fn ts_crash_dumps_the_cap_is_small_and_positive() {
    const { assert!(CRASH_DUMP_KEEP >= 1) };
    const { assert!(CRASH_DUMP_KEEP <= 10) };
}

#[test]
fn ts_crash_dumps_at_or_under_the_cap_nothing_is_deleted() {
    let files: Vec<DumpFile> = (0..CRASH_DUMP_KEEP)
        .map(|i| dmp(&format!("d{i}.dmp"), 1000.0 + i as f64))
        .collect();
    assert!(plan_dump_prune(&files, &opts(None, None, Some(2000.0))).is_empty());
    assert!(plan_dump_prune(&[], &PruneOptions::default()).is_empty());
}

#[test]
fn ts_crash_dumps_over_the_default_cap_the_oldest_dumps_go_and_the_newest_crash_dump_keep_stay() {
    let files: Vec<DumpFile> = (0..CRASH_DUMP_KEEP + 3)
        .map(|i| dmp(&format!("d{i}.dmp"), 1000.0 + i as f64))
        .collect();
    let n = files.len();
    // Shuffle so the plan cannot rely on input order.
    let mut shuffled = vec![
        files[3].clone(),
        files[0].clone(),
        files[n - 1].clone(),
        files[1].clone(),
    ];
    shuffled.extend(files[4..n - 1].iter().cloned());
    shuffled.push(files[2].clone());
    let doomed = plan_dump_prune(&shuffled, &opts(None, None, Some(2000.0)));
    assert_eq!(
        set(&doomed),
        set(&[
            files[0].path.clone(),
            files[1].path.clone(),
            files[2].path.clone()
        ])
    );
    assert_eq!(doomed.len(), 3);
}

#[test]
fn ts_crash_dumps_an_explicit_keep_is_honored() {
    let files = vec![
        dmp("a.dmp", 10.0),
        dmp("b.dmp", 30.0),
        dmp("c.dmp", 20.0),
        dmp("d.dmp", 40.0),
    ];
    assert_eq!(
        set(&plan_dump_prune(&files, &opts(Some(2), None, Some(2000.0)))),
        set(&["/dumps/a.dmp".to_string(), "/dumps/c.dmp".to_string()])
    );
    let all: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
    assert_eq!(
        set(&plan_dump_prune(&files, &opts(Some(0), None, Some(2000.0)))),
        set(&all)
    );
}

#[test]
fn ts_crash_dumps_only_minidumps_count_toward_the_cap_and_only_minidumps_are_ever_deleted() {
    let files = vec![
        dmp("settings.dat", 1.0),
        dmp("metadata", 2.0),
        dmp("old.json", 3.0),
        dmp("x.dmp", 100.0),
        dmp("y.DMP", 200.0),
        dmp("z.dmp", 300.0),
    ];
    assert_eq!(
        plan_dump_prune(&files, &opts(Some(2), None, Some(2000.0))),
        vec!["/dumps/x.dmp".to_string()]
    );
    assert!(plan_dump_prune(&files, &opts(Some(3), None, Some(2000.0))).is_empty());
}

#[test]
fn ts_crash_dumps_dumps_older_than_the_maximum_age_go_even_under_the_cap() {
    let now = 100.0 * CRASH_DUMP_MAX_AGE_MS;
    let files = vec![
        dmp("old.dmp", now - CRASH_DUMP_MAX_AGE_MS - 1.0),
        dmp("fresh.dmp", now - 1000.0),
    ];
    assert_eq!(
        plan_dump_prune(&files, &opts(None, None, Some(now))),
        vec!["/dumps/old.dmp".to_string()]
    );
    assert!(
        plan_dump_prune(
            &files,
            &opts(None, Some(2.0 * CRASH_DUMP_MAX_AGE_MS), Some(now))
        )
        .is_empty()
    );
}

#[test]
fn ts_crash_dumps_a_renderer_or_gpu_crash_loop_never_evicts_the_newest_main_process_dump() {
    let now = 1_000_000.0;
    let mut files = vec![
        DumpFile {
            path: "/dumps/main-old.dmp".into(),
            mtime_ms: now - 500.0,
            main: true,
        },
        DumpFile {
            path: "/dumps/main-new.dmp".into(),
            mtime_ms: now - 400.0,
            main: true,
        },
    ];
    files.extend((0..6).map(|i| dmp(&format!("gpu{i}.dmp"), now - 300.0 + f64::from(i))));
    let doomed = set(&plan_dump_prune(&files, &opts(Some(2), None, Some(now))));
    assert!(!doomed.contains("/dumps/main-new.dmp"));
    assert!(doomed.contains("/dumps/main-old.dmp"));
    assert!(!doomed.contains("/dumps/gpu5.dmp"));
    assert_eq!(doomed.len(), 5);
}

// ---------------------------------------------------------------------------------------------
// crash_dumps.test.ts: pruneCrashDumps

#[test]
fn ts_crash_dumps_deletes_the_oldest_dumps_beyond_the_cap_including_crashpads_nested_report_folders()
 {
    let s = Scratch::new("crash-dumps-test-");
    let dir = &s.0;
    // Crashpad keeps reports in subfolders (completed/, pending/, new/); WER writes into the folder itself.
    let paths = [
        dir.join("completed").join("r1.dmp"),
        dir.join("pending").join("r2.dmp"),
        dir.join("LucidAgentIDE.exe.1234.dmp"),
        dir.join("completed").join("r4.dmp"),
        dir.join("new").join("r5.dmp"),
    ];
    for (i, p) in paths.iter().enumerate() {
        put(p, 1000.0 - i as f64 * 100.0); // paths[0] oldest, paths[4] newest
    }
    let settings = dir.join("settings.dat");
    fs::write(&settings, "x").unwrap();
    set_mtime_secs(&settings, 1.0); // the oldest file of all, and still not a dump

    let deleted = prune_crash_dumps(dir, &opts(Some(2), None, None));
    assert_eq!(ps(&deleted), ps(&paths[..3]));
    for p in &paths[..3] {
        assert!(!p.exists());
    }
    for p in &paths[3..] {
        assert!(p.exists());
    }
    assert!(settings.exists());
}

#[test]
fn ts_crash_dumps_uses_crash_dump_keep_by_default() {
    let s = Scratch::new("crash-dumps-test-");
    let dir = &s.0;
    let paths: Vec<PathBuf> = (0..CRASH_DUMP_KEEP + 2)
        .map(|i| dir.join(format!("d{i}.dmp")))
        .collect();
    for (i, p) in paths.iter().enumerate() {
        put(p, 1000.0 - i as f64 * 10.0);
    }
    let deleted = prune_crash_dumps(dir, &PruneOptions::default());
    assert_eq!(ps(&deleted), ps(&paths[..2]));
    for p in &paths[2..] {
        assert!(p.exists());
    }
}

#[test]
fn ts_crash_dumps_keeps_the_newest_main_process_dump_crashpad_ptype_browser_and_wer_dumps_of_a_recorded_main_pid()
 {
    let s = Scratch::new("crash-dumps-test-");
    let dir = &s.0;
    let crashpad_main = dir.join("pending").join("main.dmp");
    let wer_main = dir.join("LucidAgentIDE.exe.4242.dmp");
    let wer_other = dir.join("LucidAgentIDE.exe.777.dmp");
    put(&crashpad_main, 900.0);
    fs::write(&crashpad_main, dump_bytes("browser")).unwrap();
    set_mtime_secs(&crashpad_main, now_secs() - 900.0);
    put(&wer_main, 800.0);
    put(&wer_other, 700.0);
    for i in 0..3 {
        put(
            &dir.join("pending").join(format!("gpu{i}.dmp")),
            100.0 - f64::from(i),
        );
    }
    fs::write(dir.join("main-pids"), "4242\n").unwrap();
    let deleted = ps(&prune_crash_dumps(dir, &opts(Some(2), None, None)));
    assert!(wer_main.exists()); // newest main dump
    assert!(deleted.contains(&crashpad_main)); // older main dump: only the newest is protected
    assert!(deleted.contains(&wer_other));
}

#[test]
fn ts_crash_dumps_detects_a_crashpad_main_process_dump_but_not_a_renderer_one() {
    let s = Scratch::new("crash-dumps-test-");
    let main = s.0.join("m.dmp");
    let rend = s.0.join("r.dmp");
    fs::write(&main, dump_bytes("browser")).unwrap();
    fs::write(&rend, dump_bytes("renderer")).unwrap();
    assert!(is_main_process_dump(&main, &HashSet::new()));
    assert!(!is_main_process_dump(&rend, &HashSet::new()));
}

#[test]
fn ts_crash_dumps_a_missing_folder_prunes_nothing_and_does_not_throw() {
    let s = Scratch::new("crash-dumps-test-");
    let dir = s.0.join("never-created");
    assert!(prune_crash_dumps(&dir, &PruneOptions::default()).is_empty());
    assert!(!dir.exists());
}

// ---------------------------------------------------------------------------------------------
// crash_dumps.test.ts: werLocalDumps

#[test]
fn ts_crash_dumps_a_per_app_local_dumps_key_under_hklm_named_for_the_executable() {
    assert_eq!(
        wer_local_dumps("LucidAgentIDE.exe", ROOT).unwrap().key,
        format!("{PREFIX}LucidAgentIDE.exe")
    );
    assert_eq!(
        wer_local_dumps("Lucid Creator.exe", ROOT).unwrap().key,
        format!("{PREFIX}Lucid Creator.exe")
    );
}

#[test]
fn ts_crash_dumps_minidumps_capped_written_under_the_data_root() {
    let values = wer_local_dumps("LucidAgentIDE.exe", ROOT).unwrap().values;
    let mut names: Vec<&str> = values.iter().map(|v| v.name).collect();
    names.sort_unstable();
    assert_eq!(names, ["DumpCount", "DumpFolder", "DumpType"]);
    assert_eq!(values.len(), 3);
    let by = |n: &str| values.iter().find(|v| v.name == n).unwrap().clone();

    // DumpType 1 = mini dump (2 would be a full dump: the whole address space, every prompt and secret).
    assert_eq!(by("DumpType").data, RegData::Dword(1));
    assert_eq!(by("DumpType").data.type_name(), "REG_DWORD");
    assert_eq!(by("DumpCount").data, RegData::Dword(CRASH_DUMP_KEEP as u32));
    assert_eq!(by("DumpCount").data.type_name(), "REG_DWORD");
    // REG_EXPAND_SZ so %LOCALAPPDATA% expands for the user whose process crashed, not the installing admin.
    assert_eq!(
        by("DumpFolder").data,
        RegData::ExpandSz(format!("{ROOT}\\crash-dumps"))
    );
    assert_eq!(by("DumpFolder").data.type_name(), "REG_EXPAND_SZ");
    assert_eq!(CRASH_DUMP_DIR_NAME, "crash-dumps");
}

#[test]
fn ts_crash_dumps_the_dump_folder_follows_the_data_root_it_is_given() {
    let values = wer_local_dumps(
        "LucidAgentIDE.exe",
        "C:\\Users\\a\\AppData\\Local\\LucidAgentIDE\\",
    )
    .unwrap()
    .values;
    let folder = values.iter().find(|v| v.name == "DumpFolder").unwrap();
    assert_eq!(
        folder.data,
        RegData::ExpandSz("C:\\Users\\a\\AppData\\Local\\LucidAgentIDE\\crash-dumps".into())
    );
}

#[test]
fn ts_crash_dumps_refuses_anything_but_a_bare_executable_name_so_the_key_cannot_escape_local_dumps()
{
    for bad in [
        "",
        "LucidAgentIDE",
        "..\\Run.exe",
        "x\\y.exe",
        "x/y.exe",
        "C:\\Program Files\\LucidAgentIDE.exe",
        "a\".exe",
    ] {
        let err = wer_local_dumps(bad, ROOT).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("not a bare executable name: {bad}")
        );
    }
}

// ---------------------------------------------------------------------------------------------
// crash_dumps_installer.test.ts: installer.nsh WER LocalDumps

#[test]
fn ts_crash_dumps_installer_dump_folder_matches_wer_local_dumps() {
    assert!(nsh().contains(&nsh_line_for("DumpFolder")));
}

#[test]
fn ts_crash_dumps_installer_dump_count_matches_wer_local_dumps() {
    assert!(nsh().contains(&nsh_line_for("DumpCount")));
}

#[test]
fn ts_crash_dumps_installer_dump_type_matches_wer_local_dumps() {
    assert!(nsh().contains(&nsh_line_for("DumpType")));
}

#[test]
fn ts_crash_dumps_installer_the_key_path_matches_wer_local_dumps() {
    let nsh = nsh();
    let key = wer_local_dumps("X.exe", "C:\\r").unwrap().key;
    let key = format!(
        "{}${{APP_EXECUTABLE_FILENAME}}",
        key.strip_suffix("X.exe").unwrap()
    );
    let marker = "!define LUCID_WER_KEY \"";
    let start = nsh.find(marker).unwrap() + marker.len();
    let captured = &nsh[start..start + nsh[start..].find('"').unwrap()];
    assert!(!captured.is_empty());
    assert_eq!(key, format!("HKLM\\{captured}"));
}

#[test]
fn ts_crash_dumps_installer_only_per_machine_installs_write_hklm() {
    use Tok::*;
    assert!(re_match(
        &nsh(),
        &[
            L("${if} $installMode == \"all\""),
            Ws,
            OptComment,
            L("SetRegView 64"),
            Ws,
            L("WriteRegExpandStr HKLM \"${LUCID_WER_KEY}\" \"DumpFolder\""),
        ]
    ));
}

#[test]
fn ts_crash_dumps_installer_the_dump_folder_name_follows_electrons_user_data_name_per_flavor() {
    use Tok::*;
    assert!(re_match(
        &nsh(),
        &[
            L("!if \"${PRODUCT_FILENAME}\" == \"LucidCreator\""),
            Ws,
            L("!define LUCID_DATA_DIR_NAME \"${PRODUCT_FILENAME}\""),
            Ws,
            L("!else"),
            Ws,
            L("!define LUCID_DATA_DIR_NAME \"${APP_PACKAGE_NAME}\""),
        ]
    ));
}

#[test]
fn ts_crash_dumps_installer_the_creator_branch_keys_on_the_creator_product_name_main_passes_to_app_set_name()
 {
    let product = lucid_base::build_flavor::CREATOR_FLAVOR.product_name;
    assert!(nsh().contains(&format!("!if \"${{PRODUCT_FILENAME}}\" == \"{product}\"")));
}

#[test]
fn ts_crash_dumps_installer_hklm_writes_and_the_uninstall_delete_use_the_64_bit_registry_view_wer_reads()
 {
    use Tok::*;
    let nsh = nsh();
    assert!(re_match(
        &nsh,
        &[
            L("SetRegView 64"),
            Ws,
            L("WriteRegExpandStr HKLM \"${LUCID_WER_KEY}\" \"DumpFolder\""),
            Any,
            L("\"DumpType\" 1"),
            Ws,
            L("SetRegView lastused"),
        ]
    ));
    assert!(re_match(
        &nsh,
        &[
            L("SetRegView 64"),
            Ws,
            L("DeleteRegKey HKLM \"${LUCID_WER_KEY}\""),
            Ws,
            L("SetRegView lastused"),
        ]
    ));
}

#[test]
fn ts_crash_dumps_installer_a_real_uninstall_not_an_update_removes_the_dump_folders_and_their_port_siblings()
 {
    use Tok::*;
    let nsh = nsh();
    let un = &nsh[nsh.find("!macro customUnInstall").unwrap()..];
    assert!(re_match(
        un,
        &[
            L("${ifNot} ${isUpdated}"),
            Any,
            L("SetShellVarContext current"),
            Any,
            L("!insertmacro lucidRemoveCrashDumps"),
        ]
    ));
    assert!(nsh.contains("RMDir /r \"$LOCALAPPDATA\\${LUCID_DATA_DIR_NAME}\\crash-dumps\""));
    assert!(nsh.contains("FindFirst $R0 $R1 \"$LOCALAPPDATA\\${LUCID_DATA_DIR_NAME}-*\""));
}

#[test]
fn ts_crash_dumps_installer_the_installer_never_writes_a_roaming_dump_folder() {
    use Tok::*;
    assert!(!re_match(
        &nsh(),
        &[L("DumpFolder\""), Ws, L("\"%APPDATA%")]
    ));
}

// ---------------------------------------------------------------------------------------------
// crash_dumps_installer.test.ts: crashDumpDirFor, reportedCrashDumpDir

#[test]
fn ts_crash_dumps_installer_windows_uses_localappdata_with_the_user_data_folder_name_per_port() {
    assert_eq!(
        crash_dump_dir_for(
            Some("C:\\Users\\a\\AppData\\Roaming\\LucidAgentIDE"),
            "win32",
            Some("C:\\Users\\a\\AppData\\Local")
        )
        .as_deref(),
        Some("C:\\Users\\a\\AppData\\Local\\LucidAgentIDE\\crash-dumps")
    );
    assert_eq!(
        crash_dump_dir_for(
            Some("C:\\Users\\a\\AppData\\Roaming\\LucidAgentIDE-7886"),
            "win32",
            Some("C:\\Users\\a\\AppData\\Local")
        )
        .as_deref(),
        Some("C:\\Users\\a\\AppData\\Local\\LucidAgentIDE-7886\\crash-dumps")
    );
}

#[test]
fn ts_crash_dumps_installer_windows_without_localappdata_gets_no_folder_rather_than_a_roaming_one()
{
    let ud = Some("C:\\Users\\a\\AppData\\Roaming\\LucidAgentIDE");
    assert_eq!(crash_dump_dir_for(ud, "win32", None), None);
    assert_eq!(crash_dump_dir_for(ud, "win32", Some("rel")), None);
}

#[test]
fn ts_crash_dumps_installer_mac_os_and_linux_keep_user_data_crash_dumps() {
    assert_eq!(
        crash_dump_dir_for(
            Some("/Users/a/Library/Application Support/LucidAgentIDE"),
            "darwin",
            Some("C:\\x")
        )
        .as_deref(),
        Some("/Users/a/Library/Application Support/LucidAgentIDE/crash-dumps")
    );
    assert_eq!(
        crash_dump_dir_for(Some("/home/a/.config/LucidAgentIDE"), "linux", None).as_deref(),
        Some("/home/a/.config/LucidAgentIDE/crash-dumps")
    );
}

#[test]
fn ts_crash_dumps_installer_shows_the_folder_main_started_the_reporter_with() {
    assert_eq!(
        reported_crash_dump_dir(Some("/u/LucidAgentIDE/crash-dumps")),
        "/u/LucidAgentIDE/crash-dumps"
    );
    assert_eq!(
        reported_crash_dump_dir(Some(
            "C:\\Users\\a\\AppData\\Local\\LucidAgentIDE\\crash-dumps"
        )),
        "C:\\Users\\a\\AppData\\Local\\LucidAgentIDE\\crash-dumps"
    );
}

#[test]
fn ts_crash_dumps_installer_hides_the_note_when_main_did_not_start_it_unset_empty_relative() {
    assert_eq!(reported_crash_dump_dir(None), "");
    assert_eq!(reported_crash_dump_dir(Some("")), "");
    assert_eq!(reported_crash_dump_dir(Some("crash-dumps")), "");
}

// Runs only on Windows, like the TS `describe.skipIf(process.platform !== "win32")("Windows host")`.

#[test]
#[cfg_attr(not(windows), ignore = "Windows host only")]
fn ts_crash_dumps_installer_the_dump_folder_sits_under_the_real_localappdata_never_appdata() {
    let appdata = std::env::var("APPDATA").unwrap();
    let local = std::env::var("LOCALAPPDATA").unwrap();
    let ud = Path::new(&appdata).join("LucidAgentIDE");
    let dir = crash_dump_dir_for(ud.to_str(), "win32", Some(&local));
    let want = Path::new(&local).join("LucidAgentIDE").join("crash-dumps");
    assert_eq!(dir.as_deref(), want.to_str());
}

#[test]
#[cfg_attr(not(windows), ignore = "Windows host only")]
fn ts_crash_dumps_installer_prune_keeps_a_wer_dump_of_a_recorded_main_pid_on_ntfs() {
    let s = Scratch::new("crash-dumps-win-");
    let dir = &s.0;
    let main = dir.join("LucidAgentIDE.exe.4242.dmp");
    fs::write(&main, "MDMP").unwrap();
    fs::create_dir(dir.join("reports")).unwrap();
    for i in 0..3 {
        fs::write(dir.join("reports").join(format!("r{i}.dmp")), "MDMP").unwrap();
    }
    fs::write(dir.join("main-pids"), "4242\r\n").unwrap();
    prune_crash_dumps(
        dir,
        &opts(Some(1), None, Some(now_secs() * 1000.0 + 60_000.0)),
    );
    assert_eq!(fs::read_to_string(&main).unwrap(), "MDMP");
}
