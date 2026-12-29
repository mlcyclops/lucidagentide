// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Asking Windows for the Group Policy key (`readRegistryPolicy` of `desktop/managed_config.ts`, ADR-0844): `reg.exe`
//! first, Windows PowerShell where that gives no clean answer.

use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use super::group_policy::{
    GPO_KEY, GroupPolicy, PS_PRESENT, lines, registry_values, starts_with_ignore_case,
};
#[cfg(windows)]
use crate::fsread::MAX_POLICY_BYTES;
use crate::jsutil::{is_js_ws, js_trim};

const GPO_PARENT: &str = r"HKLM\Software\Policies";
const PS_ABSENT: &str = "LUCID-POLICY absent";
const FIRST: Duration = Duration::from_secs(4);
const AGAIN: Duration = Duration::from_secs(15);

/// Why a query gave no text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Failure {
    /// The exit code, when the program ended by itself.
    status: Option<i32>,
    /// It printed more than fits.
    over_cap: bool,
    /// What it printed until then.
    stdout: String,
}

type Answer = Result<String, Failure>;

/// Does the text name the policy key or a key under it?
fn names_policy_key(text: &str) -> bool {
    const KEY: &str = r"HKEY_LOCAL_MACHINE\Software\Policies\LucidAgentIDE";
    lines(text).any(|l| {
        starts_with_ignore_case(l, KEY)
            && l.get(KEY.len()..)
                .is_some_and(|rest| rest.starts_with('\\') || js_trim(rest).is_empty())
    })
}

enum Asked {
    Text(String),
    /// Exit code 1 without output, which `reg.exe` also gives when it is not allowed to run a query.
    Absent,
    OverCap,
    NoAnswer,
}

/// One `reg query`, tried once more with 15 seconds; output over the cap is not read again. Also whether what any
/// try printed, one that failed included, names the policy key by `is_key`.
fn reg_query(run: &mut dyn FnMut(Duration) -> Answer, is_key: fn(&str) -> bool) -> (Asked, bool) {
    let mut named = false;
    for timeout in [FIRST, AGAIN] {
        match run(timeout) {
            Ok(text) => {
                named |= is_key(&text);
                return (Asked::Text(text), named);
            }
            Err(e) => {
                named |= is_key(&e.stdout);
                if e.status == Some(1) && js_trim(&e.stdout).is_empty() {
                    return (Asked::Absent, named);
                }
                if e.over_cap {
                    return (Asked::OverCap, named);
                }
            }
        }
    }
    (Asked::NoAnswer, named)
}

/// The Group Policy text. `reg.exe` is asked first: its text counts when it names the key or holds a value, and
/// its "absent" counts once the parent key, which every computer has, answers with its keys and the policy key is
/// not among them. Otherwise PowerShell is asked once. When any try of `reg.exe` named the key, "absent" from
/// PowerShell contradicts it and is no answer; in the answer to the key's own query every key name counts, also
/// one cut short. No answer from either is a source that cannot be used.
fn ask(
    reg: &mut dyn FnMut(&str, Duration) -> Answer,
    powershell: impl FnOnce(Duration) -> Answer,
) -> GroupPolicy {
    let (own, mut named) = reg_query(&mut |t| reg(GPO_KEY, t), |text| {
        lines(text).any(|l| starts_with_ignore_case(l, "HKEY_"))
    });
    match own {
        Asked::Text(text) if names_policy_key(&text) || !registry_values(&text).is_empty() => {
            return GroupPolicy::Text(text);
        }
        Asked::OverCap => return GroupPolicy::Unusable,
        Asked::Absent => {
            let (parent, parent_named) = reg_query(&mut |t| reg(GPO_PARENT, t), names_policy_key);
            named |= parent_named;
            let below = r"HKEY_LOCAL_MACHINE\Software\Policies\";
            if !named
                && let Asked::Text(text) = parent
                && lines(&text).any(|l| starts_with_ignore_case(l, below) && l.len() > below.len())
            {
                return GroupPolicy::Absent;
            }
        }
        Asked::Text(_) | Asked::NoAnswer => {}
    }
    match powershell(AGAIN) {
        Ok(text) if js_trim(&text) == PS_ABSENT && !named => GroupPolicy::Absent,
        Ok(text)
            if text
                .trim_end_matches(is_js_ws)
                .strip_suffix(PS_PRESENT)
                .is_some_and(|head| head.ends_with('\n')) =>
        {
            GroupPolicy::Text(text)
        }
        _ => GroupPolicy::Unusable,
    }
}

/// The PowerShell query for `key` (`HKLM\...`): its values and those of its subkeys as `reg query` prints them,
/// then [`PS_PRESENT`], or [`PS_ABSENT`] alone; exit code 3 when it cannot tell. Cmdlets, properties and core
/// types only, so it also runs in Constrained Language mode. No double quotes: it travels as one argument.
fn powershell_script(key: &str) -> String {
    let drive = key
        .strip_prefix("HKLM\\")
        .map_or_else(|| key.to_owned(), |rest| format!("HKLM:\\{rest}"));
    [
        "$ErrorActionPreference = 'Stop'; try {",
        r"if (-not (Test-Path -LiteralPath 'HKLM:\Software\Policies')) { exit 3 }",
        &format!("$k = '{drive}'"),
        &format!("if (-not (Test-Path -LiteralPath $k)) {{ '{PS_ABSENT}'; exit 0 }}"),
        "foreach ($i in @(Get-Item -LiteralPath $k) + @(Get-ChildItem -LiteralPath $k -Recurse)) {",
        "$i.Name; $all = Get-ItemProperty -LiteralPath $i.PSPath",
        "foreach ($n in $i.Property) { $v = $all.$n",
        "if ($v -is [string]) { $t = 'REG_SZ' }",
        r"elseif ($v -is [string[]]) { $t = 'REG_MULTI_SZ'; $v = $v -join '\0' }",
        "elseif ($v -is [int] -or $v -is [uint32]) { $t = 'REG_DWORD'; $v = '0x{0:x}' -f $v }",
        "elseif ($v -is [long] -or $v -is [uint64]) { $t = 'REG_QWORD'; $v = '0x{0:x}' -f $v }",
        "else { $t = 'REG_BINARY'; $v = '' }",
        "'    ' + $n + '    ' + $t + '    ' + $v } }",
        &format!("'{PS_PRESENT}'; exit 0 }} catch {{ exit 3 }}"),
    ]
    .join("\n")
}

/// Runs `cmd` and returns its stdout when it ends successfully within `timeout` with at most `cap` bytes.
fn run_bounded(mut cmd: Command, timeout: Duration, cap: u64) -> Answer {
    use std::io::Read;

    let start = Instant::now();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Failure::default())?;
    let output = Arc::new(Mutex::new(Vec::new()));
    let (send, ended) = mpsc::channel();
    if let Some(stdout) = child.stdout.take() {
        let output = Arc::clone(&output);
        let mut stdout = stdout.take(cap.saturating_add(1));
        std::thread::spawn(move || {
            let mut chunk = vec![0; 1 << 16];
            let whole = loop {
                match stdout.read(&mut chunk) {
                    Ok(0) => break true,
                    Ok(n) => output
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend_from_slice(&chunk[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break false,
                }
            };
            // The receiver is gone when the deadline passed; nothing to report then.
            let _ = send.send(whole);
        });
    }
    let whole = ended.recv_timeout(timeout) == Ok(true);
    let bytes = std::mem::take(&mut *output.lock().unwrap_or_else(PoisonError::into_inner));
    let over_cap = u64::try_from(bytes.len()).map_or(true, |n| n > cap);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if whole && !over_cap && start.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => {
                // Too much, too late or unwaitable: it failed whether or not the kill arrives.
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    }
    .filter(|_| whole);
    let stdout = String::from_utf8_lossy(&bytes).into_owned();
    if status.is_some_and(|s| s.success()) && !over_cap {
        return Ok(stdout);
    }
    Err(Failure {
        status: status.and_then(|s| s.code()),
        over_cap,
        stdout,
    })
}

/// The Group Policy of this computer.
#[cfg(windows)]
pub(super) fn read() -> GroupPolicy {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let windows = super::windows_folder(
        std::path::Path::new(r"C:\Windows"),
        std::env::var_os("SystemRoot"),
    );
    let tools = std::collections::HashMap::from([(
        "SystemRoot".to_owned(),
        windows.to_string_lossy().into_owned(),
    )]);
    let powershell = lucid_base::exe_path::powershell_exe(&tools);
    // PowerShell loads its cmdlets from PSModulePath; an inherited one can name another version's modules.
    let modules = powershell.replace("powershell.exe", "Modules");
    let run = |exe: &str, args: &[&str], timeout| {
        let mut cmd = Command::new(exe);
        cmd.args(args)
            .env("PSModulePath", &modules)
            .creation_flags(CREATE_NO_WINDOW);
        run_bounded(cmd, timeout, MAX_POLICY_BYTES)
    };
    let reg = lucid_base::exe_path::system32_exe("reg.exe", &tools);
    ask(
        &mut |key, timeout| {
            let all: &[&str] = if key == GPO_KEY { &["/s"] } else { &[] };
            run(&reg, &[&["query", key], all].concat(), timeout)
        },
        |timeout| {
            let script = powershell_script(GPO_KEY);
            let args = [
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &script,
            ];
            run(&powershell, &args, timeout)
        },
    )
}

/// Port of `desktop/policy_registry.test.ts`; the programs are closures, and `/bin/sh` for the child itself.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::managed_config::parse_registry_policy;
    use std::collections::VecDeque;

    const VALUES: &str = "\r\nHKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE\r\n    OrgName    REG_SZ    Example Corp\r\n";
    const OTHERS: &str = "\r\nHKEY_LOCAL_MACHINE\\Software\\Policies\\Example\r\n";
    const ABSENT: &str = "LUCID-POLICY absent\r\n";

    #[expect(clippy::unnecessary_wraps, reason = "an answer like the others")]
    fn text(s: &str) -> Answer {
        Ok(s.to_owned())
    }
    fn failed(status: Option<i32>, stdout: &str) -> Answer {
        Err(Failure {
            status,
            over_cap: false,
            stdout: stdout.to_owned(),
        })
    }
    fn not_there() -> Answer {
        failed(Some(1), "")
    }
    fn late(stdout: &str) -> Answer {
        failed(None, stdout)
    }
    fn present() -> String {
        format!("{VALUES}LUCID-POLICY present\r\n")
    }
    fn listed() -> String {
        format!("{OTHERS}HKEY_LOCAL_MACHINE\\SOFTWARE\\Policies\\LUCIDAgentIDE\r\n")
    }

    /// Each list answers in order, its last entry again and again. Returns the policy and who was asked how long.
    fn answers(
        key: &[Answer],
        parent: &[Answer],
        ps: Option<Answer>,
    ) -> (GroupPolicy, Vec<String>) {
        let mut left = [key, parent].map(|l| l.iter().cloned().collect::<VecDeque<_>>());
        let calls = std::cell::RefCell::new(Vec::new());
        let policy = ask(
            &mut |k, t| {
                let (who, queue) = if k == GPO_KEY {
                    ("key", &mut left[0])
                } else {
                    assert_eq!(k, GPO_PARENT);
                    ("parent", &mut left[1])
                };
                calls.borrow_mut().push(format!("{who} {}", t.as_secs()));
                if queue.len() > 1 {
                    queue.pop_front().expect("not empty")
                } else {
                    queue.front().expect("was not expected to be asked").clone()
                }
            },
            |t| {
                calls
                    .borrow_mut()
                    .push(format!("powershell {}", t.as_secs()));
                ps.expect("PowerShell was not expected to be asked")
            },
        );
        (policy, calls.into_inner())
    }

    #[test]
    fn values_from_reg_exe_are_used_and_nothing_else_is_asked() {
        for t in [
            VALUES,
            "\r\nHKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE\r\n",
        ] {
            assert_eq!(
                answers(&[text(t)], &[], None),
                (GroupPolicy::Text(t.to_owned()), vec!["key 4".to_owned()])
            );
        }
    }

    #[test]
    fn not_there_counts_once_the_parent_answers_without_the_key() {
        assert_eq!(
            answers(&[not_there()], &[text(OTHERS)], None),
            (
                GroupPolicy::Absent,
                vec!["key 4".to_owned(), "parent 4".to_owned()]
            )
        );
        let ask = |ps| answers(&[not_there()], &[text(&listed())], Some(ps)).0;
        assert_eq!(ask(text(&present())), GroupPolicy::Text(present()));
        assert_eq!(ask(failed(Some(3), "")), GroupPolicy::Unusable);
        assert_eq!(ask(text(ABSENT)), GroupPolicy::Unusable);
    }

    #[test]
    fn powershell_is_asked_once_when_reg_exe_gives_no_clean_answer() {
        let silent: [(Answer, Option<Answer>); 8] = [
            (not_there(), Some(not_there())),
            (late(""), None),
            (failed(Some(1), "refused by example\r\n"), None),
            (failed(Some(2), ""), None),
            (text("refused by example\r\n"), None),
            (not_there(), Some(text(""))),
            (not_there(), Some(text("refused by example\r\n"))),
            (not_there(), Some(late(""))),
        ];
        for (key, parent) in silent {
            let parent = parent.as_slice();
            let ask = |ps| answers(std::slice::from_ref(&key), parent, Some(ps));
            let (policy, calls) = ask(text(ABSENT));
            assert_eq!(policy, GroupPolicy::Absent, "{key:?} {parent:?}");
            assert_eq!(calls.last().map(String::as_str), Some("powershell 15"));
            assert_eq!(ask(text(&present())).0, GroupPolicy::Text(present()));
            let more = format!("{ABSENT}more\r\n");
            for ps in [
                late(""),
                failed(Some(3), ""),
                failed(Some(1), ABSENT),
                text(""),
                text(VALUES),
                text(&more),
            ] {
                assert_eq!(ask(ps).0, GroupPolicy::Unusable, "{key:?} {parent:?}");
            }
        }
    }

    #[test]
    fn a_key_that_reg_exe_named_is_not_absent() {
        let cut = "\r\nHKEY_LOCAL_MACHINE\\Software\\Policies\\L";
        let named: [(Vec<Answer>, Vec<Answer>); 9] = [
            (vec![failed(Some(1), VALUES)], vec![]),
            (vec![late(VALUES)], vec![]),
            (vec![late(VALUES), not_there()], vec![text(OTHERS)]),
            (vec![late(VALUES), text("")], vec![]),
            (vec![late(VALUES), text("refused by example\r\n")], vec![]),
            (vec![not_there()], vec![failed(Some(1), &listed())]),
            (vec![not_there()], vec![late(&listed()), text(OTHERS)]),
            (vec![late(cut)], vec![]),
            (vec![text(cut)], vec![]),
        ];
        for (key, parent) in named {
            let ask = |ps| answers(&key, &parent, Some(ps)).0;
            assert_eq!(ask(text(ABSENT)), GroupPolicy::Unusable, "{key:?}");
            assert_eq!(
                ask(text(&present())),
                GroupPolicy::Text(present()),
                "{key:?}"
            );
        }
    }

    #[test]
    fn output_over_the_cap_is_unusable_at_once_and_a_failure_is_tried_once_more() {
        let over = Err(Failure {
            over_cap: true,
            ..Failure::default()
        });
        assert_eq!(
            answers(&[over], &[], None),
            (GroupPolicy::Unusable, vec!["key 4".to_owned()])
        );
        let (policy, calls) = answers(&[late(""), text(VALUES)], &[], None);
        assert_eq!(policy, GroupPolicy::Text(VALUES.to_owned()));
        assert_eq!(calls, ["key 4", "key 15"]);
    }

    #[test]
    fn the_text_powershell_prints_parses_like_the_one_of_reg_exe() {
        let text = "HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE\r\n    ExecDenylist    REG_MULTI_SZ    npm\\0make\r\n    ExecLock    REG_DWORD    0x1\r\n    OrgName    REG_SZ    \r\nLUCID-POLICY present\r\n";
        assert_eq!(
            parse_registry_policy(text),
            super::super::ManagedConfig::parse(
                r#"{"security":{"exec":{"lock":true,"denylist":["npm","make"]}}}"#
            )
        );
    }

    /// The query is one argument, so it holds no double quote.
    #[test]
    fn the_powershell_query_names_the_key_and_holds_no_double_quote() {
        let script = powershell_script(GPO_KEY);
        assert!(script.contains(r"$k = 'HKLM:\Software\Policies\LucidAgentIDE'"));
        assert!(!script.contains('"'));
    }

    #[cfg(unix)]
    #[test]
    fn a_child_is_bounded_in_output_time_and_status() {
        let sh = |script: &str, timeout| {
            let mut c = Command::new("/bin/sh");
            c.args(["-c", script]);
            run_bounded(c, timeout, 8)
        };
        // The cases that do not test the deadline get a long one: a loaded runner starts `sh` slowly.
        let patient = |s: &str| sh(s, Duration::from_secs(10));
        assert_eq!(patient("printf 12345678"), text("12345678"));
        let over = patient("printf 123456789").expect_err("over the cap");
        assert!(over.over_cap, "{over:?}");
        assert_eq!(patient("printf x; exit 1"), failed(Some(1), "x"));
        assert_eq!(patient("exit 1"), not_there());
        let start = Instant::now();
        let cut = sh("printf x; exec sleep 9", Duration::from_secs(2));
        assert_eq!(cut, late("x"), "over the deadline, with what it printed");
        assert!(
            sh("exec yes", Duration::from_secs(2)).is_err_and(|e| e.over_cap),
            "endless output"
        );
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "{:?}",
            start.elapsed()
        );
        let none = run_bounded(Command::new("/no/such/program"), FIRST, 8);
        assert_eq!(none, late(""));
    }

    /// Real programs on a small key every computer has, read only: both must read the same.
    #[cfg(windows)]
    #[test]
    fn the_powershell_query_prints_a_key_as_reg_exe_does() {
        let env =
            std::collections::HashMap::from([("SystemRoot".to_owned(), r"C:\Windows".to_owned())]);
        let run = |exe: String, args: &[&str]| {
            let mut c = Command::new(exe);
            c.args(args);
            run_bounded(c, Duration::from_secs(60), MAX_POLICY_BYTES).expect("an answer")
        };
        let ps = |key: &str| {
            let script = powershell_script(key);
            run(
                lucid_base::exe_path::powershell_exe(&env),
                &[
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    &script,
                ],
            )
        };
        let key = r"HKLM\SYSTEM\CurrentControlSet\Control\ComputerName";
        let values = |text: &str| {
            let mut v: Vec<String> = registry_values(text)
                .iter()
                .map(|v| format!("{} {} {}", v.name, v.kind, v.text))
                .collect();
            v.sort();
            v
        };
        let reg = run(
            lucid_base::exe_path::system32_exe("reg.exe", &env),
            &["query", key, "/s"],
        );
        assert_eq!(values(&ps(key)), values(&reg));
        assert!(!values(&reg).is_empty(), "{reg}");
        assert_eq!(
            js_trim(&ps(r"HKLM\Software\Policies\LucidExampleNotThere")),
            PS_ABSENT
        );
    }
}
