// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Recent jobs and the audio library (rows CREATOR-220..226, 228..233, 316, 379..384, 386). The
//! ledgers in `jobs.json` and `library.json` were written by `desktop/creator_jobs.ts` and
//! `desktop/creator_library.ts`.

#[expect(dead_code, reason = "each Creator test crate uses its own part")]
mod creator_fake;

use creator_fake::{
    App, Fake, REGISTRY, TALL, UNLOCKED, count, edited, has, hover, studio_sized, toasts,
};
use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::creator::CreatorArea;
use lucid_ui_kit::widgets::ToastTone;
use serde_json::{Value, json};

const JOBS: &str = include_str!("../src/areas/creator/fixtures/jobs.json");
const LIBRARY: &str = include_str!("../src/areas/creator/fixtures/library.json");
const JOBS_ROUTE: &str = "GET /api/creator/jobs";
const CANCEL: &str = "POST /api/creator/jobs";
const CHANGE: &str = "POST /api/creator/library";
/// One second after the fixtures' last ledger line.
const NOW: f64 = 1_791_468_012_000.0;

fn registry() -> String {
    edited(UNLOCKED, |data| {
        let library: Value = serde_json::from_str(LIBRARY).expect("fixture");
        // No providers: the jobs and the library stay inside the test window.
        data["providers"] = json!([]);
        data["tracks"] = library["tracks"].clone();
        data["stats"] = library["stats"].clone();
    })
}

fn engine() -> Fake {
    let fake = Fake::with_registry(&registry());
    fake.on(JOBS_ROUTE, JOBS);
    fake.on(CANCEL, r#"{"ok":true,"data":{}}"#);
    fake.on(CHANGE, r#"{"ok":true,"data":{}}"#);
    fake
}

fn studio(engine: &Fake) -> App {
    studio_sized(CreatorArea::with_clock(NOW), engine, TALL)
}

fn job_id(label: &str) -> String {
    let v: Value = serde_json::from_str(JOBS).expect("fixture");
    let jobs = v["data"]["jobs"].as_array().expect("jobs");
    let job = jobs.iter().find(|j| j["label"] == label).expect("job");
    job["id"].as_str().expect("id").to_owned()
}

fn track(title: &str) -> Value {
    let v: Value = serde_json::from_str(LIBRARY).expect("fixture");
    let tracks = v["tracks"].as_array().expect("tracks");
    tracks
        .iter()
        .find(|t| t["title"] == title)
        .expect("track")
        .clone()
}

fn press(h: &mut App, label: &str) {
    h.get_by_label(label).click();
    h.run();
}

fn type_into(h: &mut App, role: Role, label: &str, text: &str) {
    h.get_by_role_and_label(role, label).focus();
    h.run();
    h.get_by_role_and_label(role, label).type_text(text);
    h.run();
}

/// CREATOR-220, 379: each job with its kind, state, duration, artifacts and the governor's words.
#[test]
fn jobs_show_what_ran() {
    let h = studio(&engine());
    h.get_by_label("Recent jobs");
    for label in [
        "sdxl_base.safetensors - neon alley",
        "probe comfyui",
        "avatar intro",
        "walk cycle sheet",
        "loop preview",
    ] {
        h.get_by_label(label);
    }
    for text in [
        "done",
        "failed",
        "refused",
        "running",
        "running (stopping)",
        "1.5s",
        "0.5s",
        "2 artifacts",
        "admitted at cpu 12%, mem 41%, gpu --%",
        "The GPU is at 99% (limit 85%).",
        "unauthorized: http://127.0.0.1:8188 refused the credential.",
    ] {
        h.get_by_label(text);
    }
}

/// CREATOR-221.
#[test]
fn job_counts() {
    let h = studio(&engine());
    for chip in ["2 active", "1 done", "1 failed", "1 refused"] {
        h.get_by_label(chip);
    }
    let quiet = edited(JOBS, |data| {
        data["stats"] = json!({"total": 1, "active": 0, "done": 1, "failed": 0, "refused": 0});
    });
    let fake = engine();
    fake.on(JOBS_ROUTE, &quiet);
    let h = studio(&fake);
    h.get_by_label("0 active");
    assert!(h.query_by_label("0 failed").is_none());
    assert!(h.query_by_label("0 refused").is_none());
}

/// CREATOR-222, 380: Stop asks the engine; only a running job that was not asked has the button.
#[test]
fn stopping_a_job() {
    let fake = engine();
    let mut h = studio(&fake);
    assert_eq!(h.query_all_by_label_contains("Stop ").count(), 1);
    press(&mut h, "Stop walk cycle sheet");
    assert_eq!(
        fake.bodies(CANCEL),
        [json!({ "cancel": job_id("walk cycle sheet") })]
    );
    assert_eq!(
        toasts(&h),
        [(
            "Stop requested".to_owned(),
            "The job settles once the runner confirms it stopped.".to_owned(),
            ToastTone::Ok
        )]
    );
    assert_eq!(fake.count(JOBS_ROUTE), 2);

    let fake = engine();
    fake.on(CANCEL, r#"{"ok":false,"error":"That job already done."}"#);
    let mut h = studio(&fake);
    press(&mut h, "Stop walk cycle sheet");
    assert_eq!(
        toasts(&h),
        [(
            "Stop".to_owned(),
            "That job already done.".to_owned(),
            ToastTone::Warn
        )]
    );
}

/// CREATOR-223, and a ledger that cannot be read says so instead of "no jobs".
#[test]
fn no_jobs_and_unread_jobs() {
    let fake = engine();
    fake.on(
        JOBS_ROUTE,
        r#"{"ok":true,"data":{"jobs":[],"stats":{"total":0,"active":0,"done":0,"failed":0,"refused":0}}}"#,
    );
    let h = studio(&fake);
    assert!(has(&h, "No Creator jobs yet."));
    let fake = engine();
    fake.fail(JOBS_ROUTE, "connection refused");
    let h = studio(&fake);
    h.get_by_label("Creator jobs could not be read.");
    assert!(!has(&h, "No Creator jobs yet."));
}

#[test]
fn only_the_newest_twelve_jobs_are_drawn() {
    let many = edited(JOBS, |data| {
        let one = data["jobs"][0].clone();
        let jobs: Vec<Value> = (0..20)
            .map(|i| {
                let mut j = one.clone();
                j["id"] = json!(format!("job{i}"));
                j["label"] = json!(format!("job number {i}"));
                j
            })
            .collect();
        data["jobs"] = json!(jobs);
    });
    let fake = engine();
    fake.on(JOBS_ROUTE, &many);
    let h = studio(&fake);
    h.get_by_label("job number 11");
    assert!(h.query_by_label("job number 12").is_none());
}

/// CREATOR-224, 229, 316, 386: the totals, and each track with its lineage and details.
#[test]
fn tracks_and_totals() {
    let mut h = studio(&engine());
    for chip in ["3 tracks", "1 remixes", "1 reviewed", "7.9 MB"] {
        h.get_by_label(chip);
    }
    h.get_by_label("Neon harbour");
    h.get_by_label("Neon harbour (remix)");
    h.get_by_label("elevenlabs");
    h.get_by_label("remix");
    h.get_by_label("3.2 MB");
    h.get_by_label("synthwave");
    assert!(
        h.query_by_label("seventh-tag").is_none(),
        "six tags at most"
    );
    h.get_by_label("slow synthwave with a harbour bell");
    h.get_by_label("Bell is too loud after the bridge.");
    assert_eq!(count(&h, "v2"), 1);
    hover(&mut h, "v2");
    assert!(has(&h, "2 versions in this chain, oldest first"));
}

/// CREATOR-226.
#[test]
fn an_empty_library() {
    let h = studio_sized(CreatorArea::default(), &Fake::with_registry(UNLOCKED), TALL);
    assert!(has(&h, "No tracks yet. Add a song you generated anywhere"));
    h.get_by_label("0 tracks");
}

/// CREATOR-228, 383: the stars show the rating and set it.
#[test]
fn rating_a_track() {
    let fake = engine();
    let mut h = studio(&fake);
    let on = |h: &App, n: u8| {
        let label = format!("Rate {n} of 5: Neon harbour");
        h.get_by_label(&label).accesskit_node().toggled() == Some(Toggled::True)
    };
    assert!(on(&h, 4) && !on(&h, 5));
    press(&mut h, "Rate 2 of 5: Neon harbour");
    assert_eq!(
        fake.bodies(CHANGE),
        [json!({ "op": "update", "id": track("Neon harbour")["id"], "rating": 2.0 })]
    );
    assert_eq!(fake.count(REGISTRY), 2, "the library is read again");
}

/// CREATOR-233, 384.
#[test]
fn removing_a_track() {
    let fake = engine();
    let mut h = studio(&fake);
    press(&mut h, "Remove Neon harbour");
    assert_eq!(
        fake.bodies(CHANGE),
        [json!({ "op": "remove", "id": track("Neon harbour")["id"] })]
    );
}

/// CREATOR-225, 381, 382: an import needs a path; the engine's refusal is shown.
#[test]
fn adding_audio() {
    let fake = engine();
    let words = ".txt is not an audio container LUCID takes (mp3, wav, flac, ogg, opus, m4a, aac).";
    fake.on(CHANGE, &json!({ "ok": false, "error": words }).to_string());
    let mut h = studio(&fake);
    press(&mut h, "Add audio");
    h.get_by_label("Add audio to the library");
    press(&mut h, "Save");
    assert_eq!(fake.count(CHANGE), 0, "no path, nothing sent");

    press(&mut h, "Add audio");
    type_into(&mut h, Role::TextInput, "File path", "/tmp/notes.txt");
    type_into(&mut h, Role::TextInput, "Tags", "a, , b ");
    press(&mut h, "Save");
    assert_eq!(
        fake.bodies(CHANGE),
        [json!({
            "op": "add", "sourcePath": "/tmp/notes.txt", "title": "", "origin": "suno",
            "prompt": "", "tags": ["a", "b"],
        })]
    );
    assert_eq!(
        toasts(&h),
        [("Library".to_owned(), words.to_owned(), ToastTone::Danger)]
    );
    assert_eq!(fake.count(REGISTRY), 1);
}

/// CREATOR-231, 232, 386: a new version starts from its parent and names it.
#[test]
fn remix_and_reprompt_keep_the_parent() {
    let parent = track("Neon harbour");
    for (button, title, op, suffix) in [
        ("Remix Neon harbour", "Add a remix", "remix", "remix"),
        (
            "Re-prompt Neon harbour",
            "Add a re-prompt",
            "reprompt",
            "reprompt",
        ),
    ] {
        let fake = engine();
        let mut h = studio(&fake);
        press(&mut h, button);
        h.get_by_label(title);
        h.get_by_label_contains("It keeps Neon harbour as its parent");
        type_into(&mut h, Role::TextInput, "File path", "/music/next.mp3");
        press(&mut h, "Save");
        assert_eq!(
            fake.bodies(CHANGE),
            [json!({
                "op": op, "id": parent["id"], "sourcePath": "/music/next.mp3",
                "title": format!("Neon harbour ({suffix})"), "origin": "suno",
                "prompt": parent["prompt"], "tags": parent["tags"],
            })]
        );
    }
}

/// CREATOR-230, 383: the review dialog starts from what is stored.
#[test]
fn reviewing_a_track() {
    let fake = engine();
    let mut h = studio(&fake);
    press(&mut h, "Review Neon harbour");
    h.get_by_label("Review this track");
    type_into(&mut h, Role::MultilineTextInput, "Notes", " Fixed.");
    press(&mut h, "Save");
    let parent = track("Neon harbour");
    let body = fake.bodies(CHANGE).remove(0);
    assert_eq!(body["op"], "update");
    assert_eq!(body["id"], parent["id"]);
    assert_eq!(body["prompt"], parent["prompt"]);
    assert_eq!(body["tags"], parent["tags"]);
    let review = body["review"].as_str().expect("review");
    assert!(review.contains("Fixed."), "{review}");
    assert!(
        review.contains("Bell is too loud after the bridge."),
        "{review}"
    );
}

#[test]
fn a_library_that_does_not_answer() {
    let fake = engine();
    fake.fail(CHANGE, "connection refused");
    let mut h = studio(&fake);
    press(&mut h, "Remove Neon harbour");
    assert_eq!(
        toasts(&h),
        [(
            "Library".to_owned(),
            "The Creator library did not answer.".to_owned(),
            ToastTone::Danger
        )]
    );
}
