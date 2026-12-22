// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/engine_launch.test.ts` plus characterization tests. Paths follow the host OS, as node:path does.
//! The TS suite runs under Bun on Linux, so the `posix` expectations are what `join()` produced there (its
//! Windows-looking fixtures join with "/"), hardcoded rather than recomputed; `windows` holds the win32 results.
use lucid_models::engine_launch::*;

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "test helper mirrors the EngineSpawn fields"
)]
fn spawn(cmd: &str, args: &[&str], compiled: bool) -> EngineSpawn {
    EngineSpawn {
        cmd: cmd.to_string(),
        args: args.iter().map(std::string::ToString::to_string).collect(),
        compiled,
    }
}

#[test]
fn ts_engine_launch_appends_exe_only_on_win32() {
    assert_eq!(engine_exe_name("win32"), "lucid-engine.exe");
    assert_eq!(engine_exe_name("darwin"), "lucid-engine");
    assert_eq!(engine_exe_name("linux"), "lucid-engine");
}

#[test]
fn ts_engine_launch_dev_run_not_packaged_always_bun_run_desktop_dev_ts_even_if() {
    let bun = "C:\\rt\\bun.exe";
    let r = resolve_engine_spawn(&EngineSpawnOpts {
        packaged: false,
        repo_root: "C:\\repo",
        bun,
        exists: &|_| true,
        platform: "win32",
    });
    assert_eq!(r, spawn(bun, &["run", "desktop/dev.ts"], false));
}

#[cfg(windows)]
mod windows {
    use super::*;

    const REPO: &str = r"C:\Program Files\LucidAgentIDE\resources\repo";
    const EXE: &str = r"C:\Program Files\LucidAgentIDE\resources\repo\bin\lucid-engine.exe";

    #[test]
    fn desktop_dir_derives_from_a_backslash_only_exec_path() {
        assert_eq!(
            engine_desktop_dir(r"B:\~BUN\root", EXE, &|_| false),
            r"C:\Program Files\LucidAgentIDE\resources\repo\desktop"
        );
    }

    #[test]
    fn desktop_dir_keeps_import_meta_dir_when_renderer_exists() {
        let exists = |p: &str| p == r"C:\repo\desktop\renderer";
        assert_eq!(
            engine_desktop_dir(r"C:\repo\desktop", r"C:\rt\bun.exe", &exists),
            r"C:\repo\desktop"
        );
    }

    #[test]
    fn packaged_spawn_finds_the_binary_under_bin() {
        let r = resolve_engine_spawn(&EngineSpawnOpts {
            packaged: true,
            repo_root: REPO,
            bun: r"C:\rt\bun.exe",
            exists: &|p| p == EXE,
            platform: "win32",
        });
        assert_eq!(r, spawn(EXE, &[], true));
    }
}

/// Results recorded from the TS under Bun on Linux.
#[cfg(not(windows))]
mod posix {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn ts_engine_launch_dev_run_import_meta_dir_is_the_desktop_dir_renderer_exists() {
        let here = "C:\\repo\\desktop";
        let exists = |p: &str| p == "C:\\repo\\desktop/renderer";
        assert_eq!(
            engine_desktop_dir(here, "C:\\somewhere\\bun.exe", &exists),
            here
        );
    }

    #[test]
    fn ts_engine_launch_compiled_import_meta_dir_is_a_virtual_bunfs_path_derive() {
        let exe_path = "C:\\Program Files\\LucidAgentIDE\\resources\\repo/bin/lucid-engine.exe";
        assert_eq!(
            engine_desktop_dir("B:\\~BUN\\root", exe_path, &|_| false),
            "C:\\Program Files\\LucidAgentIDE\\resources\\repo/desktop"
        );
    }

    #[test]
    fn ts_engine_launch_packaged_the_compiled_binary_present_spawn_the_binary_no() {
        let repo = "C:\\Program Files\\LucidAgentIDE\\resources\\repo";
        let exe = "C:\\Program Files\\LucidAgentIDE\\resources\\repo/bin/lucid-engine.exe";
        let exists = |p: &str| p == exe;
        let r = resolve_engine_spawn(&EngineSpawnOpts {
            packaged: true,
            repo_root: repo,
            bun: "C:\\rt\\bun.exe",
            exists: &exists,
            platform: "win32",
        });
        assert_eq!(r, spawn(exe, &[], true));
    }

    #[test]
    fn ts_engine_launch_packaged_but_the_binary_is_missing_fall_back_to_bun_run() {
        let bun = "C:\\rt\\bun.exe";
        let r = resolve_engine_spawn(&EngineSpawnOpts {
            packaged: true,
            repo_root: "C:\\x\\resources\\repo",
            bun,
            exists: &|_| false,
            platform: "win32",
        });
        assert_eq!(r, spawn(bun, &["run", "desktop/dev.ts"], false));
    }

    #[test]
    fn ts_engine_launch_posix_packaged_binary_name_carries_no_exe() {
        let exe = "/opt/LucidAgentIDE/resources/repo/bin/lucid-engine";
        assert!(format!("/opt/x/bin/{}", engine_exe_name("linux")).ends_with("lucid-engine"));
        let exists = |p: &str| p == exe;
        let r = resolve_engine_spawn(&EngineSpawnOpts {
            packaged: true,
            repo_root: "/opt/LucidAgentIDE/resources/repo",
            bun: "/rt/bun",
            exists: &exists,
            platform: "linux",
        });
        assert_eq!(r, spawn(exe, &[], true));
    }

    #[test]
    fn characterization_exe_name_matches_win32_exactly() {
        for p in ["WIN32", "win32 ", " win32", "win64", "cygwin", "", "wïn32"] {
            assert_eq!(engine_exe_name(p), "lucid-engine", "{p:?}");
        }
    }

    #[test]
    fn characterization_desktop_dir_probes_once_and_returns_import_meta_dir_verbatim() {
        let probes = RefCell::new(Vec::new());
        let exists = |p: &str| {
            probes.borrow_mut().push(p.to_string());
            p == "/x/renderer"
        };
        // Trailing slash kept on the returned dir; the probe path is normalized by join.
        assert_eq!(engine_desktop_dir("/x/", "/a/b/", &exists), "/x/");
        assert_eq!(probes.into_inner(), vec!["/x/renderer".to_string()]);
    }

    #[test]
    fn characterization_desktop_dir_normalizes_like_node_posix_join() {
        let no = |_: &str| false;
        assert_eq!(engine_desktop_dir("", "", &no), "../desktop");
        assert_eq!(engine_desktop_dir(".", "lucid-engine", &no), "../desktop");
        assert_eq!(engine_desktop_dir("/x/", "/", &no), "/desktop");
        assert_eq!(engine_desktop_dir("/x/", "/a/b/", &no), "/desktop");
        assert_eq!(
            engine_desktop_dir("//a//b/./c/..", "//opt//r/./bin//lucid-engine", &no),
            "/opt/r/desktop"
        );
        assert_eq!(
            engine_desktop_dir("/a/b", "/a/b/c/d/../../bin/lucid-engine", &no),
            "/a/b/desktop"
        );
        assert_eq!(
            engine_desktop_dir("rel/dir", "rel/bin/engine", &no),
            "rel/desktop"
        );
        assert_eq!(
            engine_desktop_dir("../..", "../../bin/x", &no),
            "../../desktop"
        );
        assert_eq!(
            engine_desktop_dir("/ünï/cødé 🦀", "/ünï/bin/lucid-engine", &no),
            "/ünï/desktop"
        );
    }

    #[test]
    fn characterization_desktop_dir_empty_import_meta_dir_probes_bare_renderer() {
        let probes = RefCell::new(Vec::new());
        let exists = |p: &str| {
            probes.borrow_mut().push(p.to_string());
            p == "renderer"
        };
        assert_eq!(engine_desktop_dir("", "", &exists), "");
        assert_eq!(probes.into_inner(), vec!["renderer".to_string()]);
    }

    #[test]
    fn characterization_spawn_probe_path_is_normalized_join() {
        let cases = [
            ("", "", "bin/lucid-engine"),
            ("/", "linux", "/bin/lucid-engine"),
            ("/a/../b/./c/", "linux", "/b/c/bin/lucid-engine"),
            ("a/b/../../..", "linux", "../bin/lucid-engine"),
            ("//srv//repo//", "darwin", "/srv/repo/bin/lucid-engine"),
            ("/opt/repo", "win32", "/opt/repo/bin/lucid-engine.exe"),
        ];
        for (root, platform, want) in cases {
            let probes = RefCell::new(Vec::new());
            let exists = |p: &str| {
                probes.borrow_mut().push(p.to_string());
                true
            };
            let r = resolve_engine_spawn(&EngineSpawnOpts {
                packaged: true,
                repo_root: root,
                bun: "bun",
                exists: &exists,
                platform,
            });
            assert_eq!(r, spawn(want, &[], true), "{root:?}");
            assert_eq!(probes.into_inner(), vec![want.to_string()], "{root:?}");
        }
    }

    #[test]
    fn characterization_spawn_unpackaged_never_probes() {
        let probes = RefCell::new(0);
        let exists = |_: &str| {
            *probes.borrow_mut() += 1;
            true
        };
        let r = resolve_engine_spawn(&EngineSpawnOpts {
            packaged: false,
            repo_root: "/opt/repo",
            bun: "",
            exists: &exists,
            platform: "linux",
        });
        assert_eq!(r, spawn("", &["run", "desktop/dev.ts"], false));
        assert_eq!(probes.into_inner(), 0);
    }
}
