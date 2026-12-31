// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/whisper_manager.test.ts`. The spawn tests start real child processes, as the TS tests do
//! (`spawnWhisperServer` is the one non-injected native launch); they use `sh` and are unix-only.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use lucid_media::whisper_capability::WhisperTier;
use lucid_media::whisper_install::whisper_model;
use lucid_media::whisper_manager::{
    BinResolveIo, BinSource, DownloadIo, DownloadResult, HttpResponse, ResolvedBin,
    download_whisper_model, resolve_whisper_bin, spawn_whisper_server,
};
use lucid_media::whisper_runtime::WhisperProc;

static UNIQ: AtomicU64 = AtomicU64::new(0);

/// A fresh temp dir whose name contains spaces (TS `mkdtempSync(join(tmpdir(), "lucid whisper ... "))`).
fn temp_dir(prefix: &str) -> PathBuf {
    let n = UNIQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("{prefix}{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn no_env() -> HashMap<String, String> {
    HashMap::new()
}

fn never(_: &str) -> bool {
    false
}

fn which_none(_: &str) -> Option<String> {
    None
}

fn bin_io(env: &HashMap<String, String>) -> BinResolveIo<'_> {
    BinResolveIo {
        env,
        exists: &never,
        which: &which_none,
        resources_path: None,
        staged_dir: None,
        platform: "darwin",
    }
}

// describe("resolveWhisperBin")

#[test]
fn ts_whisper_manager_prefers_an_explicit_lucid_whisper_bin_that_exists() {
    let env: HashMap<String, String> =
        [("LUCID_WHISPER_BIN".to_string(), "/opt/ws".to_string())].into();
    let exists = |p: &str| p == "/opt/ws";
    let r = resolve_whisper_bin(&BinResolveIo {
        exists: &exists,
        ..bin_io(&env)
    });
    assert_eq!(
        r,
        Some(ResolvedBin {
            path: "/opt/ws".into(),
            source: BinSource::Env
        })
    );
}

#[test]
fn ts_whisper_manager_falls_back_to_a_bundled_binary_in_the_packaged_app() {
    let env = no_env();
    let exists = |p: &str| p == "/app/res/whisper/whisper-server";
    let r = resolve_whisper_bin(&BinResolveIo {
        resources_path: Some("/app/res"),
        exists: &exists,
        ..bin_io(&env)
    });
    assert_eq!(
        r,
        Some(ResolvedBin {
            path: "/app/res/whisper/whisper-server".into(),
            source: BinSource::Bundled
        })
    );
}

#[test]
fn ts_whisper_manager_resolves_the_staged_binary_when_no_bundle_exists() {
    let env = no_env();
    let exists = |p: &str| p == "/home/u/.omp/whisper/bin/whisper-server";
    let r = resolve_whisper_bin(&BinResolveIo {
        staged_dir: Some("/home/u/.omp/whisper/bin"),
        exists: &exists,
        ..bin_io(&env)
    });
    assert_eq!(
        r,
        Some(ResolvedBin {
            path: "/home/u/.omp/whisper/bin/whisper-server".into(),
            source: BinSource::Staged
        })
    );
}

#[test]
fn ts_whisper_manager_the_bundle_still_wins_over_the_staged_dir_staged_wins_over_path() {
    let env = no_env();
    let always = |_: &str| true;
    let both = resolve_whisper_bin(&BinResolveIo {
        resources_path: Some("/app/res"),
        staged_dir: Some("/staged"),
        exists: &always,
        ..bin_io(&env)
    });
    assert_eq!(both.map(|b| b.source), Some(BinSource::Bundled));
    let exists = |p: &str| p == "/staged/whisper-server";
    let which = |_: &str| Some("/usr/bin/whisper-server".to_string());
    let staged_vs_path = resolve_whisper_bin(&BinResolveIo {
        staged_dir: Some("/staged"),
        exists: &exists,
        which: &which,
        ..bin_io(&env)
    });
    assert_eq!(staged_vs_path.map(|b| b.source), Some(BinSource::Staged));
}

#[test]
fn ts_whisper_manager_uses_a_binary_on_path_for_a_dev_who_already_has_whisper_cpp() {
    let env = no_env();
    let which = |n: &str| {
        if n == "whisper-server" {
            Some("/usr/local/bin/whisper-server".to_string())
        } else {
            None
        }
    };
    let r = resolve_whisper_bin(&BinResolveIo {
        which: &which,
        ..bin_io(&env)
    });
    assert_eq!(
        r,
        Some(ResolvedBin {
            path: "/usr/local/bin/whisper-server".into(),
            source: BinSource::Path
        })
    );
}

#[test]
fn ts_whisper_manager_returns_null_when_nothing_resolves_ui_then_flags_the_bundle_step() {
    let env = no_env();
    assert_eq!(resolve_whisper_bin(&bin_io(&env)), None);
}

#[test]
fn ts_whisper_manager_uses_the_exe_name_on_windows() {
    let env = no_env();
    let which = |n: &str| {
        if n == "whisper-server.exe" {
            Some("C:/ws.exe".to_string())
        } else {
            None
        }
    };
    let r = resolve_whisper_bin(&BinResolveIo {
        platform: "win32",
        which: &which,
        ..bin_io(&env)
    });
    assert_eq!(r.map(|b| b.path).as_deref(), Some("C:/ws.exe"));
}

// describe("local Whisper assets and native processes")

fn host_platform() -> &'static str {
    if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}

fn exists_fs(p: &str) -> bool {
    Path::new(p).exists()
}

/// `Bun.which(name, { PATH: dir })` for a single-directory PATH.
fn which_in(dir: &Path, name: &str) -> Option<String> {
    let p = dir.join(name);
    p.is_file().then(|| p.to_string_lossy().into_owned())
}

#[test]
fn ts_whisper_manager_resolves_build_staged_assets_in_a_dev_resources_directory_with_spaces() {
    let root = temp_dir("lucid whisper assets ");
    std::fs::create_dir(root.join("whisper")).unwrap();
    let exe = if cfg!(windows) {
        "whisper-server.exe"
    } else {
        "whisper-server"
    };
    let file = root.join("whisper").join(exe);
    std::fs::write(&file, "binary discovery fixture").unwrap();
    let env = no_env();
    let root_s = root.to_string_lossy().into_owned();
    let resolved = resolve_whisper_bin(&BinResolveIo {
        env: &env,
        exists: &exists_fs,
        which: &which_none,
        resources_path: Some(&root_s),
        staged_dir: None,
        platform: host_platform(),
    });
    let _ = std::fs::remove_dir_all(&root);
    let resolved = resolved.expect("resolved");
    assert_eq!(resolved.source, BinSource::Bundled);
    assert_eq!(PathBuf::from(&resolved.path), file);
}

#[test]
fn ts_whisper_manager_does_not_mistake_a_cli_only_path_installation_for_an_http_server() {
    let root = temp_dir("lucid whisper cli ");
    let exe = if cfg!(windows) {
        "whisper-cli.exe"
    } else {
        "whisper-cli"
    };
    std::fs::write(root.join(exe), "CLI discovery fixture").unwrap();
    let env = no_env();
    let which = |name: &str| which_in(&root, name);
    let found_cli = which(exe);
    let r = resolve_whisper_bin(&BinResolveIo {
        env: &env,
        exists: &exists_fs,
        which: &which,
        resources_path: None,
        staged_dir: None,
        platform: host_platform(),
    });
    let _ = std::fs::remove_dir_all(&root);
    assert!(found_cli.is_some());
    assert_eq!(r, None);
}

/// TS `nativeFailure`: poll `failure()`. The limit only ends a hang: a loaded runner needs seconds.
fn native_failure(proc: &WhisperProc) -> String {
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if let Some(f) = proc.failure.as_ref().and_then(|f| f()) {
            return f;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("Native process did not report its exit");
}

#[cfg(unix)]
#[test]
fn ts_whisper_manager_preserves_spaced_and_quoted_argv_and_reports_the_real_child_exit_and_stderr()
{
    let root = temp_dir("lucid whisper process ");
    let script = root.join("native child.sh");
    std::fs::write(&script, "printf '%s' \"$1\" >&2; exit 7\n").unwrap();
    let arg = "C:/Voice models/tiny \"quoted\" & local.bin";
    let proc = spawn_whisper_server(
        "/bin/sh",
        &[script.to_string_lossy().into_owned(), arg.to_string()],
    );
    let reason = native_failure(&proc);
    (proc.kill)();
    let _ = std::fs::remove_dir_all(&root);
    assert!(reason.contains("exited (7)"), "{reason}");
    assert!(reason.contains(arg), "{reason}");
}

#[test]
fn ts_whisper_manager_reports_a_missing_executable_without_waiting_for_the_health_timeout() {
    let root = temp_dir("lucid whisper missing ");
    let proc = spawn_whisper_server(
        &root.join("absent-whisper-server.exe").to_string_lossy(),
        &[],
    );
    let reason = native_failure(&proc);
    (proc.kill)();
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        reason.contains("Could not start whisper-server:"),
        "{reason}"
    );
    assert!(reason.contains("absent-whisper-server.exe"), "{reason}");
}

#[cfg(unix)]
#[test]
fn ts_whisper_manager_bounds_diagnostics_from_a_noisy_failed_native_process() {
    let proc = spawn_whisper_server(
        "/bin/sh",
        &[
            "-c".into(),
            "head -c 5000 /dev/zero | tr '\\0' x >&2; printf MODEL_LOAD_FAILED >&2; exit 3".into(),
        ],
    );
    let reason = native_failure(&proc);
    (proc.kill)();
    assert!(reason.contains("MODEL_LOAD_FAILED"), "{reason}");
    assert!(reason.chars().count() < 2200);
}

// describe("downloadWhisperModel")

const BIG: u64 = 200 * 1024 * 1024;

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "test helper mirrors the TS fake Response fields"
)]
fn res(ok: bool, status: u16, body: bool, len: Option<&str>) -> HttpResponse {
    HttpResponse {
        ok,
        status,
        content_length: Some(len.map_or_else(|| BIG.to_string(), str::to_string)),
        body: if body {
            Some(Box::new(std::io::empty()))
        } else {
            None
        },
    }
}

fn dl_io<'a>() -> DownloadIo<'a> {
    DownloadIo {
        fetch: Box::new(|_| Ok(res(true, 200, true, None))),
        write_stream: Box::new(|_, _, on_bytes| {
            on_bytes(BIG);
            Ok(BIG)
        }),
        read_head: Box::new(|_, _| Ok(vec![0x00, 0x01, 0x02, 0x03])),
        rename: Box::new(|_, _| Ok(())),
        remove: Box::new(|_| Ok(())),
    }
}

#[test]
fn ts_whisper_manager_streams_integrity_checks_and_atomically_renames_on_success() {
    let renamed = RefCell::new(None::<(String, String)>);
    let io = DownloadIo {
        rename: Box::new(|a, b| {
            *renamed.borrow_mut() = Some((a.into(), b.into()));
            Ok(())
        }),
        ..dl_io()
    };
    let r = download_whisper_model(
        whisper_model(WhisperTier::Base),
        "/m/ggml-base.en.bin",
        &io,
        None,
    );
    assert!(r.is_ok());
    assert_eq!(
        r,
        DownloadResult::Ok {
            path: "/m/ggml-base.en.bin".into(),
            bytes: BIG
        }
    );
    assert_eq!(
        *renamed.borrow(),
        Some((
            "/m/ggml-base.en.bin.part".into(),
            "/m/ggml-base.en.bin".into()
        ))
    );
}

#[test]
fn ts_whisper_manager_fails_on_an_http_error_never_throwing() {
    let io = DownloadIo {
        fetch: Box::new(|_| Ok(res(false, 404, true, None))),
        ..dl_io()
    };
    let r = download_whisper_model(whisper_model(WhisperTier::Base), "/m/x.bin", &io, None);
    assert!(!r.is_ok());
    match r {
        DownloadResult::Err { reason } => assert!(reason.contains("404"), "{reason}"),
        other => panic!("expected Err, got {other:?}"),
    }
}

#[test]
fn ts_whisper_manager_rejects_and_cleans_up_an_html_error_page_saved_as_bin() {
    let removed = RefCell::new(String::new());
    let io = DownloadIo {
        read_head: Box::new(|_, _| Ok(vec![0x3c])),
        remove: Box::new(|p| {
            *removed.borrow_mut() = p.into();
            Ok(())
        }),
        ..dl_io()
    };
    let r = download_whisper_model(whisper_model(WhisperTier::Base), "/m/x.bin", &io, None);
    assert!(!r.is_ok());
    assert_eq!(*removed.borrow(), "/m/x.bin.part");
}

// Characterization: observable behavior with no TS test.

#[test]
fn char_whisper_manager_empty_or_missing_env_bin_falls_through() {
    let empty: HashMap<String, String> = [("LUCID_WHISPER_BIN".to_string(), String::new())].into();
    let always = |_: &str| true;
    let which = |_: &str| Some("/usr/bin/whisper-server".to_string());
    let r = resolve_whisper_bin(&BinResolveIo {
        exists: &always,
        which: &which,
        ..bin_io(&empty)
    });
    assert_eq!(r.map(|b| b.source), Some(BinSource::Path));
    let gone: HashMap<String, String> =
        [("LUCID_WHISPER_BIN".to_string(), "/opt/gone".to_string())].into();
    let r = resolve_whisper_bin(&BinResolveIo {
        which: &which,
        ..bin_io(&gone)
    });
    assert_eq!(
        r,
        Some(ResolvedBin {
            path: "/usr/bin/whisper-server".into(),
            source: BinSource::Path
        })
    );
}

#[test]
fn char_whisper_manager_empty_dirs_are_skipped_and_windows_falls_back_to_bare_name_on_path() {
    let env = no_env();
    let always = |_: &str| true;
    let asked = RefCell::new(Vec::<String>::new());
    let which = |n: &str| {
        asked.borrow_mut().push(n.into());
        if n == "whisper-server" {
            Some("C:/bin/whisper-server".to_string())
        } else {
            None
        }
    };
    let r = resolve_whisper_bin(&BinResolveIo {
        resources_path: Some(""),
        staged_dir: Some(""),
        platform: "win32",
        exists: &always,
        which: &which,
        ..bin_io(&env)
    });
    assert_eq!(
        r,
        Some(ResolvedBin {
            path: "C:/bin/whisper-server".into(),
            source: BinSource::Path
        })
    );
    assert_eq!(
        *asked.borrow(),
        vec![
            "whisper-server.exe".to_string(),
            "whisper-server".to_string()
        ]
    );
}

#[test]
fn char_whisper_manager_bundled_and_staged_paths_use_forward_slash_and_platform_exe() {
    let env = no_env();
    let seen = RefCell::new(Vec::<String>::new());
    let exists = |p: &str| {
        seen.borrow_mut().push(p.into());
        false
    };
    let r = resolve_whisper_bin(&BinResolveIo {
        resources_path: Some("C:\\App\\res"),
        staged_dir: Some("/staged/"),
        platform: "win32",
        exists: &exists,
        ..bin_io(&env)
    });
    assert_eq!(r, None);
    assert_eq!(
        *seen.borrow(),
        vec![
            "C:\\App\\res/whisper/whisper-server.exe".to_string(),
            "/staged//whisper-server.exe".to_string()
        ]
    );
}

#[test]
fn char_whisper_manager_download_without_body_reports_http_status() {
    let io = DownloadIo {
        fetch: Box::new(|_| Ok(res(true, 200, false, None))),
        ..dl_io()
    };
    let r = download_whisper_model(whisper_model(WhisperTier::Tiny), "/m/t.bin", &io, None);
    assert_eq!(
        r,
        DownloadResult::Err {
            reason: "download failed (HTTP 200)".into()
        }
    );
    let io = DownloadIo {
        fetch: Box::new(|_| Ok(res(false, 0, true, None))),
        ..dl_io()
    };
    let r = download_whisper_model(whisper_model(WhisperTier::Tiny), "/m/t.bin", &io, None);
    assert_eq!(
        r,
        DownloadResult::Err {
            reason: "download failed (HTTP 0)".into()
        }
    );
}

#[test]
fn char_whisper_manager_download_fetches_the_model_url() {
    let url = RefCell::new(String::new());
    let io = DownloadIo {
        fetch: Box::new(|u| {
            *url.borrow_mut() = u.into();
            Ok(res(true, 200, true, None))
        }),
        ..dl_io()
    };
    download_whisper_model(whisper_model(WhisperTier::Small), "/m/s.bin", &io, None);
    assert_eq!(
        *url.borrow(),
        "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en.bin"
    );
}

#[test]
fn char_whisper_manager_fetch_error_cleans_up_and_returns_the_message() {
    let removed = RefCell::new(Vec::<String>::new());
    let io = DownloadIo {
        fetch: Box::new(|_| Err("getaddrinfo ENOTFOUND".into())),
        remove: Box::new(|p| {
            removed.borrow_mut().push(p.into());
            Err("ENOENT".into())
        }),
        ..dl_io()
    };
    let r = download_whisper_model(whisper_model(WhisperTier::Base), "/m/b.bin", &io, None);
    assert_eq!(
        r,
        DownloadResult::Err {
            reason: "getaddrinfo ENOTFOUND".into()
        }
    );
    assert_eq!(*removed.borrow(), vec!["/m/b.bin.part".to_string()]);
}

#[test]
fn char_whisper_manager_rename_error_is_reported_and_part_removed() {
    let removed = RefCell::new(Vec::<String>::new());
    let io = DownloadIo {
        rename: Box::new(|_, _| Err("EXDEV: cross-device link".into())),
        remove: Box::new(|p| {
            removed.borrow_mut().push(p.into());
            Ok(())
        }),
        ..dl_io()
    };
    let r = download_whisper_model(whisper_model(WhisperTier::Base), "/m/b.bin", &io, None);
    assert_eq!(
        r,
        DownloadResult::Err {
            reason: "EXDEV: cross-device link".into()
        }
    );
    assert_eq!(*removed.borrow(), vec!["/m/b.bin.part".to_string()]);
}

#[test]
fn char_whisper_manager_truncated_download_fails_the_size_floor() {
    let io = DownloadIo {
        write_stream: Box::new(|_, _, _| Ok(10)),
        ..dl_io()
    };
    let r = download_whisper_model(whisper_model(WhisperTier::Base), "/m/b.bin", &io, None);
    assert_eq!(
        r,
        DownloadResult::Err {
            reason: "download is far smaller than expected (incomplete or an error page)".into()
        }
    );
}

#[test]
fn char_whisper_manager_progress_uses_content_length_and_clamps_to_one() {
    let mut fr = Vec::<f64>::new();
    let io = DownloadIo {
        fetch: Box::new(|_| Ok(res(true, 200, true, Some("400")))),
        write_stream: Box::new(|_, _, on_bytes| {
            on_bytes(100);
            on_bytes(100);
            on_bytes(300);
            Ok(BIG)
        }),
        ..dl_io()
    };
    download_whisper_model(
        whisper_model(WhisperTier::Base),
        "/m/b.bin",
        &io,
        Some(&mut |f| fr.push(f)),
    );
    assert_eq!(fr, vec![0.25, 0.5, 1.0]);
}

#[test]
fn char_whisper_manager_progress_falls_back_to_approx_size_on_bad_content_length() {
    let total = 148.0 * 1024.0 * 1024.0;
    for len in ["", "0", "abc"] {
        let mut fr = Vec::<f64>::new();
        let io = DownloadIo {
            fetch: Box::new(move |_| Ok(res(true, 200, true, Some(len)))),
            write_stream: Box::new(|_, _, on_bytes| {
                on_bytes(1024 * 1024);
                Ok(BIG)
            }),
            ..dl_io()
        };
        download_whisper_model(
            whisper_model(WhisperTier::Base),
            "/m/b.bin",
            &io,
            Some(&mut |f| fr.push(f)),
        );
        assert_eq!(fr, vec![1024.0 * 1024.0 / total], "content-length {len:?}");
    }
}

#[test]
fn char_whisper_manager_streams_the_body_to_the_part_file() {
    let target = RefCell::new(String::new());
    let read_back = RefCell::new(String::new());
    let io = DownloadIo {
        fetch: Box::new(|_| {
            Ok(HttpResponse {
                ok: true,
                status: 200,
                content_length: None,
                body: Some(Box::new(std::io::Cursor::new(b"payload".to_vec()))),
            })
        }),
        write_stream: Box::new(|p, mut body, on_bytes| {
            *target.borrow_mut() = p.into();
            let mut s = String::new();
            body.read_to_string(&mut s).map_err(|e| e.to_string())?;
            *read_back.borrow_mut() = s;
            on_bytes(BIG);
            Ok(BIG)
        }),
        ..dl_io()
    };
    let r = download_whisper_model(whisper_model(WhisperTier::Base), "/m/b.bin", &io, None);
    assert!(r.is_ok());
    assert_eq!(*target.borrow(), "/m/b.bin.part");
    assert_eq!(*read_back.borrow(), "payload");
}

#[test]
fn char_whisper_manager_json_error_page_is_rejected() {
    let removed = Cell::new(false);
    let io = DownloadIo {
        read_head: Box::new(|_, n| {
            assert_eq!(n, 16);
            Ok(b"{\"error\":1}".to_vec())
        }),
        remove: Box::new(|_| {
            removed.set(true);
            Ok(())
        }),
        ..dl_io()
    };
    let r = download_whisper_model(whisper_model(WhisperTier::Base), "/m/b.bin", &io, None);
    assert_eq!(
        r,
        DownloadResult::Err {
            reason: "the download looks like an HTML/JSON error page, not model weights".into()
        }
    );
    assert!(removed.get());
}

#[cfg(target_os = "linux")]
#[test]
fn char_whisper_manager_spawn_prefixes_ld_library_path_with_the_binary_dir() {
    let root = temp_dir("lucid whisper ldpath ");
    let bin = root.join("whisper-server");
    // A link to the shell, never a script written here: a child forked by another test thread
    // inherits the write fd until it execs, and our exec then fails with ETXTBSY.
    std::os::unix::fs::symlink("/bin/sh", &bin).unwrap();
    let proc = spawn_whisper_server(
        &bin.to_string_lossy(),
        &[
            "-c".into(),
            "printf '%s' \"$LD_LIBRARY_PATH\" >&2; exit 2".into(),
        ],
    );
    let reason = native_failure(&proc);
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        reason.starts_with("whisper-server exited (2): "),
        "{reason}"
    );
    assert!(reason.contains(&*root.to_string_lossy()), "{reason}");
}

#[cfg(unix)]
#[test]
fn char_whisper_manager_running_child_reports_no_failure_until_killed() {
    let proc = spawn_whisper_server("/bin/sh", &["-c".into(), "sleep 30".into()]);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(proc.failure.as_ref().and_then(|f| f()), None);
    assert!(proc.pid > 0);
    (proc.kill)();
    let reason = native_failure(&proc);
    assert_eq!(reason, "whisper-server exited (SIGTERM)");
}

#[cfg(unix)]
#[test]
fn char_whisper_manager_a_killed_server_is_reaped_not_left_a_zombie() {
    let proc = lucid_media::whisper_manager::spawn_whisper_server("sleep", &["60".to_owned()]);
    (proc.kill)();
    let pid = proc.pid;
    drop(proc);
    // A zombie still has its number, so its end means the child was waited on.
    let listed = || lucid_base::processes::pid_alive(pid.into());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while listed() {
        assert!(
            std::time::Instant::now() < deadline,
            "pid {pid} is still in the process table"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// A process whose command line holds the server's arguments, so that it reads as a whisper-server.
#[cfg(target_os = "linux")]
const SERVER: &str = r#"sh -c "sleep 60; :" sh --host 127.0.0.1 --port 1"#;
/// `ps` shows no environment for the programs of the system, so `sh` will not do.
#[cfg(target_os = "macos")]
const SERVER: &str = r#"bun -e "setTimeout(() => {}, 60000)" -- --host 127.0.0.1 --port 1"#;

/// An engine that starts a server, says its process id and waits.
#[cfg(unix)]
fn engine(server_env: &str) -> (std::process::Child, u32) {
    use std::io::BufRead as _;
    let mut engine = std::process::Command::new("sh")
        .args(["-c", &format!("{server_env} {SERVER} & echo $!; wait")])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("engine");
    let mut line = String::new();
    std::io::BufReader::new(engine.stdout.as_mut().expect("piped"))
        .read_line(&mut line)
        .expect("a process id");
    (engine, line.trim().parse().expect("a number"))
}

#[cfg(unix)]
#[test]
fn ts_whisper_manager_left_whisper_servers_names_a_server_once_the_engine_that_started_it_has_ended()
 {
    use lucid_media::whisper_manager::left_whisper_servers;
    let named = |pid: u32| left_whisper_servers().contains(&pid);
    let (mut left, left_pid) = engine("LUCID_WHISPER_STARTED_BY=$$");
    let (mut runs, runs_pid) = engine("LUCID_WHISPER_STARTED_BY=$$");
    // One that the user started has no engine in its environment.
    let (mut own, own_pid) = engine("");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        [left_pid, runs_pid, own_pid].map(named),
        [false, false, false]
    );
    for e in [&mut left, &mut own] {
        e.kill().expect("killed");
        e.wait().expect("ended");
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    while !named(left_pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        [left_pid, runs_pid, own_pid].map(named),
        [true, false, false]
    );
    let _ = runs.kill();
    let _ = runs.wait();
    for pid in [left_pid, runs_pid, own_pid] {
        let _ = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
    }
}

#[cfg(unix)]
#[test]
fn char_whisper_manager_a_spawned_server_names_this_engine_and_is_not_left() {
    let server = ["--host", "127.0.0.1", "--port", "1"];
    // `ps` of macOS shows no environment for the programs of the system.
    let (bin, first): (_, &[&str]) = if cfg!(target_os = "macos") {
        ("bun", &["-e", "setTimeout(() => {}, 60000)", "--"])
    } else {
        ("/bin/sh", &["-c", "sleep 60; :", "sh"])
    };
    let args: Vec<String> = first.iter().chain(&server).map(|&a| a.to_owned()).collect();
    let proc = spawn_whisper_server(bin, &args);
    let want = format!("LUCID_WHISPER_STARTED_BY={}", std::process::id());
    let has = || {
        if cfg!(target_os = "macos") {
            let ps = std::process::Command::new("/bin/ps")
                .args(["-wwE", "-o", "command=", "-p", &proc.pid.to_string()])
                .output()
                .expect("ps runs");
            let line = String::from_utf8_lossy(&ps.stdout).into_owned();
            // Until it has started the program, a child reads as this one.
            return line.contains("--port 1") && line.split_ascii_whitespace().any(|e| e == want);
        }
        std::fs::read(format!("/proc/{}/environ", proc.pid))
            .is_ok_and(|env| env.split(|b| *b == 0).any(|e| e == want.as_bytes()))
    };
    // Until it has started the program, a child has the environment of this one.
    let deadline = Instant::now() + Duration::from_secs(30);
    while !has() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(has(), "the server does not name this engine");
    assert!(!lucid_media::whisper_manager::left_whisper_servers().contains(&proc.pid));
    (proc.kill)();
}

/// The system closes the handles of a program that is killed, and the server goes with the last one.
#[cfg(windows)]
#[test]
fn a_server_ends_when_nothing_of_the_program_that_started_it_is_left() {
    let ping = ["-n", "60", "127.0.0.1"].map(String::from);
    let proc = spawn_whisper_server("ping.exe", &ping);
    let pid = proc.pid.to_string();
    let runs = || {
        let filter = format!("PID eq {pid}");
        let out = std::process::Command::new("tasklist.exe")
            .args(["/NH", "/FI", &filter])
            .output()
            .expect("tasklist");
        String::from_utf8_lossy(&out.stdout).contains(&pid)
    };
    assert!(runs(), "it started");
    drop(proc);
    let began = std::time::Instant::now();
    while runs() {
        assert!(began.elapsed().as_secs() < 20, "it runs on");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
