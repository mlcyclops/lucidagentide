// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_monitor (see tests/differential.rs).
use lucid_base::system_profile::{CpuInfo, ProfileIo};
use lucid_media::creator_monitor::*;
use serde::Serialize;
use serde_json::{Value, json};

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["creator_monitor"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

/// Compares the JSON TEXT of each number with `JSON.stringify`'s, so `1.0` for `1` fails.
fn same(got: &impl Serialize, want: &Value, what: &Value) {
    let got: Value =
        serde_json::from_str(&serde_json::to_string(got).expect("json")).expect("value");
    assert_eq!(&got, want, "{what}");
}

fn num(v: &Value) -> f64 {
    v.as_f64().expect("number")
}

fn sample(v: &Value) -> CreatorSample {
    CreatorSample {
        at: num(&v["at"]),
        cpu_pct: v["cpuPct"].as_f64(),
        mem_pct: v["memPct"].as_f64(),
        gpu_pct: v["gpuPct"].as_f64(),
        vram_pct: v["vramPct"].as_f64(),
    }
}

fn history(v: &Value) -> Vec<CreatorSample> {
    v.as_array().expect("history").iter().map(sample).collect()
}

fn gpu(v: &Value) -> GpuTelemetry {
    let available = v["available"].as_bool().expect("available");
    GpuTelemetry {
        available,
        source: if available {
            GpuSource::NvidiaSmi
        } else {
            GpuSource::None
        },
        devices: v["devices"]
            .as_array()
            .expect("devices")
            .iter()
            .map(|d| GpuDeviceTelemetry {
                index: num(&d["index"]),
                name: d["name"].as_str().expect("name").to_string(),
                vendor: GpuVendor::Nvidia,
                busy_pct: d["busyPct"].as_f64(),
                mem_total_mb: d["memTotalMB"].as_f64(),
                mem_used_mb: d["memUsedMB"].as_f64(),
                mem_pct: d["memPct"].as_f64(),
                temp_c: None,
                power_w: None,
                power_cap_w: None,
            })
            .collect(),
        note: String::new(),
    }
}

fn info(model: &str, speed: u32, idle: f64, user: f64) -> CpuInfo {
    CpuInfo {
        model: model.to_string(),
        speed,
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

struct Fake {
    calls: u32,
    total: u64,
    free: u64,
}

impl ProfileIo for Fake {
    fn cpus(&mut self) -> std::io::Result<Vec<CpuInfo>> {
        self.calls += 1;
        Ok(if self.calls == 1 {
            vec![
                info(" M \u{feff}", 3600, 100.0, 0.0),
                info("n", 1, 100.0, 0.0),
            ]
        } else {
            vec![info("M", 9, 150.0, 50.0), info("n", 1, 100.0, 100.0)]
        })
    }
    fn totalmem(&mut self) -> u64 {
        self.total
    }
    fn freemem(&mut self) -> u64 {
        self.free
    }
    fn sleep(&mut self, _ms: u64) {}
}

#[expect(clippy::too_many_lines, reason = "one block per TS export")]
pub(crate) fn run(fixture: &Value) {
    for c in cases(fixture, "parseNvidiaSmi") {
        same(
            &parse_nvidia_smi(c["in"].as_str().expect("text")),
            &c["out"],
            &c["in"],
        );
    }
    for c in cases(fixture, "parsePrometheusText") {
        let got = parse_prometheus_text(c["in"].as_str().expect("text"), &DCGM_FIELDS);
        same(&got, &c["out"], &c["in"]);
    }
    for c in cases(fixture, "gpuFromDcgm") {
        same(
            &gpu_from_dcgm(c["in"].as_str().expect("text")),
            &c["out"],
            &c["in"],
        );
    }
    for c in cases(fixture, "telemetryFromAgentJson") {
        let got = telemetry_from_agent_json(&c["in"], "i", "L", 1234.0);
        same(&got, &c["out"], &c["in"]);
        same(&sample_of(&got), &c["sample"], &c["in"]);
        same(&gpu_peak(&got.gpu), &c["peak"], &c["in"]);
    }
    for c in cases(fixture, "validateRemoteTarget") {
        let def: RemoteTargetDef = serde_json::from_value(c["in"].clone()).expect("target");
        same(&validate_remote_target(&def), &c["out"], &c["in"]);
    }
    for c in cases(fixture, "sampleCreatorCpu") {
        let mut io = Fake {
            calls: 0,
            total: c["in"]["total"].as_u64().expect("total"),
            free: c["in"]["free"].as_u64().expect("free"),
        };
        let (cpu, mem) = sample_creator_cpu(&mut io, 0);
        same(&json!({"cpu": cpu, "mem": mem}), &c["out"], &c["in"]);
    }
    for c in cases(fixture, "perCoreBusy") {
        let n = |i: usize| num(&c["in"][i]);
        let prev = [info("", 0, n(0), n(1)), info("", 0, n(2), n(3))];
        let next = [info("", 0, n(2), n(3))];
        same(&per_core_busy(&prev, &next), &c["out"], &c["in"]);
    }
    for c in cases(fixture, "sampleLocalGpu") {
        let text = c["in"]["text"].as_str();
        let mut exec = |_: &[&str]| {
            text.map(str::to_string)
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
        };
        let platform = c["in"]["platform"].as_str().expect("platform");
        same(&sample_local_gpu(&mut exec, platform), &c["out"], &c["in"]);
    }
    for c in cases(fixture, "freshnessOf") {
        same(
            &freshness_of(num(&c["in"][0]), num(&c["in"][1])),
            &c["out"],
            &c["in"],
        );
    }
    for c in cases(fixture, "pressureLevel") {
        same(&pressure_level(c["in"].as_f64()), &c["out"], &c["in"]);
    }
    for c in cases(fixture, "hotMsFor") {
        let metric = match c["in"]["metric"].as_str().expect("metric") {
            "cpuPct" => CreatorMetric::CpuPct,
            "memPct" => CreatorMetric::MemPct,
            "gpuPct" => CreatorMetric::GpuPct,
            _ => CreatorMetric::VramPct,
        };
        let got = hot_ms_for(&history(&c["in"]["history"]), metric, CREATOR_PRESSURE_PCT);
        assert!(
            (got - num(&c["out"])).abs() < f64::EPSILON,
            "{got}: {}",
            c["in"]
        );
    }
    for c in cases(fixture, "pushCreatorSample") {
        let got = push_creator_sample(
            history(&c["in"]["history"]),
            sample(&c["in"]["sample"]),
            num(&c["in"]["sustainMs"]),
        );
        same(&got, &c["out"], &c["in"]["sample"]);
    }
    for c in cases(fixture, "creatorAdmission") {
        let need = CreatorJobNeed {
            label: c["in"]["need"]["label"]
                .as_str()
                .expect("label")
                .to_string(),
            gpu: c["in"]["need"]["gpu"].as_bool().unwrap_or(false),
            vram_mb: c["in"]["need"]["vramMB"].as_f64(),
        };
        let got = creator_admission(
            &history(&c["in"]["history"]),
            &need,
            &gpu(&c["in"]["gpu"]),
            num(&c["in"]["linePct"]),
            num(&c["in"]["sustainMs"]),
        );
        same(&got, &c["out"], &c["in"]);
    }
}
