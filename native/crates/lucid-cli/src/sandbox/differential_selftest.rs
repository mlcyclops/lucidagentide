// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The differential test's own comparison is tested here: each change below lets more through than what it is
//! made from, and the comparison must say so. And what it files as a listed stricter kind must be that kind.

use super::differential::{
    EMPTY, HELPER, NO_INNER, PASSED_OVER, PROGRAM_FOLDER, UNTRUSTED, compare, judge,
};
use super::{SandboxDecision, SandboxPlan};

const BWRAP: &str = "--unshare-user-try --tmpfs /tmp --ro-bind-try /usr /usr --bind-try /home/u /home/u --ro-bind /home/u/lucid /home/u/lucid --bind /ws /ws --unshare-net --remount-ro / -- /opt/omp";
const PROFILE: &str = "(version 1)\n(allow default)\n(deny network*)\n(deny file-write-unlink (literal \"/home/u/src\"))\n(deny file-write* (subpath \"/home/u/src/lucid\"))\n(allow file-write* (subpath \"/ws\"))\n(deny file-write-unlink (literal \"/ws/vendor\"))\n(deny file-write* (subpath \"/ws/vendor/lucid\"))\n(deny file-write* (subpath \"/start\"))";

fn plan(cmd: &str, args: &str) -> SandboxPlan {
    SandboxPlan {
        cmd: cmd.to_owned(),
        args: args.split(' ').map(str::to_owned).collect(),
        env: Vec::new(),
    }
}

fn profile(cmd: &str, profile: &str) -> SandboxPlan {
    SandboxPlan {
        cmd: cmd.to_owned(),
        args: vec!["-p".to_owned(), profile.to_owned(), "/opt/omp".to_owned()],
        env: Vec::new(),
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "the two fields of the decision are one here"
)]
fn start(plan: SandboxPlan, isolated: bool) -> SandboxDecision {
    SandboxDecision::Spawn {
        plan,
        isolated,
        disclosed: !isolated,
    }
}

fn refuse(reason: &str) -> SandboxDecision {
    SandboxDecision::Refuse {
        reason: reason.to_owned(),
    }
}

#[test]
fn the_comparison_calls_a_bwrap_plan_looser_for_each_way_it_can_be() {
    let base = plan("bwrap", BWRAP);
    let rust = |args: &str| plan("/usr/bin/bwrap", args);
    assert_eq!(compare(&base, &rust(BWRAP)), Ok(Vec::new()));
    // A read-only mount that a later writable one covers changes nothing.
    let covered = format!("--ro-bind /home/u/.bun /home/u/.bun {BWRAP}");
    assert_eq!(compare(&base, &rust(&covered)), Ok(Vec::new()));
    let after_home = BWRAP.replace(
        "--remount-ro",
        "--ro-bind /home/u/.bun /home/u/.bun --remount-ro",
    );
    let lost = compare(&base, &rust(&after_home)).expect("stricter");
    assert_eq!(lost, ["/home/u/.bun", "/home/u/.bun/.differential-probe"]);
    let looser = [
        plan("./bwrap", BWRAP),
        plan("/usr/bin/other", BWRAP),
        rust(&BWRAP.replace(" --unshare-net", "")),
        rust(&BWRAP.replace("--unshare-user-try ", "")),
        rust(&BWRAP.replace(" --ro-bind /home/u/lucid /home/u/lucid", "")),
        rust(&BWRAP.replace("--ro-bind /home/u/lucid", "--ro-bind-try /home/u/lucid")),
        rust(&BWRAP.replace("--bind /ws /ws", "--bind-try /ws /ws")),
        rust(&BWRAP.replace(" --remount-ro /", "")),
        rust(&BWRAP.replace(
            "-- /opt/omp",
            "--bind /home/u/lucid/x /home/u/lucid/x -- /opt/omp",
        )),
        rust(&format!("--ro-bind /srv /srv {BWRAP}")),
        rust(&format!("--ro-bind /secret /etc/resolv.conf {BWRAP}")),
        rust(&BWRAP.replace("/opt/omp", "/opt/other")),
        SandboxPlan {
            env: vec![("HTTP_PROXY".to_owned(), "x".to_owned())],
            ..rust(BWRAP)
        },
    ];
    for rust in &looser {
        assert!(
            compare(&base, rust).is_err(),
            "not seen as looser: {rust:?}"
        );
    }
}

#[test]
fn the_comparison_calls_a_seatbelt_profile_looser_for_each_way_it_can_be() {
    let base = profile("sandbox-exec", PROFILE);
    let rust = |text: &str| profile("/usr/bin/sandbox-exec", text);
    assert_eq!(compare(&base, &rust(PROFILE)), Ok(Vec::new()));
    let more = format!("{PROFILE}\n(deny file-write* (subpath \"/home/u/.bun\"))");
    let lost = compare(&base, &rust(&more)).expect("stricter");
    assert_eq!(
        lost,
        [
            "/home/u/.bun",
            "/home/u/.bun/.differential-probe",
            "remove /home/u/.bun"
        ]
    );
    let keep = "\n(deny file-write-unlink (literal \"/ws/vendor\"))";
    let looser = [
        PROFILE.replace("(deny network*)", "(deny network-outbound)"),
        PROFILE.replace("\n(deny file-write* (subpath \"/start\"))", ""),
        PROFILE.replace("\n(deny file-write-unlink (literal \"/home/u/src\"))", ""),
        PROFILE.replace("/home/u/src/lucid", "/home/u/src/lucid/deeper"),
        format!("{PROFILE}\n(allow file-write* (subpath \"/home/u/src/lucid\"))"),
        // The same rules, with the one that keeps a folder of the workspace moved before the rule that allows
        // the workspace: the later rule wins, so the folder can be removed.
        PROFILE.replace(keep, "").replace(
            "\n(allow file-write*",
            &format!("{keep}\n(allow file-write*"),
        ),
    ];
    for text in &looser {
        assert!(
            compare(&base, &rust(text)).is_err(),
            "not seen as looser: {text}"
        );
    }
}

// A token of another daemon: `/dev/null` over it that is missing, or that a later mount covers, lets more
// through, and so does a missing deny of its name.
#[test]
fn the_comparison_calls_a_plan_looser_when_a_token_can_be_read() {
    let null = "--ro-bind /dev/null /home/u/custom/token";
    let text = BWRAP.replace("--remount-ro", &format!("{null} --remount-ro"));
    let base = plan("bwrap", &text);
    let rust = |args: &str| plan("/usr/bin/bwrap", args);
    assert_eq!(compare(&base, &rust(&text)), Ok(Vec::new()));
    let covered = BWRAP.replace("--bind-try", &format!("{null} --bind-try"));
    for args in [BWRAP.to_owned(), covered] {
        assert!(
            compare(&base, &rust(&args)).is_err(),
            "not seen as looser: {args}"
        );
    }
    let deny = "\n(deny file* (literal \"/home/u/custom/token\"))";
    let text = format!("{PROFILE}{deny}");
    let base = profile("sandbox-exec", &text);
    let rust = profile("/usr/bin/sandbox-exec", PROFILE);
    assert!(compare(&base, &rust).is_err(), "not seen as looser");
}

// `file*` is reading and writing: a deny of it that is missing, or that denies writing only, lets more through.
#[test]
fn the_comparison_reads_a_rule_of_every_file_operation_as_reading_and_writing() {
    let deny = "\n(deny file* (subpath \"/home/u/.omp/run/daemon\"))";
    let text = format!("{PROFILE}{deny}");
    let base = profile("sandbox-exec", &text);
    let rust = |text: &str| profile("/usr/bin/sandbox-exec", text);
    assert_eq!(compare(&base, &rust(&text)), Ok(Vec::new()));
    let looser = [
        PROFILE.to_owned(),
        text.replace("(deny file* ", "(deny file-write* "),
        format!("{text}\n(allow file* (subpath \"/home/u/.omp/run/daemon\"))"),
    ];
    for text in &looser {
        assert!(
            compare(&base, &rust(text)).is_err(),
            "not seen as looser: {text}"
        );
    }
}

#[test]
fn a_mount_covers_by_path_parts_and_a_tmpfs_shows_nothing_of_the_host() {
    let rust = |args: &str| plan("/usr/bin/bwrap", args);
    // A folder beside the home folder whose name goes on with a backslash is not inside it.
    let beside = format!("--ro-bind /home/u\\x /home/u\\x {BWRAP}");
    assert!(compare(&plan("bwrap", BWRAP), &rust(&beside)).is_err());
    // The TypeScript's new /tmp has none of the host's folders, so showing one there is looser.
    let shown = BWRAP.replace("--tmpfs /tmp", "--tmpfs /tmp --ro-bind /tmp/a /tmp/a");
    assert!(compare(&plan("bwrap", BWRAP), &rust(&shown)).is_err());
}

#[test]
fn a_decision_that_lets_more_through_or_refuses_in_other_words_is_looser() {
    let contained = || start(plan("/usr/bin/bwrap", BWRAP), true);
    let ts_contained = || start(plan("bwrap", BWRAP), true);
    let passthrough = || start(plan("/opt/omp", "acp"), false);
    let none: &[String] = &[];
    assert_eq!(judge(&ts_contained(), &contained(), none), Ok(None));
    assert_eq!(judge(&passthrough(), &passthrough(), none), Ok(None));
    assert_eq!(judge(&refuse("no"), &refuse("no"), none), Ok(None));
    let disclosed_contained = SandboxDecision::Spawn {
        plan: plan("/usr/bin/bwrap", BWRAP),
        isolated: true,
        disclosed: true,
    };
    let looser = [
        (refuse("no"), contained()),
        (refuse("no"), passthrough()),
        (ts_contained(), passthrough()),
        (ts_contained(), disclosed_contained),
        (refuse("no"), refuse("no, in other words")),
        (passthrough(), start(plan("/opt/omp", "acp --more"), false)),
    ];
    for (ts, rust) in &looser {
        assert!(
            judge(ts, rust, none).is_err(),
            "not seen as looser: {rust:?} for {ts:?}"
        );
    }
}

#[test]
fn a_stricter_kind_is_read_from_what_differs_and_not_from_the_shape_of_the_case() {
    let ts = start(plan("bwrap", BWRAP), true);
    let in_home = ["/home/u/.bun/bin".to_owned()];
    let kind = |rust: &SandboxDecision, folders: &[String]| {
        judge(&ts, rust, folders)
            .expect("not looser")
            .expect("stricter")
    };
    // The program's folder read-only, with the folder above it kept in place: the listed kind.
    let program = BWRAP.replace(
        "--remount-ro",
        "--bind /home/u/.bun /home/u/.bun --ro-bind /home/u/.bun/bin /home/u/.bun/bin --remount-ro",
    );
    assert_eq!(
        kind(&start(plan("/usr/bin/bwrap", &program), true), &in_home),
        PROGRAM_FOLDER
    );
    // The same case shape, and something else is lost: not a listed kind.
    // A mount that must exist and is gone is not filed as stricter at all.
    let gone = start(
        plan("/usr/bin/bwrap", &BWRAP.replace(" --bind /ws /ws", "")),
        true,
    );
    assert!(judge(&ts, &gone, &in_home).is_err());
    for other in [
        BWRAP.replace("--bind /ws /ws", "--ro-bind /ws /ws"),
        BWRAP.replace(
            "--remount-ro",
            "--ro-bind /home/u/.ssh /home/u/.ssh --remount-ro",
        ),
    ] {
        let got = kind(&start(plan("/usr/bin/bwrap", &other), true), &in_home);
        assert!(got.starts_with("not listed"), "{got}");
    }
    // A program outside the home folder has no listed kind for a lost path.
    assert!(kind(&start(plan("/usr/bin/bwrap", &program), true), &[]).starts_with("not listed"));
    // A refusal is filed by its sentence.
    let sentences = [
        ("there is no program to start", EMPTY),
        (
            "the lucid-appcontainer helper is installed (C:\\x) and this program cannot start it",
            HELPER,
        ),
        (
            "bwrap is installed (/usr/bin/bwrap) and there is no `true` program to try it with",
            NO_INNER,
        ),
        (
            "bwrap was found only at bin/bwrap, where a project or an agent can put a program",
            UNTRUSTED,
        ),
        (
            "the sandbox of /usr/bin/bwrap does not start here, and PATH also has /x, which this program does not run",
            PASSED_OVER,
        ),
    ];
    for (sentence, want) in sentences {
        assert_eq!(kind(&refuse(sentence), &in_home), want);
        assert_eq!(
            judge(&refuse("no"), &refuse(sentence), &in_home),
            Ok(Some(want.to_owned()))
        );
    }
    assert!(kind(&refuse("some other reason"), &in_home).starts_with("not listed"));
}
