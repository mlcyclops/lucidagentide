// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the policy and overlay cases of `desktop/result_window.test.ts`. The renderer and omp
//! cases stay with their modules; see PORTING.md.

use std::fs;

use lucid_models::local_providers::{
    LocalAuthKind, LocalModelDef, LocalProviderApi, LocalProviderDef, Zone,
};
use lucid_models::result_window::*;
use serde_json::{Value, json};

fn window(threshold_kb: f64, share: f64, tail_lines: f64) -> ResultWindow {
    ResultWindow {
        threshold_kb,
        head_kb: share,
        tail_kb: share,
        tail_lines,
    }
}

fn provider(name: &str, models: &[(&str, Option<f64>)]) -> LocalProviderDef {
    LocalProviderDef {
        id: name.into(),
        name: name.into(),
        omp_provider: name.into(),
        base_url: "http://127.0.0.1:8000/v1".into(),
        api: LocalProviderApi::OpenaiCompletions,
        auth_kind: LocalAuthKind::None,
        vault_ref: None,
        header_name: None,
        zone: Zone::Internal,
        enclave: None,
        models: models
            .iter()
            .map(|&(id, context_window)| LocalModelDef {
                id: id.into(),
                name: None,
                context_window,
                max_tokens: None,
                reasoning: None,
                vision: None,
                supports_tools: None,
                compat: None,
            })
            .collect(),
        enabled: true,
        created_at: 0.0,
        updated_at: 0.0,
    }
}

fn providers() -> Vec<LocalProviderDef> {
    vec![
        provider(
            "dgx-spark",
            &[("glm-5.3-flash", Some(524_288.0)), ("bespoke-merge", None)],
        ),
        provider(
            "ollama-box",
            &[
                ("llama3.1:8b", Some(8_192.0)),
                ("qwen2.5:3b", Some(32_768.0)),
            ],
        ),
        LocalProviderDef {
            enabled: false,
            ..provider("parked", &[("llama3.1:8b", Some(8_192.0))])
        },
    ]
}

const HEAD: &str = "# Written by LUCID at every omp spawn (P-CTX.2b). Do not edit: the chat model and Settings decide it.\n";

fn yaml_2kb() -> String {
    format!(
        "{HEAD}tools:\n  artifactSpillThreshold: 2\n  artifactHeadBytes: 0.8\n  artifactTailBytes: 0.8\n  artifactTailLines: 25\n"
    )
}

#[test]
fn ts_result_window_threshold_in_kb_for_the_common_context_windows() {
    for (tokens, kb) in [
        (8_192.0, 2.0),
        (16_384.0, 4.0),
        (32_768.0, 8.0),
        (65_536.0, 16.0),
        (131_072.0, 32.0),
        (200_000.0, 48.5),
    ] {
        assert_eq!(threshold_kb_for_context(tokens), kb, "{tokens}");
    }
}

#[test]
fn ts_result_window_never_under_the_floor_never_over_omps_default() {
    for tokens in [2_048.0, 4_096.0, 0.0, f64::NAN, -5.0, f64::INFINITY] {
        assert_eq!(
            threshold_kb_for_context(tokens),
            MIN_THRESHOLD_KB,
            "{tokens}"
        );
    }
    for tokens in [204_800.0, 1_000_000.0] {
        assert_eq!(threshold_kb_for_context(tokens), OMP_DEFAULT_THRESHOLD_KB);
    }
}

#[test]
fn ts_result_window_head_and_tail_keep_omps_proportions_and_fit_under_the_threshold() {
    assert_eq!(window_for_threshold(50.0), window(50.0, 20.0, 500.0));
    assert_eq!(window_for_threshold(8.0), window(8.0, 3.2, 80.0));
    assert_eq!(window_for_threshold(2.0), window(2.0, 0.8, 25.0));
    for kb in [2.0, 2.5, 4.0, 8.0, 16.0, 32.0, 48.5] {
        let w = window_for_threshold(kb);
        assert!(w.head_kb + w.tail_kb < w.threshold_kb, "{w:?}");
        assert!(w.tail_lines >= 25.0, "{w:?}");
    }
}

#[test]
fn ts_result_window_auto_sizes_a_known_small_window_and_leaves_the_default_otherwise() {
    let auto = |t| resolve_result_window(ResultWindowSetting::Auto, t);
    assert_eq!(auto(Some(8_192.0)), Some(window_for_threshold(2.0)));
    assert_eq!(auto(Some(32_768.0)), Some(window_for_threshold(8.0)));
    assert_eq!(auto(Some(524_288.0)), None);
    assert_eq!(auto(None), None);
}

#[test]
fn ts_result_window_omp_always_leaves_omps_default() {
    assert_eq!(
        resolve_result_window(ResultWindowSetting::Omp, Some(8_192.0)),
        None
    );
    assert_eq!(resolve_result_window(ResultWindowSetting::Omp, None), None);
}

#[test]
fn ts_result_window_a_fixed_size_applies_to_every_model_and_the_default_size_writes_nothing() {
    let four = ResultWindowSetting::Kb(4.0);
    assert_eq!(
        resolve_result_window(four, None),
        Some(window_for_threshold(4.0))
    );
    assert_eq!(
        resolve_result_window(four, Some(1_000_000.0)),
        Some(window_for_threshold(4.0))
    );
    assert_eq!(
        resolve_result_window(ResultWindowSetting::Kb(50.0), Some(8_192.0)),
        None
    );
}

#[test]
fn ts_result_window_keeps_omp_and_a_size_from_1_to_50_everything_else_is_auto() {
    use ResultWindowSetting::{Auto, Kb, Omp};
    assert_eq!(parse_result_window_setting(&json!("omp")), Omp);
    assert_eq!(parse_result_window_setting(&json!(8)), Kb(8.0));
    assert_eq!(parse_result_window_setting(&json!(2.5)), Kb(2.5));
    for v in [
        json!("auto"),
        Value::Null,
        json!(0),
        json!(51),
        json!("8"),
        json!({ "kb": 8 }),
    ] {
        assert_eq!(parse_result_window_setting(&v), Auto, "{v}");
    }
}

#[test]
fn ts_result_window_returns_the_window_the_provider_declares_for_the_model() {
    let p = providers();
    let of = |m| chat_model_context_window(m, &p);
    assert_eq!(of("ollama-box/llama3.1:8b"), Some(8_192.0));
    assert_eq!(of("ollama-box/qwen2.5:3b"), Some(32_768.0));
    assert_eq!(of("dgx-spark/glm-5.3-flash"), Some(524_288.0));
}

#[test]
fn ts_result_window_a_local_model_with_no_declared_window_gets_omps_default() {
    assert_eq!(
        chat_model_context_window("dgx-spark/bespoke-merge", &providers()),
        Some(DEFAULT_LOCAL_CONTEXT_TOKENS)
    );
}

#[test]
fn ts_result_window_a_model_id_containing_a_slash_is_matched_whole() {
    let p = [provider(
        "vllm",
        &[("Qwen/Qwen3-Coder-30B", Some(262_144.0))],
    )];
    assert_eq!(
        chat_model_context_window("vllm/Qwen/Qwen3-Coder-30B", &p),
        Some(262_144.0)
    );
}

#[test]
fn ts_result_window_null_for_a_cloud_unknown_disabled_or_malformed_model() {
    let p = providers();
    for m in [
        "anthropic/claude-fable-5-2",
        "ollama-box/not-served",
        "parked/llama3.1:8b",
        "",
        "no-slash",
        "/leading-slash",
    ] {
        assert_eq!(chat_model_context_window(m, &p), None, "{m}");
    }
}

#[test]
fn ts_result_window_a_window_writes_omps_four_spill_settings_under_tools() {
    assert_eq!(
        result_window_overlay_yaml(Some(&window_for_threshold(8.0))),
        format!(
            "{HEAD}tools:\n  artifactSpillThreshold: 8\n  artifactHeadBytes: 3.2\n  artifactTailBytes: 3.2\n  artifactTailLines: 80\n"
        )
    );
}

#[test]
fn ts_result_window_no_window_writes_an_empty_map() {
    assert_eq!(result_window_overlay_yaml(None), format!("{HEAD}{{}}\n"));
}

#[test]
fn ts_result_window_write_overlay_writes_the_file_and_overwrites_a_previous_window() {
    let dir = std::env::temp_dir().join(format!("lucid-window-{}", std::process::id()));
    fs::create_dir(&dir).expect("temp dir");
    let file = dir.join("lucid-result-window.yml");
    write_result_window_overlay(&file, Some(&window_for_threshold(2.0))).expect("write");
    assert_eq!(fs::read_to_string(&file).expect("read"), yaml_2kb());
    write_result_window_overlay(&file, None).expect("write");
    assert_eq!(
        fs::read_to_string(&file).expect("read"),
        format!("{HEAD}{{}}\n")
    );
    write_result_window_overlay(&dir.join("missing-subdir").join("x.yml"), None)
        .expect_err("a path that cannot be opened refuses the spawn");
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn ts_result_window_reads_stored_shown_and_the_artifact_id_from_truncation_metadata() {
    let raw = json!({ "content": [], "details": { "meta": { "truncation": truncation() } } });
    assert_eq!(spill_from_raw_output(&raw), Some(spill(Some("0"))));
}

fn truncation() -> Value {
    json!({ "direction": "middle", "totalLines": 40000, "totalBytes": 2_068_889, "outputBytes": 40898, "artifactId": "0" })
}

fn spill(artifact_id: Option<&str>) -> ResultSpill {
    ResultSpill {
        stored_bytes: 2_068_889.0,
        shown_bytes: 40_898.0,
        artifact_id: artifact_id.map(str::to_owned),
    }
}

#[test]
fn ts_result_window_a_cut_result_whose_artifact_was_not_saved_reports_no_id() {
    for id in [Value::Null, json!("../1"), json!(""), json!(7), json!("١")] {
        let mut t = truncation();
        t["artifactId"] = id.clone();
        let raw = json!({ "details": { "meta": { "truncation": t } } });
        assert_eq!(spill_from_raw_output(&raw), Some(spill(None)), "{id}");
    }
}

#[test]
fn ts_result_window_null_for_an_uncut_result_and_insane_sizes() {
    let cut = |total: Value, output: Value| json!({ "details": { "meta": { "truncation": { "totalBytes": total, "outputBytes": output } } } });
    for raw in [
        Value::Null,
        json!({ "content": [{ "type": "text", "text": "ok" }] }),
        json!({ "details": { "serverName": "github" } }),
        json!({ "details": { "meta": {} } }),
        cut(json!("2068889"), json!(40898)),
        cut(json!(100), json!(200)),
        cut(json!(0), json!(0)),
        cut(json!(f64::INFINITY), json!(1)),
    ] {
        assert_eq!(spill_from_raw_output(&raw), None, "{raw}");
    }
}

#[test]
fn ts_result_window_human_bytes() {
    for (n, text) in [
        (0.0, "0 B"),
        (812.0, "812 B"),
        (3_769.0, "3.7 KB"),
        (2_068_889.0, "2.0 MB"),
        (-1.0, "0 B"),
        (f64::NAN, "0 B"),
        // toFixed sends an exact tie up.
        (2_304.0, "2.3 KB"),
        (1_280.0, "1.3 KB"),
    ] {
        assert_eq!(human_bytes(n), text, "{n}");
    }
}

#[test]
fn result_window_two_spawns_writing_one_overlay_at_once_both_succeed() {
    let dir = std::env::temp_dir().join(format!("lucid-rw-race-{}", std::process::id()));
    std::fs::create_dir(&dir).expect("temp dir");
    let path = dir.join("overlay.yml");
    let failed: Vec<String> = std::thread::scope(|scope| {
        let writers: Vec<_> = (0..2)
            .map(|_| {
                scope.spawn(|| {
                    (0..200)
                        .filter_map(|_| write_result_window_overlay(&path, None).err())
                        .map(|e| e.to_string())
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        writers
            .into_iter()
            .flat_map(|w| w.join().expect("writer"))
            .collect()
    });
    let left = std::fs::read_dir(&dir).expect("folder").count();
    std::fs::remove_dir_all(&dir).expect("cleanup");
    assert_eq!(failed, Vec::<String>::new());
    assert_eq!(left, 1, "no temp file is left");
}
