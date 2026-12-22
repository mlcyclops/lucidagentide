// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/whisper_runtime.test.ts`. The TS module state is a `WhisperRuntime` here: each test owns a
//! fresh one, which replaces the TS `afterEach(stopWhisper)` reset.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use lucid_media::whisper_capability::{Accel, MachineSpecs, WhisperTier, whisper_capability};
use lucid_media::whisper_manager::{BinSource, DownloadResult, ResolvedBin};
use lucid_media::whisper_runtime::{
    AutostartVoice, BIN_HINT, DEFAULT_WHISPER_PORT, StartOptions, WhisperActionResult,
    WhisperInstallPhase, WhisperProc, WhisperRuntime, WhisperRuntimeDeps, WhisperStatusView,
    default_port_from_env, should_autostart_whisper, whisper_model_files,
};

fn mac8() -> MachineSpecs {
    MachineSpecs {
        arch: "arm64".into(),
        platform: "darwin".into(),
        total_ram_gb: 8.0,
        cpu_cores: 10,
        accel: Some(Accel::Metal),
    }
}

fn ram(gb: f64) -> MachineSpecs {
    MachineSpecs {
        total_ram_gb: gb,
        ..mac8()
    }
}

fn proc_noop(pid: u32) -> WhisperProc {
    WhisperProc {
        pid,
        kill: Box::new(|| {}),
        failure: None,
    }
}

fn deps<'a>() -> WhisperRuntimeDeps<'a> {
    WhisperRuntimeDeps {
        specs: Box::new(mac8),
        model_dir: "/models".into(),
        list_models: Box::new(Vec::new),
        resolve_bin: Box::new(|| {
            Some(ResolvedBin {
                path: "/bin/whisper-server".into(),
                source: BinSource::Path,
            })
        }),
        download: Box::new(|_, _, _| DownloadResult::Ok {
            path: "/models/x.bin".into(),
            bytes: 200 * 1024 * 1024,
        }),
        spawn: Box::new(|_, _| Ok(proc_noop(4242))),
        health: Box::new(|_| true),
        set_stt_url: Box::new(|_| {}),
        sleep: Box::new(|_| {}),
        reap_port: None,
        remove_model: None,
        model_size_mb: None,
    }
}

fn models(names: &[&str]) -> Box<dyn Fn() -> Vec<String>> {
    let v: Vec<String> = names.iter().map(ToString::to_string).collect();
    Box::new(move || v.clone())
}

fn rt() -> WhisperRuntime {
    WhisperRuntime::new(DEFAULT_WHISPER_PORT)
}

fn tier_view(
    s: &WhisperStatusView,
    t: WhisperTier,
) -> &lucid_media::whisper_runtime::WhisperTierView {
    s.tiers.iter().find(|v| v.tier == t).expect("tier present")
}

fn opts(tier: Option<WhisperTier>, port: Option<u16>) -> StartOptions<'static> {
    StartOptions {
        tier,
        port,
        on_progress: None,
    }
}

fn whisper_voice(url: &str) -> AutostartVoice {
    AutostartVoice {
        stt_provider: "whisper".into(),
        stt_url: url.into(),
    }
}

// describe("whisperStatus")

#[test]
fn ts_whisper_runtime_reports_capability_binary_availability_and_which_tiers_are_installed() {
    let r = rt();
    let s = r.whisper_status(&WhisperRuntimeDeps {
        list_models: models(&["ggml-small.en.bin"]),
        ..deps()
    });
    assert!(s.capable);
    assert!(s.bin_available);
    assert!(tier_view(&s, WhisperTier::Small).installed);
    assert!(!tier_view(&s, WhisperTier::Base).installed);
    assert!(!s.running);
}

#[test]
fn ts_whisper_runtime_flags_a_missing_binary_with_an_actionable_hint() {
    let r = rt();
    let s = r.whisper_status(&WhisperRuntimeDeps {
        resolve_bin: Box::new(|| None),
        ..deps()
    });
    assert!(!s.bin_available);
    assert!(s.bin_hint.contains("LUCID_WHISPER_BIN") || s.bin_hint.contains("bundle"));
}

#[test]
fn ts_whisper_runtime_marks_tiny_base_small_offered_and_medium_large_remove_only() {
    let r = rt();
    let s = r.whisper_status(&deps());
    let offered: Vec<WhisperTier> = s
        .tiers
        .iter()
        .filter(|t| t.offered)
        .map(|t| t.tier)
        .collect();
    assert_eq!(
        offered,
        vec![WhisperTier::Tiny, WhisperTier::Base, WhisperTier::Small]
    );
    assert!(!tier_view(&s, WhisperTier::Medium).offered);
    assert!(!tier_view(&s, WhisperTier::LargeTurbo).offered);
}

#[test]
fn ts_whisper_runtime_carries_a_reason_for_a_non_runnable_tier_so_the_ui_can_gray_it_out_not_hide_it()
 {
    let r = rt();
    let s = r.whisper_status(&WhisperRuntimeDeps {
        specs: Box::new(|| ram(2.0)),
        ..deps()
    });
    let small = tier_view(&s, WhisperTier::Small);
    assert!(!small.runnable);
    assert!(small.reason.contains("RAM"));
}

#[test]
fn ts_whisper_runtime_reports_the_real_on_disk_size_for_installed_models_null_otherwise() {
    let r = rt();
    let s = r.whisper_status(&WhisperRuntimeDeps {
        list_models: models(&["ggml-small.en.bin"]),
        model_size_mb: Some(Box::new(|f| {
            if f == "ggml-small.en.bin" {
                Some(466.0)
            } else {
                None
            }
        })),
        ..deps()
    });
    assert_eq!(tier_view(&s, WhisperTier::Small).disk_mb, Some(466.0));
    assert_eq!(tier_view(&s, WhisperTier::Base).disk_mb, None);
}

#[test]
fn ts_whisper_runtime_clamps_the_recommendation_and_the_summary_to_the_offered_set_on_a_workstation()
 {
    let r = rt();
    let s = r.whisper_status(&WhisperRuntimeDeps {
        specs: Box::new(|| ram(512.0)),
        ..deps()
    });
    assert_eq!(s.recommended, Some(WhisperTier::Small));
    assert!(s.summary.contains("recommended model: small"));
    assert!(!s.summary.contains("large-turbo"));
}

// describe("removeWhisperModel")

#[test]
fn ts_whisper_runtime_deletes_an_installed_model_s_file_any_tier_offered_or_not() {
    let removed = RefCell::new(Vec::<String>::new());
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-medium.en.bin"]),
        remove_model: Some(Box::new(|f| {
            removed.borrow_mut().push(f.to_string());
            true
        })),
        ..deps()
    };
    let r = rt().remove_whisper_model(&d, WhisperTier::Medium);
    assert!(r.ok);
    assert_eq!(*removed.borrow(), vec!["ggml-medium.en.bin".to_string()]);
}

#[test]
fn ts_whisper_runtime_is_idempotent_when_the_file_is_already_absent_never_calls_the_remover() {
    let called = Cell::new(false);
    let d = WhisperRuntimeDeps {
        list_models: models(&[]),
        remove_model: Some(Box::new(|_| {
            called.set(true);
            true
        })),
        ..deps()
    };
    let r = rt().remove_whisper_model(&d, WhisperTier::Base);
    assert!(r.ok);
    assert!(!called.get());
}

#[test]
fn ts_whisper_runtime_refuses_the_tier_the_running_server_has_loaded_allows_it_after_stop() {
    let spawned = Cell::new(false);
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-base.en.bin"]),
        spawn: Box::new(|_, _| {
            spawned.set(true);
            Ok(proc_noop(1))
        }),
        health: Box::new(|_| spawned.get()),
        remove_model: Some(Box::new(|_| true)),
        ..deps()
    };
    let r = rt();
    assert!(r.start_whisper(&d, opts(Some(WhisperTier::Base), None)).ok);
    let blocked = r.remove_whisper_model(&d, WhisperTier::Base);
    assert!(!blocked.ok);
    assert!(blocked.reason.as_deref().unwrap_or("").contains("stop"));
    assert_eq!(
        r.remove_whisper_model(&d, WhisperTier::Tiny),
        WhisperActionResult {
            ok: true,
            reason: None,
            tier: Some(WhisperTier::Tiny)
        }
    );
    r.stop_whisper(None);
    assert!(r.remove_whisper_model(&d, WhisperTier::Base).ok);
}

#[test]
fn ts_whisper_runtime_reports_a_filesystem_failure_instead_of_pretending() {
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-tiny.en.bin"]),
        remove_model: Some(Box::new(|_| false)),
        ..deps()
    };
    let r = rt().remove_whisper_model(&d, WhisperTier::Tiny);
    assert!(!r.ok);
    assert!(
        r.reason
            .as_deref()
            .unwrap_or("")
            .contains("ggml-tiny.en.bin")
    );
}

#[test]
fn ts_whisper_runtime_reports_removal_as_unavailable_when_the_build_has_no_remover_fail_closed_not_silent()
 {
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-tiny.en.bin"]),
        ..deps()
    };
    let r = rt().remove_whisper_model(&d, WhisperTier::Tiny);
    assert!(!r.ok);
}

// describe("startWhisper")

#[test]
fn ts_whisper_runtime_downloads_a_missing_model_spawns_health_checks_wires_stt_and_reports_running()
{
    let events = Arc::new(Mutex::new(Vec::<String>::new()));
    let stt_url = RefCell::new(String::new());
    let (ev_dl, ev_sp, ev_h) = (
        Arc::clone(&events),
        Arc::clone(&events),
        Arc::clone(&events),
    );
    let d = WhisperRuntimeDeps {
        list_models: models(&[]),
        download: Box::new(move |_, _, _| {
            ev_dl.lock().unwrap().push("download".into());
            DownloadResult::Ok {
                path: "/models/m.bin".into(),
                bytes: 1,
            }
        }),
        spawn: Box::new(move |_, _| {
            ev_sp.lock().unwrap().push("spawn".into());
            let ev_k = Arc::clone(&ev_sp);
            Ok(WhisperProc {
                pid: 1,
                kill: Box::new(move || ev_k.lock().unwrap().push("kill".into())),
                failure: None,
            })
        }),
        health: Box::new(move |_| ev_h.lock().unwrap().iter().any(|e| e == "spawn")),
        set_stt_url: Box::new(|u| *stt_url.borrow_mut() = u.to_string()),
        ..deps()
    };
    let r = rt();
    let res = r.start_whisper(&d, opts(Some(WhisperTier::Base), Some(9123)));
    assert!(res.ok);
    assert_eq!(
        *events.lock().unwrap(),
        vec!["download".to_string(), "spawn".to_string()]
    );
    assert_eq!(*stt_url.borrow(), "http://127.0.0.1:9123");
    assert!(r.whisper_status(&d).running);
    assert_eq!(
        r.whisper_status(&d).serve_url.as_deref(),
        Some("http://127.0.0.1:9123")
    );
}

#[test]
fn ts_whisper_runtime_skips_the_download_when_the_model_is_already_present() {
    let downloaded = Cell::new(false);
    let spawned = Cell::new(false);
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-base.en.bin"]),
        download: Box::new(|_, _, _| {
            downloaded.set(true);
            DownloadResult::Ok {
                path: "x".into(),
                bytes: 1,
            }
        }),
        spawn: Box::new(|_, _| {
            spawned.set(true);
            Ok(proc_noop(1))
        }),
        health: Box::new(|_| spawned.get()),
        ..deps()
    };
    let r = rt().start_whisper(&d, opts(Some(WhisperTier::Base), None));
    assert!(r.ok);
    assert!(!downloaded.get());
    assert!(spawned.get());
}

#[test]
fn ts_whisper_runtime_reclaims_a_squatted_port_before_spawning_reap_works_fresh_server_accurate_tier()
 {
    let events = RefCell::new(Vec::<String>::new());
    let squatter = Cell::new(true);
    let spawned = Cell::new(false);
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-base.en.bin"]),
        reap_port: Some(Box::new(|port| {
            events.borrow_mut().push(format!("reap:{port}"));
            squatter.set(false);
        })),
        spawn: Box::new(|_, _| {
            events.borrow_mut().push("spawn".into());
            spawned.set(true);
            Ok(proc_noop(2))
        }),
        health: Box::new(|_| squatter.get() || spawned.get()),
        ..deps()
    };
    let r = rt();
    let res = r.start_whisper(&d, opts(Some(WhisperTier::Base), Some(9123)));
    assert!(res.ok);
    assert_eq!(
        *events.borrow(),
        vec!["reap:9123".to_string(), "spawn".to_string()]
    );
    assert_eq!(r.whisper_status(&d).active_tier, Some(WhisperTier::Base));
}

#[test]
fn ts_whisper_runtime_adopts_an_unkillable_squatter_instead_of_double_spawning_no_reaper_available()
{
    let spawned = Cell::new(false);
    let stt_url = RefCell::new(String::new());
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-base.en.bin"]),
        spawn: Box::new(|_, _| {
            spawned.set(true);
            Ok(proc_noop(3))
        }),
        set_stt_url: Box::new(|u| *stt_url.borrow_mut() = u.to_string()),
        ..deps()
    };
    let r = rt();
    let res = r.start_whisper(&d, opts(Some(WhisperTier::Base), Some(9123)));
    assert!(res.ok);
    assert!(res.reason.as_deref().unwrap_or("").contains("adopted"));
    assert!(!spawned.get());
    assert_eq!(*stt_url.borrow(), "http://127.0.0.1:9123");
    let s = r.whisper_status(&d);
    assert!(s.running);
    assert_eq!(s.active_tier, None);
}

#[test]
fn ts_whisper_runtime_stop_reaps_an_adopted_server_s_port_no_pid_handle_to_kill() {
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-base.en.bin"]),
        ..deps()
    };
    let r = rt();
    r.start_whisper(&d, opts(Some(WhisperTier::Base), Some(9126)));
    let reaped = RefCell::new(Vec::<u16>::new());
    let stop_deps = WhisperRuntimeDeps {
        reap_port: Some(Box::new(|p| reaped.borrow_mut().push(p))),
        ..deps()
    };
    r.stop_whisper(Some(&stop_deps));
    assert_eq!(*reaped.borrow(), vec![9126]);
    assert!(!r.whisper_status(&d).running);
}

#[test]
fn ts_whisper_runtime_fails_fast_with_a_hint_when_no_binary_is_available_no_spawn() {
    let spawned = Cell::new(false);
    let d = WhisperRuntimeDeps {
        resolve_bin: Box::new(|| None),
        spawn: Box::new(|_, _| {
            spawned.set(true);
            Ok(proc_noop(0))
        }),
        ..deps()
    };
    let r = rt().start_whisper(&d, StartOptions::default());
    assert!(!r.ok);
    assert!(!spawned.get());
    let reason = r.reason.unwrap_or_default();
    assert!(reason.contains("LUCID_WHISPER_BIN") || reason.contains("bundle"));
}

#[test]
fn ts_whisper_runtime_refuses_on_an_incapable_machine() {
    let r = rt().start_whisper(
        &WhisperRuntimeDeps {
            specs: Box::new(|| ram(1.0)),
            ..deps()
        },
        StartOptions::default(),
    );
    assert!(!r.ok);
}

#[test]
fn ts_whisper_runtime_stops_fails_when_the_server_never_becomes_healthy() {
    let killed = Arc::new(AtomicBool::new(false));
    let k = Arc::clone(&killed);
    let d = WhisperRuntimeDeps {
        health: Box::new(|_| false),
        list_models: models(&["ggml-base.en.bin"]),
        spawn: Box::new(move |_, _| {
            let k = Arc::clone(&k);
            Ok(WhisperProc {
                pid: 9,
                kill: Box::new(move || k.store(true, Ordering::SeqCst)),
                failure: None,
            })
        }),
        ..deps()
    };
    let r = rt().start_whisper(&d, opts(Some(WhisperTier::Base), None));
    assert!(!r.ok);
    assert!(killed.load(Ordering::SeqCst));
}

// describe("installWhisper")

#[test]
fn ts_whisper_runtime_downloads_the_tiny_default_when_no_tier_is_picked() {
    let dl = Cell::new(false);
    let d = WhisperRuntimeDeps {
        download: Box::new(|_, _, _| {
            dl.set(true);
            DownloadResult::Ok {
                path: "x".into(),
                bytes: 1,
            }
        }),
        ..deps()
    };
    let r = rt().install_whisper(&d, None, &mut |_| {});
    assert!(r.ok);
    assert_eq!(r.tier, Some(WhisperTier::Tiny));
    assert!(dl.get());
}

#[test]
fn ts_whisper_runtime_is_a_no_op_when_already_installed() {
    let dl = Cell::new(false);
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-small.en.bin"]),
        download: Box::new(|_, _, _| {
            dl.set(true);
            DownloadResult::Ok {
                path: "x".into(),
                bytes: 1,
            }
        }),
        ..deps()
    };
    let r = rt().install_whisper(&d, Some(WhisperTier::Small), &mut |_| {});
    assert!(r.ok);
    assert!(!dl.get());
}

// describe("whisperInstallState (download progress)")

#[test]
fn ts_whisper_runtime_tracks_downloading_starting_done_through_a_successful_start() {
    let r = rt();
    let seen = RefCell::new(Vec::<(WhisperInstallPhase, f64)>::new());
    let up = Cell::new(false);
    let d = WhisperRuntimeDeps {
        list_models: models(&[]),
        download: Box::new(|_, _, on_p| {
            on_p(0.25);
            let s = r.whisper_install_state();
            seen.borrow_mut().push((s.phase, s.fraction));
            on_p(0.75);
            let s = r.whisper_install_state();
            seen.borrow_mut().push((s.phase, s.fraction));
            DownloadResult::Ok {
                path: "x".into(),
                bytes: 1,
            }
        }),
        spawn: Box::new(|_, _| {
            up.set(true);
            Ok(proc_noop(1))
        }),
        health: Box::new(|_| up.get()),
        ..deps()
    };
    let res = r.start_whisper(&d, opts(Some(WhisperTier::Base), Some(9124)));
    assert!(res.ok);
    let phases: Vec<WhisperInstallPhase> = seen.borrow().iter().map(|s| s.0).collect();
    assert_eq!(
        phases,
        vec![
            WhisperInstallPhase::Downloading,
            WhisperInstallPhase::Downloading
        ]
    );
    let fractions: Vec<f64> = seen.borrow().iter().map(|s| s.1).collect();
    assert_eq!(fractions, vec![0.25, 0.75]);
    let end = r.whisper_install_state();
    assert!(!end.active);
    assert_eq!(end.phase, WhisperInstallPhase::Done);
    assert_eq!(end.fraction, 1.0);
    assert_eq!(
        r.whisper_status(&d).install.phase,
        WhisperInstallPhase::Done
    );
}

#[test]
fn ts_whisper_runtime_marks_phase_error_active_false_with_the_reason_when_the_download_fails() {
    let d = WhisperRuntimeDeps {
        list_models: models(&[]),
        download: Box::new(|_, _, _| DownloadResult::Err {
            reason: "network down".into(),
        }),
        ..deps()
    };
    let r = rt();
    let res = r.start_whisper(&d, opts(Some(WhisperTier::Base), None));
    assert!(!res.ok);
    let st = r.whisper_install_state();
    assert!(!st.active);
    assert_eq!(st.phase, WhisperInstallPhase::Error);
    assert_eq!(st.reason.as_deref(), Some("network down"));
}

#[test]
fn ts_whisper_runtime_goes_straight_to_starting_no_download_when_the_model_is_already_present() {
    let r = rt();
    let phases = RefCell::new(Vec::<WhisperInstallPhase>::new());
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-base.en.bin"]),
        spawn: Box::new(|_, _| {
            phases.borrow_mut().push(r.whisper_install_state().phase);
            Ok(proc_noop(1))
        }),
        health: Box::new(|_| !phases.borrow().is_empty()),
        ..deps()
    };
    r.start_whisper(&d, opts(Some(WhisperTier::Base), Some(9125)));
    assert_eq!(*phases.borrow(), vec![WhisperInstallPhase::Starting]);
    assert_eq!(r.whisper_install_state().phase, WhisperInstallPhase::Done);
}

#[test]
fn ts_whisper_runtime_install_whisper_alone_reports_downloading_and_still_fires_the_caller_s_on_progress()
 {
    let mut fr = Vec::<f64>::new();
    let d = WhisperRuntimeDeps {
        list_models: models(&[]),
        download: Box::new(|_, _, on_p| {
            on_p(0.5);
            DownloadResult::Ok {
                path: "x".into(),
                bytes: 1,
            }
        }),
        ..deps()
    };
    let r = rt();
    let res = r.install_whisper(&d, Some(WhisperTier::Base), &mut |f| fr.push(f));
    assert!(res.ok);
    assert_eq!(fr, vec![0.5]);
    assert_eq!(r.whisper_install_state().phase, WhisperInstallPhase::Done);
}

// describe("shouldAutostartWhisper (installed-app autostart gate)")

#[expect(
    clippy::needless_pass_by_value,
    reason = "callers build the deps inline; the TS helper takes them by value"
)]
fn view(d: WhisperRuntimeDeps<'_>) -> WhisperStatusView {
    rt().whisper_status(&d)
}

#[test]
fn ts_whisper_runtime_status_exposes_the_tiny_default_tier_for_the_picker() {
    assert_eq!(view(deps()).default_tier, WhisperTier::Tiny);
}

#[test]
fn ts_whisper_runtime_autostarts_when_a_binary_resolves_whisper_stt_no_custom_url_capable() {
    assert!(should_autostart_whisper(&view(deps()), &whisper_voice("")));
}

#[test]
fn ts_whisper_runtime_never_races_a_non_whisper_stt_engine() {
    let voice = AutostartVoice {
        stt_provider: "elevenlabs".into(),
        stt_url: String::new(),
    };
    assert!(!should_autostart_whisper(&view(deps()), &voice));
}

#[test]
fn ts_whisper_runtime_loopback_stt_urls_stay_managed_a_remote_url_is_the_user_s_own_server_no_clobber()
 {
    assert!(should_autostart_whisper(
        &view(deps()),
        &whisper_voice("http://127.0.0.1:9111")
    ));
    assert!(should_autostart_whisper(
        &view(deps()),
        &whisper_voice("http://localhost:9000")
    ));
    assert!(!should_autostart_whisper(
        &view(deps()),
        &whisper_voice("http://stt.example.com:9000")
    ));
}

#[test]
fn ts_whisper_runtime_requires_a_resolved_binary_and_capable_hardware_a_fresh_dev_checkout_stays_quiet()
 {
    let voice = whisper_voice("");
    assert!(!should_autostart_whisper(
        &view(WhisperRuntimeDeps {
            resolve_bin: Box::new(|| None),
            ..deps()
        }),
        &voice
    ));
    assert!(!should_autostart_whisper(
        &view(WhisperRuntimeDeps {
            specs: Box::new(|| ram(1.0)),
            ..deps()
        }),
        &voice
    ));
}

#[test]
fn ts_whisper_runtime_skips_when_the_managed_server_already_runs() {
    let up = Arc::new(AtomicBool::new(false));
    let (u_sp, u_h) = (Arc::clone(&up), up);
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-tiny.en.bin"]),
        spawn: Box::new(move |_, _| {
            u_sp.store(true, Ordering::SeqCst);
            let u_k = Arc::clone(&u_sp);
            Ok(WhisperProc {
                pid: 1,
                kill: Box::new(move || u_k.store(false, Ordering::SeqCst)),
                failure: None,
            })
        }),
        health: Box::new(move |_| u_h.load(Ordering::SeqCst)),
        ..deps()
    };
    let r = rt();
    let res = r.start_whisper(&d, opts(None, Some(9126)));
    assert!(res.ok);
    assert_eq!(res.tier, Some(WhisperTier::Tiny));
    assert!(!should_autostart_whisper(
        &r.whisper_status(&d),
        &whisper_voice("")
    ));
}

// Characterization: observable behavior with no TS test.

#[test]
fn char_whisper_runtime_idle_status_has_default_port_no_serve_url_and_idle_install() {
    let s = WhisperRuntime::new(9200).whisper_status(&deps());
    assert_eq!(s.port, 9200);
    assert_eq!(s.serve_url, None);
    assert_eq!(s.active_tier, None);
    assert_eq!(s.bin_hint, "whisper-server (path)");
    assert!(!s.install.active);
    assert_eq!(s.install.phase, WhisperInstallPhase::Idle);
    assert_eq!(s.install.fraction, 0.0);
    assert_eq!(s.install.tier, None);
    assert_eq!(s.tiers.len(), 5);
}

#[test]
fn char_whisper_runtime_missing_binary_hint_is_the_exact_bin_hint() {
    let s = rt().whisper_status(&WhisperRuntimeDeps {
        resolve_bin: Box::new(|| None),
        ..deps()
    });
    assert_eq!(s.bin_hint, BIN_HINT);
    let r = rt().start_whisper(
        &WhisperRuntimeDeps {
            resolve_bin: Box::new(|| None),
            ..deps()
        },
        StartOptions::default(),
    );
    assert_eq!(r.reason.as_deref(), Some(BIN_HINT));
}

#[test]
fn char_whisper_runtime_summary_unchanged_when_recommendation_already_offered() {
    let s = rt().whisper_status(&deps());
    assert_eq!(s.summary, whisper_capability(&mac8()).summary);
}

#[test]
fn char_whisper_runtime_status_clears_a_failed_proc_and_reports_error() {
    let failed = Arc::new(AtomicBool::new(false));
    let f = Arc::clone(&failed);
    // Healthy after spawn, then the process dies: the next status read notices.
    let up = Arc::new(AtomicBool::new(false));
    let (u_sp, u_h) = (Arc::clone(&up), up);
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-base.en.bin"]),
        spawn: Box::new(move |_, _| {
            u_sp.store(true, Ordering::SeqCst);
            let f = Arc::clone(&f);
            Ok(WhisperProc {
                pid: 5,
                kill: Box::new(|| {}),
                failure: Some(Box::new(move || {
                    if f.load(Ordering::SeqCst) {
                        Some("whisper-server exited (1)".into())
                    } else {
                        None
                    }
                })),
            })
        }),
        health: Box::new(move |_| u_h.load(Ordering::SeqCst)),
        ..deps()
    };
    let r = rt();
    assert!(
        r.start_whisper(&d, opts(Some(WhisperTier::Base), Some(9130)))
            .ok
    );
    failed.store(true, Ordering::SeqCst);
    let s = r.whisper_status(&d);
    assert!(!s.running);
    assert_eq!(s.active_tier, None);
    assert_eq!(s.port, 9130);
    assert_eq!(s.serve_url, None);
    assert!(!s.install.active);
    assert_eq!(s.install.phase, WhisperInstallPhase::Error);
    assert_eq!(
        s.install.reason.as_deref(),
        Some("whisper-server exited (1)")
    );
}

#[test]
fn char_whisper_runtime_spawn_error_is_reported_with_prefix() {
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-base.en.bin"]),
        health: Box::new(|_| false),
        spawn: Box::new(|_, _| Err("ENOENT".into())),
        ..deps()
    };
    let r = rt();
    let res = r.start_whisper(&d, opts(Some(WhisperTier::Base), None));
    assert!(!res.ok);
    assert_eq!(
        res.reason.as_deref(),
        Some("Could not start whisper-server: ENOENT")
    );
    let st = r.whisper_install_state();
    assert_eq!(st.phase, WhisperInstallPhase::Error);
    assert!(!st.active);
    assert!(!r.whisper_status(&d).running);
}

#[test]
fn char_whisper_runtime_failure_during_health_poll_stops_and_reports_it() {
    let killed = Arc::new(AtomicBool::new(false));
    let k = Arc::clone(&killed);
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-base.en.bin"]),
        health: Box::new(|_| false),
        spawn: Box::new(move |_, _| {
            let k = Arc::clone(&k);
            Ok(WhisperProc {
                pid: 6,
                kill: Box::new(move || k.store(true, Ordering::SeqCst)),
                failure: Some(Box::new(|| {
                    Some("Could not start whisper-server: spawn EACCES".into())
                })),
            })
        }),
        ..deps()
    };
    let r = rt();
    let res = r.start_whisper(&d, opts(Some(WhisperTier::Base), None));
    assert_eq!(
        res,
        WhisperActionResult {
            ok: false,
            reason: Some("Could not start whisper-server: spawn EACCES".into()),
            tier: None
        }
    );
    assert!(killed.load(Ordering::SeqCst));
    assert_eq!(r.whisper_install_state().phase, WhisperInstallPhase::Error);
}

#[test]
fn char_whisper_runtime_unhealthy_timeout_reason_and_probe_count() {
    let probes = Cell::new(0u32);
    let sleeps = RefCell::new(Vec::<u64>::new());
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-base.en.bin"]),
        health: Box::new(|_| {
            probes.set(probes.get() + 1);
            false
        }),
        sleep: Box::new(|ms| sleeps.borrow_mut().push(ms)),
        ..deps()
    };
    let r = rt();
    let res = r.start_whisper(&d, opts(Some(WhisperTier::Base), None));
    assert_eq!(
        res.reason.as_deref(),
        Some("the whisper server did not become healthy in time")
    );
    // One pre-spawn squat probe plus 60 polls.
    assert_eq!(probes.get(), 61);
    let s = sleeps.borrow();
    assert_eq!(s.len(), 61);
    assert_eq!(s[0], 300);
    assert!(s[1..].iter().all(|&ms| ms == 500));
    assert_eq!(
        r.whisper_install_state().reason.as_deref(),
        Some("the whisper server did not become healthy in time")
    );
}

#[test]
fn char_whisper_runtime_start_passes_server_args_and_bin_path_to_spawn() {
    let call = RefCell::new(None::<(String, Vec<String>)>);
    let up = Cell::new(false);
    let d = WhisperRuntimeDeps {
        model_dir: "/models/".into(),
        list_models: models(&["ggml-base.en.bin"]),
        spawn: Box::new(|bin, args| {
            *call.borrow_mut() = Some((bin.to_string(), args.to_vec()));
            up.set(true);
            Ok(proc_noop(7))
        }),
        health: Box::new(|_| up.get()),
        ..deps()
    };
    assert!(
        rt().start_whisper(&d, opts(Some(WhisperTier::Base), Some(9140)))
            .ok
    );
    let (bin, args) = call.borrow().clone().expect("spawned");
    assert_eq!(bin, "/bin/whisper-server");
    assert_eq!(
        args,
        vec![
            "-m",
            "/models/ggml-base.en.bin",
            "--host",
            "127.0.0.1",
            "--port",
            "9140"
        ]
    );
}

#[test]
fn char_whisper_runtime_install_dest_strips_one_trailing_slash_only() {
    let dest = RefCell::new(String::new());
    let d = WhisperRuntimeDeps {
        model_dir: "/models//".into(),
        download: Box::new(|_, p, _| {
            *dest.borrow_mut() = p.to_string();
            DownloadResult::Ok {
                path: p.into(),
                bytes: 1,
            }
        }),
        ..deps()
    };
    assert!(rt().install_whisper(&d, None, &mut |_| {}).ok);
    assert_eq!(*dest.borrow(), "/models//ggml-tiny.en.bin");
}

#[test]
fn char_whisper_runtime_start_forwards_download_progress_to_on_progress() {
    let mut fr = Vec::<f64>::new();
    let up = Cell::new(false);
    let d = WhisperRuntimeDeps {
        list_models: models(&[]),
        download: Box::new(|_, _, on_p| {
            on_p(0.1);
            on_p(0.9);
            DownloadResult::Ok {
                path: "x".into(),
                bytes: 1,
            }
        }),
        spawn: Box::new(|_, _| {
            up.set(true);
            Ok(proc_noop(1))
        }),
        health: Box::new(|_| up.get()),
        ..deps()
    };
    let res = rt().start_whisper(
        &d,
        StartOptions {
            tier: Some(WhisperTier::Base),
            port: Some(9141),
            on_progress: Some(&mut |f| fr.push(f)),
        },
    );
    assert!(res.ok);
    assert_eq!(fr, vec![0.1, 0.9]);
}

#[test]
fn char_whisper_runtime_install_failures_report_reason_and_error_phase() {
    let r = rt();
    let d = WhisperRuntimeDeps {
        download: Box::new(|_, _, _| DownloadResult::Err {
            reason: "HTTP 503".into(),
        }),
        ..deps()
    };
    let res = r.install_whisper(&d, Some(WhisperTier::Base), &mut |_| {});
    assert_eq!(
        res,
        WhisperActionResult {
            ok: false,
            reason: Some("HTTP 503".into()),
            tier: None
        }
    );
    let st = r.whisper_install_state();
    assert_eq!(
        (st.active, st.phase, st.tier),
        (false, WhisperInstallPhase::Error, Some(WhisperTier::Base))
    );
    assert_eq!(st.reason.as_deref(), Some("HTTP 503"));

    let blocked = rt().install_whisper(
        &WhisperRuntimeDeps {
            specs: Box::new(|| ram(1.0)),
            ..deps()
        },
        None,
        &mut |_| {},
    );
    assert!(!blocked.ok);
    assert!(
        blocked
            .reason
            .unwrap_or_default()
            .contains("can't run on-device Whisper")
    );
}

#[test]
fn char_whisper_runtime_unoffered_tier_cannot_be_installed_or_started() {
    let r = rt().install_whisper(&deps(), Some(WhisperTier::Medium), &mut |_| {});
    assert!(!r.ok);
    assert!(r.reason.unwrap_or_default().contains("no longer offered"));
    let s = rt().start_whisper(&deps(), opts(Some(WhisperTier::LargeTurbo), None));
    assert!(!s.ok);
    assert!(s.reason.unwrap_or_default().contains("no longer offered"));
}

#[test]
fn char_whisper_runtime_restart_kills_the_previous_proc() {
    let kills = Arc::new(Mutex::new(Vec::<u32>::new()));
    let up = Arc::new(AtomicBool::new(false));
    let (u_sp, u_h, u_k) = (Arc::clone(&up), up, Arc::clone(&kills));
    let pid = Arc::new(Mutex::new(0u32));
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-base.en.bin", "ggml-tiny.en.bin"]),
        spawn: Box::new(move |_, _| {
            u_sp.store(true, Ordering::SeqCst);
            let mut p = pid.lock().unwrap();
            *p += 1;
            let mine = *p;
            let (k, u) = (Arc::clone(&u_k), Arc::clone(&u_sp));
            Ok(WhisperProc {
                pid: mine,
                kill: Box::new(move || {
                    k.lock().unwrap().push(mine);
                    u.store(false, Ordering::SeqCst);
                }),
                failure: None,
            })
        }),
        health: Box::new(move |_| u_h.load(Ordering::SeqCst)),
        ..deps()
    };
    let r = rt();
    assert!(
        r.start_whisper(&d, opts(Some(WhisperTier::Base), Some(9150)))
            .ok
    );
    let second = r.start_whisper(&d, opts(Some(WhisperTier::Tiny), Some(9150)));
    assert!(second.ok);
    assert_eq!(second.tier, Some(WhisperTier::Tiny));
    assert_eq!(*kills.lock().unwrap(), vec![1]);
    assert_eq!(r.whisper_status(&d).active_tier, Some(WhisperTier::Tiny));
}

#[test]
fn char_whisper_runtime_stop_without_reaper_forgets_an_adopted_server() {
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-base.en.bin"]),
        ..deps()
    };
    let r = rt();
    assert!(
        r.start_whisper(&d, opts(Some(WhisperTier::Base), Some(9160)))
            .ok
    );
    assert!(r.whisper_status(&d).running);
    assert_eq!(
        r.stop_whisper(None),
        WhisperActionResult {
            ok: true,
            reason: None,
            tier: None
        }
    );
    // TS quirk kept: the squatter is still alive, but the runtime no longer reports it.
    let s = r.whisper_status(&d);
    assert!(!s.running);
    assert_eq!(s.port, 9160);
}

#[test]
fn char_whisper_runtime_adopted_server_allows_removing_any_tier() {
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-base.en.bin"]),
        remove_model: Some(Box::new(|_| true)),
        ..deps()
    };
    let r = rt();
    assert!(
        r.start_whisper(&d, opts(Some(WhisperTier::Base), Some(9161)))
            .ok
    );
    assert_eq!(
        r.remove_whisper_model(&d, WhisperTier::Base),
        WhisperActionResult {
            ok: true,
            reason: None,
            tier: Some(WhisperTier::Base)
        }
    );
}

#[test]
fn char_whisper_runtime_remove_reason_strings() {
    let r = rt().remove_whisper_model(
        &WhisperRuntimeDeps {
            list_models: models(&["ggml-tiny.en.bin"]),
            ..deps()
        },
        WhisperTier::Tiny,
    );
    assert_eq!(
        r.reason.as_deref(),
        Some("model removal is unavailable in this build")
    );
    let r = rt().remove_whisper_model(
        &WhisperRuntimeDeps {
            list_models: models(&["ggml-tiny.en.bin"]),
            remove_model: Some(Box::new(|_| false)),
            ..deps()
        },
        WhisperTier::Tiny,
    );
    assert_eq!(
        r.reason.as_deref(),
        Some("couldn't delete ggml-tiny.en.bin from /models")
    );
}

#[test]
fn char_whisper_runtime_running_tier_refusal_reason_names_the_tier() {
    let spawned = Cell::new(false);
    let d = WhisperRuntimeDeps {
        list_models: models(&["ggml-small.en.bin"]),
        spawn: Box::new(|_, _| {
            spawned.set(true);
            Ok(proc_noop(1))
        }),
        health: Box::new(|_| spawned.get()),
        remove_model: Some(Box::new(|_| true)),
        ..deps()
    };
    let r = rt();
    assert!(r.start_whisper(&d, opts(Some(WhisperTier::Small), None)).ok);
    assert_eq!(
        r.remove_whisper_model(&d, WhisperTier::Small)
            .reason
            .as_deref(),
        Some("The small model is loaded by the running server - stop it first.")
    );
}

#[test]
fn char_whisper_runtime_autostart_gate_edges() {
    let base = view(deps());
    // Unparseable url: treated as unset and managed locally.
    assert!(should_autostart_whisper(&base, &whisper_voice("not a url")));
    assert!(should_autostart_whisper(
        &base,
        &whisper_voice("http://[::1]:9111")
    ));
    let mut busy = base.clone();
    busy.install.active = true;
    assert!(!should_autostart_whisper(&busy, &whisper_voice("")));
    let mut running = base.clone();
    running.running = true;
    assert!(!should_autostart_whisper(&running, &whisper_voice("")));
    assert!(!should_autostart_whisper(
        &base,
        &AutostartVoice {
            stt_provider: "Whisper".into(),
            stt_url: String::new()
        }
    ));
}

#[test]
fn char_whisper_runtime_default_port_from_env_follows_js_number() {
    assert_eq!(default_port_from_env(None), 9111);
    assert_eq!(default_port_from_env(Some("")), 9111);
    assert_eq!(default_port_from_env(Some("9200")), 9200);
    assert_eq!(default_port_from_env(Some(" 9300 ")), 9300);
    assert_eq!(default_port_from_env(Some("0")), 9111);
    assert_eq!(default_port_from_env(Some("-1")), 9111);
    assert_eq!(default_port_from_env(Some("abc")), 9111);
    assert_eq!(default_port_from_env(Some("0x2399")), 9113);
    assert_eq!(default_port_from_env(Some("1e3")), 1000);
    assert_eq!(default_port_from_env(Some("9111.5")), 9111);
    assert_eq!(default_port_from_env(Some("70000")), 9111);
}

#[test]
fn char_whisper_runtime_model_files_lists_the_catalog_in_tier_order() {
    assert_eq!(
        whisper_model_files(),
        vec![
            "ggml-tiny.en.bin",
            "ggml-base.en.bin",
            "ggml-small.en.bin",
            "ggml-medium.en.bin",
            "ggml-large-v3-turbo.bin"
        ]
    );
}
