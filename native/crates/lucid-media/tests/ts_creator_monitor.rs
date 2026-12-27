// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from `desktop/creator_monitor.test.ts`.
use std::fmt::Write as _;
use std::io;

use lucid_base::system_profile::{CpuInfo, ProfileIo};
use lucid_media::creator_monitor::*;
use serde_json::json;

fn cpu(idle: f64, user: f64) -> CpuInfo {
    CpuInfo {
        model: "Test CPU".to_string(),
        speed: 3600,
        times: [
            ("idle", idle),
            ("user", user),
            ("nice", 0.0),
            ("sys", 0.0),
            ("irq", 0.0),
        ]
        .map(|(k, v)| (k.to_string(), v))
        .to_vec(),
    }
}

struct FakeProfile {
    readings: Vec<io::Result<Vec<CpuInfo>>>,
    total: u64,
    free: u64,
}

impl ProfileIo for FakeProfile {
    fn cpus(&mut self) -> io::Result<Vec<CpuInfo>> {
        self.readings.remove(0)
    }
    fn totalmem(&mut self) -> u64 {
        self.total
    }
    fn freemem(&mut self) -> u64 {
        self.free
    }
    fn sleep(&mut self, _ms: u64) {}
}

fn no_gpu() -> GpuTelemetry {
    GpuTelemetry {
        available: false,
        source: GpuSource::None,
        devices: vec![],
        note: "none".to_string(),
    }
}

fn device(index: f64, busy: f64, total: f64, used: f64, pct: f64) -> GpuDeviceTelemetry {
    GpuDeviceTelemetry {
        index,
        name: "GB10".to_string(),
        vendor: GpuVendor::Nvidia,
        busy_pct: Some(busy),
        mem_total_mb: Some(total),
        mem_used_mb: Some(used),
        mem_pct: Some(pct),
        temp_c: None,
        power_w: None,
        power_cap_w: None,
    }
}

fn gpu(total: f64) -> GpuTelemetry {
    GpuTelemetry {
        available: true,
        source: GpuSource::NvidiaSmi,
        devices: vec![device(0.0, 5.0, total, 0.0, 0.0)],
        note: String::new(),
    }
}

fn sample(at: f64, cpu: Option<f64>, mem: f64, gpu: f64, vram: f64) -> CreatorSample {
    CreatorSample {
        at,
        cpu_pct: cpu,
        mem_pct: Some(mem),
        gpu_pct: Some(gpu),
        vram_pct: Some(vram),
    }
}

fn run(history: impl IntoIterator<Item = CreatorSample>) -> Vec<CreatorSample> {
    history.into_iter().fold(Vec::new(), |h, s| {
        push_creator_sample(h, s, CREATOR_SUSTAIN_MS)
    })
}

fn admit(history: &[CreatorSample], need: &CreatorJobNeed, gpu: &GpuTelemetry) -> CreatorAdmission {
    creator_admission(history, need, gpu, CREATOR_PRESSURE_PCT, CREATOR_SUSTAIN_MS)
}

fn need(label: &str) -> CreatorJobNeed {
    CreatorJobNeed {
        label: label.to_string(),
        gpu: false,
        vram_mb: None,
    }
}

#[test]
fn ts_creator_monitor_each_core_gets_its_own_busy_so_one_pegged_core_is_visible() {
    let a = [cpu(100.0, 0.0), cpu(100.0, 0.0)];
    let b = [cpu(100.0, 100.0), cpu(200.0, 0.0)];
    assert_eq!(
        per_core_busy(&a, &b),
        [
            CoreReading {
                id: 0,
                busy_pct: Some(100.0)
            },
            CoreReading {
                id: 1,
                busy_pct: Some(0.0)
            }
        ]
    );
}

#[test]
fn ts_creator_monitor_a_regressed_or_empty_window_is_null_per_core_never_zero() {
    assert_eq!(
        per_core_busy(&[cpu(100.0, 100.0)], &[cpu(100.0, 0.0)])[0].busy_pct,
        None
    );
    assert_eq!(per_core_busy(&[], &[cpu(1.0, 1.0)]), []);
}

#[test]
fn ts_creator_monitor_sample_creator_cpu_reports_aggregate_per_core_and_memory_percent() {
    let mut io = FakeProfile {
        readings: vec![
            Ok(vec![cpu(100.0, 0.0), cpu(100.0, 0.0)]),
            Ok(vec![cpu(150.0, 50.0), cpu(100.0, 100.0)]),
        ],
        total: 16 * 1024 * 1024 * 1024,
        free: 4 * 1024 * 1024 * 1024,
    };
    let (c, m) = sample_creator_cpu(&mut io, 0);
    let c = c.expect("cpu");
    assert_eq!(c.cores, 2.0);
    assert_eq!(c.busy_pct, Some(75.0));
    assert_eq!(
        c.per_core.iter().map(|p| p.busy_pct).collect::<Vec<_>>(),
        [Some(50.0), Some(100.0)]
    );
    assert_eq!(m.expect("mem").used_pct, Some(75.0));
}

#[test]
fn ts_creator_monitor_a_throwing_io_yields_nulls_never_a_crash_and_never_a_fake_reading() {
    let mut io = FakeProfile {
        readings: vec![Err(io::Error::other("no"))],
        total: 1,
        free: 1,
    };
    let (c, m) = sample_creator_cpu(&mut io, 0);
    assert!(c.is_none());
    assert!(m.is_none());
}

#[test]
fn ts_creator_monitor_the_argv_is_fixed_queries_no_shell_and_asks_for_unit_less_csv() {
    assert_eq!(NVIDIA_SMI_ARGS[0], "nvidia-smi");
    assert!(
        NVIDIA_SMI_ARGS
            .join(" ")
            .contains("--format=csv,noheader,nounits")
    );
    for a in NVIDIA_SMI_ARGS {
        assert!(!a.contains([';', '&', '|', '`', '$', '>', '<']), "{a}");
    }
}

#[test]
fn ts_creator_monitor_parses_two_devices_with_vram_percent_derived_from_used_over_total() {
    let out = parse_nvidia_smi(
        "0, NVIDIA GB10, 42, 131072, 65536, 61, 118.5, 250\n1, NVIDIA GB10, 0, 131072, 1024, 44, 30.0, 250",
    );
    assert_eq!(out.len(), 2);
    let d = &out[0];
    assert_eq!(
        (d.index, d.name.as_str(), d.vendor),
        (0.0, "NVIDIA GB10", GpuVendor::Nvidia)
    );
    assert_eq!(
        (d.busy_pct, d.mem_pct, d.temp_c, d.power_w, d.power_cap_w),
        (Some(42.0), Some(50.0), Some(61.0), Some(118.5), Some(250.0))
    );
    assert_eq!(out[1].mem_pct, Some(1.0));
}

#[test]
fn ts_creator_monitor_na_and_not_supported_stay_null_an_unreported_counter_is_not_zero() {
    let out = parse_nvidia_smi("0, Quadro P400, [N/A], 2048, 512, [N/A], Not Supported, [N/A]");
    assert_eq!(out[0].busy_pct, None);
    assert_eq!(out[0].temp_c, None);
    assert_eq!(out[0].power_w, None);
    assert_eq!(out[0].mem_pct, Some(25.0));
}

#[test]
fn ts_creator_monitor_torn_and_empty_lines_contribute_nothing() {
    assert_eq!(parse_nvidia_smi("\n \nbroken\n0, GPU\n"), []);
}

#[test]
fn ts_creator_monitor_a_missing_binary_is_honest_no_evidence_with_a_platform_hint() {
    let mut missing = |_: &[&str]| Err(io::Error::from(io::ErrorKind::NotFound));
    let g = sample_local_gpu(&mut missing, "win32");
    assert!(!g.available);
    assert_eq!(g.source, GpuSource::None);
    assert_eq!(g.devices, []);
    assert!(g.note.contains("nvidia-smi"));
    assert!(
        sample_local_gpu(&mut missing, "darwin")
            .note
            .contains("powermetrics")
    );
}

#[test]
fn ts_creator_monitor_a_successful_call_is_reported_as_measured() {
    let g = sample_local_gpu(
        &mut |_: &[&str]| Ok("0, NVIDIA GB10, 7, 131072, 1024, 40, 25, 250".to_string()),
        "linux",
    );
    assert!(g.available);
    assert_eq!(g.source, GpuSource::NvidiaSmi);
    assert_eq!(g.devices[0].busy_pct, Some(7.0));
}

fn target(url: &str, vault_ref: Option<&str>, id: &str) -> RemoteTargetDef {
    RemoteTargetDef {
        id: id.to_string(),
        label: "DGX Spark".to_string(),
        url: url.to_string(),
        kind: "dcgm-exporter".to_string(),
        vault_ref: vault_ref.map(str::to_string),
        enabled: true,
    }
}

#[test]
fn ts_creator_monitor_a_url_with_embedded_credentials_is_refused_the_vault_holds_values() {
    let bad = validate_remote_target(&target(
        "https://user:pass@dgx.internal:9400/metrics",
        None,
        "dgx",
    ));
    assert!(!bad.ok);
    assert!(
        bad.errors
            .join(" ")
            .contains("credentials must never be embedded")
    );
}

#[test]
fn ts_creator_monitor_a_vault_ref_must_look_like_a_name_and_a_good_target_validates() {
    let url = "https://dgx.internal:9400/metrics";
    assert!(!validate_remote_target(&target(url, Some("sk-abcdefghijklmnop"), "dgx")).ok);
    assert!(validate_remote_target(&target(url, Some("dgx_a_token"), "dgx-a")).ok);
}

#[test]
fn ts_creator_monitor_prometheus_text_parsing_keeps_labels_and_drops_nan_and_inf() {
    let m = parse_prometheus_text(
        "# HELP DCGM_FI_DEV_GPU_UTIL util\nDCGM_FI_DEV_GPU_UTIL{gpu=\"0\",modelName=\"NVIDIA GB10\"} 55\nDCGM_FI_DEV_GPU_UTIL{gpu=\"1\"} NaN\nOTHER_METRIC 3",
        &DCGM_FIELDS,
    );
    assert_eq!(m["DCGM_FI_DEV_GPU_UTIL"].len(), 1);
    assert_eq!(
        m["DCGM_FI_DEV_GPU_UTIL"][0].labels["modelName"],
        "NVIDIA GB10"
    );
    assert!(!m.contains_key("OTHER_METRIC"));
}

#[test]
fn ts_creator_monitor_a_dcgm_scrape_folds_into_devices_with_vram_total_used_plus_free() {
    let g = gpu_from_dcgm(
        "DCGM_FI_DEV_GPU_UTIL{gpu=\"0\",modelName=\"NVIDIA GB10\"} 61\nDCGM_FI_DEV_FB_USED{gpu=\"0\"} 40000\nDCGM_FI_DEV_FB_FREE{gpu=\"0\"} 60000\nDCGM_FI_DEV_GPU_TEMP{gpu=\"0\"} 58\nDCGM_FI_DEV_POWER_USAGE{gpu=\"0\"} 140.4",
    );
    assert!(g.available);
    assert_eq!(g.source, GpuSource::DcgmExporter);
    let d = &g.devices[0];
    assert_eq!((d.index, d.name.as_str()), (0.0, "NVIDIA GB10"));
    assert_eq!(
        (
            d.busy_pct,
            d.mem_total_mb,
            d.mem_used_mb,
            d.mem_pct,
            d.temp_c,
            d.power_w
        ),
        (
            Some(61.0),
            Some(100_000.0),
            Some(40000.0),
            Some(40.0),
            Some(58.0),
            Some(140.0)
        )
    );
}

#[test]
fn ts_creator_monitor_an_exporter_that_publishes_nothing_useful_is_unavailable_not_idle() {
    let g = gpu_from_dcgm("# nothing here\nOTHER 1");
    assert!(!g.available);
    assert!(g.note.contains("no DCGM GPU fields"));
}

#[test]
fn ts_creator_monitor_a_partial_agent_payload_keeps_what_it_has_and_nulls_the_rest() {
    let t = telemetry_from_agent_json(
        &json!({"cpu": {"busyPct": 12, "cores": 20}, "gpu": {"devices": [{"index": 0, "name": "GB10", "vendor": "nvidia", "busyPct": 90}]}}),
        "spark",
        "Spark A",
        1000.0,
    );
    let c = t.cpu.expect("cpu");
    assert_eq!((c.busy_pct, c.cores), (Some(12.0), 20.0));
    assert!(t.mem.is_none());
    let d = &t.gpu.devices[0];
    assert_eq!((d.busy_pct, d.mem_pct, d.temp_c), (Some(90.0), None, None));
    assert_eq!(t.kind, TargetKind::Remote);
}

#[test]
fn ts_creator_monitor_junk_in_the_agent_payload_never_becomes_a_number() {
    let t = telemetry_from_agent_json(
        &json!({"cpu": {"busyPct": "99"}, "gpu": {"devices": [{"busyPct": "80", "vendor": "acme"}]}}),
        "x",
        "X",
        5.0,
    );
    assert!(t.cpu.is_none());
    assert_eq!(t.gpu.devices[0].busy_pct, None);
    assert_eq!(t.gpu.devices[0].vendor, GpuVendor::Unknown);
}

#[test]
fn ts_creator_monitor_fresh_stale_and_blind_are_distinct() {
    assert_eq!(freshness_of(1000.0, 1500.0), Freshness::Fresh);
    assert_eq!(freshness_of(1000.0, 10_000.0), Freshness::Stale);
    assert_eq!(freshness_of(1000.0, 1000.0 + BLIND_MS), Freshness::Blind);
    assert_eq!(freshness_of(0.0, 1.0), Freshness::Blind);
}

#[test]
fn ts_creator_monitor_the_ring_is_bounded_and_a_backwards_clock_resets() {
    let h = run((0..400).map(|i| sample(f64::from(i) * 3000.0, Some(10.0), 10.0, 10.0, 10.0)));
    assert!(h.len() <= CREATOR_HISTORY_MAX);
    let reset = push_creator_sample(h, sample(0.0, Some(5.0), 5.0, 5.0, 5.0), CREATOR_SUSTAIN_MS);
    assert_eq!(reset.len(), 1);
}

#[test]
fn ts_creator_monitor_a_burst_is_free_only_an_unbroken_streak_accumulates() {
    let h = run((0..=5).map(|i| sample(f64::from(i) * 3000.0, Some(96.0), 20.0, 95.0, 50.0)));
    assert_eq!(
        hot_ms_for(&h, CreatorMetric::CpuPct, CREATOR_PRESSURE_PCT),
        15_000.0
    );
    let empty = GpuTelemetry {
        note: String::new(),
        ..no_gpu()
    };
    assert!(admit(&h, &need("a render"), &empty).ok);
}

#[test]
fn ts_creator_monitor_a_cool_or_blind_reading_breaks_the_streak() {
    let h = run((0..=12).map(|i| sample(f64::from(i) * 3000.0, Some(96.0), 20.0, 20.0, 20.0)));
    let line = CREATOR_PRESSURE_PCT;
    assert!(hot_ms_for(&h, CreatorMetric::CpuPct, line) >= CREATOR_SUSTAIN_MS);
    let blind = push_creator_sample(
        h.clone(),
        sample(39_000.0, None, 20.0, 20.0, 20.0),
        CREATOR_SUSTAIN_MS,
    );
    assert_eq!(hot_ms_for(&blind, CreatorMetric::CpuPct, line), 0.0);
    let cool = push_creator_sample(
        h,
        sample(39_000.0, Some(12.0), 20.0, 20.0, 20.0),
        CREATOR_SUSTAIN_MS,
    );
    assert_eq!(hot_ms_for(&cool, CreatorMetric::CpuPct, line), 0.0);
}

#[test]
fn ts_creator_monitor_pressure_level_keeps_unknown_as_its_own_band() {
    assert_eq!(pressure_level(None), PressureLevel::Unknown);
    assert_eq!(pressure_level(Some(10.0)), PressureLevel::Cool);
    assert_eq!(pressure_level(Some(75.0)), PressureLevel::Warm);
    assert_eq!(
        pressure_level(Some(CREATOR_PRESSURE_PCT)),
        PressureLevel::Hot
    );
}

#[test]
fn ts_creator_monitor_gpu_peak_reports_the_worst_device_not_an_average() {
    let g = GpuTelemetry {
        devices: vec![
            device(0.0, 10.0, 100.0, 10.0, 10.0),
            device(1.0, 97.0, 100.0, 90.0, 90.0),
        ],
        ..gpu(100.0)
    };
    assert_eq!(
        gpu_peak(&g),
        GpuPeak {
            busy_pct: Some(97.0),
            vram_pct: Some(90.0)
        }
    );
}

#[test]
fn ts_creator_monitor_no_evidence_admits_the_job_but_never_claims_a_measured_all_clear() {
    let n = CreatorJobNeed {
        gpu: true,
        ..need("a video render")
    };
    let a = admit(&[], &n, &no_gpu());
    assert!(a.ok);
    assert!(a.gpu_evidence_missing);
    assert_eq!(a.gpu_pct, None);
}

#[test]
fn ts_creator_monitor_thirty_unbroken_seconds_of_memory_pressure_refuses() {
    let h = run((0..=14).map(|i| sample(f64::from(i) * 3000.0, Some(30.0), 94.0, 10.0, 10.0)));
    let a = admit(&h, &need("a Blender frame range"), &no_gpu());
    assert!(!a.ok);
    for part in ["94%", "42s", "a Blender frame range"] {
        assert!(a.reason.contains(part), "{}", a.reason);
    }
}

#[test]
fn ts_creator_monitor_a_sustained_gpu_render_refuses_a_second_one() {
    let h = run((0..=14).map(|i| sample(f64::from(i) * 3000.0, Some(20.0), 20.0, 99.0, 80.0)));
    let a = admit(&h, &need("a diffusion batch"), &gpu(24576.0));
    assert!(!a.ok);
    assert!(a.reason.contains("GPU has been at 99%"), "{}", a.reason);
}

#[test]
fn ts_creator_monitor_a_known_vram_shortfall_refuses_with_both_numbers_even_on_an_idle_gpu() {
    let n = CreatorJobNeed {
        vram_mb: Some(40960.0),
        ..need("a 40 GB video model")
    };
    let a = admit(&[sample(1.0, Some(3.0), 20.0, 0.0, 0.0)], &n, &gpu(8192.0));
    assert!(!a.ok);
    assert!(a.reason.contains("40 GB"), "{}", a.reason);
    assert!(a.reason.contains("8 GB"), "{}", a.reason);
}

#[test]
fn ts_creator_monitor_a_vram_requirement_that_fits_passes_and_an_unmeasured_gpu_never_fabricates_one()
 {
    let fits = CreatorJobNeed {
        vram_mb: Some(8192.0),
        ..need("an image batch")
    };
    assert!(
        admit(
            &[sample(1.0, Some(3.0), 10.0, 2.0, 1.0)],
            &fits,
            &gpu(24576.0)
        )
        .ok
    );
    let big = CreatorJobNeed {
        vram_mb: Some(40960.0),
        ..need("an image batch")
    };
    let blind = CreatorSample {
        gpu_pct: None,
        vram_pct: None,
        ..sample(1.0, Some(3.0), 10.0, 0.0, 0.0)
    };
    assert!(admit(&[blind], &big, &no_gpu()).ok);
}

#[test]
fn char_creator_monitor_target_validation_messages_and_redacted_debug() {
    let bad = RemoteTargetDef {
        id: "A".to_string(),
        label: " \u{feff}".to_string(),
        url: "not a url".to_string(),
        kind: "other".to_string(),
        vault_ref: Some("Bearer abcdefghijklmnop".to_string()),
        enabled: false,
    };
    assert_eq!(
        validate_remote_target(&bad).errors,
        [
            "id must be lowercase letters, digits, dash or underscore (2-49 chars)",
            "label is required",
            "url must be a valid URL",
            "kind must be dcgm-exporter or lucid-agent",
            "vaultRef must be a credential NAME, not a value",
        ]
    );
    let shown = format!(
        "{:?}",
        target(
            "https://u:hunter2@h/?t=abc",
            Some("sk-secretsecretsecret"),
            "dgx"
        )
    );
    assert!(!shown.contains("hunter2"), "{shown}");
    assert!(!shown.contains("abc"), "{shown}");
    assert!(!shown.contains("secretsecret"), "{shown}");
    assert_eq!(
        validate_remote_target(&target("ftp://h/", Some(""), "dgx")).errors,
        ["url must be http or https"]
    );
}

#[test]
fn char_creator_monitor_resources_serialize_with_the_route_names_and_whole_numbers() {
    let mut t = telemetry_from_agent_json(&json!({"cpu": {"cores": 2}}), "a", "A", 5.0);
    t.procs.push(lucid_base::system_profile::ProcGroup {
        name: "omp".to_string(),
        count: 2,
        mem_mb: 10,
        cpu_sec: None,
    });
    let data = CreatorResourcesData {
        history: vec![sample_of(&t)],
        admission: admit(&[], &need("x"), &no_gpu()),
        policy: CreatorPolicy::default(),
        targets: vec![t],
    };
    assert_eq!(
        serde_json::to_value(&data).expect("json").to_string(),
        json!({
            "targets": [{
                "id": "a", "label": "A", "kind": "remote", "sampledAt": 5, "ageMs": 0, "freshness": "fresh",
                "cpu": {"model": "", "cores": 2, "speedMHz": 0, "busyPct": null, "perCore": []},
                "mem": null,
                "gpu": {"available": false, "source": "none", "devices": [], "note": "The agent answered with no GPU devices."},
                "procs": [{"name": "omp", "count": 2, "memMB": 10, "cpuSec": null}],
                "error": ""
            }],
            "history": [{"at": 5, "cpuPct": null, "memPct": null, "gpuPct": null, "vramPct": null}],
            "admission": {"ok": true, "reason": "", "cpuPct": null, "memPct": null, "gpuPct": null, "vramPct": null,
                "cpuHotMs": 0, "memHotMs": 0, "gpuHotMs": 0, "pressurePct": 90, "sustainMs": 30000, "gpuEvidenceMissing": false},
            "policy": {"pressurePct": 90, "warmPct": 70, "sustainMs": 30000}
        })
        .to_string()
    );
}

#[test]
fn char_creator_monitor_many_dcgm_devices_fold_in_linear_time() {
    let text = (0..200_000).fold(String::new(), |mut text, i| {
        writeln!(text, "DCGM_FI_DEV_GPU_UTIL{{gpu=\"{i}\"}} 1")
            .expect("writing to a String cannot fail");
        text
    });
    let started = std::time::Instant::now();
    let g = gpu_from_dcgm(&text);
    assert_eq!(g.devices.len(), 200_000);
    // About 11 s unoptimized on an idle machine and over 30 s on a loaded one. Quadratic work would take hours.
    assert!(started.elapsed().as_secs() < 120, "{:?}", started.elapsed());
}
