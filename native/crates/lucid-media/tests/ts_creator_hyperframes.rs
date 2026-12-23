// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/creator_hyperframes.test.ts`, one test per TS test.

mod support;

use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::io;

use lucid_media::creator_blender::SpawnResult;
use lucid_media::creator_hyperframes::{
    ChildNetwork, DirEntry, DirEntryKind, HyperframesDeclared, HyperframesDeps, HyperframesPlan,
    HyperframesPlanInput, HyperframesRunOptions, HyperframesRunResult, HyperframesSpawn,
    HyperframesSpawnOptions, HyperframesStage, RenderFiles, find_external_refs, hyperframes_env,
    hyperframes_version_argv, plan_hyperframes_render, preflight_hyperframes,
    run_hyperframes_render,
};
use lucid_media::creator_jobs::CreatorJobState;
use support::{Artifacts, BASE, Jobs};

const NODE: &str = "C:/node/node.exe";
const CLI: &str = "C:/hf/node_modules/hyperframes/dist/cli.js";
const PROJECT: &str = "C:/work/promo";
const OUT: &str = "C:/creator/hyperframes/hf_1/render.mp4";

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

fn planned(change: impl FnOnce(&mut HyperframesPlanInput<'_>)) -> Result<HyperframesPlan, String> {
    let prefix = strings(&[CLI]);
    let mut input = HyperframesPlanInput {
        declared: HyperframesDeclared {
            exe: NODE,
            prefix_args: &prefix,
        },
        project_dir: PROJECT,
        out_path: OUT,
        format: None,
        quality: None,
        roots: &[],
    };
    change(&mut input);
    plan_hyperframes_render(&input)
}

fn plan() -> HyperframesPlan {
    planned(|_| {}).expect("a plan")
}

fn refusal(change: impl FnOnce(&mut HyperframesPlanInput<'_>)) -> String {
    planned(change).expect_err("a refusal")
}

fn refusal_of_dir(dir: &'static str) -> String {
    refusal(|i| i.project_dir = dir)
}

#[test]
fn lint_then_render_with_format_quality_one_worker_and_lucids_own_output_path() {
    let p = planned(|i| {
        i.format = Some("webm");
        i.quality = Some("draft");
    })
    .expect("a plan");
    assert_eq!(p.lint_argv, strings(&[NODE, CLI, "lint", PROJECT]));
    assert_eq!(
        p.render_argv,
        strings(&[
            NODE,
            CLI,
            "render",
            PROJECT,
            "--format",
            "webm",
            "--quality",
            "draft",
            "--workers",
            "1",
            "--output",
            OUT,
        ])
    );
    assert_eq!(p.mime(), "video/webm");
    assert!(plan().render_argv.contains(&"mp4".to_string()));
    let mov = planned(|i| i.format = Some("mov")).expect("a plan");
    assert_eq!(mov.mime(), "video/quicktime");
}

#[test]
fn cloud_publish_auth_and_lambda_can_never_ride_the_declared_args() {
    for word in ["cloud", "publish", "auth", "lambda", "Cloudrun", " deploy "] {
        let prefix = strings(&[CLI, word]);
        let input = HyperframesPlanInput {
            declared: HyperframesDeclared {
                exe: NODE,
                prefix_args: &prefix,
            },
            project_dir: PROJECT,
            out_path: OUT,
            format: None,
            quality: None,
            roots: &[],
        };
        let error = plan_hyperframes_render(&input).expect_err("a refusal");
        assert!(error.contains("never runs"), "{word}: {error}");
    }
}

#[test]
fn a_shell_launcher_is_refused_so_no_shell_ever_parses_the_argv() {
    for exe in [
        "C:/hf/node_modules/.bin/hyperframes.cmd",
        "C:/x/run.BAT",
        "C:/x/hf.ps1",
    ] {
        assert!(
            refusal(|i| i.declared.exe = exe).contains("shell launcher"),
            "{exe}"
        );
    }
    let shim = HyperframesDeclared {
        exe: "C:/hf/hyperframes.cmd",
        prefix_args: &[],
    };
    assert!(hyperframes_version_argv(&shim).is_err());
    let prefix = strings(&[CLI]);
    let node = HyperframesDeclared {
        exe: NODE,
        prefix_args: &prefix,
    };
    assert_eq!(
        hyperframes_version_argv(&node),
        Ok(strings(&[NODE, CLI, "--version"]))
    );
}

#[test]
fn the_project_folder_is_absolute_never_climbs_and_stays_inside_managed_roots() {
    assert!(refusal_of_dir("promo").contains("absolute"));
    assert!(refusal_of_dir("C:/work/../Windows").contains(".."));
    assert!(refusal_of_dir("").contains("project folder"));
    assert!(refusal_of_dir("C:/work/promo\nrm").contains("control characters"));
    let approved = strings(&["D:/approved"]);
    let error = planned_in(PROJECT, &approved).expect_err("a refusal");
    assert!(error.contains("workspace roots"));
    let work = strings(&["c:\\work"]);
    assert_eq!(
        planned_in(PROJECT, &work).expect("a plan").project_dir,
        PROJECT
    );
    let home = strings(&["/home/operator"]);
    assert_eq!(
        planned_in("/home/operator/promo", &home)
            .expect("a plan")
            .project_dir,
        "/home/operator/promo"
    );
    let error = planned_in("/home/operators/promo", &home).expect_err("a refusal");
    assert!(error.contains("workspace roots"));
}

fn planned_in(dir: &str, roots: &[String]) -> Result<HyperframesPlan, String> {
    plan_hyperframes_render(&HyperframesPlanInput {
        declared: HyperframesDeclared {
            exe: NODE,
            prefix_args: &[],
        },
        project_dir: dir,
        out_path: OUT,
        format: None,
        quality: None,
        roots,
    })
}

#[test]
fn unknown_format_or_quality_is_refused_not_defaulted() {
    assert!(refusal(|i| i.format = Some("gif")).contains("format"));
    assert!(refusal(|i| i.quality = Some("ultra")).contains("quality"));
}

fn pairs(list: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    list.iter().map(|(k, v)| (k.into(), v.into())).collect()
}

#[test]
fn telemetry_is_off_and_engine_secrets_never_reach_the_child() {
    let env = hyperframes_env(&pairs(&[
        ("PATH", "/usr/bin"),
        ("HOME", "/home/operator"),
        ("ELEVENLABS_API_KEY", "sk-secret"),
        ("LUCID_COMFY_TOKEN", "t"),
        ("HYPERFRAMES_NO_TELEMETRY", "0"),
        ("HYPERFRAMES_BROWSER_PATH", "/usr/bin/chromium"),
    ]));
    let expected: BTreeMap<&str, OsString> = [
        ("PATH", "/usr/bin"),
        ("HOME", "/home/operator"),
        ("HYPERFRAMES_BROWSER_PATH", "/usr/bin/chromium"),
        ("HYPERFRAMES_NO_TELEMETRY", "1"),
        ("DO_NOT_TRACK", "1"),
    ]
    .into_iter()
    .map(|(k, v)| (k, v.into()))
    .collect();
    assert_eq!(env, expected);
}

#[test]
fn urls_in_attributes_css_and_imports_are_found_local_and_data_urls_are_not() {
    let html = r#"<link href="https://fonts.example.com/a.css"><img src='//cdn.example.com/x.png'>
      <div style="background:url(https://img.example.com/b.jpg)"></div><style>@import "https://x.example/y.css";</style>
      <video src="assets/clip.mp4"></video><img src="data:image/png;base64,AAAA"><script type="module">import "https://esm.example/m.js"</script>"#;
    let mut refs = find_external_refs(html);
    refs.sort();
    assert_eq!(
        refs,
        strings(&[
            "//cdn.example.com/x.png",
            "https://esm.example/m.js",
            "https://fonts.example.com/a.css",
            "https://img.example.com/b.jpg",
            "https://x.example/y.css",
        ])
    );
    let local = r#"<div class="clip" data-start="0" data-duration="3"><img src="logo.png"></div>"#;
    assert_eq!(find_external_refs(local), Vec::<String>::new());
}

/// Files by path; a path in `bytes` or `texts` exists.
#[derive(Default)]
struct Files {
    texts: BTreeMap<String, String>,
    bytes: BTreeMap<String, Vec<u8>>,
}

impl RenderFiles for Files {
    fn exists(&self, path: &str) -> bool {
        self.texts.contains_key(path) || self.bytes.contains_key(path)
    }
    fn read_text(&mut self, path: &str, _max_bytes: u64) -> io::Result<String> {
        Ok(self.texts.get(path).cloned().unwrap_or_default())
    }
    fn read_bytes(&mut self, path: &str, _max_bytes: u64) -> io::Result<Vec<u8>> {
        self.bytes
            .get(path)
            .cloned()
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
    fn file_size(&mut self, _path: &str) -> io::Result<u64> {
        Ok(1)
    }
    fn list_dir(&mut self, dir: &str) -> io::Result<Vec<DirEntry>> {
        let prefix = format!("{dir}/");
        Ok(self
            .texts
            .keys()
            .filter_map(|path| path.strip_prefix(&prefix))
            .filter(|name| !name.contains('/'))
            .map(|name| DirEntry {
                name: name.to_string(),
                kind: DirEntryKind::File,
            })
            .collect())
    }
}

fn files(list: &[(String, &str)]) -> Files {
    Files {
        texts: list
            .iter()
            .map(|(p, t)| (p.clone(), (*t).to_string()))
            .collect(),
        bytes: BTreeMap::new(),
    }
}

#[test]
fn under_cui_lockdown_external_urls_are_refused_before_any_job_exists_unlocked_it_is_a_note() {
    let index = format!("{PROJECT}/index.html");
    let mut d = files(&[
        (NODE.to_string(), ""),
        (index, r#"<img src="https://cdn.example.com/x.png">"#),
    ]);
    let locked = preflight_hyperframes(&mut d, &plan(), NODE, true).expect_err("a refusal");
    assert_eq!(locked.stage, HyperframesStage::ExternalRefs);
    assert!(locked.error.contains("CUI lockdown"));
    let note = preflight_hyperframes(&mut d, &plan(), NODE, false).expect("allowed");
    assert!(note.contains("not offline"));
    let mut only_exe = files(&[(NODE.to_string(), "")]);
    let missing = preflight_hyperframes(&mut only_exe, &plan(), NODE, false).expect_err("refused");
    assert_eq!(missing.stage, HyperframesStage::MissingProject);
    let missing =
        preflight_hyperframes(&mut Files::default(), &plan(), NODE, false).expect_err("refused");
    assert_eq!(missing.stage, HyperframesStage::MissingExe);
}

/// Answers from a queue; a successful render writes the output file.
struct Spawn {
    queue: VecDeque<SpawnResult>,
    calls: Vec<(Vec<String>, BTreeMap<&'static str, OsString>, String)>,
    output: Output,
}

/// Whether a successful render leaves a file.
#[derive(Clone, Copy, PartialEq)]
enum Output {
    Written,
    Missing,
}

/// The files of a run: the output exists once the spawn wrote it.
struct RunFiles<'a>(&'a std::cell::Cell<bool>);

impl RenderFiles for RunFiles<'_> {
    fn exists(&self, path: &str) -> bool {
        path == OUT && self.0.get()
    }
    fn read_text(&mut self, _path: &str, _max_bytes: u64) -> io::Result<String> {
        Ok(String::new())
    }
    fn read_bytes(&mut self, _path: &str, _max_bytes: u64) -> io::Result<Vec<u8>> {
        Ok(vec![0, 0, 0, 24, 102, 116, 121, 112])
    }
    fn file_size(&mut self, _path: &str) -> io::Result<u64> {
        Ok(1)
    }
    fn list_dir(&mut self, _dir: &str) -> io::Result<Vec<DirEntry>> {
        Ok(Vec::new())
    }
}

struct Recording<'a> {
    spawn: Spawn,
    wrote: &'a std::cell::Cell<bool>,
    network: Result<ChildNetwork, String>,
    /// `offline` of every question.
    asked: Vec<bool>,
}

impl HyperframesSpawn for Recording<'_> {
    fn network(
        &mut self,
        _argv: &[String],
        opts: &HyperframesSpawnOptions<'_>,
    ) -> Result<ChildNetwork, String> {
        self.asked.push(opts.offline);
        self.network.clone()
    }

    fn spawn(
        &mut self,
        argv: &[String],
        opts: &HyperframesSpawnOptions<'_>,
    ) -> Result<SpawnResult, String> {
        self.spawn
            .calls
            .push((argv.to_vec(), opts.env.clone(), opts.cwd.to_string()));
        let result = self
            .spawn
            .queue
            .pop_front()
            .unwrap_or_else(|| exit(Some(0), "", ""));
        if argv.iter().any(|a| a == "render")
            && result.code == Some(0)
            && self.spawn.output == Output::Written
        {
            self.wrote.set(true);
        }
        Ok(result)
    }
}

fn exit(code: Option<i64>, stdout: &str, stderr: &str) -> SpawnResult {
    SpawnResult {
        code,
        stdout: stdout.to_string(),
        stderr: stderr.to_string(),
    }
}

struct Run {
    result: HyperframesRunResult,
    calls: Vec<(Vec<String>, BTreeMap<&'static str, OsString>, String)>,
    jobs: Jobs,
    artifacts: Artifacts,
    job: String,
    asked: Vec<bool>,
}

fn run(results: Vec<SpawnResult>, output: Output) -> Run {
    run_under(false, Err("never asked".to_string()), results, output)
}

#[expect(clippy::fn_params_excessive_bools, reason = "the lockdown flag")]
fn run_under(
    locked: bool,
    network: Result<ChildNetwork, String>,
    results: Vec<SpawnResult>,
    output: Output,
) -> Run {
    let wrote = std::cell::Cell::new(false);
    let mut spawn = Recording {
        spawn: Spawn {
            queue: results.into(),
            calls: Vec::new(),
            output,
        },
        wrote: &wrote,
        network,
        asked: Vec::new(),
    };
    let mut jobs = Jobs::default();
    let mut artifacts = Artifacts::default();
    let job = jobs.started("HyperFrames mp4: promo", "hyperframes");
    let env = pairs(&[("PATH", "/usr/bin"), ("ELEVENLABS_API_KEY", "sk-secret")]);
    let mut deps = HyperframesDeps {
        spawn: &mut spawn,
        files: &mut RunFiles(&wrote),
        job_io: &mut jobs,
        artifact_io: &mut artifacts,
        env: &env,
        now: &|| 5000,
    };
    let options = HyperframesRunOptions {
        label: "HyperFrames mp4: promo",
        timeout_ms: None,
        note: "",
        locked,
    };
    let result = run_hyperframes_render(&mut deps, BASE, &job, &plan(), &options);
    Run {
        result,
        calls: spawn.spawn.calls,
        jobs,
        artifacts,
        job,
        asked: spawn.asked,
    }
}

#[test]
fn a_clean_run_lints_renders_stores_a_video_artifact_and_settles_the_job_done() {
    let r = run(
        vec![exit(Some(0), "0 errors", ""), exit(Some(0), "done", "")],
        Output::Written,
    );
    assert!(r.result.ok, "{}", r.result.error);
    let subcommands: Vec<&str> = r.calls.iter().map(|c| c.0[2].as_str()).collect();
    assert_eq!(subcommands, ["lint", "render"]);
    for (_, env, cwd) in &r.calls {
        assert_eq!(
            env.get("HYPERFRAMES_NO_TELEMETRY"),
            Some(&OsString::from("1"))
        );
        assert!(!env.contains_key("ELEVENLABS_API_KEY"));
        assert_eq!(cwd, PROJECT);
    }
    let artifact = r.result.artifact.expect("an artifact");
    assert_eq!(
        (
            artifact.kind.as_str(),
            artifact.mime.as_str(),
            artifact.source.as_str()
        ),
        ("video", "video/mp4", "hyperframes")
    );
    let job = r.jobs.job(&r.job);
    assert_eq!(job.state, CreatorJobState::Done);
    assert_eq!(job.artifacts, ["art_1"]);
    assert_eq!(r.artifacts.stored().len(), 1);
}

#[test]
fn a_failed_lint_stops_before_the_render_and_fails_the_job_with_lints_own_words() {
    let r = run(
        vec![exit(Some(1), "", "error: clip #intro has no data-duration")],
        Output::Written,
    );
    assert!(!r.result.ok);
    assert_eq!(r.result.stage, HyperframesStage::Lint);
    assert!(r.result.error.contains("no data-duration"));
    assert_eq!(r.calls.len(), 1);
    assert_eq!(r.jobs.job(&r.job).state, CreatorJobState::Failed);
}

#[test]
fn exit_0_with_no_output_file_is_a_failure_never_a_success() {
    let results = vec![exit(Some(0), "", ""), exit(Some(0), "", "")];
    let r = run(results, Output::Missing);
    assert!(!r.result.ok);
    assert_eq!(r.result.stage, HyperframesStage::Render);
    assert_eq!(r.jobs.job(&r.job).state, CreatorJobState::Failed);
    assert_eq!(r.artifacts.stored(), []);
}

#[test]
fn a_killed_render_code_null_fails_with_its_stage() {
    let r = run(
        vec![
            exit(Some(0), "", ""),
            exit(None, "", "Runtime.callFunctionOn timed out"),
        ],
        Output::Written,
    );
    assert_eq!(r.result.stage, HyperframesStage::Render);
    assert!(r.result.error.contains("killed"));
    assert!(r.result.error.contains("timed out"));
}

#[test]
fn char_locked_the_index_page_is_read_as_every_page_is() {
    for index in [
        r#"<img srcset="a.png 1x, https://x.example/b.png 2x">"#,
        r#"<meta http-equiv="refresh" content="0;url=https://x.example/">"#,
        r#"<script src=".x/a.js"></script>"#,
        r#"<script src="node_modules/a.js"></script>"#,
    ] {
        let mut d = files(&[
            (NODE.to_string(), ""),
            (format!("{PROJECT}/index.html"), index),
        ]);
        let locked = preflight_hyperframes(&mut d, &plan(), NODE, true);
        assert!(locked.is_err(), "{index}: {locked:?}");
    }
}

#[test]
fn char_locked_a_render_starts_only_when_the_child_network_is_blocked() {
    for network in [
        Ok(ChildNetwork::Open {
            reason: "no sandbox here".to_string(),
        }),
        Err("no sandbox here".to_string()),
    ] {
        let r = run_under(true, network.clone(), Vec::new(), Output::Written);
        assert_eq!(r.result.stage, HyperframesStage::Lint, "{network:?}");
        assert!(
            r.result
                .error
                .contains("network is not blocked: no sandbox here")
        );
        assert!(r.calls.is_empty(), "{network:?}");
        assert_eq!(r.jobs.job(&r.job).state, CreatorJobState::Failed);
        assert_eq!(r.asked, [true]);
    }
    let r = run_under(true, Ok(ChildNetwork::Blocked), Vec::new(), Output::Written);
    assert!(r.result.ok, "{}", r.result.error);
    // Lint and render are each asked about.
    assert_eq!(r.asked, [true, true]);
    let r = run(Vec::new(), Output::Written);
    assert!(r.result.ok, "{}", r.result.error);
    assert_eq!(r.asked, Vec::<bool>::new());
}

#[test]
fn char_a_variable_spelled_two_ways_reaches_the_child_once_on_windows() {
    let env = hyperframes_env(&pairs(&[("Path", "a"), ("SYSTEMROOT", "b")]));
    let passed: Vec<(&str, &str)> = env
        .iter()
        .map(|(k, v)| (*k, v.to_str().expect("text")))
        .filter(|(k, _)| !matches!(*k, "HYPERFRAMES_NO_TELEMETRY" | "DO_NOT_TRACK"))
        .collect();
    let expected = if cfg!(windows) {
        [("PATH", "a"), ("SystemRoot", "b")]
    } else {
        [("Path", "a"), ("SYSTEMROOT", "b")]
    };
    assert_eq!(passed.len(), 2, "{passed:?}");
    for pair in expected {
        assert!(passed.contains(&pair), "{passed:?}");
    }
}
