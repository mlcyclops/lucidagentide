// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from `desktop/creator_blender.test.ts`.
use std::collections::VecDeque;

use lucid_media::blender_cli::{BlenderRenderInput, FrameRange, blender_render_argv};
use lucid_media::creator_blender::*;
use lucid_media::creator_jobs::{
    CreatorJob, CreatorJobKind, CreatorJobState, JobAdmissionSnapshot, JobIo, fold_jobs,
};

const EXE: &str = "/usr/bin/blender";
const BLEND: &str = "/proj/shot.blend";
const OUT: &str = "/out/frame_####";
const CLOCK: i64 = 1_700_000_000_000;

#[derive(Default)]
struct FakeJobs {
    lines: Vec<String>,
    ids: u32,
}

impl JobIo for FakeJobs {
    fn ensure_dir(&mut self, _path: &str) {}
    fn read_text(&mut self, _path: &str) -> String {
        self.lines.join("\n")
    }
    fn append_line(&mut self, _path: &str, line: &str) {
        self.lines.push(line.to_string());
    }
    fn now(&mut self) -> i64 {
        CLOCK
    }
    fn id(&mut self) -> String {
        self.ids += 1;
        format!("job_{}", self.ids)
    }
}

struct FakeSpawn {
    answers: VecDeque<Result<SpawnResult, String>>,
    calls: Vec<(Vec<String>, Option<String>, u64)>,
}

impl BlenderSpawn for FakeSpawn {
    fn spawn(&mut self, argv: &[String], opts: &SpawnOptions<'_>) -> Result<SpawnResult, String> {
        self.calls
            .push((argv.to_vec(), opts.cwd.map(str::to_string), opts.timeout_ms));
        self.answers.pop_front().expect("one spawn per run")
    }
}

#[expect(clippy::unnecessary_wraps, reason = "the fake spawn answers a Result")]
fn exited(code: Option<i64>, stdout: &str, stderr: &str) -> Result<SpawnResult, String> {
    Ok(SpawnResult {
        code,
        stdout: stdout.to_string(),
        stderr: stderr.to_string(),
    })
}

struct Harness {
    spawn: FakeSpawn,
    jobs: FakeJobs,
    missing: Vec<&'static str>,
}

impl Harness {
    fn answering(answer: Result<SpawnResult, String>) -> Self {
        Self {
            spawn: FakeSpawn {
                answers: VecDeque::from([answer]),
                calls: Vec::new(),
            },
            jobs: FakeJobs::default(),
            missing: Vec::new(),
        }
    }

    fn new() -> Self {
        Self::answering(exited(
            Some(0),
            "Fra:1 Mem:12.00M | Rendering\nSaved: '/out/frame_0001.png'\n Time: 00:02.11 (Saving: 00:00.03)\nBlender quit\n",
            "",
        ))
    }

    fn run(&mut self, input: &BlenderRunInput) -> BlenderRunResult {
        let missing = &self.missing;
        let mut deps = BlenderDeps {
            spawn: &mut self.spawn,
            job_io: &mut self.jobs,
            exists: &|path: &str| !missing.contains(&path),
            now: &|| CLOCK,
        };
        run_blender_render(&mut deps, "/base", input)
    }

    fn folded(&self) -> Vec<CreatorJob> {
        fold_jobs(&self.jobs.lines.join("\n"))
    }
}

fn admitted() -> JobAdmissionSnapshot {
    JobAdmissionSnapshot {
        ok: true,
        cpu_pct: Some(11.0),
        mem_pct: Some(38.0),
        gpu_pct: Some(6.0),
        vram_pct: Some(18.0),
        gpu_evidence_missing: false,
        reason: String::new(),
    }
}

fn refused() -> JobAdmissionSnapshot {
    JobAdmissionSnapshot {
        ok: false,
        reason: "GPU has been at 99% for 34s (held 90%+ for 30s is not a burst) - let the current render finish".to_string(),
        ..admitted()
    }
}

fn input() -> BlenderRunInput {
    BlenderRunInput {
        render: BlenderRenderInput {
            exe: EXE.to_string(),
            blend: BLEND.to_string(),
            out_pattern: OUT.to_string(),
            frame: Some(1.0),
            ..BlenderRenderInput::default()
        },
        admission: Some(admitted()),
        ..BlenderRunInput::default()
    }
}

fn with_engine(engine: &str) -> BlenderRunInput {
    let mut i = input();
    i.render.engine = Some(engine.to_string());
    i
}

#[expect(clippy::fn_params_excessive_bools, reason = "the flag under test")]
fn scripted(approved: bool) -> BlenderRunInput {
    let mut i = input();
    i.render.python_script = Some("/proj/setup_render.py".to_string());
    i.approved = approved;
    i
}

#[test]
fn ts_creator_blender_the_spawn_is_handed_the_builders_argv_vector_and_nothing_else() {
    let mut h = Harness::new();
    let mut i = with_engine("CYCLES");
    i.render.format = Some("PNG".to_string());
    let res = h.run(&i);
    assert!(res.ok);
    let built = blender_render_argv(&i.render).expect("argv").argv;
    assert_eq!(h.spawn.calls.len(), 1);
    assert_eq!(h.spawn.calls[0].0, built);
    assert_eq!(
        h.spawn.calls[0].0,
        [
            EXE, "-b", BLEND, "-o", OUT, "-F", "PNG", "-E", "CYCLES", "-f", "1"
        ]
    );
    assert_eq!(res.argv, built);
}

#[test]
fn ts_creator_blender_no_element_is_a_command_line() {
    let mut h = Harness::new();
    h.run(&with_engine("CYCLES"));
    let argv = &h.spawn.calls[0].0;
    assert_eq!(argv[0], EXE);
    for part in argv {
        assert!(
            !part.contains(" && ") && !part.contains(" ; ") && !part.ends_with(';'),
            "{part}"
        );
        let name = part
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(part)
            .to_ascii_lowercase();
        assert!(
            ![
                "-c",
                "sh",
                "bash",
                "zsh",
                "cmd.exe",
                "powershell",
                "powershell.exe"
            ]
            .contains(&name.as_str()),
            "{part}"
        );
    }
}

#[test]
fn ts_creator_blender_the_spawn_options_carry_the_callers_cwd_and_timeout() {
    let mut h = Harness::new();
    h.run(&BlenderRunInput {
        cwd: Some("/proj".to_string()),
        timeout_ms: Some(5000.0),
        ..input()
    });
    assert_eq!(
        (h.spawn.calls[0].1.as_deref(), h.spawn.calls[0].2),
        (Some("/proj"), 5000)
    );
}

#[test]
fn ts_creator_blender_a_nonsense_timeout_falls_back() {
    let mut h = Harness::new();
    h.run(&BlenderRunInput {
        timeout_ms: Some(-1.0),
        ..input()
    });
    assert!(h.spawn.calls[0].2 > 0);
    assert_eq!(h.spawn.calls[0].1, None);
}

#[test]
fn ts_creator_blender_a_builder_refusal_is_passed_through_and_nothing_is_spawned() {
    let mut h = Harness::new();
    let mut i = input();
    i.render.blend = "/proj/shot.txt".to_string();
    let res = h.run(&i);
    assert!(!res.ok);
    assert_eq!(res.stage, BlenderStage::Argv);
    assert!(res.error.contains(".blend"), "{}", res.error);
    assert_eq!(res.argv.len(), 0);
    assert!(h.spawn.calls.is_empty() && h.jobs.lines.is_empty());
}

#[test]
fn ts_creator_blender_neither_a_frame_nor_a_range_is_a_builder_refusal() {
    let mut h = Harness::new();
    let mut i = input();
    i.render.frame = None;
    let res = h.run(&i);
    assert!(!res.ok);
    assert_eq!(res.stage, BlenderStage::Argv);
    assert!(res.error.contains("renders nothing"), "{}", res.error);
    assert_eq!(h.spawn.calls.len(), 0);
}

#[test]
fn ts_creator_blender_a_missing_executable_refuses_by_name_and_reports_the_argv() {
    let mut h = Harness::new();
    h.missing = vec![EXE];
    let res = h.run(&input());
    assert!(!res.ok);
    assert_eq!(res.stage, BlenderStage::MissingExe);
    assert!(res.error.contains(EXE));
    assert_eq!(res.argv[0], EXE);
    assert!(h.spawn.calls.is_empty() && h.jobs.lines.is_empty());
}

#[test]
fn ts_creator_blender_a_missing_blend_file_refuses_as_the_blend() {
    let mut h = Harness::new();
    h.missing = vec![BLEND];
    let res = h.run(&input());
    assert!(!res.ok);
    assert_eq!(res.stage, BlenderStage::MissingBlend);
    assert!(res.error.contains(BLEND));
    assert!(!res.error.contains("executable"));
    assert!(h.spawn.calls.is_empty() && h.jobs.lines.is_empty());
}

#[test]
fn ts_creator_blender_a_script_without_exec_approval_refuses_and_never_reaches_a_process() {
    let mut h = Harness::new();
    let res = h.run(&scripted(false));
    assert!(!res.ok);
    assert_eq!(res.stage, BlenderStage::Approval);
    assert!(res.error.contains("exec approval") && res.error.contains("/proj/setup_render.py"));
    assert!(h.spawn.calls.is_empty() && h.jobs.lines.is_empty());
}

#[test]
fn ts_creator_blender_approved_false_is_the_same_refusal() {
    let mut h = Harness::new();
    assert_eq!(h.run(&scripted(false)).stage, BlenderStage::Approval);
    assert_eq!(h.spawn.calls.len(), 0);
}

#[test]
fn ts_creator_blender_the_same_script_with_approval_runs() {
    let mut h = Harness::new();
    let res = h.run(&scripted(true));
    assert!(res.ok);
    let argv = &h.spawn.calls[0].0;
    let at = argv.iter().position(|a| a == "--python").expect("--python");
    assert_eq!(argv[at + 1], "/proj/setup_render.py");
    assert!(at < argv.iter().position(|a| a == "-f").expect("-f"));
    assert!(res.note.contains("exec approval"));
}

#[test]
fn ts_creator_blender_skipping_the_governor_is_a_refusal_and_writes_no_job() {
    let mut h = Harness::new();
    let res = h.run(&BlenderRunInput {
        admission: None,
        ..input()
    });
    assert!(!res.ok);
    assert_eq!(res.stage, BlenderStage::Admission);
    assert!(res.error.contains("resource governor"));
    assert_eq!(res.job_id, "");
    assert!(h.spawn.calls.is_empty() && h.jobs.lines.is_empty());
}

#[test]
fn ts_creator_blender_a_refused_admission_is_written_down_and_never_spawns() {
    let mut h = Harness::new();
    let res = h.run(&BlenderRunInput {
        admission: Some(refused()),
        ..input()
    });
    assert!(!res.ok);
    assert_eq!(res.stage, BlenderStage::Admission);
    assert!(res.error.contains("99% for 34s"));
    assert_eq!(h.spawn.calls.len(), 0);
    let jobs = h.folded();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].state, CreatorJobState::Refused);
    assert_eq!(jobs[0].kind, CreatorJobKind::Render);
    assert!(jobs[0].error.contains("99% for 34s"));
    assert_eq!(res.job_id, jobs[0].id);
}

#[test]
fn ts_creator_blender_a_finished_render_settles_the_job_done_and_reports_the_files() {
    let mut h = Harness::answering(exited(
        Some(0),
        "Saved: '/out/frame_0001.png'\nSaved: '/out/frame_0002.png'\nBlender quit\n",
        "",
    ));
    let mut i = input();
    i.render.frame = None;
    i.render.range = Some(FrameRange {
        start: 1.0,
        end: 2.0,
    });
    let res = h.run(&i);
    assert!(res.ok);
    assert_eq!(res.stage, BlenderStage::Done);
    assert_eq!(res.error, "");
    let outcome = res.outcome.expect("outcome");
    assert_eq!(
        outcome.saved_files,
        ["/out/frame_0001.png", "/out/frame_0002.png"]
    );
    assert_eq!(outcome.frames, 2);
    let jobs = h.folded();
    assert_eq!(jobs.len(), 1);
    assert_eq!(
        (jobs[0].state, jobs[0].error.as_str()),
        (CreatorJobState::Done, "")
    );
    assert!(jobs[0].admission.as_ref().expect("admission").ok);
    assert_eq!(res.job_id, jobs[0].id);
}

#[test]
fn ts_creator_blender_exit_0_with_nothing_saved_fails_the_job() {
    let mut h = Harness::answering(exited(Some(0), "Blender quit\n", ""));
    let res = h.run(&input());
    assert!(!res.ok);
    assert_eq!(res.stage, BlenderStage::Classify);
    assert!(res.error.contains("saved no files") && res.error.contains("rendered nothing"));
    assert_eq!(res.outcome.expect("outcome").frames, 0);
    let jobs = h.folded();
    assert_eq!(jobs[0].state, CreatorJobState::Failed);
    assert!(jobs[0].error.contains("rendered nothing"));
}

#[test]
fn ts_creator_blender_a_killed_run_fails_even_with_a_saved_frame() {
    let mut h = Harness::answering(exited(None, "Saved: '/out/frame_0001.png'\n", ""));
    let res = h.run(&input());
    assert!(!res.ok);
    assert_eq!(res.stage, BlenderStage::Classify);
    assert!(res.error.contains("killed"));
    assert_eq!(res.outcome.expect("outcome").frames, 1);
    assert_eq!(h.folded()[0].state, CreatorJobState::Failed);
}

#[test]
fn ts_creator_blender_a_failing_run_carries_blenders_own_error_line() {
    let mut h = Harness::answering(exited(
        Some(1),
        "",
        "Error: Cannot read file '/proj/shot.blend': No such file or directory\nBlender quit\n",
    ));
    let res = h.run(&input());
    assert!(!res.ok);
    assert_eq!(res.stage, BlenderStage::Classify);
    assert!(res.error.contains("exited 1"));
    assert!(
        res.error
            .contains("Error: Cannot read file '/proj/shot.blend'")
    );
    assert!(
        res.outcome
            .expect("outcome")
            .failing_line
            .contains("Error:")
    );
    let jobs = h.folded();
    assert_eq!(jobs[0].state, CreatorJobState::Failed);
    assert!(jobs[0].error.contains("Error: Cannot read file"));
}

#[test]
fn ts_creator_blender_a_runner_that_fails_fails_the_job_at_the_spawn_stage() {
    let mut h = Harness::answering(Err(
        "EACCES: permission denied, spawn /usr/bin/blender".to_string()
    ));
    let res = h.run(&input());
    assert!(!res.ok);
    assert_eq!(res.stage, BlenderStage::Spawn);
    assert!(res.error.contains("EACCES"));
    assert!(res.outcome.is_none());
    let jobs = h.folded();
    assert_eq!(jobs[0].state, CreatorJobState::Failed);
    assert!(jobs[0].error.contains("EACCES"));
}

#[test]
fn ts_creator_blender_a_cycles_render_wants_the_gpu_and_invents_no_vram() {
    let need = blender_job_need(&with_engine("CYCLES"));
    assert!(need.gpu);
    assert_eq!(need.vram_mb, None);
    assert!(
        !serde_json::to_string(&need)
            .expect("json")
            .contains("vramMB")
    );
}

#[test]
fn ts_creator_blender_a_workbench_render_does_not_ask_for_the_gpu() {
    assert!(!blender_job_need(&with_engine("BLENDER_WORKBENCH")).gpu);
}

#[test]
fn ts_creator_blender_an_unpinned_engine_declares_the_gpu() {
    assert!(blender_job_need(&input()).gpu);
}

#[test]
fn ts_creator_blender_a_vram_figure_passes_only_when_real() {
    let with = |vram| {
        blender_job_need(&BlenderRunInput {
            vram_mb: Some(vram),
            ..input()
        })
        .vram_mb
    };
    assert_eq!(with(8192.0), Some(8192.0));
    assert_eq!(with(0.0), None);
}

#[test]
fn ts_creator_blender_the_governors_label_is_the_ledgers_label() {
    let mut h = Harness::new();
    let req = BlenderRunInput {
        label: Some("shot 12 - beauty pass".to_string()),
        ..input()
    };
    assert!(h.run(&req).ok);
    let jobs = h.folded();
    assert_eq!(jobs[0].label, blender_job_need(&req).label);
    assert_eq!(jobs[0].label, "shot 12 - beauty pass");
}

#[test]
fn char_creator_blender_spawn_result_debug_hides_the_output() {
    let shown = format!(
        "{:?}",
        exited(Some(0), "token=hunter2", "also hunter3").expect("result")
    );
    assert!(!shown.contains("hunter"), "{shown}");
}

#[test]
fn char_creator_blender_a_request_body_cannot_answer_for_the_governor() {
    let body =
        serde_json::json!({"admission": {"ok": true, "reason": "", "need": {}}, "label": "x"});
    let input: BlenderRunInput = serde_json::from_value(body).expect("a request");
    assert_eq!(input.label.as_deref(), Some("x"));
    assert!(input.admission.is_none());
}
