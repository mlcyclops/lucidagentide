// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the gate and outcome cases of `desktop/renderer/creator_video.test.ts`.

use lucid_api::creator::{OpenfilmJobView, OpenfilmLookVerdictView};
use lucid_ui::creator_video::{
    AvatarForm, EndpointChoice, LookLineKind, OpenfilmAction, Tone, avatar_job_tone,
    hyperframes_render_block, look_card, openfilm_block, openfilm_job_outcome, video_render_block,
};
use serde_json::{Value, json};

fn endpoint(refused: Option<&str>) -> Vec<EndpointChoice> {
    vec![EndpointChoice {
        id: "box".into(),
        refused: refused.map(Into::into),
    }]
}

fn form(endpoints: &[EndpointChoice]) -> AvatarForm<'_> {
    AvatarForm {
        busy: "",
        endpoints,
        endpoint_id: "box",
        template_path: "/t/a.mp4",
        text: "Hello",
        voice: "v1",
    }
}

fn block(f: &AvatarForm<'_>) -> String {
    video_render_block(f).unwrap_or_default()
}

#[test]
fn a_complete_form_may_render() {
    assert_eq!(video_render_block(&form(&endpoint(None))), None);
}

#[test]
fn the_cui_refusal_outranks_missing_fields() {
    let eps = endpoint(Some("not a DGX enclave"));
    let mut f = form(&eps);
    f.text = "";
    f.template_path = "";
    assert_eq!(block(&f), "Refused under CUI lockdown: not a DGX enclave");
}

#[test]
fn each_missing_input_names_itself() {
    let eps = endpoint(None);
    let ok = form(&eps);
    assert_eq!(
        block(&form(&[])),
        "No dgx-avatar endpoint is declared. Import one from the Private AI Platform or connect one under Integrations."
    );
    assert_eq!(
        block(&AvatarForm {
            endpoint_id: "gone",
            ..ok
        }),
        "Pick a dgx-avatar endpoint."
    );
    assert_eq!(
        block(&AvatarForm {
            template_path: "",
            ..ok
        }),
        "Pick a template (a portrait video or image on the DGX box)."
    );
    assert_eq!(
        block(&AvatarForm { text: "   ", ..ok }),
        "Write what the avatar should say."
    );
    assert_eq!(
        block(&AvatarForm { voice: "", ..ok }),
        "Pick a voice for the dots-tts narration."
    );
    assert_eq!(
        block(&AvatarForm {
            busy: "Rendering...",
            ..ok
        }),
        "Rendering..."
    );
}

#[test]
fn hyperframes_gate() {
    assert_eq!(hyperframes_render_block(None, "C:/comp"), None);
    assert_eq!(
        hyperframes_render_block(None, " ").as_deref(),
        Some("Enter the HyperFrames project directory (the folder holding index.html).")
    );
    assert_eq!(
        hyperframes_render_block(Some("x"), "").as_deref(),
        Some("Refused under CUI lockdown: x")
    );
}

#[test]
fn openfilm_gate_order() {
    use OpenfilmAction::{Look, Render};
    assert_eq!(openfilm_block(None, "C:/film", 30.0, Render), None);
    assert_eq!(openfilm_block(None, "C:/film", 30.0, Look), None);
    for action in [Look, Render] {
        assert_eq!(
            openfilm_block(Some("external refs"), "", 0.0, action).as_deref(),
            Some("Refused under CUI lockdown: external refs")
        );
        assert_eq!(
            openfilm_block(None, "  ", 30.0, action).as_deref(),
            Some("Enter the OpenFilm project directory (the folder holding film.html).")
        );
    }
}

#[test]
fn fps_gates_only_a_render() {
    for fps in [0.0, 241.0, 29.5, f64::NAN] {
        assert_eq!(
            openfilm_block(None, "d", fps, OpenfilmAction::Render).as_deref(),
            Some("FPS must be a whole number from 1 to 240.")
        );
        assert_eq!(openfilm_block(None, "d", fps, OpenfilmAction::Look), None);
    }
    for fps in [1.0, 240.0] {
        assert_eq!(openfilm_block(None, "d", fps, OpenfilmAction::Render), None);
    }
}

fn verdict_json() -> Value {
    json!({"ok": false, "exitCode": 1, "head": "film 6s", "errors": ["page error"], "warnings": ["cut off"],
           "passed": ["same t"], "notes": ["theme.mp3"], "sheets": ["art-1"]})
}

fn passing_json() -> Value {
    let mut v = verdict_json();
    v["ok"] = json!(true);
    v
}

fn verdict(v: Value) -> OpenfilmLookVerdictView {
    serde_json::from_value(v).expect("verdict")
}

fn job(kind: &str, state: &str, error: &str, artifacts: &[&str], look: &Value) -> OpenfilmJobView {
    serde_json::from_value(
        json!({"jobId": "j1", "kind": kind, "state": state, "error": error,
        "artifacts": artifacts, "look": look}),
    )
    .expect("job")
}

#[track_caller]
fn check(j: &OpenfilmJobView, want: (bool, &str, Tone)) {
    let o = openfilm_job_outcome(j);
    assert_eq!(
        (o.settled, o.status.as_str(), o.tone),
        want,
        "{job:?}",
        job = j.job_id
    );
}

#[test]
fn unsettled_and_unknown_jobs() {
    check(
        &job("render", "running", "", &[], &Value::Null),
        (false, "OpenFilm render running (job j1).", Tone::Plain),
    );
    check(
        &job("look", "queued", "", &[], &Value::Null),
        (false, "OpenFilm look queued (job j1).", Tone::Plain),
    );
    check(
        &job("render", "unknown", "", &[], &Value::Null),
        (
            true,
            "OpenFilm render job j1 is no longer known to the engine.",
            Tone::Error,
        ),
    );
}

#[test]
fn refused_and_failed_jobs() {
    check(
        &job("render", "refused", "CUI lockdown", &[], &Value::Null),
        (true, "OpenFilm render refused: CUI lockdown", Tone::Error),
    );
    let failed = job("look", "failed", "", &[], &verdict_json());
    check(
        &failed,
        (true, "OpenFilm look failed: no reason given", Tone::Error),
    );
    assert_eq!(
        openfilm_job_outcome(&failed).look,
        Some(verdict(verdict_json()))
    );
    check(
        &job("render", "cancelled", "stop", &[], &Value::Null),
        (true, "OpenFilm render cancelled: stop", Tone::Error),
    );
}

#[test]
fn a_finished_render_hands_over_its_video() {
    let done = job("render", "done", "", &["vid-1", "vid-2"], &Value::Null);
    check(
        &done,
        (
            true,
            "OpenFilm render complete; the video is in the Creator library.",
            Tone::Ok,
        ),
    );
    assert_eq!(
        openfilm_job_outcome(&done).artifact_id.as_deref(),
        Some("vid-1")
    );
    check(
        &job("render", "done", "", &[], &Value::Null),
        (
            true,
            "OpenFilm render finished but stored no video.",
            Tone::Error,
        ),
    );
}

#[test]
fn a_finished_look() {
    check(
        &job("look", "done", "", &[], &Value::Null),
        (
            true,
            "OpenFilm look finished; the engine restarted since, so the verdict is gone. Run Look again.",
            Tone::Error,
        ),
    );
    let ok = job("look", "done", "", &[], &passing_json());
    check(
        &ok,
        (
            true,
            "Look passed: the same t drew the same picture.",
            Tone::Ok,
        ),
    );
    assert_eq!(
        openfilm_job_outcome(&ok).look,
        Some(verdict(passing_json()))
    );
    check(
        &job("look", "done", "", &[], &verdict_json()),
        (true, "Look found film errors.", Tone::Error),
    );
}

#[test]
fn verdict_card_order() {
    let card = look_card(&verdict(verdict_json()));
    assert_eq!(card.verdict, "Look found errors: film 6s");
    let line = |k, t: &str| (k, t.to_owned());
    assert_eq!(
        card.lines,
        [
            line(LookLineKind::Error, "page error"),
            line(LookLineKind::Warning, "cut off"),
            line(LookLineKind::Passed, "Passed: same t"),
            line(LookLineKind::Note, "theme.mp3"),
        ]
    );
    let mut v = passing_json();
    v["head"] = json!("");
    let v: OpenfilmLookVerdictView = serde_json::from_value(v).expect("verdict");
    assert_eq!(look_card(&v).verdict, "Look passed");
}

#[test]
fn avatar_job_colors() {
    assert_eq!(avatar_job_tone("done"), Tone::Ok);
    for s in ["failed", "cancelled", "refused"] {
        assert_eq!(avatar_job_tone(s), Tone::Error);
    }
    assert_eq!(avatar_job_tone("running"), Tone::Plain);
}
