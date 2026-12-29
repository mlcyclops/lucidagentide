// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The tests of `desktop/report_copy.test.ts` that are about the copy, with a real git against the local
//! https servers of `native/fixtures/lucid-workspace/report_copy_server.ts`. Where the TypeScript test
//! asks the report collector for a report, `World::report` does what the collector does with the copy
//! (prune, user settings, the user's insteadOf, fetch) and the assertions read the copy and git's
//! answer. `PORTING.md` names the tests that are about the collector itself.
#![cfg_attr(
    unix,
    expect(clippy::unwrap_used, reason = "a test fails on what it did not expect")
)]
#![cfg(unix)]
mod common;
mod host_git_world;

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use common::Tmp;
use host_git_world::*;
use lucid_workspace::host_git::{HostGit, HostGitResult, OwnGitOptions, empty_hooks_dir};
use lucid_workspace::repo_fs::{
    Alias, RepoOrigin, alias_url, branch_tips, global_config_paths, read_repo_origin,
};
use lucid_workspace::report_copy::*;

const DAY: Duration = Duration::from_hours(24);
const FORMAT: &str =
    "[core]\n\trepositoryformatversion = 0\n\tbare = true\n\tlogallrefupdates = false\n";

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A served repository, the user's home, the copies and the engine's environment.
struct World {
    host: HostGit,
    copies: ReportCopies,
    base: String,
    root: PathBuf,
    n: AtomicU32,
    _server: Server,
    _tmp: Tmp,
}

fn world(tag: &str) -> World {
    let tmp = Tmp::new(tag);
    let root = fs::canonicalize(tmp.path()).unwrap();
    fs::create_dir_all(root.join("bin")).unwrap();
    let mut host = host(&root);
    let path = format!("{}:{}", root.join("bin").display(), host.env["PATH"]);
    host.env.insert("PATH".into(), path);
    fs::create_dir_all(root.join("srv")).unwrap();
    git(&root, &["init", "-q", "--bare", "-b", "main", "srv/w.git"]);
    let seed = repo(&root, "seed");
    // Bytes that do not compress, so a transfer that sent them again would be large.
    let noise: Vec<u8> = (0..60_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13).to_le_bytes()[0])
        .collect();
    fs::write(seed.join("big.bin"), noise).unwrap();
    git(&seed, &["add", "-A"]);
    git(&seed, &["commit", "-q", "-m", "big"]);
    commit(&seed, "b.txt", "b\n");
    commit(&seed, "c.txt", "c\n");
    git(&seed, &["push", "-q", "../srv/w.git", "main"]);
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/lucid-workspace/report_copy_server.ts");
    let mut child = Command::new("bun")
        .env_clear()
        .envs(&host.env)
        .arg(script)
        .arg(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("bun is on PATH (CI installs it)");
    let mut ready = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    let port = ready
        .strip_prefix("READY ")
        .expect("the server started")
        .trim();
    let base = format!("https://127.0.0.1:{port}");
    fs::write(
        root.join(".gitconfig"),
        format!(
            "[http]\n\tsslCAInfo = {}\n[user]\n\tname = Test\n\temail = t@example.com\n[init]\n\tdefaultBranch = main\n",
            root.join("cert.pem").display()
        ),
    )
    .unwrap();
    World {
        copies: ReportCopies::new(None, &root.join("data")),
        host,
        base,
        n: AtomicU32::new(0),
        _server: Server(child),
        _tmp: tmp,
        root,
    }
}

fn commit(dir: &Path, name: &str, text: &str) -> String {
    fs::write(dir.join(name), text).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", &format!("add {name}")]);
    git(dir, &["rev-parse", "HEAD"])
}

fn set_modified(path: &Path, at: SystemTime) {
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(at)
        .unwrap();
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

impl World {
    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn next(&self) -> u32 {
        self.n.fetch_add(1, Ordering::Relaxed)
    }

    fn clone_served(&self, options: &[&str]) -> PathBuf {
        let name = format!("work-{}", self.next());
        let url = format!("file://{}", self.path("srv/w.git").display());
        let mut args = vec!["clone", "-q"];
        args.extend(options);
        args.extend([url.as_str(), name.as_str()]);
        git(&self.root, &args);
        let work = self.path(&name);
        git(
            &work,
            &[
                "remote",
                "set-url",
                "origin",
                &format!("{}/w.git", self.base),
            ],
        );
        work
    }

    /// A clone whose origin is `url`.
    fn origin_at(&self, url: &str) -> PathBuf {
        let work = self.clone_served(&[]);
        git(&work, &["remote", "set-url", "origin", url]);
        work
    }

    /// A clone whose origin asks for a login.
    fn guarded(&self) -> PathBuf {
        self.origin_at(&format!("{}/auth/w.git", self.base))
    }

    /// A new commit on `branch` of the served repository; its subject.
    fn advance(&self, branch: &str) -> String {
        let n = self.next();
        let name = format!("push-{n}");
        git(&self.root, &["clone", "-q", "srv/w.git", &name]);
        let dir = self.path(&name);
        commit(&dir, &format!("n{n}.txt"), &format!("{n}\n"));
        git(
            &dir,
            &[
                "push",
                "-q",
                "-f",
                "../srv/w.git",
                &format!("HEAD:{branch}"),
            ],
        );
        format!("add n{n}.txt")
    }

    fn origin(&self, work: &Path) -> RepoOrigin {
        let env = self.host.env.clone();
        let globals = global_config_paths(|name| env.get(name).map(Into::into));
        read_repo_origin(work, &globals).expect("an origin")
    }

    fn name_of(&self, work: &Path) -> String {
        copy_name(work.to_str().unwrap(), ObjectFormat::of(&self.origin(work)))
    }

    fn copy_of(&self, work: &Path) -> PathBuf {
        self.copies.dir().join(self.name_of(work))
    }

    /// What the collector does with the copy of `work` when `listed` are the report's repositories.
    fn try_report(&self, work: &Path, listed: &[&Path]) -> std::io::Result<HostGitResult> {
        let keep: HashSet<String> = listed.iter().map(|w| self.name_of(w)).collect();
        self.copies.prune_copies(&keep, SystemTime::now());
        let origin = self.origin(work);
        let timeout = Duration::from_secs(8);
        let user = user_settings(&self.host, work, timeout).expect("the user's settings");
        let address = alias_url(&origin.raw_url, &user, Alias::InsteadOf)
            .unwrap_or_else(|| origin.raw_url.clone());
        let tips: Vec<String> = git(
            work,
            &[
                "for-each-ref",
                "--format=%(objectname)",
                "refs/heads",
                "refs/remotes",
            ],
        )
        .lines()
        .map(str::to_owned)
        .collect();
        self.copies
            .with_copy(&self.name_of(work), COPY_WAIT, |dir| {
                self.copies.fetch_copy(
                    &self.host,
                    &Fetch {
                        dir,
                        origin: &origin,
                        address: &address,
                        user: &user,
                        tips: &tips,
                        timeout: Duration::from_secs(25),
                    },
                )
            })?
    }

    /// One fetch of `address` into the copy of `work` with nothing offered, its user settings and
    /// origin read before `spoil` runs.
    fn fetch_from(
        &self,
        work: &Path,
        address: &str,
        timeout: Duration,
        spoil: impl FnOnce(),
    ) -> HostGitResult {
        let origin = self.origin(work);
        let user =
            user_settings(&self.host, work, Duration::from_secs(8)).expect("the user's settings");
        let name = self.name_of(work);
        spoil();
        self.copies
            .with_copy(&name, COPY_WAIT, |dir| {
                self.copies.fetch_copy(
                    &self.host,
                    &Fetch {
                        dir,
                        origin: &origin,
                        address,
                        user: &user,
                        tips: &[],
                        timeout,
                    },
                )
            })
            .unwrap()
            .unwrap()
    }

    fn report(&self, work: &Path) -> HostGitResult {
        self.try_report(work, &[work]).expect("the copy is kept")
    }

    fn fetched(&self, work: &Path) {
        let ran = self.report(work);
        assert!(ran.ok, "{}", ran.err);
    }

    /// The subjects of `origin/<branch>` as the copy of `work` has it.
    fn subjects(&self, work: &Path, branch: &str) -> Vec<String> {
        let origin = self.origin(work);
        let objects = origin.common.join("objects");
        let ran = self.host.own_git(
            &self.copy_of(work),
            &[
                "log",
                "--pretty=format:%s",
                &format!("refs/remotes/origin/{branch}"),
                "--",
            ],
            &OwnGitOptions {
                objects: Some(&objects),
                ..OwnGitOptions::default()
            },
        );
        assert!(ran.ok, "{}", ran.err);
        ran.out.lines().map(str::to_owned).collect()
    }

    /// The copies made, the empty repository and the lock files left out.
    fn copy_dirs(&self) -> Vec<String> {
        names(self.copies.dir())
            .into_iter()
            .filter(|n| n != "empty.git" && n != "locks")
            .collect()
    }

    fn config_of(&self, copy: &str) -> String {
        fs::read_to_string(self.copies.dir().join(copy).join("config")).unwrap()
    }

    /// Runs `work` with `text` added to the user's own global git settings.
    fn with_global(&self, text: &str, work: impl FnOnce()) {
        let cfg = self.path(".gitconfig");
        let before = fs::read_to_string(&cfg).unwrap();
        fs::write(&cfg, format!("{before}{text}")).unwrap();
        work();
        fs::write(&cfg, before).unwrap();
    }

    /// An included settings file.
    fn include(&self, text: &str) -> String {
        let file = self.path(&format!("inc-{}", self.next()));
        fs::write(&file, text).unwrap();
        file.display().to_string()
    }

    /// A program on the engine's PATH.
    fn program(&self, name: &str, body: &str) -> String {
        let file = self.path("bin").join(name);
        script(&file, body);
        file.display().to_string()
    }
}

#[test]
fn ts_report_copy_holds_only_what_the_users_repository_lacks_in_a_private_folder() {
    let w = world("rc-lacks");
    let work = w.clone_served(&[]);
    let newest = w.advance("main");
    w.fetched(&work);
    assert_eq!(w.subjects(&work, "main")[0], newest);
    let copy = w.copy_of(&work);
    assert_eq!(
        fs::metadata(&copy).unwrap().permissions().mode() & 0o777,
        0o700
    );
    // One commit, one tree, one file, and at most the older tree the new one is a delta of.
    let counted = git(&copy, &["count-objects", "-v"]);
    assert!(counted.starts_with("count: 0\n"), "{counted}");
    assert!(
        counted.contains("in-pack: 3\n") || counted.contains("in-pack: 4\n"),
        "{counted}"
    );
}

#[test]
fn ts_report_copy_is_made_again_when_the_users_repository_dropped_an_object_it_relied_on() {
    let w = world("rc-gc");
    w.advance("side");
    let work = w.clone_served(&[]);
    w.fetched(&work);
    // The branch leaves both sides' refs, and the user's gc drops its commit.
    git(&work, &["update-ref", "-d", "refs/remotes/origin/side"]);
    git(&work, &["reflog", "expire", "--expire=now", "--all"]);
    git(&work, &["gc", "-q", "--prune=now"]);
    let newest = w.advance("main");
    w.fetched(&work);
    assert_eq!(w.subjects(&work, "main")[0], newest);
    assert_ne!(w.subjects(&work, "side"), Vec::<String>::new());
}

#[test]
fn ts_report_copy_reads_a_shallow_clones_history_to_where_the_clone_ends() {
    let w = world("rc-shallow");
    let work = w.clone_served(&["--depth=1", "--branch=main"]);
    w.advance("main");
    w.fetched(&work);
    assert_eq!(w.subjects(&work, "main").len(), 2);
}

#[test]
fn ts_report_copy_is_kept_in_the_apps_data_folder_when_there_is_one_the_pickers_empty_repository_too()
 {
    let mut w = world("rc-data");
    let app = w.path("app");
    w.copies = ReportCopies::new(Some(&app), &w.path("data"));
    let work = w.clone_served(&[]);
    w.fetched(&work);
    let empty = w.copies.empty_repo().unwrap();
    assert_eq!(empty, app.join("report-copies/empty.git"));
    assert_eq!(w.copies.empty_repo().unwrap(), empty);
    // A removed one is made again.
    fs::remove_dir_all(&empty).unwrap();
    assert!(w.copies.empty_repo().unwrap().join("config").is_file());
    let mut kept = vec![w.name_of(&work), "empty.git".to_owned(), "locks".to_owned()];
    kept.sort();
    assert_eq!(names(&app.join("report-copies")), kept);
    assert!(!w.path("data").exists());
}

#[test]
fn ts_report_copy_is_not_made_through_a_link_and_one_that_is_a_link_goes_without_its_target() {
    let w = world("rc-link");
    let work = w.clone_served(&[]);
    let outside = w.path("outside-copy");
    w.fetched(&work);
    let copy = w.copy_of(&work);
    fs::remove_dir_all(&copy).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("config"), "mine\n").unwrap();
    symlink(&outside, &copy).unwrap();
    w.fetched(&work);
    assert_eq!(names(&outside), ["config"]);
    fs::remove_dir_all(w.copies.dir()).unwrap();
    symlink(&outside, w.copies.dir()).unwrap();
    let refused = w.try_report(&work, &[&work]).expect_err("a link");
    assert_eq!(refused.to_string(), "report-copies is a link, not a folder");
    w.copies.empty_repo().expect_err("a link");
    assert_eq!(names(&outside), ["config"]);
    assert_eq!(
        fs::read_to_string(outside.join("config")).unwrap(),
        "mine\n"
    );
}

#[test]
fn ts_report_copy_goes_with_its_repositorys_entry_and_after_30_days_without_use() {
    let w = world("rc-prune");
    let (one, two) = (w.clone_served(&[]), w.clone_served(&[]));
    let both: [&Path; 2] = [&one, &two];
    assert!(w.try_report(&one, &both).unwrap().ok);
    let first = w.name_of(&one);
    assert!(w.try_report(&two, &both).unwrap().ok);
    assert_eq!(w.copy_dirs().len(), 2);
    let old = SystemTime::now() - 31 * DAY;
    set_modified(&w.copy_of(&one).join("config"), old);
    assert!(w.try_report(&two, &both).unwrap().ok);
    assert_eq!(w.copy_dirs(), [w.name_of(&two)]);
    assert_ne!(w.name_of(&two), first);
    // `two` is no longer listed.
    w.copies
        .prune_copies(&HashSet::from([first]), SystemTime::now());
    assert_eq!(w.copy_dirs(), Vec::<String>::new());
}

#[test]
fn char_report_copy_a_copy_in_use_is_neither_pruned_nor_cleaned_and_its_users_take_turns() {
    let t = Tmp::new("rc-busy");
    let copies = ReportCopies::new(None, t.path());
    let name = format!("{}.git", "a".repeat(64));
    let dir = copies.dir().join(&name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("config"), "dirty\n").unwrap();
    set_modified(&dir.join("config"), SystemTime::now() - 40 * DAY);
    let (entered, inside) = mpsc::channel();
    let (leave, held) = mpsc::channel::<()>();
    let first = thread::spawn({
        let (copies, name) = (copies.clone(), name.clone());
        move || {
            copies
                .with_copy(&name, COPY_WAIT, |_| {
                    entered.send(()).unwrap();
                    held.recv().unwrap();
                })
                .unwrap();
        }
    });
    inside.recv().unwrap();
    let (ran, second_ran) = mpsc::channel();
    let second = thread::spawn({
        let copies = copies.clone();
        move || {
            copies
                .with_copy(&name, COPY_WAIT, |_| ran.send(()).unwrap())
                .unwrap();
        }
    });
    copies.prune_copies(&HashSet::new(), SystemTime::now());
    copies.clean_copies(Duration::ZERO);
    assert_eq!(fs::read_to_string(dir.join("config")).unwrap(), "dirty\n");
    assert!(second_ran.recv_timeout(Duration::from_millis(200)).is_err());
    leave.send(()).unwrap();
    second_ran.recv_timeout(Duration::from_secs(10)).unwrap();
    first.join().unwrap();
    second.join().unwrap();
    copies.prune_copies(&HashSet::new(), SystemTime::now());
    assert!(!dir.exists());
}

const OTHER_PERSONAL: &str = "LUCID_TEST_OTHER_PERSONAL";
const OTHER_COPY: &str = "LUCID_TEST_OTHER_COPY";

/// The second process: it prunes, cleans and asks for the copy the first one is fetching into.
fn other_process(personal: &Path, name: &str) {
    let copies = ReportCopies::new(None, personal);
    copies.prune_copies(&HashSet::new(), SystemTime::now());
    copies.clean_copies(Duration::ZERO);
    let refused = copies
        .with_copy(name, Duration::from_millis(100), |_| {})
        .expect_err("the copy is in use");
    assert_eq!(
        refused.to_string(),
        "another LUCID is using it",
        "the reason"
    );
}

#[test]
fn char_report_copy_a_copy_another_process_fetches_into_is_left_to_it() {
    if let (Ok(personal), Ok(name)) = (std::env::var(OTHER_PERSONAL), std::env::var(OTHER_COPY)) {
        other_process(Path::new(&personal), &name);
        return;
    }
    let w = world("rc-two");
    let work = w.origin_at("ssh://h.example/w.git");
    let (started, go) = (w.path("started"), w.path("go"));
    // ssh that waits in the middle of the fetch for the other process to be done.
    w.program(
        "ssh",
        &format!(
            "touch \"{}\"\nwhile [ ! -f \"{}\" ]; do sleep 0.02; done\nexec git-upload-pack \"{}\"",
            started.display(),
            go.display(),
            w.path("srv/w.git").display()
        ),
    );
    let name = w.name_of(&work);
    thread::scope(|scope| {
        let fetch = scope.spawn(|| w.try_report(&work, &[&work]));
        let end = Instant::now() + Duration::from_secs(15);
        while !started.exists() {
            assert!(Instant::now() < end && !fetch.is_finished(), "no fetch");
            thread::sleep(Duration::from_millis(10));
        }
        let during = w.config_of(&name);
        let other = Command::new(std::env::current_exe().unwrap())
            .args([
                "char_report_copy_a_copy_another_process_fetches_into_is_left_to_it",
                "--exact",
            ])
            .env(OTHER_PERSONAL, w.path("data"))
            .env(OTHER_COPY, &name)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&other.stdout);
        assert!(
            other.status.success() && said.contains("1 passed"),
            "{said}"
        );
        assert_eq!(w.config_of(&name), during);
        fs::write(&go, "").unwrap();
        let ran = fetch.join().unwrap().unwrap();
        assert!(ran.ok, "{}", ran.err);
    });
    // Free again: the copy goes, the lock files stay and are no copy.
    w.copies.prune_copies(&HashSet::new(), SystemTime::now());
    assert_eq!(names(w.copies.dir()), ["locks"]);
}

#[test]
fn char_report_copy_a_lock_path_that_is_a_link_is_refused_and_its_target_left_alone() {
    for plant in ["lock file", "lock file to nothing", "locks folder"] {
        let s = start_folder("rc-planted");
        let copies = s.data.join("report-copies");
        let name = copy_folder_name('a');
        folder_with(&copies.join(&name), &format!("{FORMAT}[x]\n\ty = z\n"));
        let (mine, absent, elsewhere) = (
            s.top.join("mine"),
            s.top.join("absent"),
            s.top.join("elsewhere"),
        );
        fs::write(&mine, "mine\n").unwrap();
        fs::set_permissions(&mine, fs::Permissions::from_mode(0o644)).unwrap();
        fs::create_dir(&elsewhere).unwrap();
        let lock = copies.join("locks").join(name.replace(".git", ".lock"));
        if plant == "locks folder" {
            symlink(&elsewhere, copies.join("locks")).unwrap();
        } else {
            fs::create_dir(copies.join("locks")).unwrap();
            symlink(if plant == "lock file" { &mine } else { &absent }, &lock).unwrap();
        }
        // The engine's start without a data folder, a report, and the start of one with its own.
        let without = ReportCopies::new(None, &s.data);
        without.clean_copies(Duration::ZERO);
        without.prune_copies(&HashSet::new(), SystemTime::now());
        let refused = without
            .with_copy(&name, Duration::from_millis(100), |_| {})
            .expect_err(plant);
        assert_eq!(refused.to_string(), "the lock path is a link", "{plant}");
        ReportCopies::new(Some(&s.app), &s.data).remove_old_copies();
        let mode = fs::metadata(&mine).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o644, "{plant}");
        assert_eq!(fs::read_to_string(&mine).unwrap(), "mine\n", "{plant}");
        assert!(!absent.exists(), "{plant}");
        assert_eq!(names(&elsewhere), Vec::<String>::new(), "{plant}");
    }
}

#[test]
fn char_report_copy_a_copy_a_holder_left_unclean_gets_its_second_look() {
    let t = Tmp::new("rc-second-look");
    let copies = ReportCopies::new(None, t.path());
    let holder = ReportCopies::new(None, t.path());
    let name = copy_folder_name('a');
    let config = copies.dir().join(&name).join("config");
    let dirty = format!("{FORMAT}[x]\n\ty = z\n");
    holder
        .with_copy(&name, COPY_WAIT, |dir| {
            fs::create_dir_all(dir).unwrap();
            fs::write(&config, &dirty).unwrap();
            copies.clean_copies(Duration::from_millis(200));
            assert_eq!(fs::read_to_string(&config).unwrap(), dirty, "it is held");
        })
        .unwrap();
    // Let go without cleaning, as a holder that was killed leaves it.
    let end = Instant::now() + Duration::from_secs(10);
    while fs::read_to_string(&config).unwrap() != FORMAT && Instant::now() < end {
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(fs::read_to_string(&config).unwrap(), FORMAT);
}

#[test]
fn char_report_copy_a_pipe_under_a_copys_name_is_pruned() {
    let t = Tmp::new("rc-fifo");
    let copies = ReportCopies::new(None, t.path());
    let pipe = copies.dir().join(copy_folder_name('a'));
    fs::create_dir_all(copies.dir()).unwrap();
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    copies.prune_copies(&HashSet::new(), SystemTime::now());
    assert!(!pipe.exists());
}

#[test]
fn char_report_copy_an_old_copy_in_use_stays_until_it_is_free() {
    let s = start_folder("rc-start-held");
    let name = copy_folder_name('a');
    // An engine without a data folder of its own keeps its copies where the others find old ones.
    let without = ReportCopies::new(None, &s.data);
    let dir = without.dir().join(&name);
    let with = ReportCopies::new(Some(&s.app), &s.data);
    without
        .with_copy(&name, COPY_WAIT, |dir| {
            folder_with(dir, FORMAT);
            with.remove_old_copies();
            assert!(dir.join("config").exists());
        })
        .unwrap();
    with.remove_old_copies();
    assert!(!dir.exists());
    assert_eq!(names(without.dir()), ["locks"]);
}

// The picker dates a repository through the empty repository: its commits are read, its config never.
#[test]
fn ts_report_copy_dates_loose_packed_remote_only_worktree_and_refused_repositories_as_git_does() {
    let w = world("rc-dates");
    let plain = repo(&w.root, "plain");
    let packed = repo(&w.root, "packed");
    git(&packed, &["pack-refs", "--all"]);
    let remote_only = w.clone_served(&[]);
    git(&remote_only, &["checkout", "-q", "--detach"]);
    git(&remote_only, &["branch", "-q", "-D", "main"]);
    let tree = w.path("tree");
    git(&plain, &["worktree", "add", "-q", "-b", "wt", "../tree"]);
    commit(&tree, "w.txt", "w\n");
    let refused = repo(&w.root, "refused");
    git(&refused, &["config", "core.pager", "cat"]);
    let empty = w.copies.empty_repo().unwrap();
    for r in [&plain, &packed, &remote_only, &tree, &refused] {
        let want = git(
            r,
            &[
                "for-each-ref",
                "--sort=-committerdate",
                "--count=1",
                "--format=%(committerdate:unix)",
                "refs/heads",
                "refs/remotes",
            ],
        );
        let common = w.path(r.file_name().unwrap().to_str().unwrap());
        let common = if r == &tree {
            plain.join(".git")
        } else {
            common.join(".git")
        };
        let stdin: String = branch_tips(&common)
            .expect("the refs are read")
            .iter()
            .flat_map(|t| [t.clone(), "\n".to_owned()])
            .collect();
        let objects = common.join("objects");
        let newest = w.host.own_git(
            &empty,
            &[
                "rev-list",
                "--no-walk=sorted",
                "--ignore-missing",
                "--timestamp",
                "--max-count=1",
                "--stdin",
            ],
            &OwnGitOptions {
                objects: Some(&objects),
                stdin: Some(&stdin),
                ..OwnGitOptions::default()
            },
        );
        assert_eq!(newest.out.split(' ').next(), Some(want.as_str()), "{r:?}");
    }
}

#[test]
fn ts_report_copy_says_that_an_address_redirects_and_the_other_address_is_not_asked() {
    let w = world("rc-moved");
    let work = w.origin_at(&format!("{}/moved/w.git", w.base));
    let ran = w.report(&work);
    assert!(
        !ran.ok && ran.err.contains("returned error: 302"),
        "{}",
        ran.err
    );
    assert!(!w.path("asked.log").exists());
}

#[test]
fn ts_report_copy_a_pipe_named_shallow_does_not_keep_the_engine_from_answering() {
    let w = world("rc-pipe");
    git(&w.root, &["init", "-q", "unborn"]);
    let work = w.path("unborn");
    git(
        &work,
        &["remote", "add", "origin", &format!("{}/w.git", w.base)],
    );
    let shallow = work.join(".git/shallow");
    let address = format!("{}/w.git", w.base);
    let started = Instant::now();
    let ran = w.fetch_from(&work, &address, Duration::from_secs(25), || {
        assert!(
            Command::new("mkfifo")
                .arg(&shallow)
                .status()
                .unwrap()
                .success()
        );
    });
    assert!(ran.ok, "{}", ran.err);
    assert!(!w.copy_of(&work).join("shallow").exists());
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn char_report_copy_a_shallow_file_that_is_no_list_of_ids_is_not_taken_over() {
    let w = world("rc-shallow-text");
    let work = w.clone_served(&[]);
    let address = format!("{}/w.git", w.base);
    let ran = w.fetch_from(&work, &address, Duration::from_secs(25), || {
        fs::write(work.join(".git/shallow"), "../x\n").unwrap();
    });
    assert!(ran.ok, "{}", ran.err);
    assert!(!w.copy_of(&work).join("shallow").exists());
}

#[test]
fn char_report_copy_a_partial_clones_objects_are_neither_read_nor_offered() {
    let w = world("rc-partial");
    let work = w.clone_served(&[]);
    for (key, value) in [
        ("core.repositoryformatversion", "1"),
        ("extensions.partialclone", "origin"),
        ("remote.origin.promisor", "true"),
    ] {
        git(&work, &["config", key, value]);
    }
    w.fetched(&work);
    let copy = w.copy_of(&work);
    assert_eq!(fs::read_to_string(copy.join("tips")).unwrap(), "");
    // The copy holds every object itself: git walks them all without the user's folder.
    let walked = w.host.own_git(
        &copy,
        &["rev-list", "--objects", "refs/remotes/origin/main", "--"],
        &OwnGitOptions::default(),
    );
    assert!(walked.ok, "{}", walked.err);
}

#[test]
fn char_report_copy_a_fetch_that_fails_or_runs_out_of_time_leaves_the_plain_config() {
    let w = world("rc-failed");
    let work = w.clone_served(&[]);
    let host = w.base.strip_prefix("https://").unwrap();
    let gone = format!("https://u:tok-71@{host}/gone/w.git");
    let ran = w.fetch_from(&work, &gone, Duration::from_secs(25), || {});
    assert!(!ran.ok);
    assert_eq!(w.config_of(&w.name_of(&work)), FORMAT);
    w.program("ssh", "exec sleep 30");
    let slow = "ssh://u:tok-72@h.example/w.git";
    let ran = w.fetch_from(&work, slow, Duration::from_secs(1), || {});
    assert_eq!(
        (ran.ok, ran.err.as_str()),
        (false, "git gave no answer in time")
    );
    assert_eq!(w.config_of(&w.name_of(&work)), FORMAT);
}

#[test]
fn char_report_copy_the_repositorys_own_settings_are_not_among_the_users() {
    let w = world("rc-local");
    let work = w.clone_served(&[]);
    git(&work, &["config", "http.postBuffer", "7"]);
    let user = user_settings(&w.host, &work, Duration::from_secs(8)).expect("settings");
    let names: Vec<&str> = user.iter().map(|e| e.name.as_str()).collect();
    assert!(names.contains(&"sslcainfo"), "{names:?}");
    assert!(!names.contains(&"postbuffer"), "{names:?}");
}

const HELPER: &str =
    "[credential]\n\thelper = \"!f() { echo username=u; echo password=pw-1; }; f\"\n";

#[test]
fn ts_report_copy_a_login_helper_for_this_folder_for_this_address_and_one_that_reads_a_token_variable()
 {
    let mut w = world("rc-helper");
    let work = w.guarded();
    let helper = w.include(HELPER);
    w.with_global(
        &format!(
            "[includeIf \"gitdir:{}/\"]\n\tpath = {helper}\n",
            work.display()
        ),
        || w.fetched(&work),
    );
    w.with_global(
        &format!(
            "[includeIf \"hasconfig:remote.*.url:{}/**\"]\n\tpath = {helper}\n",
            w.base
        ),
        || w.fetched(&work),
    );
    w.host.env.insert("GH_TOKEN".into(), "pw-1".into());
    w.with_global(
        "[credential]\n\thelper = \"!f() { echo username=u; echo password=$GH_TOKEN; }; f\"\n",
        || w.fetched(&work),
    );
    // None of them set: no login.
    let ran = w.report(&work);
    assert!(!ran.ok);
    assert!(
        ran.err.contains("unable to get password from user"),
        "{}",
        ran.err
    );
}

#[test]
fn ts_report_copy_no_answer_about_the_users_settings_is_said_and_nothing_is_fetched() {
    let mut w = world("rc-noanswer");
    let work = w.clone_served(&[]);
    let wrapper = w.program(
        "git-no-scope",
        &format!(
            "case \"$*\" in *--show-scope*) exit 1;; esac\nexec \"{}\" \"$@\"",
            git_exe().display()
        ),
    );
    assert!(user_settings(&w.host, &work, Duration::from_secs(8)).is_some());
    w.host.git = PathBuf::from(wrapper);
    assert!(user_settings(&w.host, &work, Duration::from_secs(8)).is_none());
    assert_eq!(w.copy_dirs(), Vec::<String>::new());
}

#[test]
fn ts_report_copy_a_header_for_one_address_is_sent_once_and_not_kept_in_the_copy() {
    let w = world("rc-header");
    let work = w.guarded();
    let secret = "dTpwdy0x"; // u:pw-1
    w.with_global(
        &format!(
            "[http \"{}/\"]\n\textraHeader = Authorization: Basic {secret}\n",
            w.base
        ),
        || w.fetched(&work),
    );
    assert_eq!(w.copy_dirs().len(), 1);
    for copy in w.copy_dirs() {
        assert_eq!(w.config_of(&copy), FORMAT);
    }
}

#[test]
fn ts_report_copy_an_address_of_the_users_for_this_folder_is_the_one_fetched() {
    let w = world("rc-alias");
    let work = w.origin_at("work:w.git");
    let host = w.base.strip_prefix("https://").unwrap();
    let inc = w.include(&format!(
        "[url \"https://u:tok-34@{host}/\"]\n\tinsteadOf = work:\n[url \"https://example.org/\"]\n\tinsteadOf = https://u:tok-34@\n"
    ));
    w.with_global(
        &format!(
            "[includeIf \"gitdir:{}/\"]\n\tpath = {inc}\n",
            work.display()
        ),
        || {
            // The second setting would send the rewritten address elsewhere, were it applied again.
            w.fetched(&work);
            assert!(!w.config_of(&w.name_of(&work)).contains("tok-34"));
        },
    );
}

#[test]
fn ts_report_copy_the_users_ssh_command_never_asks() {
    let mut w = world("rc-ssh");
    let work = w.origin_at("git@example.com:acme/w.git");
    let log = w.path("ssh.log");
    w.program(
        "ssh",
        &format!("printf '%s\\n' \"$*\" >> \"{}\"; exit 255", log.display()),
    );
    let ran = |w: &World| {
        let _ = fs::remove_file(&log);
        assert!(!w.report(&work).ok);
        fs::read_to_string(&log).expect("ssh ran")
    };
    let inc = w.include("[core]\n\tsshCommand = ssh -i work-key\n");
    w.with_global(
        &format!(
            "[includeIf \"gitdir:{}/\"]\n\tpath = {inc}\n",
            work.display()
        ),
        || {
            let args = ran(&w);
            assert!(
                args.starts_with("-o BatchMode=yes ")
                    && args.contains("-i work-key ")
                    && args.contains("example.com"),
                "{args}"
            );
        },
    );
    assert!(!ran(&w).contains("-i "));
    w.host
        .env
        .insert("GIT_SSH_COMMAND".into(), "ssh -i env-key".into());
    let args = ran(&w);
    assert!(
        args.starts_with("-o BatchMode=yes ") && args.contains("-i env-key "),
        "{args}"
    );
}

#[test]
fn ts_report_copy_a_login_helper_is_told_not_to_ask() {
    let w = world("rc-helper-ask");
    let work = w.guarded();
    let log = w.path("helper.log");
    w.with_global(
        &format!(
            "[credential]\n\tinteractive = true\n\thelper = \"!f() {{ echo \\\"$GCM_INTERACTIVE $(git config credential.interactive)\\\" > '{}'; }}; f\"\n",
            log.display()
        ),
        || {
            assert!(!w.report(&work).ok);
        },
    );
    assert_eq!(fs::read_to_string(log).unwrap().trim(), "never false");
}

#[test]
fn ts_report_copy_applies_the_users_object_checks_and_the_exceptions_they_made() {
    let w = world("rc-fsck");
    git(
        &w.root,
        &["clone", "-q", "--bare", "srv/w.git", "srv/bad.git"],
    );
    let bad = w.path("srv/bad.git");
    let text: String = git(&bad, &["cat-file", "commit", "main"])
        .lines()
        .map(|l| {
            if l.starts_with("author ") {
                "author Test<t@example.com> 1700000000 +0000\n".to_owned()
            } else {
                format!("{l}\n")
            }
        })
        .collect();
    let commit_file = w.path("bad-commit");
    fs::write(&commit_file, text).unwrap();
    let id = git(
        &bad,
        &[
            "hash-object",
            "-t",
            "commit",
            "-w",
            "--literally",
            commit_file.to_str().unwrap(),
        ],
    );
    git(&bad, &["update-ref", "refs/heads/main", &id]);
    let work = w.origin_at(&format!("{}/bad.git", w.base));
    for key in ["transfer", "fetch"] {
        w.with_global(&format!("[{key}]\n\tfsckObjects = true\n"), || {
            assert!(!w.report(&work).ok, "{key}");
        });
    }
    w.with_global(
        "[transfer]\n\tfsckObjects = true\n[fetch \"fsck\"]\n\tmissingSpaceBeforeEmail = ignore\n",
        || w.fetched(&work),
    );
}

#[test]
fn ts_report_copy_no_window_asks_for_a_login() {
    let mut w = world("rc-askpass");
    let work = w.guarded();
    let mark = w.path("asked");
    let ask = w.program("ask", &format!("touch \"{}\"; echo x", mark.display()));
    w.host.env.insert("SSH_ASKPASS".into(), ask.clone());
    w.host.env.insert("DISPLAY".into(), ":9".into());
    w.with_global(&format!("[core]\n\taskPass = {ask}\n"), || {
        assert!(!w.report(&work).ok);
    });
    assert!(!mark.exists());
}

#[test]
fn ts_report_copy_leaves_only_the_format_in_each_copys_config_at_once_or_when_a_fetch_can_no_longer_be_using_it()
 {
    let w = world("rc-start");
    let repos = [
        w.clone_served(&[]),
        w.clone_served(&[]),
        w.clone_served(&[]),
    ];
    let listed: Vec<&Path> = repos.iter().map(PathBuf::as_path).collect();
    for r in &repos {
        assert!(w.try_report(r, &listed).unwrap().ok);
    }
    let [a, b, c] = repos.map(|r| w.copy_of(&r).join("config"));
    let old = SystemTime::now() - Duration::from_hours(1);
    let dirty =
        format!("{FORMAT}[remote \"origin\"]\n\turl = https://u:tok-36@example.com/a.git\n");
    for config in [&a, &b] {
        fs::write(config, &dirty).unwrap();
    }
    let left = a.with_file_name("config.1.aaaaaaaa.tmp");
    fs::write(&left, "tok-36").unwrap();
    for file in [&a, &left, &c] {
        set_modified(file, old);
    }
    set_modified(&b, SystemTime::now());
    w.copies.clean_copies(Duration::from_millis(1_500));
    assert_eq!(fs::read_to_string(&a).unwrap(), FORMAT);
    assert_eq!(fs::read_to_string(&b).unwrap(), dirty, "it is young");
    let end = Instant::now() + Duration::from_secs(15);
    while fs::read_to_string(&b).unwrap() != FORMAT && Instant::now() < end {
        thread::sleep(Duration::from_millis(50));
    }
    for config in [&a, &b, &c] {
        assert_eq!(fs::read_to_string(config).unwrap(), FORMAT);
    }
    assert!(!left.exists());
    // A copy that needed nothing keeps the date of its last use.
    let kept = fs::metadata(&c).unwrap().modified().unwrap();
    let apart = kept.duration_since(old).unwrap_or_else(|e| e.duration());
    assert!(apart < Duration::from_secs(1), "{apart:?}");
}

#[test]
fn ts_report_copy_a_fetch_nobody_waits_for_ends_by_itself_git_has_a_low_speed_limit_past_the_reports_own()
 {
    let w = world("rc-speed");
    let work = w.origin_at("git@example.com:acme/w.git");
    let log = w.path("speed.log");
    w.program(
        "ssh",
        &format!(
            "echo \"$GIT_HTTP_LOW_SPEED_LIMIT $GIT_HTTP_LOW_SPEED_TIME\" > \"{}\"; exit 255",
            log.display()
        ),
    );
    assert!(!w.report(&work).ok);
    assert_eq!(fs::read_to_string(log).unwrap().trim(), "1000 30");
}

#[test]
fn ts_report_copy_a_copy_with_many_packs_is_made_again() {
    let w = world("rc-packs");
    let work = w.clone_served(&[]);
    w.advance("main");
    w.fetched(&work);
    let packs = w.copy_of(&work).join("objects/pack");
    for i in 0..60 {
        fs::write(packs.join(format!("x{i}.pack")), "").unwrap();
    }
    w.advance("main");
    w.fetched(&work);
    assert!(names(&packs).len() < 10, "{:?}", names(&packs));
}

/// Every entry under `dir` with its mode and content.
fn entries(dir: &Path, into: &mut Vec<String>) {
    for name in names(dir) {
        let path = dir.join(&name);
        let meta = fs::symlink_metadata(&path).unwrap();
        let mode = meta.permissions().mode();
        if meta.is_dir() {
            into.push(format!("{} {mode:o}", path.display()));
            entries(&path, into);
        } else {
            into.push(format!(
                "{} {mode:o} {:?}",
                path.display(),
                fs::read(&path).unwrap()
            ));
        }
    }
}

#[test]
fn char_report_copy_a_fetch_leaves_the_users_git_folder_byte_for_byte_as_it_was() {
    let w = world("rc-untouched");
    let work = w.clone_served(&[]);
    for (key, value) in [
        ("remote.origin.fetch", "+refs/heads/*:refs/heads/*"),
        ("fetch.writeCommitGraph", "true"),
        ("gc.auto", "1"),
    ] {
        git(&work, &["config", "--replace-all", key, value]);
    }
    git(&work, &["pack-refs", "--all"]);
    let mark = w.path("hook-ran");
    script(
        &work.join(".git/hooks/reference-transaction"),
        &format!("touch \"{}\"", mark.display()),
    );
    let newest = w.advance("main");
    let take = || {
        let mut all = Vec::new();
        entries(&work.join(".git"), &mut all);
        all
    };
    let before = take();
    w.fetched(&work);
    assert_eq!(take(), before);
    assert_eq!(w.subjects(&work, "main")[0], newest);
    assert!(!mark.exists());
}

/// A folder as the engine's start finds it: `data` is LUCID's own, `app` the engine's data folder.
struct Start {
    top: PathBuf,
    data: PathBuf,
    app: PathBuf,
    _tmp: Tmp,
}

fn start_folder(tag: &str) -> Start {
    let tmp = Tmp::new(tag);
    let top = fs::canonicalize(tmp.path()).unwrap();
    Start {
        data: top.join("data"),
        app: top.join("app"),
        top,
        _tmp: tmp,
    }
}

impl Start {
    /// What the engine's start does, within 10 s.
    fn run(&self, data_root: Option<&Path>) {
        let copies = ReportCopies::new(data_root, &self.data);
        let (done, waited) = mpsc::channel();
        thread::spawn(move || {
            copies.clean_copies(CLEAN_BUSY);
            copies.remove_old_copies();
            done.send(()).unwrap();
        });
        waited
            .recv_timeout(Duration::from_secs(10))
            .expect("the start ended");
    }
}

fn copy_folder_name(c: char) -> String {
    format!("{}.git", c.to_string().repeat(64))
}

/// A folder with an hour old `config` and a temporary file of one.
fn folder_with(dir: &Path, config: &str) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    for file in ["config", "config.old.tmp"] {
        fs::write(dir.join(file), config).unwrap();
        set_modified(&dir.join(file), SystemTime::now() - Duration::from_hours(1));
    }
    dir.to_owned()
}

fn texts(dir: &Path) -> Vec<String> {
    names(dir)
        .iter()
        .map(|n| fs::read_to_string(dir.join(n)).unwrap())
        .collect()
}

#[test]
fn ts_report_copy_a_copy_that_is_a_link_leaves_the_folder_it_leads_to_as_it_is() {
    let s = start_folder("rc-start-link");
    let outside = folder_with(&s.top.join("outside"), "mine\n");
    let other = folder_with(
        &s.data.join("report-copies").join(copy_folder_name('b')),
        &format!("{FORMAT}[x]\n\ty = z\n"),
    );
    symlink(
        &outside,
        s.data.join("report-copies").join(copy_folder_name('a')),
    )
    .unwrap();
    s.run(None);
    assert_eq!(texts(&outside), ["mine\n", "mine\n"]);
    assert_eq!(names(&other), ["config"]);
    assert_eq!(texts(&other), [FORMAT]);
}

#[test]
fn ts_report_copy_report_copies_that_is_a_link_leaves_the_folders_behind_it_as_they_are() {
    let s = start_folder("rc-start-top");
    let outside = folder_with(&s.top.join("outside").join(copy_folder_name('a')), "mine\n");
    fs::create_dir(&s.data).unwrap();
    symlink(s.top.join("outside"), s.data.join("report-copies")).unwrap();
    s.run(None);
    s.run(Some(&s.app));
    assert_eq!(texts(&outside), ["mine\n", "mine\n"]);
}

#[test]
fn ts_report_copy_a_config_that_is_a_pipe_or_a_link_does_not_keep_the_engine_from_starting() {
    let s = start_folder("rc-start-pipe");
    let copies = s.data.join("report-copies");
    let (a, b) = (
        copies.join(copy_folder_name('a')),
        copies.join(copy_folder_name('b')),
    );
    for d in [&a, &b] {
        fs::create_dir_all(d).unwrap();
    }
    for file in ["config", "config.1.tmp"] {
        assert!(
            Command::new("mkfifo")
                .arg(a.join(file))
                .status()
                .unwrap()
                .success()
        );
    }
    fs::write(s.top.join("mine"), "mine\n").unwrap();
    symlink(s.top.join("mine"), b.join("config")).unwrap();
    s.run(None);
    assert_eq!(fs::read_to_string(s.top.join("mine")).unwrap(), "mine\n");
}

#[test]
fn ts_report_copy_a_config_dated_after_now_is_cleaned() {
    let s = start_folder("rc-start-future");
    let dir = folder_with(
        &s.data.join("report-copies").join(copy_folder_name('a')),
        &format!("{FORMAT}[x]\n\ty = z\n"),
    );
    set_modified(&dir.join("config"), SystemTime::now() + DAY);
    s.run(None);
    assert_eq!(fs::read_to_string(dir.join("config")).unwrap(), FORMAT);
}

#[test]
fn ts_report_copy_copies_outside_the_apps_data_folder_are_removed_without_following_a_link_other_files_stay()
 {
    let s = start_folder("rc-start-old");
    let was = s.data.join("report-copies");
    let outside = folder_with(&s.top.join("outside"), "mine\n");
    for name in [copy_folder_name('a'), "empty.git".into(), "notes".into()] {
        folder_with(&was.join(name), FORMAT);
    }
    symlink(&outside, was.join(copy_folder_name('b'))).unwrap();
    symlink(&outside, was.join(copy_folder_name('a')).join("objects")).unwrap();
    let kept = folder_with(
        &s.app.join("report-copies").join(copy_folder_name('c')),
        FORMAT,
    );
    s.run(Some(&s.app));
    assert_eq!(names(&was), ["notes"]);
    assert_eq!(names(&outside).len(), 2);
    assert!(kept.join("config").exists());
    fs::remove_dir_all(was.join("notes")).unwrap();
    s.run(Some(&s.app));
    assert!(!was.exists());
}

#[test]
fn ts_report_copy_one_data_folder_for_both_keeps_its_copies() {
    let s = start_folder("rc-start-one");
    let dir = folder_with(
        &s.data.join("report-copies").join(copy_folder_name('a')),
        FORMAT,
    );
    s.run(Some(&s.data.join("x/..")));
    assert_eq!(fs::read_to_string(dir.join("config")).unwrap(), FORMAT);
    let link = s.top.join("link");
    symlink(&s.data, &link).unwrap();
    s.run(Some(&link));
    assert_eq!(fs::read_to_string(dir.join("config")).unwrap(), FORMAT);
}

#[test]
fn ts_report_copy_elsewhere_than_windows_the_hooks_folder_is_the_null_device() {
    assert_eq!(empty_hooks_dir(None).unwrap(), Path::new("/dev/null"));
}

#[test]
fn char_report_copy_a_name_is_of_the_real_path_and_the_object_format() {
    let t = Tmp::new("rc-name");
    t.mkdir("repo");
    let real = fs::canonicalize(t.path().join("repo")).unwrap();
    let link = t.path().join("link");
    symlink(&real, &link).unwrap();
    let name = copy_name(real.to_str().unwrap(), ObjectFormat::Sha1);
    assert_eq!(copy_name(link.to_str().unwrap(), ObjectFormat::Sha1), name);
    assert_ne!(
        copy_name(real.to_str().unwrap(), ObjectFormat::Sha256),
        name
    );
    assert_eq!(name.len(), 68);
    // A folder that is gone keeps its spelling.
    // sha256sum of "sha1\0/nowhere/x/../r".
    assert_eq!(
        copy_name("/nowhere/x/../r", ObjectFormat::Sha1),
        "513d96ee20a86a917c4ba25c6243cac465143e25991c1a65f3065f82db695326.git"
    );
}
