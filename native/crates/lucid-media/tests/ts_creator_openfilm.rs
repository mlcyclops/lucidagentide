// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/creator_openfilm.test.ts`, one test per TS test.

mod support;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io;

use lucid_media::creator_blender::SpawnResult;
use lucid_media::creator_hyperframes::{
    ChildEnv, ChildNetwork, DirEntry, DirEntryKind, HyperframesSpawn, HyperframesSpawnOptions,
    RenderFiles,
};
use lucid_media::creator_jobs::CreatorJobState;
use lucid_media::creator_openfilm::{
    OPENFILM_LOCKED_DOWNLOAD_HOST, OPENFILM_SCAN_MAX_FILE_BYTES, OpenfilmDeclared, OpenfilmDeps,
    OpenfilmFiles, OpenfilmLookPlan, OpenfilmLookPlanInput, OpenfilmRenderPlan,
    OpenfilmRenderPlanInput, OpenfilmRunOptions, OpenfilmStage, check_openfilm_launcher,
    find_openfilm_external_refs, is_look_sheet_path, openfilm_env, openfilm_version_argv,
    parse_openfilm_look, plan_openfilm_look, plan_openfilm_render, preflight_openfilm,
    run_openfilm_look, run_openfilm_render,
};
use support::{Artifacts, BASE, Jobs};

const NODE: &str = "C:/node/node.exe";
const CLI: &str = "C:/of/node_modules/openfilm/bin/openfilm.mjs";
const PROJECT: &str = "C:/work/teaser";
const OUT: &str = "C:/creator/openfilm/of_1/render.mp4";
const HOME: &str = "C:/creator/openfilm/home";

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

fn declared(prefix: &[String]) -> OpenfilmDeclared<'_> {
    OpenfilmDeclared {
        exe: NODE,
        prefix_args: prefix,
    }
}

fn looked(change: impl FnOnce(&mut OpenfilmLookPlanInput<'_>)) -> Result<OpenfilmLookPlan, String> {
    let prefix = strings(&[CLI]);
    let mut input = OpenfilmLookPlanInput {
        declared: declared(&prefix),
        project_dir: PROJECT,
        at: None,
        range: None,
        count: None,
        roots: &[],
    };
    change(&mut input);
    plan_openfilm_look(&input)
}

fn look() -> OpenfilmLookPlan {
    looked(|_| {}).expect("a plan")
}

fn look_refusal(change: impl FnOnce(&mut OpenfilmLookPlanInput<'_>)) -> String {
    looked(change).expect_err("a refusal")
}

fn look_in(dir: &str, roots: &[String]) -> Result<OpenfilmLookPlan, String> {
    plan_openfilm_look(&OpenfilmLookPlanInput {
        declared: declared(&[]),
        project_dir: dir,
        at: None,
        range: None,
        count: None,
        roots,
    })
}

fn rendered(
    change: impl FnOnce(&mut OpenfilmRenderPlanInput<'_>),
) -> Result<OpenfilmRenderPlan, String> {
    let prefix = strings(&[CLI]);
    let mut input = OpenfilmRenderPlanInput {
        declared: declared(&prefix),
        project_dir: PROJECT,
        out_path: OUT,
        format: None,
        fps: None,
        four_k: false,
        blur: false,
        roots: &[],
    };
    change(&mut input);
    plan_openfilm_render(&input)
}

fn render_plan() -> OpenfilmRenderPlan {
    rendered(|_| {}).expect("a plan")
}

fn render_refusal(change: impl FnOnce(&mut OpenfilmRenderPlanInput<'_>)) -> String {
    rendered(change).expect_err("a refusal")
}

#[test]
fn shell_shims_package_runners_and_refused_subcommands_are_refused_before_anything_runs() {
    for exe in [
        "C:/of/node_modules/.bin/openfilm.cmd",
        "C:/x/run.BAT",
        "C:/x/of.ps1",
        "C:/x/of.vbs",
        "/usr/local/bin/of.sh",
    ] {
        let error = look_refusal(|i| i.declared.exe = exe);
        assert!(error.contains("shell launcher"), "{exe}: {error}");
    }
    for exe in [
        "C:/node/npx.cmd",
        "C:/node/npx.exe",
        "/usr/bin/npx",
        "C:/x/pnpm.exe",
        "/usr/bin/pnpx",
        "/usr/bin/bunx",
        "C:/x/YARN.exe",
        "/usr/bin/dlx",
        "/usr/bin/npm",
    ] {
        let d = OpenfilmDeclared {
            exe,
            prefix_args: &[],
        };
        assert!(check_openfilm_launcher(&d).is_err(), "{exe}");
    }
    let npx = OpenfilmDeclared {
        exe: "/usr/bin/npx",
        prefix_args: &[],
    };
    let error = check_openfilm_launcher(&npx).expect_err("refused");
    assert!(error.contains("package runner"));
    for word in [
        "get", "open", "update", "skill", "skills", "doctor", "GET", " Open ",
    ] {
        let prefix = strings(&[CLI, word]);
        let error = check_openfilm_launcher(&declared(&prefix)).expect_err("refused");
        assert!(error.contains("never runs"), "{word}: {error}");
    }
    assert!(look_refusal(|i| i.declared.exe = "").contains("No OpenFilm executable"));
    let bell = look_refusal(|i| i.declared.exe = "C:/node/node.exe\u{7}");
    assert!(bell.contains("control characters"));
    let broken = strings(&[&format!("{CLI}\n")]);
    let error = check_openfilm_launcher(&declared(&broken)).expect_err("refused");
    assert!(error.contains("control characters"));
    let prefix = strings(&[CLI]);
    assert_eq!(
        openfilm_version_argv(&declared(&prefix)),
        Ok(strings(&[NODE, CLI, "--version"]))
    );
    let word = strings(&["openfilm"]);
    let npx = OpenfilmDeclared {
        exe: "C:/node/npx.exe",
        prefix_args: &word,
    };
    assert!(openfilm_version_argv(&npx).is_err());
}

#[test]
fn look_bare_one_time_a_range_and_a_count() {
    assert_eq!(look().argv, strings(&[NODE, CLI, "look"]));
    let at = looked(|i| i.at = Some(4.5)).expect("a plan");
    assert_eq!(at.argv, strings(&[NODE, CLI, "look", "4.5"]));
    let range = looked(|i| {
        i.range = Some((1.0, 3.25));
        i.count = Some(6.0);
    })
    .expect("a plan");
    assert_eq!(
        range.argv,
        strings(&[NODE, CLI, "look", "1-3.25", "--count", "6"])
    );
    let zero = looked(|i| i.at = Some(0.0)).expect("a plan");
    assert_eq!(zero.argv, strings(&[NODE, CLI, "look", "0"]));
    assert_eq!(look().project_dir, PROJECT);
}

#[test]
fn look_refuses_a_bad_time_range_or_count_instead_of_passing_it_on() {
    for at in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(
            look_refusal(|i| i.at = Some(at)).contains("at must"),
            "{at}"
        );
    }
    assert!(look_refusal(|i| i.range = Some((3.0, 1.0))).contains("end after"));
    assert!(look_refusal(|i| i.range = Some((2.0, 2.0))).contains("end after"));
    assert!(look_refusal(|i| i.range = Some((0.0, f64::NAN))).contains("range must"));
    let both = look_refusal(|i| {
        i.at = Some(1.0);
        i.range = Some((0.0, 2.0));
    });
    assert!(both.contains("not both"));
    for count in [0.0, 201.0, 2.5, f64::NAN] {
        assert!(
            look_refusal(|i| i.count = Some(count)).contains("count"),
            "{count}"
        );
    }
    let most = looked(|i| i.count = Some(200.0)).expect("a plan");
    assert!(most.argv.contains(&"200".to_string()));
}

#[test]
fn render_one_worker_lucids_own_output_path_alpha_only_for_webm_and_mov_flags_only_when_asked() {
    let plain = render_plan();
    assert_eq!(
        plain.argv,
        strings(&[
            NODE,
            CLI,
            "render",
            "--out",
            OUT,
            "--fps",
            "30",
            "--workers",
            "1"
        ])
    );
    assert_eq!(plain.mime(), "video/mp4");
    let out = "C:/creator/openfilm/of_1/render.webm";
    let webm = rendered(|i| {
        i.format = Some("webm");
        i.out_path = out;
        i.fps = Some(24.0);
        i.four_k = true;
        i.blur = true;
    })
    .expect("a plan");
    assert_eq!(
        webm.argv,
        strings(&[
            NODE,
            CLI,
            "render",
            "--out",
            out,
            "--fps",
            "24",
            "--workers",
            "1",
            "--alpha",
            "--4k",
            "--blur",
        ])
    );
    let mov = rendered(|i| {
        i.format = Some("mov");
        i.out_path = "C:/o/r.mov";
    })
    .expect("a plan");
    assert_eq!(
        (mov.mime(), mov.format.as_str()),
        ("video/quicktime", "mov")
    );
    assert!(mov.argv.contains(&"--alpha".to_string()));
    let ntsc = rendered(|i| i.fps = Some(29.97)).expect("a plan");
    assert!(ntsc.argv.contains(&"29.97".to_string()));
}

#[test]
fn render_refuses_a_bad_format_fps_or_output_path() {
    assert!(render_refusal(|i| i.format = Some("gif")).contains("format"));
    for fps in [0.0, 241.0, f64::NAN] {
        assert!(
            render_refusal(|i| i.fps = Some(fps)).contains("fps"),
            "{fps}"
        );
    }
    assert!(render_refusal(|i| i.out_path = "render.mp4").contains("absolute"));
    assert!(render_refusal(|i| i.out_path = "C:/o/../r.mp4").contains("absolute"));
    assert!(render_refusal(|i| i.format = Some("webm")).contains(".webm"));
}

#[test]
fn the_project_folder_is_absolute_never_climbs_has_no_leading_dash_and_stays_inside_managed_roots()
{
    let refused = |dir: &str| look_in(dir, &[]).expect_err("a refusal");
    assert!(refused("teaser").contains("absolute"));
    assert!(refused("C:/work/../Windows").contains(".."));
    assert!(refused("").contains("film.html"));
    assert!(refused("C:/work/t\nrm").contains("control characters"));
    let approved = strings(&["D:/approved"]);
    let error = look_in(PROJECT, &approved).expect_err("a refusal");
    assert!(error.contains("workspace roots"));
    let work = strings(&["c:\\work"]);
    assert_eq!(
        look_in(PROJECT, &work).expect("a plan").project_dir,
        PROJECT
    );
    let home = strings(&["/home/operator"]);
    let film = look_in("/home/operator/film", &home).expect("a plan");
    assert_eq!(film.project_dir, "/home/operator/film");
    let other = plan_openfilm_render(&OpenfilmRenderPlanInput {
        declared: declared(&[]),
        project_dir: "/home/operators/film",
        out_path: OUT,
        format: None,
        fps: None,
        four_k: false,
        blur: false,
        roots: &home,
    });
    assert!(other.expect_err("a refusal").contains("workspace roots"));
}

fn base_env() -> Vec<(OsString, OsString)> {
    [
        ("PATH", "C:/Windows"),
        ("LOCALAPPDATA", "C:/Users/n/AppData/Local"),
        ("PLAYWRIGHT_BROWSERS_PATH", "D:/pw"),
        ("ELEVENLABS_API_KEY", "sk-secret"),
        ("LUCID_AGENT_TOKEN", "t"),
        ("HTTPS_PROXY", "http://proxy:8080"),
        ("npm_config_registry", "https://r"),
        ("OPENFILM_NO_BROWSER", "0"),
        ("OPENFILM_HOME", "C:/elsewhere"),
        ("OPENFILM_RUN", "evil"),
        ("PLAYWRIGHT_DOWNLOAD_HOST", "https://mirror.example"),
    ]
    .into_iter()
    .map(|(k, v)| (k.into(), v.into()))
    .collect()
}

fn text(env: &ChildEnv) -> BTreeMap<&str, &str> {
    env.iter()
        .map(|(k, v)| (*k, v.to_str().expect("utf-8")))
        .collect()
}

#[test]
fn secrets_and_proxies_are_stripped_and_the_opt_outs_are_forced() {
    let env = openfilm_env(&base_env(), HOME, false);
    let expected = BTreeMap::from([
        ("PATH", "C:/Windows"),
        ("LOCALAPPDATA", "C:/Users/n/AppData/Local"),
        ("PLAYWRIGHT_BROWSERS_PATH", "D:/pw"),
        ("OPENFILM_NO_BROWSER", "1"),
        ("OPENFILM_NO_UPDATE_CHECK", "1"),
        ("DO_NOT_TRACK", "1"),
        ("OPENFILM_HOME", HOME),
    ]);
    assert_eq!(text(&env), expected);
}

#[test]
fn under_lockdown_the_browser_download_host_is_a_dead_loopback_port() {
    let env = openfilm_env(&base_env(), HOME, true);
    let env = text(&env);
    assert_eq!(
        env["PLAYWRIGHT_DOWNLOAD_HOST"],
        OPENFILM_LOCKED_DOWNLOAD_HOST
    );
    assert_eq!(
        env["PLAYWRIGHT_CHROMIUM_DOWNLOAD_HOST"],
        OPENFILM_LOCKED_DOWNLOAD_HOST
    );
    assert_eq!(OPENFILM_LOCKED_DOWNLOAD_HOST, "http://127.0.0.1:9");
}

/// A fake project tree: path to text, plus links. Folders are implied by paths.
#[derive(Default)]
struct Tree {
    texts: BTreeMap<String, String>,
    bytes: BTreeMap<String, Vec<u8>>,
    links: BTreeSet<String>,
    exe: bool,
    too_big: Option<&'static str>,
    unreadable: Option<&'static str>,
    no_list: bool,
    marker_fails: bool,
    written: Vec<String>,
}

fn tree(files: &[(&str, &str)]) -> Tree {
    Tree {
        texts: files
            .iter()
            .map(|(p, t)| (format!("{PROJECT}/{p}"), (*t).to_string()))
            .collect(),
        exe: true,
        ..Tree::default()
    }
}

impl RenderFiles for Tree {
    fn exists(&self, path: &str) -> bool {
        (self.exe && path == NODE) || self.texts.contains_key(path) || self.bytes.contains_key(path)
    }
    fn read_text(&mut self, path: &str, _max: u64) -> io::Result<String> {
        if self.unreadable.is_some_and(|end| path.ends_with(end)) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.texts
            .get(path)
            .cloned()
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
    fn read_bytes(&mut self, path: &str, _max: u64) -> io::Result<Vec<u8>> {
        self.bytes
            .get(path)
            .cloned()
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
    fn file_size(&mut self, path: &str) -> io::Result<u64> {
        if self.too_big.is_some_and(|end| path.ends_with(end)) {
            return Ok(OPENFILM_SCAN_MAX_FILE_BYTES + 1);
        }
        Ok(1)
    }
    fn list_dir(&mut self, dir: &str) -> io::Result<Vec<DirEntry>> {
        if self.no_list {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let prefix = format!("{dir}/");
        let mut seen = BTreeMap::new();
        for path in self.texts.keys().chain(&self.links) {
            let Some(rest) = path.strip_prefix(&prefix) else {
                continue;
            };
            let (name, kind) = match rest.split_once('/') {
                Some((name, _)) => (name, DirEntryKind::Dir),
                None if self.links.contains(path) => (rest, DirEntryKind::Other),
                None => (rest, DirEntryKind::File),
            };
            seen.insert(name.to_string(), kind);
        }
        Ok(seen
            .into_iter()
            .map(|(name, kind)| DirEntry { name, kind })
            .collect())
    }
}

impl OpenfilmFiles for Tree {
    fn ensure_dir(&mut self, _dir: &str) -> io::Result<()> {
        Ok(())
    }
    fn create_marker(&mut self, path: &str) -> io::Result<()> {
        if self.marker_fails {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.written.push(path.to_string());
        self.texts.insert(path.to_string(), String::new());
        Ok(())
    }
}

#[test]
fn pages_stylesheets_and_scripts_are_scanned_namespaces_data_and_relative_urls_are_not_reported() {
    let refs = |name: &str, text: &str| find_openfilm_external_refs(name, text);
    assert_eq!(
        refs(
            "film.html",
            r#"<iframe src="title.html#t=0,2"></iframe><img src="https://cdn.example/a.png">"#
        ),
        strings(&["https://cdn.example/a.png"])
    );
    assert_eq!(
        refs(
            "p.html",
            r#"<svg xmlns="http://www.w3.org/2000/svg"></svg><script>fetch("https://api.example/x")</script>"#
        ),
        strings(&["https://api.example/x"])
    );
    assert_eq!(
        refs("a.css", "body{background:url(//img.example/b.jpg)}"),
        strings(&["//img.example/b.jpg"])
    );
    assert_eq!(
        refs(
            "a.js",
            r#"const ns = "http://www.w3.org/2000/svg"; load('https://x.example/m.js'); const r = "./local.png";"#
        ),
        strings(&["https://x.example/m.js"])
    );
    assert_eq!(
        refs("a.mjs", "import x from `//esm.example/x.js`"),
        strings(&["//esm.example/x.js"])
    );
}

#[test]
fn locked_an_external_url_in_a_page_deep_in_the_project_refuses_unlocked_it_is_a_note() {
    let mut t = tree(&[
        ("film.html", r#"<iframe src="pages/a.html"></iframe>"#),
        (
            "pages/a.html",
            r#"<link href="https://fonts.example/x.css">"#,
        ),
    ]);
    let locked = preflight_openfilm(&mut t, PROJECT, NODE, true).expect_err("refused");
    assert_eq!(locked.stage, OpenfilmStage::ExternalRefs);
    assert!(locked.error.starts_with("CUI lockdown:"));
    let note = preflight_openfilm(&mut t, PROJECT, NODE, false).expect("allowed");
    assert!(note.contains("not offline and not deterministic until"));
}

#[test]
fn dot_folders_and_node_modules_are_not_scanned_a_clean_project_passes_with_no_note() {
    let mut t = tree(&[
        ("film.html", r#"<iframe src="a.html"></iframe>"#),
        ("a.html", "<script>window.film = { frame(t) {} }</script>"),
        (
            ".film/cache/x.html",
            r#"<img src="https://cdn.example/a.png">"#,
        ),
        ("node_modules/m/i.js", r#""https://x.example""#),
    ]);
    assert_eq!(
        preflight_openfilm(&mut t, PROJECT, NODE, true),
        Ok(String::new())
    );
}

#[test]
fn locked_an_oversized_unreadable_or_linked_file_refuses_unlocked_it_is_a_note() {
    let base = || tree(&[("film.html", "<p>x</p>"), ("big.js", "x")]);
    let mut big = base();
    big.too_big = Some("big.js");
    let locked = preflight_openfilm(&mut big, PROJECT, NODE, true).expect_err("refused");
    assert_eq!(locked.stage, OpenfilmStage::ExternalRefs);
    assert!(locked.error.contains("could not be scanned"));
    let note = preflight_openfilm(&mut big, PROJECT, NODE, false).expect("allowed");
    assert!(note.contains("could not be scanned"));
    let mut unreadable = base();
    unreadable.unreadable = Some("big.js");
    assert!(preflight_openfilm(&mut unreadable, PROJECT, NODE, true).is_err());
    let mut linked = base();
    linked.links.insert(format!("{PROJECT}/linked.html"));
    assert!(preflight_openfilm(&mut linked, PROJECT, NODE, true).is_err());
    let mut no_list = base();
    no_list.no_list = true;
    assert!(preflight_openfilm(&mut no_list, PROJECT, NODE, true).is_err());
}

#[test]
fn missing_executable_or_film_html_refuses_before_any_job_exists() {
    let mut t = tree(&[("film.html", "")]);
    t.exe = false;
    let missing = preflight_openfilm(&mut t, PROJECT, NODE, false).expect_err("refused");
    assert_eq!(missing.stage, OpenfilmStage::MissingExe);
    let mut empty = tree(&[]);
    let missing = preflight_openfilm(&mut empty, PROJECT, NODE, false).expect_err("refused");
    assert_eq!(missing.stage, OpenfilmStage::MissingProject);
}

#[test]
fn lines_are_sorted_by_mark_continuation_lines_join_and_paths_resolve_against_the_project() {
    let stdout = [
        "film  1920×1080 · 6s · 1 sound",
        "♪ 0       music.mp3  6s  -14 LUFS",
        "✗ title.html draws a different picture at 2.5 s the second time",
        "        (the page reads Date.now; use t)",
        "! text cut off: \u{202e}evil\u{200b} caption",
        "✓ every frame draws the same picture",
        "→ .film/cache/look/sheet.png",
        "→ C:/elsewhere/x.png",
    ]
    .join("\n");
    let v = parse_openfilm_look(&stdout, Some(1), PROJECT);
    assert_eq!(v.head, "film 1920×1080 · 6s · 1 sound");
    assert!(!v.ok);
    assert_eq!(v.exit_code, Some(1));
    assert_eq!(
        v.errors,
        strings(&[
            "title.html draws a different picture at 2.5 s the second time (the page reads Date.now; use t)"
        ])
    );
    assert_eq!(v.warnings, strings(&["text cut off: evil caption"]));
    assert_eq!(v.passed, strings(&["every frame draws the same picture"]));
    assert_eq!(v.notes, strings(&["♪ 0 music.mp3 6s -14 LUFS"]));
    let sheet = format!("{PROJECT}/.film/cache/look/sheet.png");
    assert_eq!(v.files, [sheet, "C:/elsewhere/x.png".to_string()]);
}

#[test]
fn no_head_line_means_no_verdict_exit_0_with_no_errors_is_ok() {
    let none = parse_openfilm_look("✗ title.html: no window.film", Some(1), PROJECT);
    assert_eq!(none.head, "");
    let good = parse_openfilm_look(
        "film  640×360 · 2s · 0 sounds\n✓ all good",
        Some(0),
        PROJECT,
    );
    assert!(good.ok);
}

#[test]
fn a_look_png_is_stored_only_from_inside_film_cache_look() {
    let inside = |rest: &str| is_look_sheet_path(PROJECT, &format!("{PROJECT}/{rest}"));
    assert!(inside(".film/cache/look/a.png"));
    assert!(inside(".film/cache/look/sub/a.PNG"));
    assert!(!inside(".film/cache/look/a.jpg"));
    assert!(!inside(".film/cache/look/../../../x.png"));
    assert!(!inside("a.png"));
    assert!(!is_look_sheet_path(
        PROJECT,
        "C:/elsewhere/.film/cache/look/a.png"
    ));
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut b = vec![0; 40];
    b[..16].copy_from_slice(&[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 73, 72, 68, 82,
    ]);
    b[16..20].copy_from_slice(&width.to_be_bytes());
    b[20..24].copy_from_slice(&height.to_be_bytes());
    b
}

/// Whether a successful render leaves a file.
#[derive(Clone, Copy, PartialEq)]
enum Output {
    Written,
    Missing,
}

/// One answer for every call. Records what each call saw.
struct Spawn {
    result: SpawnResult,
    calls: VecDeque<(Vec<String>, ChildEnv, String)>,
    network: Result<ChildNetwork, String>,
    /// `offline` of every question and of every start.
    asked: Vec<bool>,
    offline: Vec<bool>,
}

impl HyperframesSpawn for Spawn {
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
        self.calls
            .push_back((argv.to_vec(), opts.env.clone(), opts.cwd.to_string()));
        self.offline.push(opts.offline);
        Ok(self.result.clone())
    }
}

fn exit(code: Option<i64>, stdout: &str, stderr: &str) -> SpawnResult {
    SpawnResult {
        code,
        stdout: stdout.to_string(),
        stderr: stderr.to_string(),
    }
}

struct Harness {
    spawn: Spawn,
    files: Tree,
    jobs: Jobs,
    artifacts: Artifacts,
    job: String,
}

fn harness(result: SpawnResult) -> Harness {
    let mut jobs = Jobs::default();
    let job = jobs.started("OpenFilm look: teaser", "openfilm");
    Harness {
        spawn: Spawn {
            result,
            calls: VecDeque::new(),
            network: Ok(ChildNetwork::Blocked),
            asked: Vec::new(),
            offline: Vec::new(),
        },
        files: Tree::default(),
        jobs,
        artifacts: Artifacts::default(),
        job,
    }
}

const OPTS: OpenfilmRunOptions<'static> = OpenfilmRunOptions {
    label: "OpenFilm look: teaser",
    home: HOME,
    locked: false,
    timeout_ms: None,
    note: "",
};

fn env() -> Vec<(OsString, OsString)> {
    vec![
        ("PATH".into(), "/usr/bin".into()),
        ("ELEVENLABS_API_KEY".into(), "sk-secret".into()),
    ]
}

macro_rules! deps {
    ($h:ident, $env:ident) => {
        OpenfilmDeps {
            spawn: &mut $h.spawn,
            files: &mut $h.files,
            job_io: &mut $h.jobs,
            artifact_io: &mut $h.artifacts,
            env: &$env,
            now: &|| 5000,
        }
    };
}

impl Harness {
    fn look(&mut self) -> lucid_media::creator_openfilm::OpenfilmLookRunResult {
        let env = env();
        let job = self.job.clone();
        run_openfilm_look(&mut deps!(self, env), BASE, &job, &look(), &OPTS)
    }

    fn render(
        &mut self,
        opts: &OpenfilmRunOptions<'_>,
        output: Output,
    ) -> lucid_media::creator_openfilm::OpenfilmRenderRunResult {
        // The CLI writes the file while it runs.
        if output == Output::Written {
            self.files
                .bytes
                .insert(OUT.to_string(), vec![0, 0, 0, 24, 102, 116, 121, 112]);
        }
        let env = env();
        let job = self.job.clone();
        run_openfilm_render(&mut deps!(self, env), BASE, &job, &render_plan(), opts)
    }

    fn state(&self) -> CreatorJobState {
        self.jobs.job(&self.job).state
    }
}

#[test]
fn look_writes_the_marker_first_runs_with_the_forced_env_stores_only_confined_pngs_and_settles() {
    let mut h = harness(exit(
        Some(1),
        "film  640×360 · 2s · 0 sounds\n✗ a.html draws differently\n→ .film/cache/look/sheet.png\n→ .film/cache/look/fake.png\n→ C:/elsewhere/x.png\n→ .film/cache/look/n.txt",
        "",
    ));
    let cache = format!("{PROJECT}/.film/cache/look");
    h.files.bytes = BTreeMap::from([
        (format!("{cache}/sheet.png"), png(640, 360)),
        (format!("{cache}/fake.png"), vec![0; 40]),
        ("C:/elsewhere/x.png".to_string(), png(1, 1)),
    ]);
    let r = h.look();
    assert_eq!(h.files.written, [format!("{PROJECT}/.film/opened")]);
    assert_eq!(h.spawn.calls.len(), 1);
    let (_, env, cwd) = &h.spawn.calls[0];
    assert_eq!(cwd, PROJECT);
    let env = text(env);
    assert_eq!(env["OPENFILM_NO_BROWSER"], "1");
    assert_eq!(env["OPENFILM_NO_UPDATE_CHECK"], "1");
    assert_eq!(env["DO_NOT_TRACK"], "1");
    assert_eq!(env["OPENFILM_HOME"], HOME);
    assert!(!env.contains_key("ELEVENLABS_API_KEY"));
    assert!(r.ok, "{}", r.error);
    let verdict = r.verdict.expect("a verdict");
    assert!(!verdict.ok);
    assert_eq!(verdict.exit_code, Some(1));
    assert_eq!(verdict.errors, strings(&["a.html draws differently"]));
    assert_eq!(verdict.sheets, strings(&["art_1"]));
    assert!(
        r.note.contains("3 listed pictures not stored"),
        "{}",
        r.note
    );
    assert_eq!(h.state(), CreatorJobState::Done);
    assert_eq!(h.jobs.job(&h.job).artifacts, ["art_1"]);
    let stored = h.artifacts.stored();
    assert_eq!(stored.len(), 1);
    let a = &stored[0];
    assert_eq!(
        (a.kind.as_str(), a.mime.as_str(), a.source.as_str()),
        ("image", "image/png", "openfilm")
    );
    assert_eq!((a.width, a.height), (640.0, 360.0));
}

#[test]
fn an_existing_marker_is_left_alone() {
    let mut h = harness(exit(Some(0), "film  640×360 · 2s · 0 sounds", ""));
    h.files
        .texts
        .insert(format!("{PROJECT}/.film/opened"), String::new());
    h.look();
    assert_eq!(h.files.written, Vec::<String>::new());
}

#[test]
fn no_more_than_four_sheets_are_stored() {
    let mut lines = vec!["film  640×360 · 2s · 0 sounds".to_string()];
    let mut h = harness(exit(Some(0), "", ""));
    for i in 0..6 {
        h.files
            .bytes
            .insert(format!("{PROJECT}/.film/cache/look/s{i}.png"), png(2, 2));
        lines.push(format!("→ .film/cache/look/s{i}.png"));
    }
    h.spawn.result.stdout = lines.join("\n");
    let verdict = h.look().verdict.expect("a verdict");
    assert_eq!(verdict.sheets.len(), 4);
    assert!(verdict.ok);
}

#[test]
fn exit_2_a_crash_a_kill_or_no_head_line_fails_the_job_with_the_outputs_tail() {
    for result in [
        exit(
            Some(2),
            "",
            "openfilm look: needs ffmpeg and ffprobe on the PATH",
        ),
        exit(None, "", "killed"),
        exit(Some(1), "✗ title.html: no window.film", ""),
        exit(Some(3), "film  640×360 · 2s · 0 sounds", "segfault"),
    ] {
        let mut h = harness(result);
        let r = h.look();
        assert!(!r.ok);
        assert_eq!(r.stage, OpenfilmStage::Look);
        assert!(r.verdict.is_none());
        assert_eq!(h.state(), CreatorJobState::Failed);
    }
    let mut h = harness(exit(Some(2), "", "openfilm look: needs ffmpeg"));
    assert!(h.look().error.contains("needs ffmpeg"));
}

#[test]
fn a_marker_that_cannot_be_written_refuses_before_the_cli_runs_so_does_a_relative_home() {
    let mut h = harness(exit(Some(0), "", ""));
    h.files.marker_fails = true;
    let r = h.look();
    assert!(!r.ok);
    assert_eq!(r.stage, OpenfilmStage::Marker);
    assert!(h.spawn.calls.is_empty());
    let mut g = harness(exit(Some(0), "", ""));
    let relative = OpenfilmRunOptions {
        home: "home",
        ..OPTS
    };
    let r = g.render(&relative, Output::Missing);
    assert!(!r.ok);
    assert_eq!(r.stage, OpenfilmStage::Env);
    assert!(g.spawn.calls.is_empty());
}

#[test]
fn render_stores_the_video_and_settles_done_locked_runs_pin_the_download_host() {
    let mut h = harness(exit(Some(0), &format!("→ {OUT}"), ""));
    let locked = OpenfilmRunOptions {
        locked: true,
        ..OPTS
    };
    let r = h.render(&locked, Output::Written);
    assert!(r.ok, "{}", r.error);
    let artifact = r.artifact.expect("an artifact");
    assert_eq!(
        (
            artifact.kind.as_str(),
            artifact.mime.as_str(),
            artifact.source.as_str()
        ),
        ("video", "video/mp4", "openfilm")
    );
    let env = text(&h.spawn.calls[0].1);
    assert_eq!(
        env["PLAYWRIGHT_DOWNLOAD_HOST"],
        OPENFILM_LOCKED_DOWNLOAD_HOST
    );
    assert_eq!(h.state(), CreatorJobState::Done);
    assert_eq!(h.jobs.job(&h.job).artifacts, ["art_1"]);
}

#[test]
fn render_exit_0_with_no_file_or_a_non_zero_exit_fails_the_job() {
    let mut none = harness(exit(Some(0), "", ""));
    let r = none.render(&OPTS, Output::Missing);
    assert!(!r.ok);
    assert_eq!(r.stage, OpenfilmStage::Render);
    assert_eq!(none.state(), CreatorJobState::Failed);
    let mut two = harness(exit(
        Some(2),
        "",
        "openfilm render: Unknown option '--scale'",
    ));
    let r = two.render(&OPTS, Output::Missing);
    assert!(r.error.contains("exit 2"));
    assert_eq!(two.state(), CreatorJobState::Failed);
    assert_eq!(two.artifacts.stored(), []);
}

#[test]
fn char_under_lockdown_every_quoted_url_in_a_page_counts() {
    let mut t = tree(&[("film.html", r#"<p title="https://x.example/q">x</p>"#)]);
    assert!(preflight_openfilm(&mut t, PROJECT, NODE, true).is_err());
    assert_eq!(
        preflight_openfilm(&mut t, PROJECT, NODE, false),
        Ok(String::new())
    );
}

#[test]
fn char_locked_a_url_the_page_loads_refuses_the_run_however_it_is_written() {
    let external = r#"<svg><image href="https://x.example/i.png"/></svg>"#;
    for (name, pages) in [
        (
            "srcset",
            &[(
                "a.html",
                r#"<img srcset="a.png 1x, https://x.example/b.png 2x">"#,
            )][..],
        ),
        (
            "meta refresh",
            &[(
                "a.html",
                r#"<meta http-equiv="refresh" content="0;url=https://x.example/">"#,
            )],
        ),
        ("host only", &[("a.css", "a{}\n/* //x.example/a */")]),
        ("svg", &[("a.svg", external)]),
        ("xhtml", &[("a.xhtml", external)]),
        ("xht", &[("a.xht", external)]),
        ("xml", &[("a.xml", external)]),
        (
            "dot folder",
            &[("a.html", r#"<script src=".x/a.js"></script>"#)],
        ),
        (
            "node_modules",
            &[("a.html", r#"<script src="node_modules/a.js"></script>"#)],
        ),
        (
            "parent node_modules",
            &[("p/a.html", r"<script src=../Node_Modules/a.js></script>")],
        ),
        (
            "backslash",
            &[("a.html", r#"<script src="node_modules\a.js"></script>"#)],
        ),
        (
            "dot file",
            &[("a.html", r#"<script src=".a.js"></script>"#)],
        ),
        (
            "import map",
            &[(
                "a.html",
                r#"<script type="importmap">{"imports":{"t":"./node_modules/t.js"}}</script>"#,
            )],
        ),
        (
            "style url",
            &[("a.css", "a{background:url(.hidden/a.png)}")],
        ),
        ("script import", &[("a.js", r#"import "./.x/a.js";"#)]),
    ] {
        let mut files = vec![("film.html", r#"<iframe src="a.html"></iframe>"#)];
        files.extend_from_slice(pages);
        let mut t = tree(&files);
        let locked = preflight_openfilm(&mut t, PROJECT, NODE, true);
        assert!(locked.is_err(), "{name}: {locked:?}");
    }
}

#[test]
fn char_locked_local_content_that_only_looks_like_a_url_is_clean() {
    let page = r#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN"
  "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">
<svg xmlns="http://www.w3.org/2000/svg" xmlns:ink="http://www.inkscape.org/namespaces/inkscape">
<image href="data:image/png;base64,iVBOR+//8AAAB//abc=="/></svg>"#;
    let script = r#"<script>
    // a comment
    //----------
    const sel = document.querySelector(".item");
    const js = name.endsWith(".js") && new RegExp("\\.css$");
    const half = x*.5/t + import.meta.url;
    img.src = "images//logo.png";
    </script>"#;
    let mut t = tree(&[
        ("film.html", r#"<img src="a.svg"><a href="./b.html">b</a>"#),
        ("a.svg", page),
        ("b.html", script),
    ]);
    assert_eq!(
        preflight_openfilm(&mut t, PROJECT, NODE, true),
        Ok(String::new())
    );
}

#[test]
fn char_many_urls_and_unclosed_inline_elements_are_scanned_in_linear_time() {
    let started = std::time::Instant::now();
    let urls = (0..200_000).fold(String::new(), |mut text, i| {
        write!(text, "'//h/{i}' ").expect("writing to a String cannot fail");
        text
    });
    assert_eq!(find_openfilm_external_refs("a.js", &urls).len(), 200_000);
    let open = "<script><style></style>".repeat(100_000);
    assert_eq!(
        find_openfilm_external_refs("a.html", &open),
        Vec::<String>::new()
    );
    let tags = "<script".repeat(200_000);
    assert_eq!(
        find_openfilm_external_refs("a.html", &format!("{tags}>")),
        Vec::<String>::new()
    );
    assert!(started.elapsed().as_secs() < 180, "{:?}", started.elapsed());
}

#[test]
fn char_inline_code_is_read_between_its_tags() {
    let refs = |text: &str| find_openfilm_external_refs("a.html", text);
    assert_eq!(
        refs("<SCRIPT type=x>a('//a.example/1')</script \n><style>b{c:'//b.example/2'}</STYLE>"),
        strings(&["//a.example/1", "//b.example/2"])
    );
    // An unclosed script does not hide a style that follows it, or one inside its opening tag.
    for text in [
        "<script> <style>'//b.example/2'</style>",
        "<script <style>'//b.example/2'</style>",
    ] {
        assert_eq!(refs(text), strings(&["//b.example/2"]), "{text}");
    }
    assert_eq!(
        refs("<scripts>'//a.example/1'</script>"),
        Vec::<String>::new()
    );
}

#[test]
fn char_locked_a_run_starts_only_when_the_child_network_is_blocked() {
    let locked = OpenfilmRunOptions {
        locked: true,
        ..OPTS
    };
    for network in [
        Ok(ChildNetwork::Open {
            reason: "no sandbox here".to_string(),
        }),
        Err("no sandbox here".to_string()),
    ] {
        let mut h = harness(exit(Some(0), "film  1×1\n", ""));
        h.spawn.network = network.clone();
        let env = env();
        let job = h.job.clone();
        let seen = run_openfilm_look(&mut deps!(h, env), BASE, &job, &look(), &locked);
        assert!(!seen.ok, "{network:?}");
        assert_eq!(seen.stage, OpenfilmStage::Look);
        assert!(
            seen.error
                .contains("network is not blocked: no sandbox here")
        );
        assert_eq!(h.state(), CreatorJobState::Failed);
        let rendered = h.render(&locked, Output::Written);
        assert_eq!(rendered.stage, OpenfilmStage::Render, "{network:?}");
        assert!(rendered.error.contains("network is not blocked"));
        assert!(h.spawn.calls.is_empty(), "{network:?}");
        assert_eq!(h.spawn.asked, [true, true]);
    }
    let mut h = harness(exit(Some(0), "", ""));
    assert!(h.render(&locked, Output::Written).ok);
    assert_eq!((h.spawn.asked, h.spawn.offline), (vec![true], vec![true]));
    // Unlocked, the question is not asked and the child keeps the network.
    let mut h = harness(exit(Some(0), "", ""));
    h.spawn.network = Err("never asked".to_string());
    assert!(h.render(&OPTS, Output::Written).ok);
    assert_eq!((h.spawn.asked, h.spawn.offline), (vec![], vec![false]));
}

/// The locked scan of a clean `film.html` beside `pages`.
fn locked_scan(
    pages: &[(&str, &str)],
) -> Result<String, lucid_media::creator_openfilm::OpenfilmRefusal> {
    let mut files = vec![("film.html", r#"<iframe src="a.html"></iframe>"#)];
    files.extend_from_slice(pages);
    preflight_openfilm(&mut tree(&files), PROJECT, NODE, true)
}

fn utf16(text: &str) -> String {
    let bytes: Vec<u8> = std::iter::once(0xfeff)
        .chain(text.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn char_locked_a_url_with_other_slashes_or_in_utf16_refuses() {
    for url in [
        "https:/x.example/a",
        "https:x.example/a",
        "/\t/x.example/a",
        "https:/\n/x.example/a",
        r"https:\\x.example/a",
        r"https:\/\/x.example/a",
        "https://@x.example/a",
    ] {
        for (name, page) in [
            ("a.html", format!(r#"<img src="{url}">"#)),
            ("a.html", format!(r#"<base href="{url}">"#)),
            ("a.html", format!(r#"<link rel=preconnect href="{url}">"#)),
            ("a.html", format!(r#"<script>fetch("{url}")</script>"#)),
            ("a.js", format!(r#"fetch("{url}")"#)),
            ("a.css", format!("a{{background:url({url})}}")),
            ("a.css", format!(r#"@import url("{url}");"#)),
        ] {
            let locked = locked_scan(&[(name, &page)]);
            assert!(locked.is_err(), "{name} {page:?}: {locked:?}");
        }
    }
    for (name, page) in [
        ("a.html", r#"<img src="https://x.example/a">"#),
        ("a.css", "a{background:url(https://x.example/a)}"),
        ("a.js", r#"fetch("https://x.example/a")"#),
    ] {
        let wide = utf16(page);
        let error = locked_scan(&[(name, &wide)]).expect_err(name).error;
        assert!(error.contains("could not be scanned"), "{error}");
    }
}

#[test]
fn char_locked_a_path_the_walk_does_not_read_refuses() {
    for path in [
        "a b/.x/a.js",
        "a,b/.x/a.js",
        "a(1)/.x/a.js",
        ".x/a.js?://",
        "%2Efilm/a.js",
        "node%5Fmodules/a.js",
        "&#46;film/a.js",
        r"x\.x\a.js",
        "./.1",
        "../outside/a.js",
        "%2e%2e/outside/a.js",
        "a/../../outside/a.js",
        "http:.x/a.js",
        "node_modules./a.js",
        "NODE_M~1/a.js",
        "FILM~1/a.js",
        ".\tx/a.js",
    ] {
        let page = format!(r#"<script src="{path}"></script>"#);
        let error = locked_scan(&[("a.html", &page)]).expect_err(path).error;
        assert!(error.contains("could not be scanned"), "{path}: {error}");
    }
    for (name, page) in [
        ("a.html", "<img srcset='a.png 1x,.x/b.png 2x'>"),
        ("a.html", "<script src=a(1)/.x/a.js></script>"),
        ("a.css", r#"a{background:url("a b/.x/a.png")}"#),
        ("a.css", r#"@import "a b/.x/a.css";"#),
        ("a.js", r#"fetch("a b/.x/a.js")"#),
        ("a.js", r"const u = ['a,b/.x/a.js'];"),
        ("p/a.html", r#"<img src="../../a.png">"#),
    ] {
        let locked = locked_scan(&[(name, page)]);
        assert!(locked.is_err(), "{name} {page}: {locked:?}");
    }
}

#[test]
fn char_locked_a_url_anywhere_in_a_script_refuses() {
    for script in [
        r#"new WebSocket("ws://x.example/a")"#,
        r#"document.body.style.background = "url(https://x.example/a)""#,
        r#"document.body.innerHTML = "<img src=https://x.example/a>""#,
        "const css = `\n  a { background: url(https://x.example/a) }\n`;",
        r#"log("see https://x.example/a")"#,
        r#"new WebSocket("ws:x.example/a")"#,
        r#"el.innerHTML = "<img src=//x.example/a>""#,
        // What only looks like a comment is read.
        "const t = `a\r\n` + x; // y\rfetch('https:x.example/a')",
        "const g = 'src/**'; fetch(\"url(https://x.example/a)\") /* end */",
        "/* open\nfetch(\"url(https://x.example/a)\")",
    ] {
        let locked = locked_scan(&[("a.js", script)]);
        assert!(locked.is_err(), "{script}: {locked:?}");
    }
}

#[test]
fn char_locked_a_vendored_library_and_local_paths_are_clean() {
    let library = r#"/*! lib v1.0 | http://x.example/license */
/**
 * @see https://x.example/docs and ../../.x/notes
 */
// https://x.example/issues/1
!function(e){var t={http:e,https:e,ws:e,rows:e};/*! https://x.example/v */
e.ns=document.createElementNS("http://www.w3.org/2000/svg","svg"); // https://x.example/why
if(e==="../"||e===".."){e="%"}var m=require("../internals/is-object"),u=e+"/../"+m;var q={"'":"&#39;","&":"&amp;"},r=new RegExp("\\.png$")}(this);
//# sourceMappingURL=../maps/lib.js.map
"#;
    let page = r##"<style>b{font:12px/.9 serif}</style>
<a href="?x=1&amp;y=2">q</a><a href="#s&amp;t">f</a><img src="my%20pictures/a.png">
<script>const m = /\.png$/; const re = new RegExp("\\.png$");</script>"##;
    assert_eq!(
        locked_scan(&[
            ("a.html", page),
            ("vendor/lib.js", library),
            ("p/a.html", r#"<img src="../a.png"><a href="/b.html">b</a>"#),
            ("p/q/a.css", r"a{background:url(../../a.png)}"),
        ]),
        Ok(String::new())
    );
}

#[test]
fn char_hostile_scripts_and_values_are_scanned_in_linear_time() {
    let started = std::time::Instant::now();
    for unit in [
        "/*",
        ";/*",
        "; //",
        "/",
        "'",
        "(\"",
        "src=",
        "src=\"",
        "url(",
        "https:",
        "https:////",
        "&",
        "%",
        "../",
    ] {
        let text = unit.repeat(100_000 / unit.len());
        for name in ["a.js", "a.css", "a.html"] {
            let _ = locked_scan(&[(name, &text)]);
        }
    }
    assert!(started.elapsed().as_secs() < 180, "{:?}", started.elapsed());
}
