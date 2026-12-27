// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The core smoke test: the real app, the real engine and the real omp, from the first start to a
//! finished day, driven as a user does ([`steps::STEPS`]). Only the model is a stand-in.
//!
//! ```text
//! cargo test --release -p lucid-app --test core_smoke -- run            every step
//! cargo test --release -p lucid-app --test core_smoke -- run 1 2 3 4    some steps
//! LUCID_SMOKE_APP=<path of lucid-app> cargo test ... -- run             a packaged app
//! LUCID_SMOKE_OUT=<folder>                                              the results go to <folder>/core-smoke
//! ```
//!
//! Without `run` it does nothing, so `cargo test --workspace` stays quick. Needs `bun install` in the
//! checkout and in `desktop/`, and `Xvfb`, `dbus-daemon`, `gnome-keyring-daemon`, `secret-tool`,
//! `unshare`, `setpriv` and `ip`. The app gets a home folder, a screen, a bus, a keyring and a network
//! (loopback only) of its own.
//!
//! On GitHub the steps of [`INTERNAL`] run, but are in no report there.
//!
//! Results: `report.md`, `report.json`, and for a failed step a picture and the accessibility tree.
//! Ends with exit code 1 when any step fails, or when the app's log says a part of it did not load.
//! Linux only so far.

#[cfg(target_os = "linux")]
mod alone;
#[cfg(target_os = "linux")]
mod desk;
#[cfg(target_os = "linux")]
mod model;
#[cfg(target_os = "linux")]
mod procs;
#[cfg(target_os = "linux")]
mod report;
#[cfg(target_os = "linux")]
mod steps;
#[cfg(target_os = "linux")]
mod world;

use std::process::ExitCode;

/// After this step, the second start, the app is watched at rest.
#[cfg(target_os = "linux")]
const IDLE_AFTER: usize = 13;

/// The steps whose results are for the team only: on GitHub they run, and no report has them.
#[cfg(target_os = "linux")]
const INTERNAL: &[usize] = &[0, 8, 9, 16];

#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a test program talks to its caller"
)]
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_none_or(|a| a != "run") {
        // Quick and without the app: the rig's own rules.
        #[cfg(target_os = "linux")]
        if let Err(e) = world::omp_rules().and_then(|()| verdict_rule()) {
            eprintln!("core smoke: {e}");
            return ExitCode::FAILURE;
        }
        println!("core smoke: not asked for; `-- run` runs it");
        return ExitCode::SUCCESS;
    }
    let only: Vec<usize> = args.iter().filter_map(|a| a.parse().ok()).collect();
    match run(&only) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("core smoke could not run: {e}");
            ExitCode::from(2)
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn run(_only: &[usize]) -> Result<bool, String> {
    Err("there is no driver for this system yet, only for Linux".to_owned())
}

/// True when no step failed: the run's exit code.
#[cfg(target_os = "linux")]
fn verdict(results: &[report::Outcome]) -> bool {
    results.iter().all(|r| r.why.is_none())
}

/// The first line of the app's log that says a part of it did not load.
#[cfg(target_os = "linux")]
fn left_out(log: &str) -> Option<&str> {
    log.lines()
        .find(|l| l.contains("did not load and is left out"))
}

/// One failed step among passed ones fails the run, whichever step it is, and so does a part the
/// log says was left out.
#[cfg(target_os = "linux")]
fn verdict_rule() -> Result<(), String> {
    let log = "[front-door] the TypeScript engine is up\n[extensions] judgment_extension did not load and is left out: A Scope\n";
    if left_out(log).is_none_or(|l| !l.starts_with("[extensions] judgment_extension"))
        || left_out("[front-door] the TypeScript engine is up\n").is_some()
    {
        return Err("a part that did not load does not fail the run".to_owned());
    }
    let step = |number, why: Option<&str>| report::Outcome {
        number,
        name: "a step",
        why: why.map(str::to_owned),
        took: std::time::Duration::ZERO,
    };
    let fine = [step(0, None), step(17, None)];
    let bad = (0..steps::STEPS.len()).all(|n| !verdict(&[step(1, None), step(n, Some("no"))]));
    if verdict(&fine) && bad {
        Ok(())
    } else {
        Err("a failed step does not fail the run".to_owned())
    }
}

/// Keeps the app's log with the results of the run (`app.txt`). False, with the line, when it says a
/// part of the app was left out.
#[cfg(target_os = "linux")]
#[expect(clippy::print_stdout, reason = "the result of the run")]
fn log_is_clean(from: &std::path::Path, out: &std::path::Path) -> bool {
    let log = std::fs::read_to_string(from).unwrap_or_default();
    let _ = std::fs::write(out.join("app.txt"), &log);
    left_out(&log).is_none_or(|line| {
        println!("FAILED: the app's log says: {line}");
        false
    })
}

/// Runs the steps (`only` these, or all). True when every step passed and the log is clean.
#[cfg(target_os = "linux")]
#[expect(clippy::print_stdout, reason = "the result of each step as it ends")]
fn run(only: &[usize]) -> Result<bool, String> {
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    use desk::text;

    alone::enter()?;
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR"));
    // A folder of this test alone: its old pictures are deleted below, and nothing else may be.
    let out = std::env::var_os("LUCID_SMOKE_OUT")
        .map_or_else(|| tmp.to_owned(), PathBuf::from)
        .join("core-smoke");
    let out = std::path::absolute(out).map_err(text("the results' folder"))?;
    // Not under /tmp, as no real home folder is; and not in the checkout, so the project that is
    // opened in it lies in no repository.
    let caches = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
    let caches =
        caches.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")));
    let dir = caches
        .ok_or("no home folder")?
        .join(format!("lucid-core-smoke/run-{}", std::process::id()));
    // A socket's path must be short.
    let bus = std::env::temp_dir().join(format!("core-smoke-{}", std::process::id()));
    for d in [&out, &bus, &dir.join("home")] {
        std::fs::create_dir_all(d).map_err(text("the run's folders"))?;
    }
    for e in std::fs::read_dir(&out).into_iter().flatten().flatten() {
        let old = e.path();
        if old.extension().is_some_and(|x| x == "png" || x == "txt") {
            let _ = std::fs::remove_file(old);
        }
    }
    let program = std::env::var_os("LUCID_SMOKE_APP")
        .map_or_else(
            || PathBuf::from(env!("CARGO_BIN_EXE_lucid-app")),
            PathBuf::from,
        )
        .canonicalize()
        .map_err(text("the app"))?;

    let desk = desk::Desk::start(&bus, &dir.join("home"))?;
    let model = model::Model::start().map_err(text("the test provider"))?;
    let mut w = world::World::new(desk, model, program.clone(), dir.clone(), bus.clone())?;
    let public = std::env::var_os("GITHUB_ACTIONS").is_some();
    let mut n = report::Numbers::default();
    let mut results = Vec::new();
    for (number, s) in steps::STEPS.iter().enumerate() {
        if !only.is_empty() && !only.contains(&number) {
            continue;
        }
        let at = Instant::now();
        let mut r = (s.run)(&mut w, &mut n);
        if let (Err(why), Ok(Some(status))) = (&mut r, w.ended()) {
            *why = format!("the app ended by itself ({status}); {why}");
        }
        let took = at.elapsed();
        let published = !(public && INTERNAL.contains(&number));
        if published {
            let word = r.as_ref().err().map_or("ok", String::as_str);
            println!(
                "{number:2} {:45} {:5.1} s  {word}",
                s.name,
                took.as_secs_f32()
            );
        }
        if r.is_err() {
            if published {
                let _ = w.desk.picture(&out.join(format!("{number:02}.png")));
                let _ = std::fs::write(out.join(format!("{number:02}.txt")), w.tree());
                let _ = std::fs::copy(dir.join("app.log"), out.join("app.txt"));
            }
            // The next step begins with a fresh start.
            w.end();
        }
        // Not part of the step: the app is left alone for its numbers at rest.
        if number == IDLE_AFTER && r.is_ok() {
            n.watch_idle(&w.mark);
        }
        results.push(report::Outcome {
            number,
            name: s.name,
            why: r.err(),
            took,
        });
    }
    if let Some(first) = results.first_mut().filter(|o| o.number == 0) {
        match w.own_programs(&n.programs, &n.omp) {
            Some(r) => first.why = first.why.take().or(r.err()),
            // A checkout has none.
            None => drop(results.remove(0)),
        }
    }
    // The verdict is made on every step, before any of them leaves the report.
    let steps_passed = verdict(&results);
    if public {
        results.retain(|r| !INTERNAL.contains(&r.number));
        n.programs.clear();
    }
    w.end();
    let passed = log_is_clean(&dir.join("app.log"), &out) && steps_passed;
    n.lost = w.lost.take();
    let t = report::write(&out, &program, &results, &w.starts, &n, &w.routes())
        .map_err(text("the report"))?;
    let _ = std::fs::copy(w.routes(), out.join("routes.log"));
    println!("\n{t}\nIn {}", out.display());
    drop(w);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&bus);
    Ok(passed)
}
