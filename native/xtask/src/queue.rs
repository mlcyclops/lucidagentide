// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Test programs side by side. Cargo starts them one after the other, so in the pull request gate
//! `xtask test-runner` only notes down each program (arguments, folder, environment), and
//! `cargo xtask test-queue <folder> <jobs>` then runs them, `jobs` at a time. Every one runs, also
//! after a failure. A few whose only failures are waits that ran out then run once more, alone: one that
//! passes there needed more of the machine than it got, and is named as unsteady, in a warning and in
//! the job's summary. The others are named at the end. The relay's gate runs its tests this way too, one
//! program at a time.
//!
//! Doc tests are not noted down: rustdoc deletes their program as soon as the runner returns.

use std::ffi::{OsStr, OsString};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Instant;

use serde_json::{Value, json};

/// A test program as cargo would have started it.
#[derive(Debug)]
pub(crate) struct Job {
    package: String,
    program: String,
    args: Vec<String>,
    dir: String,
    env: Vec<(String, String)>,
}

/// Cargo names its test programs `<target>-<16 hex digits>`. Anything else, a doc test's `rust_out`
/// for one, has to run at once. The folder is no guide: it differs between cargo versions.
pub(crate) fn is_test_program(program: &OsStr) -> bool {
    Path::new(program)
        .file_stem()
        .and_then(OsStr::to_str)
        .and_then(|name| name.rsplit_once('-'))
        .is_some_and(|(_, hash)| hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn utf8(s: OsString) -> Result<String, String> {
    s.into_string()
        .map_err(|s| format!("{}: not UTF-8", s.display()))
}

/// Notes down `program`, to be run later with the folder and the environment of this process.
pub(crate) fn add(
    queue: &Path,
    program: OsString,
    args: impl Iterator<Item = OsString>,
) -> Result<(), String> {
    let program = utf8(program)?;
    let file = Path::new(&program)
        .file_name()
        .ok_or_else(|| format!("{program}: no file name"))?;
    let path = queue.join(file).with_extension("json");
    let args = args.map(utf8).collect::<Result<Vec<_>, _>>()?;
    let env = std::env::vars_os()
        // Windows keeps its per-drive folders in names that start with `=`; they cannot be set.
        .filter(|(k, _)| !k.as_encoded_bytes().starts_with(b"="))
        .map(|(k, v)| Ok((utf8(k)?, utf8(v)?)))
        .collect::<Result<Vec<_>, String>>()?;
    let dir = std::env::current_dir().map_err(|e| e.to_string())?;
    let job = json!({
        "package": std::env::var("CARGO_PKG_NAME").unwrap_or_default(),
        "program": program,
        "args": args,
        "dir": utf8(dir.into_os_string())?,
        "env": env,
    });
    std::fs::write(&path, job.to_string()).map_err(|e| format!("{}: {e}", path.display()))
}

fn read(path: &Path) -> Result<Job, String> {
    let fail = |what: &str| format!("{}: {what}", path.display());
    let text = std::fs::read_to_string(path).map_err(|e| fail(&e.to_string()))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| fail(&e.to_string()))?;
    let text = |key: &str| {
        v[key]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| fail(&format!("no {key}")))
    };
    Ok(Job {
        package: text("package")?,
        program: text("program")?,
        args: serde_json::from_value(v["args"].clone()).map_err(|e| fail(&e.to_string()))?,
        dir: text("dir")?,
        env: serde_json::from_value(v["env"].clone()).map_err(|e| fail(&e.to_string()))?,
    })
}

/// The slowest test programs, slowest first (`package`, name): started first, none of them is the one
/// the others end up waiting for. A name that no longer exists is skipped. By the longer of their times
/// on the Linux and the Windows runners.
const SLOWEST: [(&str, &str); 16] = [
    ("lucid-ui", "chat_goal"),
    ("lucid-jobs", "report_store"),
    ("lucid-vault", "personal_bun"),
    ("lucid-jobs", "goal_memory_races"),
    ("lucid-engine", "lucid_engine"),
    ("lucid-ui", "chat_agent_browser"),
    ("lucid-engine", "personal_door"),
    ("lucid-ui", "onboarding"),
    ("lucid-engine", "owners"),
    ("lucid-vault", "personal"),
    ("lucid-settings", "two_languages"),
    ("lucid-base", "common_lock"),
    ("lucid-ui", "remote_sessions"),
    ("lucid-ui", "first_keys"),
    ("lucid-relay-client", "differential"),
    ("lucid-ui", "ide_view"),
];

/// Where `job` stands in [`SLOWEST`]; all others come after.
fn rank(job: &Job) -> usize {
    let file = Path::new(&job.program)
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or_default();
    // `name-<hash>`.
    let name = file.rsplit_once('-').map_or(file, |(name, _)| name);
    SLOWEST
        .iter()
        .position(|&slow| slow == (job.package.as_str(), name))
        .unwrap_or(SLOWEST.len())
}

/// Every job noted down in `queue`, in a fixed order: [`SLOWEST`] first, then by file name.
fn jobs_in(queue: &Path) -> Result<Vec<Job>, String> {
    let mut paths = std::fs::read_dir(queue)
        .and_then(|d| {
            d.map(|e| e.map(|e| e.path()))
                .collect::<Result<Vec<PathBuf>, _>>()
        })
        .map_err(|e| format!("{}: {e}", queue.display()))?;
    paths.retain(|p| p.extension().is_some_and(|x| x == "json"));
    paths.sort();
    let mut jobs = paths
        .iter()
        .map(|p| read(p))
        .collect::<Result<Vec<_>, _>>()?;
    jobs.sort_by_key(rank);
    Ok(jobs)
}

/// Runs one job with standard output and error in one file, so that they stay in order. Gives the exit code
/// (none when a signal ended it), how it ended in words, and what it said.
fn run_one(job: &Job, log: &Path) -> (Option<i32>, String, Vec<u8>) {
    let status = std::fs::File::create(log).and_then(|out| {
        let err = out.try_clone()?;
        Command::new(&job.program)
            .args(&job.args)
            .current_dir(&job.dir)
            .env_clear()
            .envs(job.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .status()
    });
    let text = std::fs::read(log).unwrap_or_default();
    match status {
        Ok(s) => (s.code(), s.to_string(), text),
        Err(e) => (None, format!("did not start: {e}"), text),
    }
}

/// The lines of a test program's output that name a failed test or say where it stopped, each on its own line.
fn what_failed(text: &[u8]) -> String {
    let text = String::from_utf8_lossy(text);
    text.lines()
        .filter(|l| l.ends_with("... FAILED") || l.contains(" panicked at "))
        .flat_map(|l| ["\n  ", l])
        .collect()
}

/// What a wait that ran out says. A busy machine makes a program wait too long; a failed comparison, a crash
/// or a signal is the same fault on any machine, and a second run must not hide it.
const WAITS: [&str; 8] = [
    "timed out",
    "TimedOut",
    "timeout",
    "Timeout",
    "Elapsed",
    "deadline has elapsed",
    "in time",
    "still waiting",
];

/// Words in the name of a program or test that looks for races. It gets no second run at all: one loss in many
/// rounds is what it is there to find, and such a loss can show as a wait.
const RACES: [&str; 11] = [
    "race",
    "races",
    "racing",
    "concurrent",
    "concurrently",
    "lost",
    "at_once",
    "at_the_same_time",
    "same_time",
    "two_processes",
    "two_writers",
];

fn looks_for_races(name: &str) -> bool {
    let words = name.to_ascii_lowercase();
    let words = words.replace(|c: char| !c.is_ascii_alphanumeric(), "_");
    let words = format!("_{words}_");
    RACES.iter().any(|w| words.contains(&format!("_{w}_")))
}

/// Whether a failed program may run once more: its test harness ended it (101, not a signal or a crash), and
/// every failed test of it says only that a wait ran out.
fn may_run_again(program: &str, code: Option<i32>, text: &[u8]) -> bool {
    let text = String::from_utf8_lossy(text);
    // `---- <test> stdout ----` and what it said, one block per failed test.
    let mut blocks = text.split("\n---- ").skip(1).peekable();
    code == Some(101)
        && !looks_for_races(program)
        && blocks.peek().is_some()
        && blocks.all(|block| {
            let block = block.split("\nfailures:\n").next().unwrap_or(block);
            let failed_test = block.split(' ').next().unwrap_or(block);
            let mut panics = block.split(" panicked at ").skip(1).peekable();
            !looks_for_races(failed_test)
                && panics.peek().is_some()
                && panics.all(|panic| {
                    // After the line that says where.
                    let message = panic.split_once('\n').map_or("", |(_, m)| m);
                    !message.contains("assertion ") && WAITS.iter().any(|w| message.contains(w))
                })
        })
}

/// `package name-<hash>`.
fn name_of(job: &Job) -> String {
    let file = Path::new(&job.program).file_name().unwrap_or_default();
    format!("{} {}", job.package, file.display())
}

/// Runs `jobs`, `width` at a time, writes what each said to `out` as it ends, and gives the failed
/// ones, each with how it ended and whether it may run again.
fn run<'a>(
    jobs: &'a [Job],
    width: usize,
    logs: &Path,
    out: &mut impl std::io::Write,
) -> std::io::Result<Vec<(&'a Job, String, bool)>> {
    let next = AtomicUsize::new(0);
    let (send, receive) = mpsc::channel();
    let mut failed = Vec::new();
    std::thread::scope(|scope| {
        for _ in 0..width.clamp(1, jobs.len().max(1)) {
            let send = send.clone();
            let next = &next;
            scope.spawn(move || {
                while let Some((i, job)) = {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    jobs.get(i).map(|job| (i, job))
                } {
                    // A program that hangs is the one with a start line and no end line.
                    if send.send((job, None)).is_err() {
                        return;
                    }
                    let start = Instant::now();
                    let ran = run_one(job, &logs.join(format!("{i}.log")));
                    if send.send((job, Some((ran, start.elapsed())))).is_err() {
                        return;
                    }
                }
            });
        }
        drop(send);
        for (job, done) in receive {
            let name = name_of(job);
            let Some(((code, ended, text), took)) = done else {
                writeln!(out, "start: {name}")?;
                continue;
            };
            writeln!(out, "\n==== {name}: {ended}, {:.0} s", took.as_secs_f32())?;
            out.write_all(&text)?;
            if code != Some(0) {
                let line = format!("{name}: {ended}{}", what_failed(&text));
                failed.push((job, line, may_run_again(&name, code, &text)));
            }
        }
        Ok::<_, std::io::Error>(())
    })?;
    failed.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(failed)
}

/// More failed programs than this are no matter of a busy machine.
const FEW: usize = 5;

/// Runs each failed program that may run again once more, alone, and gives the lines of those that failed (again) and
/// of those that passed.
fn again(
    failed: Vec<(&Job, String, bool)>,
    logs: &Path,
    out: &mut impl std::io::Write,
) -> std::io::Result<(Vec<String>, Vec<String>)> {
    let (mut still, mut passed) = (Vec::new(), Vec::new());
    let few = failed.len() <= FEW;
    for (job, line, chance) in failed {
        if !few || !chance {
            still.push(line);
            continue;
        }
        let (code, ended, text) = run_one(job, &logs.join("again.log"));
        writeln!(out, "\n==== alone: {}: {ended}", name_of(job))?;
        out.write_all(&text)?;
        if code == Some(0) {
            &mut passed
        } else {
            &mut still
        }
        .push(line);
    }
    Ok((still, passed))
}

/// What the job's summary says: nothing when every program passed the first time.
fn summary(unsteady: &[String], failed: &[String]) -> String {
    let part = |title: &str, lines: &[String]| {
        if lines.is_empty() {
            String::new()
        } else {
            format!("### {title}\n\n```text\n{}\n```\n", lines.join("\n"))
        }
    };
    [
        part("Unsteady: passed only when run again alone", unsteady),
        part("Failed", failed),
    ]
    .concat()
}

/// One line for the log, and one that GitHub shows on the page of the run, also to who cannot read the log.
fn tell(out: &mut impl std::io::Write, what: &str, level: &str, line: &str) -> std::io::Result<()> {
    writeln!(out, "{what}: {line}")?;
    if std::env::var_os("GITHUB_ACTIONS").is_some() {
        let line = line.replace('%', "%25").replace('\n', "%0A");
        writeln!(out, "::{level}::{what}: {line}")?;
    }
    Ok(())
}

fn run_queue(queue: &Path, width: usize) -> Result<(), String> {
    let jobs = jobs_in(queue)?;
    if jobs.is_empty() {
        return Err(format!("{}: no test program noted down", queue.display()));
    }
    let start = Instant::now();
    let mut out = std::io::stdout().lock();
    let failed = run(&jobs, width, queue, &mut out).map_err(|e| e.to_string())?;
    let (failed, unsteady) = again(failed, queue, &mut out).map_err(|e| e.to_string())?;
    writeln!(
        out,
        "\n{} test program(s), {width} at a time, {:.0} s, {} failed, {} passed only alone",
        jobs.len(),
        start.elapsed().as_secs_f32(),
        failed.len(),
        unsteady.len()
    )
    .map_err(|e| e.to_string())?;
    for line in &unsteady {
        tell(&mut out, "PASSED ONLY ALONE", "warning", line).map_err(|e| e.to_string())?;
    }
    for line in &failed {
        tell(&mut out, "FAILED", "error", line).map_err(|e| e.to_string())?;
    }
    if let Some(path) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut f| f.write_all(summary(&unsteady, &failed).as_bytes()))
            .map_err(|e| format!("GITHUB_STEP_SUMMARY: {e}"))?;
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err("test programs failed".to_owned())
    }
}

/// `cargo xtask test-queue <folder> <jobs>`.
#[expect(clippy::print_stderr, reason = "a CLI reports on the terminal")]
pub(crate) fn test_queue(mut args: impl Iterator<Item = OsString>) -> ExitCode {
    let queue = args.next();
    let width = args.next().and_then(|w| w.to_str()?.parse().ok());
    let (Some(queue), Some(width)) = (queue, width) else {
        eprintln!("usage: cargo xtask test-queue <folder> <programs at a time>");
        return ExitCode::from(2);
    };
    match run_queue(Path::new(&queue), width) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This test program stands in for the others: a filter that matches nothing passes, an
    /// unknown option fails.
    fn job(package: &str, arg: &str) -> Job {
        let here = std::env::current_dir().expect("a folder");
        Job {
            package: package.to_owned(),
            program: utf8(
                std::env::current_exe()
                    .expect("this program")
                    .into_os_string(),
            )
            .expect("UTF-8"),
            args: vec![arg.to_owned()],
            dir: utf8(here.into_os_string()).expect("UTF-8"),
            env: std::env::vars().collect(),
        }
    }

    #[test]
    fn a_failure_runs_the_rest_and_every_failed_program_is_named() {
        let logs = std::env::temp_dir().join(format!("lucid-queue-test-{}", std::process::id()));
        std::fs::create_dir_all(&logs).expect("a folder");
        for width in [1, 3] {
            let jobs = [
                job("first", "--no-such-option"),
                job("second", "no-test-has-this-name"),
                job("third", "--no-such-option"),
            ];
            let mut out = Vec::new();
            let failed = run(&jobs, width, &logs, &mut out).expect("writes");
            let names: Vec<&str> = failed
                .iter()
                .filter_map(|(_, f, _)| f.split(' ').next())
                .collect();
            assert_eq!(names, ["first", "third"], "{width}: {failed:?}");
            let (still, passed) = again(failed, &logs, &mut out).expect("writes");
            assert_eq!((still.len(), passed.len()), (2, 0), "{still:?}");
            let out = String::from_utf8_lossy(&out);
            assert!(out.contains("==== second "), "{out}");
            assert!(out.contains("test result: ok"), "{out}");
        }
        std::fs::remove_dir_all(&logs).expect("removes");
    }

    #[test]
    fn a_program_that_passes_alone_is_named_but_the_rest_stay_red() {
        let logs = std::env::temp_dir().join(format!("lucid-queue-again-{}", std::process::id()));
        std::fs::create_dir_all(&logs).expect("a folder");
        let steady = job("busy", "no-test-has-this-name");
        let line = |s: &str| s.to_owned();
        let failed = vec![
            (&steady, line("busy"), true),
            (&steady, line("wrong"), false),
        ];
        let (still, passed) = again(failed, &logs, &mut Vec::new()).expect("writes");
        assert_eq!((still, passed), (vec![line("wrong")], vec![line("busy")]));
        let many = vec![(&steady, line("busy"), true); FEW + 1];
        let (still, passed) = again(many, &logs, &mut Vec::new()).expect("writes");
        assert_eq!((still.len(), passed.len()), (FEW + 1, 0));
        std::fs::remove_dir_all(&logs).expect("removes");
    }

    /// A test program's output with one failed test that panicked with `message`.
    fn output(test: &str, message: &str) -> String {
        format!(
            "test {test} ... FAILED\n\nfailures:\n\n---- {test} stdout ----\n\nthread '{test}' (7) panicked at \
             tests/timeout.rs:1:2:\n{message}\nnote: run with `RUST_BACKTRACE=1`\n\n\nfailures:\n    {test}\n\n\
             test result: FAILED. 0 passed; 1 failed\n"
        )
    }

    #[test]
    fn only_a_wait_that_ran_out_gets_a_second_run() {
        let again = |test: &str, message: &str| {
            may_run_again("x app-1f", Some(101), output(test, message).as_bytes())
        };
        assert!(again("a::starts", "process list: Kind(TimedOut)"));
        assert!(again("a::starts", "still waiting: a reply"));
        // A failed comparison: the lost save (600 of 601) and the passed limit.
        let compared = "assertion `left == right` failed\n  left: 600\n right: 601";
        assert!(!again("a::saves", compared));
        assert!(!again(
            "a::waits",
            "assertion `left == right` failed: timed out"
        ));
        assert!(!again("a::starts", "no helper"));
        // Races by name, also when they show as a wait.
        for test in [
            "twenty_concurrent_reservations_never_cross_the_limit",
            "two_writers",
            "two_writers_racing_never_pass_the_budget",
            "saves_at_the_same_time",
        ] {
            assert!(!again(test, "timed out"), "{test}");
        }
        assert!(again("a::a_trace", "timed out"));
        let wait = output("a::starts", "timed out");
        assert!(!may_run_again(
            "x goal_memory_races-1f",
            Some(101),
            wait.as_bytes()
        ));
        // A signal, another code, or no failed test to read.
        assert!(!may_run_again("x app-1f", None, wait.as_bytes()));
        assert!(!may_run_again("x app-1f", Some(1), wait.as_bytes()));
        assert!(!may_run_again("x app-1f", Some(101), b"timed out"));
        // One test that waited and one that was wrong.
        let both = format!("{wait}{}", output("a::other", compared));
        assert!(!may_run_again("x app-1f", Some(101), both.as_bytes()));
    }

    #[test]
    fn the_summary_names_the_unsteady_apart_from_the_failed() {
        assert_eq!(summary(&[], &[]), "");
        let text = summary(&["a x-1: exit status: 101".to_owned()], &[]);
        assert!(text.starts_with("### Unsteady"), "{text}");
        assert!(
            text.contains("a x-1") && !text.contains("### Failed"),
            "{text}"
        );
        let text = summary(&[], &["b y-2".to_owned()]);
        assert!(
            text.starts_with("### Failed") && text.contains("b y-2"),
            "{text}"
        );
    }

    #[test]
    fn a_failed_program_is_listed_with_its_failed_tests() {
        let text = b"test a::b ... ok\ntest a::c ... FAILED\nthread 'a::c' (7) panicked at src/a.rs:1:2:\nwhy\n";
        assert_eq!(
            what_failed(text),
            "\n  test a::c ... FAILED\n  thread 'a::c' (7) panicked at src/a.rs:1:2:"
        );
    }

    /// From `native/.cargo/config.toml`: a lavapipe with a thread per CPU of the host loses devices.
    #[test]
    fn test_programs_run_with_a_bounded_software_rasterizer() {
        assert!(std::env::var_os("LP_NUM_THREADS").is_some());
    }

    #[test]
    fn the_slowest_programs_are_started_first() {
        let named = |package: &str, program: &str| {
            let mut j = job(package, "");
            j.program = program.to_owned();
            j
        };
        let mut jobs = [
            named("lucid-ui", "/t/agents-1f"),
            named("lucid-ui", "/t/ide_view-2e"),
            // Another package's program of the same name is not the slow one.
            named("lucid-base", "/t/differential-3d"),
            named("lucid-relay-client", "/t/differential-4c"),
        ];
        jobs.sort_by_key(rank);
        let order: Vec<&str> = jobs.iter().map(|j| j.program.as_str()).collect();
        assert_eq!(
            order,
            [
                "/t/differential-4c",
                "/t/ide_view-2e",
                "/t/agents-1f",
                "/t/differential-3d"
            ]
        );
    }

    #[test]
    fn only_cargo_test_programs_wait() {
        let program = |p: &str| is_test_program(OsStr::new(p));
        assert!(program("/w/target/debug/deps/shell-7a73f132539884a1"));
        assert!(program(
            "/w/target/debug/build/x/1f/out/lucid-ui-7a73f132539884a1.exe"
        ));
        assert!(!program("/tmp/rustdoctestAbC/rust_out"));
        assert!(!program("/w/target/debug/lucid-app"));
    }
}
