// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The left over lock between real processes. Every process is started here (this test program again, or nothing), in a
//! temporary folder.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("lucid-left-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(windows)]
#[test]
fn windows_has_no_such_lock_and_finds_none() {
    let d = Dir::new();
    for name in ["SingletonLock", "SingletonSocket", "SingletonCookie"] {
        std::fs::write(d.0.join(name), "elsewhere-1").expect("file");
    }
    assert!(lucid_base::leftover_lock::find(&d.0).is_none());
    assert!(d.0.join("SingletonLock").exists(), "untouched");
}

#[cfg(unix)]
mod unix {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixListener;
    use std::path::Path;
    use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
    use std::time::{Duration, SystemTime};

    use lucid_base::leftover_lock::{COOKIE, Holder, LOCK, Leftover, Refusal, SOCKET, find};

    use super::Dir;

    const ROLE: &str = "LUCID_LEFTOVER_ROLE";
    const FOLDER: &str = "LUCID_LEFTOVER_FOLDER";
    const THREE: [&str; 3] = [LOCK, SOCKET, COOKIE];

    fn host() -> String {
        rustix::system::uname()
            .nodename()
            .to_string_lossy()
            .into_owned()
    }

    fn present(folder: &Path, name: &str) -> bool {
        std::fs::symlink_metadata(folder.join(name)).is_ok()
    }

    fn files(folder: &Path) -> usize {
        std::fs::read_dir(folder).expect("list").count()
    }

    /// The three links as the holder makes them, the lock last.
    fn link_lock(folder: &Path, target: &str) {
        symlink("123456", folder.join(COOKIE)).expect("cookie");
        symlink(folder.join("socket"), folder.join(SOCKET)).expect("socket link");
        symlink(target, folder.join(LOCK)).expect("lock");
    }

    fn say(line: &str) {
        let mut out = std::io::stdout();
        writeln!(out, "@{line}").expect("say");
        out.flush().expect("flush");
    }

    fn wait_for_line() {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).expect("stdin");
    }

    /// Not a test: what a child of the tests below does.
    #[test]
    #[ignore = "a child process of the other tests"]
    fn child() {
        let (Ok(role), Some(folder)) = (std::env::var(ROLE), std::env::var_os(FOLDER)) else {
            return;
        };
        let folder = PathBuf::from(folder);
        match role.as_str() {
            // Holds the lock the way Electron does, until it is killed.
            "hold" => {
                let _ = std::fs::remove_file(folder.join("socket"));
                let _listener = UnixListener::bind(folder.join("socket")).expect("listen");
                link_lock(&folder, &format!("{}-{}", host(), std::process::id()));
                say("ready");
                wait_for_line();
            }
            // One window: looks, shows the button, and clicks it when told.
            "click" => {
                let found = find(&folder).expect("a lock");
                say("ready");
                wait_for_line();
                match found.clean() {
                    Ok(()) => say("won"),
                    Err(Refusal::Faster) => say("faster"),
                    Err(e) => say(&format!("{e:?}")),
                }
            }
            _ => wait_for_line(),
        }
    }

    use std::path::PathBuf;

    struct Running {
        process: Child,
        input: ChildStdin,
        output: BufReader<ChildStdout>,
    }

    impl Running {
        fn start(role: &str, folder: &Path) -> Self {
            let mut process = Command::new(std::env::current_exe().expect("this program"))
                .args(["--ignored", "--exact", "unix::child", "--nocapture"])
                .env(ROLE, role)
                .env(FOLDER, folder)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("child");
            let input = process.stdin.take().expect("stdin");
            let output = BufReader::new(process.stdout.take().expect("stdout"));
            Self {
                process,
                input,
                output,
            }
        }

        fn pid(&self) -> i32 {
            i32::try_from(self.process.id()).expect("pid")
        }

        /// The next `@` line. The harness may put its own words before it on the same line.
        fn heard(&mut self) -> String {
            loop {
                let mut line = String::new();
                let n = self.output.read_line(&mut line).expect("read");
                assert_ne!(n, 0, "the child ended without a word");
                if let Some((_, word)) = line.trim_end().split_once('@') {
                    return word.to_owned();
                }
            }
        }

        fn go(&mut self) {
            self.input.write_all(b"go\n").expect("go");
            self.input.flush().expect("flush");
        }

        /// SIGKILL, and reaped.
        fn end(mut self) {
            self.process.kill().expect("kill");
            self.process.wait().expect("wait");
        }
    }

    /// The number of a process that has run and is gone.
    fn gone_pid() -> i32 {
        let mut c = Command::new("true").spawn().expect("true");
        let pid = i32::try_from(c.id()).expect("pid");
        c.wait().expect("wait");
        pid
    }

    fn holder(folder: &Path) -> Holder {
        find(folder).expect("a lock").holder().clone()
    }

    fn assert_refused(found: &Leftover) {
        let got = found.clean();
        assert!(matches!(got, Err(Refusal::Faster)), "{got:?}");
    }

    fn set_made(path: &Path, when: SystemTime) {
        use rustix::fs::{AtFlags, CWD, Timespec, Timestamps, utimensat};
        let since = when
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("after 1970");
        let at = Timespec {
            tv_sec: since.as_secs().try_into().expect("seconds"),
            tv_nsec: 0,
        };
        let times = Timestamps {
            last_access: at,
            last_modification: at,
        };
        utimensat(CWD, path, &times, AtFlags::SYMLINK_NOFOLLOW).expect("set the time");
    }

    #[test]
    fn a_holder_that_was_killed_hard_is_cleaned_up_200_times() {
        let d = Dir::new();
        for round in 0..200 {
            let mut first = Running::start("hold", &d.0);
            assert_eq!(first.heard(), "ready", "round {round}");
            let found = find(&d.0).expect("a lock");
            assert_eq!(
                found.holder(),
                &Holder::Running { pid: first.pid() },
                "round {round}"
            );
            assert_refused(&found);
            assert!(
                THREE.iter().all(|n| present(&d.0, n)),
                "round {round}: a running holder keeps its files"
            );
            let pid = first.pid();
            first.end();
            let found = find(&d.0).expect("left over");
            assert_eq!(found.holder(), &Holder::Gone { pid }, "round {round}");
            let listed: Vec<_> = found.files().map(Path::to_path_buf).collect();
            assert_eq!(listed, THREE.map(|n| d.0.join(n)), "round {round}");
            found.clean().expect("cleaned");
            assert!(
                THREE.iter().all(|n| !present(&d.0, n)),
                "round {round}: removed"
            );
            assert!(find(&d.0).is_none(), "round {round}");
        }
        assert_eq!(files(&d.0), 1, "only the dead socket, nothing left aside");
    }

    #[test]
    fn a_number_used_again_does_not_keep_the_lock() {
        let d = Dir::new();
        let other = Running::start("idle", &d.0);
        link_lock(&d.0, &format!("{}-{}", host(), other.pid()));
        assert_eq!(
            holder(&d.0),
            Holder::Running { pid: other.pid() },
            "a lock made after the process started is its own"
        );
        // Real process, real start time: only the lock is older than it.
        set_made(
            &d.0.join(LOCK),
            SystemTime::now() - Duration::from_secs(3600),
        );
        assert_eq!(holder(&d.0), Holder::Gone { pid: other.pid() });
        find(&d.0).expect("a lock").clean().expect("cleaned");
        assert!(!present(&d.0, LOCK));
        other.end();
    }

    #[test]
    fn a_process_of_another_user_counts() {
        let d = Dir::new();
        link_lock(&d.0, &format!("{}-1", host()));
        // Linux says when process 1 started; macOS does not tell an ordinary user.
        let got = holder(&d.0);
        assert!(
            matches!(
                got,
                Holder::Running { pid: 1 } | Holder::Unknown { pid: Some(1), .. }
            ),
            "{got:?}"
        );
        assert_refused(&find(&d.0).expect("a lock"));
        assert!(THREE.iter().all(|n| present(&d.0, n)));
    }

    #[test]
    fn a_socket_that_answers_keeps_the_lock() {
        let d = Dir::new();
        let pid = gone_pid();
        link_lock(&d.0, &format!("{}-{pid}", host()));
        let _listener = UnixListener::bind(d.0.join("socket")).expect("listen");
        let got = holder(&d.0);
        assert!(
            matches!(got, Holder::Unknown { pid: Some(p), .. } if p == pid),
            "{got:?}"
        );
        assert_refused(&find(&d.0).expect("a lock"));
        assert!(THREE.iter().all(|n| present(&d.0, n)));
    }

    #[test]
    fn another_computers_lock_is_never_removed() {
        let d = Dir::new();
        let pid = gone_pid();
        let other = format!("{}-not-this-one", host());
        link_lock(&d.0, &format!("{other}-{pid}"));
        assert_eq!(holder(&d.0), Holder::OtherMachine { host: other, pid });
        assert_refused(&find(&d.0).expect("a lock"));
        assert!(THREE.iter().all(|n| present(&d.0, n)));
    }

    #[test]
    fn a_lock_that_cannot_be_read_as_one_stays() {
        for target in [None, Some("nonsense"), Some("host-0"), Some("host--5")] {
            let d = Dir::new();
            match target {
                Some(t) => symlink(t, d.0.join(LOCK)).expect("link"),
                None => std::fs::write(d.0.join(LOCK), "x").expect("file"),
            }
            let got = holder(&d.0);
            // "host--5" reads as process 5 on the computer "host-", which is not this one.
            let kept = match target {
                Some("host--5") => matches!(got, Holder::OtherMachine { .. }),
                _ => matches!(got, Holder::Unknown { pid: None, .. }),
            };
            assert!(kept, "{target:?}: {got:?}");
            assert_refused(&find(&d.0).expect("a lock"));
            assert!(present(&d.0, LOCK), "{target:?}");
        }
    }

    #[test]
    fn without_the_lock_link_there_is_nothing_to_do() {
        let d = Dir::new();
        assert!(find(&d.0).is_none());
        symlink("123456", d.0.join(COOKIE)).expect("cookie");
        symlink(d.0.join("socket"), d.0.join(SOCKET)).expect("socket");
        assert!(find(&d.0).is_none());
        assert!(find(&d.0.join("no such folder")).is_none());
    }

    #[test]
    fn a_lock_that_changes_between_check_and_click_stays() {
        let dead = || format!("{}-{}", host(), gone_pid());
        let checked = |d: &Dir| {
            link_lock(&d.0, &dead());
            let found = find(&d.0).expect("a lock");
            assert!(matches!(found.holder(), Holder::Gone { .. }));
            found
        };
        let replace = |d: &Dir, name: &str, target: &str| {
            let next = d.0.join("next");
            symlink(target, &next).expect("link");
            std::fs::rename(next, d.0.join(name)).expect("replace");
        };

        for name in THREE {
            let d = Dir::new();
            let found = checked(&d);
            let target = dead();
            replace(&d, name, &target);
            assert_refused(&found);
            assert_eq!(
                std::fs::read_link(d.0.join(name)).expect("kept"),
                Path::new(&target),
                "{name}"
            );
            assert!(THREE.iter().all(|n| present(&d.0, n)), "{name}: all stay");
        }

        // The holder answers after all.
        let d = Dir::new();
        let found = checked(&d);
        let _listener = UnixListener::bind(d.0.join("socket")).expect("listen");
        assert_refused(&found);
        assert!(THREE.iter().all(|n| present(&d.0, n)));

        // Deleted by hand meanwhile.
        let d = Dir::new();
        let found = checked(&d);
        std::fs::remove_file(d.0.join(LOCK)).expect("remove");
        assert_refused(&found);
        assert!(present(&d.0, SOCKET) && present(&d.0, COOKIE));
    }

    #[test]
    fn of_two_clicks_at_once_exactly_one_wins() {
        let d = Dir::new();
        let mut first_won = 0;
        for round in 0..200 {
            for name in THREE {
                let _ = std::fs::remove_file(d.0.join(name));
            }
            link_lock(&d.0, &format!("{}-{}", host(), gone_pid()));
            let mut a = Running::start("click", &d.0);
            let mut b = Running::start("click", &d.0);
            assert_eq!(a.heard(), "ready");
            assert_eq!(b.heard(), "ready");
            // Sometimes one first, sometimes the other.
            if round % 2 == 0 {
                a.go();
                b.go();
            } else {
                b.go();
                a.go();
            }
            let mut said = [a.heard(), b.heard()];
            first_won += u32::from(said[0] == "won");
            said.sort();
            assert_eq!(said, ["faster", "won"], "round {round}");
            assert_eq!(files(&d.0), 0, "round {round}");
            a.end();
            b.end();
        }
        let _ = writeln!(std::io::stderr(), "two clicks: A {first_won} of 200");
    }
}
