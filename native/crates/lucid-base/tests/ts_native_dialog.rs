// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/native_dialog.test.ts` (5 tests), then characterization tests of the pick
//! flows (scripted runner) and of `run_to_text` (real `sh`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use lucid_base::native_dialog::{
    CANCEL_MARK, NativePickOpts, NativePickResult, PICKED_MARK, PickParse, RunOptions, RunOutput,
    escape_apple_script, linux_pick_commands, mac_pick_source, parse_win_pick,
    pick_folder_native_with, win_pick_failure_reason, win_pick_script,
};

fn picked(path: &str) -> PickParse {
    PickParse::Picked(path.to_owned())
}

#[test]
fn ts_native_dialog_win32_script_opens_the_modern_ifileopendialog_folder_picker_not_the_legacy_tree()
 {
    let s = win_pick_script();
    assert!(s.contains("FOS_PICKFOLDERS"));
    assert!(s.contains("DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7"));
    assert!(!s.contains("FolderBrowserDialog"));
    assert!(s.contains("$env:LUCID_PICK_TITLE"));
    assert!(s.contains("$env:LUCID_PICK_OK"));
    assert!(s.contains(PICKED_MARK) && s.contains(CANCEL_MARK));
}

#[test]
fn ts_native_dialog_win32_stdout_parse_picked_cancelled_garbage_noise_before_the_marker() {
    assert_eq!(
        parse_win_pick(&format!("{PICKED_MARK}C:\\Users\\me\\data\r\n")),
        picked("C:\\Users\\me\\data")
    );
    assert_eq!(parse_win_pick(CANCEL_MARK), PickParse::Cancelled);
    assert_eq!(
        parse_win_pick("unexpected compiler output"),
        PickParse::Error
    );
    assert_eq!(
        parse_win_pick(&format!("warning noise\n{PICKED_MARK}D:\\x")),
        picked("D:\\x")
    );
    assert_eq!(parse_win_pick(PICKED_MARK), PickParse::Error);
}

#[test]
fn ts_native_dialog_applescript_titles_are_escaped_so_a_quote_cannot_break_out_of_the_source() {
    assert_eq!(
        escape_apple_script("a \"quoted\" \\ title"),
        "a \\\"quoted\\\" \\\\ title"
    );
    assert_eq!(
        mac_pick_source("say \"hi\""),
        "POSIX path of (choose folder with prompt \"say \\\"hi\\\"\")"
    );
}

#[test]
fn ts_native_dialog_linux_candidates_zenity_first_kdialog_fallback_title_as_its_own_argv_element() {
    let title = "My title; rm -rf /";
    let commands = linux_pick_commands(title, Some("/home/me"));
    assert_eq!(commands[0][0], "zenity");
    assert_eq!(commands[1][0], "kdialog");
    for argv in &commands {
        assert!(argv.iter().any(|a| a == title), "{argv:?}");
    }
}

#[test]
fn ts_native_dialog_winpickfailurereason_names_constrained_language_mode_else_the_first_stderr_line()
 {
    assert!(
        win_pick_failure_reason(
            "Cannot add type. Definition of new types is not supported in this language mode.\r\nAt line:2"
        )
        .contains("Constrained Language Mode")
    );
    assert_eq!(
        win_pick_failure_reason("\r\nAdd-Type : something else broke\r\n"),
        "the folder dialog script failed: Add-Type : something else broke"
    );
    assert_eq!(
        win_pick_failure_reason(""),
        "the folder dialog script produced no result"
    );
}

#[test]
fn char_native_dialog_the_reason_is_cut_in_utf16_units_without_splitting_a_character() {
    let line = format!("{}\u{1f600}", "e".repeat(159));
    assert_eq!(
        win_pick_failure_reason(&line),
        format!("the folder dialog script failed: {}", "e".repeat(159))
    );
}

fn out(exit_code: i32, stdout: &str, stderr: &str) -> RunOutput {
    RunOutput {
        exit_code,
        stdout: stdout.to_owned(),
        stderr: stderr.to_owned(),
    }
}

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// Runs a pick with scripted replies; returns the result and each argv that was run.
fn pick(
    platform: &str,
    vars: &[(&str, &str)],
    opts: &NativePickOpts,
    replies: &[RunOutput],
) -> (NativePickResult, Vec<Vec<String>>) {
    let calls = RefCell::new(Vec::new());
    let mut replies = replies.iter();
    let result = pick_folder_native_with(
        opts,
        platform,
        &env(vars),
        &AtomicBool::new(false),
        |argv: &[String], _: RunOptions<'_>| {
            calls.borrow_mut().push(argv.to_vec());
            replies.next().expect("an unscripted run").clone()
        },
    );
    (result, calls.into_inner())
}

fn answered(path: Option<&str>) -> NativePickResult {
    NativePickResult {
        supported: true,
        path: path.map(str::to_owned),
        reason: None,
    }
}

fn unsupported(reason: Option<&str>) -> NativePickResult {
    NativePickResult {
        supported: false,
        path: None,
        reason: reason.map(str::to_owned),
    }
}

const DISPLAY: &[(&str, &str)] = &[("DISPLAY", ":0")];

#[test]
fn char_native_dialog_linux_without_a_display_is_unsupported_and_runs_nothing() {
    for vars in [&[][..], &[("DISPLAY", ""), ("WAYLAND_DISPLAY", "")]] {
        let (result, calls) = pick("linux", vars, &NativePickOpts::default(), &[]);
        assert_eq!(result, unsupported(None));
        assert!(calls.is_empty(), "{calls:?}");
    }
}

#[test]
fn char_native_dialog_linux_takes_the_first_dialog_that_answers() {
    let opts = NativePickOpts::default();
    let wayland = &[("WAYLAND_DISPLAY", "wayland-1")];
    let (result, calls) = pick("linux", wayland, &opts, &[out(0, "/srv/data\n", "")]);
    assert_eq!(result, answered(Some("/srv/data")));
    assert_eq!(calls.len(), 1);
    // Exit 1 is the user's cancel: kdialog is not asked.
    let (result, calls) = pick("linux", DISPLAY, &opts, &[out(1, "", "")]);
    assert_eq!(result, answered(None));
    assert_eq!(calls.len(), 1);
    // A missing zenity (exit -1), or an empty success, falls through to kdialog.
    for first in [out(-1, "", ""), out(0, " \n", "")] {
        let (result, calls) = pick("linux", DISPLAY, &opts, &[first, out(0, "/k\n", "")]);
        assert_eq!(result, answered(Some("/k")));
        assert_eq!(calls[1][0], "kdialog");
    }
    let (result, _) = pick("linux", DISPLAY, &opts, &[out(-1, "", ""), out(-1, "", "")]);
    assert_eq!(result, unsupported(None));
}

#[test]
fn char_native_dialog_a_path_printed_by_a_failed_dialog_is_not_a_pick() {
    let opts = NativePickOpts::default();
    let failed = out(5, "/x\n", "");
    let (result, calls) = pick("linux", DISPLAY, &opts, &[failed, out(0, "/k\n", "")]);
    assert_eq!(result, answered(Some("/k")));
    assert_eq!(calls.len(), 2);
    let failed = out(1, "/x\n", "boom");
    assert_eq!(pick("darwin", &[], &opts, &[failed]).0, unsupported(None));
}

#[test]
fn char_native_dialog_mac_reads_cancel_from_the_error_number() {
    let opts = NativePickOpts {
        title: Some("T".into()),
        ..NativePickOpts::default()
    };
    let (result, calls) = pick("darwin", &[], &opts, &[out(0, "/Users/me/x/\n", "")]);
    assert_eq!(result, answered(Some("/Users/me/x/")));
    assert_eq!(calls[0], ["osascript", "-e", &mac_pick_source("T")]);
    let cancel = out(1, "", "execution error: User canceled. (-128)");
    assert_eq!(pick("darwin", &[], &opts, &[cancel]).0, answered(None));
    let broken = out(1, "", "no such thing");
    assert_eq!(pick("darwin", &[], &opts, &[broken]).0, unsupported(None));
}

#[test]
fn char_native_dialog_win32_parses_the_script_marks_then_falls_back_to_the_helper() {
    let plain = NativePickOpts::default();
    let (result, calls) = pick(
        "win32",
        &[],
        &plain,
        &[out(0, &format!("{PICKED_MARK}C:\\x"), "")],
    );
    assert_eq!(result, answered(Some("C:\\x")));
    assert_eq!(
        calls[0][1..],
        [
            "-NoProfile",
            "-NonInteractive",
            "-Sta",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "-"
        ]
    );
    assert!(calls[0][0].ends_with("powershell.exe"), "{}", calls[0][0]);
    assert_eq!(
        pick("win32", &[], &plain, &[out(0, CANCEL_MARK, "")]).0,
        answered(None)
    );
    let broke = out(1, "", "boom\n");
    assert_eq!(
        pick("win32", &[], &plain, std::slice::from_ref(&broke)).0,
        unsupported(Some("the folder dialog script failed: boom"))
    );
    let helper = NativePickOpts {
        title: Some("Pick".into()),
        helper_fallback: Some("C:\\h.exe".into()),
        ..NativePickOpts::default()
    };
    let (result, calls) = pick(
        "win32",
        &[],
        &helper,
        &[broke.clone(), out(0, &format!("{PICKED_MARK}C:\\y"), "")],
    );
    assert_eq!(result, answered(Some("C:\\y")));
    assert_eq!(calls[1], ["C:\\h.exe", "--pick-folder", "Pick"]);
    assert_eq!(
        pick(
            "win32",
            &[],
            &helper,
            &[broke.clone(), out(0, CANCEL_MARK, "")]
        )
        .0,
        answered(None)
    );
    let long = "e".repeat(200);
    let (result, _) = pick("win32", &[], &helper, &[broke.clone(), out(1, "", &long)]);
    assert_eq!(
        result.reason.expect("reason"),
        format!(
            "the folder dialog script failed: boom; the helper fallback also failed: {}",
            "e".repeat(120)
        )
    );
    let (result, _) = pick("win32", &[], &helper, &[broke, out(1, "", " \n")]);
    assert_eq!(
        result.reason.as_deref(),
        Some("the folder dialog script failed: boom; the helper fallback also failed")
    );
}

#[test]
fn char_native_dialog_win32_passes_the_texts_in_the_environment() {
    let opts = NativePickOpts {
        button_label: Some("Allow".into()),
        ..NativePickOpts::default()
    };
    let mut seen = Vec::new();
    pick_folder_native_with(
        &opts,
        "win32",
        &HashMap::new(),
        &AtomicBool::new(false),
        |_: &[String], run: RunOptions<'_>| {
            assert_eq!(run.stdin_text, Some(win_pick_script()));
            seen = run
                .env
                .iter()
                .map(|(k, v)| ((*k).to_owned(), v.map(str::to_owned)))
                .collect();
            out(0, CANCEL_MARK, "")
        },
    );
    assert_eq!(
        seen,
        [
            (
                "LUCID_PICK_TITLE".to_owned(),
                Some("Choose a folder".to_owned())
            ),
            ("LUCID_PICK_OK".to_owned(), Some("Allow".to_owned())),
        ]
    );
}

#[test]
fn char_native_dialog_a_second_ask_reads_as_cancel_and_the_flag_is_released() {
    let in_flight = AtomicBool::new(false);
    let ask = |run: &mut dyn FnMut() -> RunOutput| {
        pick_folder_native_with(
            &NativePickOpts::default(),
            "darwin",
            &HashMap::new(),
            &in_flight,
            |_: &[String], _: RunOptions<'_>| run(),
        )
    };
    let first = ask(&mut || {
        let second = ask(&mut || panic!("a second dialog must not open"));
        assert_eq!(second, answered(None));
        out(0, "/a", "")
    });
    assert_eq!(first, answered(Some("/a")));
    assert!(!in_flight.load(Ordering::SeqCst));
}

#[test]
fn char_native_dialog_debug_hides_what_goes_in_and_comes_out_of_a_child() {
    let env = [("KEY", Some("hunter2"))];
    let options = RunOptions {
        stdin_text: Some("hunter2"),
        env: &env,
        ..RunOptions::default()
    };
    let output = out(0, "hunter2", "hunter2");
    assert!(!format!("{options:?} {output:?}").contains("hunter2"));
}

#[cfg(unix)]
mod run_to_text {
    use std::time::{Duration, Instant};

    use lucid_base::native_dialog::{MAX_OUTPUT_BYTES, RunOptions, run_to_text};

    fn sh(script: &str, options: RunOptions<'_>) -> (i32, String, String) {
        let argv = ["/bin/sh".to_owned(), "-c".to_owned(), script.to_owned()];
        let out = run_to_text(&argv, options);
        (out.exit_code, out.stdout, out.stderr)
    }

    #[test]
    fn char_native_dialog_run_to_text_collects_both_streams_and_the_exit_code() {
        let (code, stdout, stderr) = sh("echo out; echo err >&2; exit 3", RunOptions::default());
        assert_eq!(
            (code, stdout.as_str(), stderr.as_str()),
            (3, "out\n", "err\n")
        );
    }

    #[test]
    fn char_native_dialog_run_to_text_writes_stdin_and_applies_the_environment() {
        let env = [("LUCID_T", Some("set")), ("HOME", None)];
        let options = RunOptions {
            stdin_text: Some("from stdin\n"),
            env: &env,
            ..RunOptions::default()
        };
        let (code, stdout, _) = sh("read line; echo \"$line|$LUCID_T|${HOME-unset}\"", options);
        assert_eq!((code, stdout.as_str()), (0, "from stdin|set|unset\n"));
        // With no stdin text the child reads end of input at once.
        let (_, stdout, _) = sh("read line || echo eof", RunOptions::default());
        assert_eq!(stdout, "eof\n");
    }

    #[test]
    fn char_native_dialog_run_to_text_a_program_that_cannot_start_is_minus_one() {
        for program in ["/nonexistent/x", "lucid-no-such-program", ""] {
            let out = run_to_text(&[program.to_owned()], RunOptions::default());
            assert_eq!(out.exit_code, -1, "{program:?}");
        }
        assert_eq!(run_to_text(&[], RunOptions::default()).exit_code, -1);
    }

    #[test]
    fn char_native_dialog_run_to_text_a_bare_name_resolves_on_the_given_path() {
        let env = [("PATH", Some("/bin:/usr/bin"))];
        let options = RunOptions {
            env: &env,
            ..RunOptions::default()
        };
        let out = run_to_text(&["true".to_owned()], options);
        assert_eq!(out.exit_code, 0);
    }

    #[test]
    fn char_native_dialog_run_to_text_never_resolves_a_bare_name_through_a_relative_path_entry() {
        let dir = std::env::temp_dir().join(format!("lucid-relpath-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let tool = dir.join("lucid-rel-tool");
        // A shell without input ends with 0. A link, because a file just written may be busy: a program that
        // another test starts at that moment still holds it open.
        std::os::unix::fs::symlink("/bin/sh", &tool).expect("link");
        // The same folder, spelled from the working folder.
        let cwd = std::env::current_dir().expect("cwd");
        let mut relative = "../".repeat(cwd.components().count() - 1);
        relative.push_str(dir.to_str().expect("utf-8").trim_start_matches('/'));
        assert!(
            std::path::Path::new(&relative)
                .join("lucid-rel-tool")
                .is_file()
        );

        let run = |path: &str| {
            let env = [("PATH", Some(path))];
            let options = RunOptions {
                env: &env,
                ..RunOptions::default()
            };
            run_to_text(&["lucid-rel-tool".to_owned()], options).exit_code
        };
        let (absolute, through_relative) = (run(dir.to_str().expect("utf-8")), run(&relative));
        std::fs::remove_dir_all(&dir).expect("cleanup");
        assert_eq!((absolute, through_relative), (0, -1));
    }

    #[test]
    fn char_native_dialog_run_to_text_a_timeout_past_the_clock_starts_nothing() {
        let marker = std::env::temp_dir().join(format!("lucid-nostart-{}", std::process::id()));
        let options = RunOptions {
            timeout: Duration::MAX,
            ..RunOptions::default()
        };
        let (code, ..) = sh(&format!(": > '{}'", marker.display()), options);
        assert_eq!(code, -1);
        assert!(!marker.exists());
    }

    #[test]
    fn char_native_dialog_run_to_text_kills_a_child_as_soon_as_it_prints_past_the_cap() {
        let started = Instant::now();
        let script = format!("head -c {} /dev/zero; exec sleep 30", MAX_OUTPUT_BYTES + 1);
        let (code, stdout, _) = sh(&script, RunOptions::default());
        assert_eq!((code, stdout.len()), (-1, 0));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn char_native_dialog_run_to_text_kills_an_abandoned_child_at_the_timeout() {
        let started = Instant::now();
        let options = RunOptions {
            timeout: Duration::from_millis(100),
            ..RunOptions::default()
        };
        let (code, ..) = sh("exec sleep 30", options);
        assert_eq!(code, -1);
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn char_native_dialog_run_to_text_does_not_wait_for_a_grandchild_holding_the_pipes() {
        let started = Instant::now();
        let (code, stdout, _) = sh("sleep 30 & echo done", RunOptions::default());
        assert_eq!((code, stdout.as_str()), (0, "done\n"));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn char_native_dialog_run_to_text_output_past_the_cap_is_a_failure_not_a_truncation() {
        let script = format!("head -c {} /dev/zero", MAX_OUTPUT_BYTES + 1);
        let (code, stdout, stderr) = sh(&script, RunOptions::default());
        assert_eq!((code, stdout.len(), stderr.len()), (-1, 0, 0));
        let script = format!("head -c {MAX_OUTPUT_BYTES} /dev/zero");
        let (code, stdout, _) = sh(&script, RunOptions::default());
        assert_eq!((code, stdout.len()), (0, MAX_OUTPUT_BYTES));
    }
}
