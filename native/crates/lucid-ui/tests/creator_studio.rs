// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Creator Studio's Integrations list and its build gate (rows CREATOR-207..212, 214, 216, 315,
//! 333..354), against registry answers written by the engine's own TypeScript.

#[expect(dead_code, reason = "each Creator test crate uses its own part")]
mod creator_fake;

use creator_fake::{
    App, Build, Fake, LOCKED, REGISTRY, UNLOCKED, WIDE, build_info, count, edited, has, hover,
    studio,
};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_ui::shell::Shell;
use serde_json::{Value, json};

fn providers(body: &str) -> Vec<Value> {
    let v: Value = serde_json::from_str(body).expect("fixture");
    v["data"]["providers"]
        .as_array()
        .expect("providers")
        .clone()
}

/// CREATOR-207 (the ported tab), 211, 333..351: every provider the engine lists is drawn under its
/// group heading with its name and note.
#[test]
fn every_provider_is_listed_under_its_group() {
    let engine = Fake::with_registry(UNLOCKED);
    let h = studio(&engine);
    h.get_by_label("Creator Studio");
    h.get_by_label("Integrations");
    let mut last = 0.0;
    for heading in [
        "Audio and voice",
        "Image and video",
        "3D and scenes",
        "CAD and drawings",
        "Game engines",
    ] {
        let top = h.get_by_label(heading).rect().top();
        assert!(top > last, "{heading} is out of order");
        last = top;
    }
    let all = providers(UNLOCKED);
    assert_eq!(all.len(), 21);
    for p in &all {
        let name = p["name"].as_str().expect("name");
        h.get_by_label(name);
        h.get_by_label(p["note"].as_str().expect("note"));
    }
    // A provider sits below its own group's heading and above the next.
    let comfy = h.get_by_label("ComfyUI").rect().top();
    assert!(comfy > h.get_by_label("Image and video").rect().top());
    assert!(comfy < h.get_by_label("3D and scenes").rect().top());
    assert!(has(&h, "A label is a promise about DOCUMENTED surfaces"));
    assert_eq!(
        engine.calls(),
        [
            (REGISTRY.to_owned(), None),
            ("GET /api/creator/jobs".to_owned(), None)
        ]
    );
}

/// CREATOR-214, 352: the state badge of each of the five states, and the declaration count.
#[test]
fn state_badges_and_configured_counts() {
    let engine = Fake::with_registry(UNLOCKED);
    let h = studio(&engine);
    let states: Vec<String> = providers(UNLOCKED)
        .iter()
        .map(|p| p["state"].as_str().expect("state").to_owned())
        .collect();
    for (state, label) in [
        ("ready", "ready"),
        ("configured", "configured"),
        ("needs-credential", "needs a credential"),
        ("needs-endpoint", "needs an endpoint"),
        ("built-in", "built in"),
    ] {
        let want = states.iter().filter(|s| *s == state).count();
        assert!(want > 0, "the fixture has no {state} provider");
        assert_eq!(count(&h, label), want, "{label}");
    }
    assert_eq!(count(&h, "1 configured"), 3);
}

/// CREATOR-353: only a capability usable now is marked, and its tooltip says what backs it.
#[test]
fn usable_capabilities_are_marked() {
    let mut h = studio(&Fake::with_registry(UNLOCKED));
    // ComfyUI's probe proved image only; video is documented but unproven.
    h.get_by_label("image (usable)");
    assert!(count(&h, "video") >= 1);
    // Every usable and available pair is marked, and no other chip is.
    let want: usize = providers(UNLOCKED)
        .iter()
        .map(|p| {
            let usable = p["usable"].as_array().expect("usable");
            p["capabilities"]
                .as_array()
                .expect("capabilities")
                .iter()
                .filter(|c| c["status"] == "available" && usable.contains(&c["id"]))
                .count()
        })
        .sum();
    assert_eq!(h.query_all_by_label_contains("(usable)").count(), want);
    hover(&mut h, "image (usable)");
    assert!(has(&h, "image \u{b7} available"));
    assert!(has(&h, "An official documented surface backs this today."));
}

/// CREATOR-216: voice providers carry the consent chip and its sentence.
#[test]
fn consent_chip_explains_itself() {
    let mut h = studio(&Fake::with_registry(UNLOCKED));
    let want = providers(UNLOCKED)
        .iter()
        .filter(|p| p["consentRequired"] == true)
        .count();
    assert!(want > 0);
    assert_eq!(count(&h, "consent"), want);
    hover(&mut h, "consent");
    assert!(has(&h, "need recorded consent from the speaker"));
}

/// CREATOR-208, 214, 354: under lockdown the banner says so and each posture chip carries the
/// engine's verdict.
#[test]
fn lockdown_banner_and_verdicts() {
    let mut h = studio(&Fake::with_registry(LOCKED));
    h.get_by_label_contains("CUI lockdown is on.");
    assert!(h.query_by_label_contains("CUI lockdown is off.").is_none());
    assert!(count(&h, "cloud") >= 1);
    assert!(count(&h, "DGX enclave") >= 1);
    assert!(count(&h, "on-device") >= 1);
    hover(&mut h, "cloud");
    assert!(has(&h, "A vendor service off this workstation"));
    assert!(has(&h, "Refused under CUI lockdown: ElevenLabs"));
    hover(&mut h, "DGX enclave");
    assert!(has(&h, "Allowed under CUI lockdown:"));
}

/// CREATOR-209.
#[test]
fn unlocked_banner() {
    let mut h = studio(&Fake::with_registry(UNLOCKED));
    h.get_by_label_contains("CUI lockdown is off. A provider marked cloud receives");
    assert!(h.query_by_label_contains("CUI lockdown is on.").is_none());
    hover(&mut h, "cloud");
    assert!(has(&h, "outside the DGX enclave. CUI lockdown is off."));
}

/// CREATOR-315: an engine that reports no posture is "posture unknown", and draws no banner.
#[test]
fn an_engine_without_posture_is_unknown_never_allowed() {
    let old = edited(UNLOCKED, |data| {
        data.as_object_mut().expect("view").remove("cui");
        for p in data["providers"].as_array_mut().expect("providers") {
            p.as_object_mut().expect("provider").remove("cui");
        }
    });
    let mut h = studio(&Fake::with_registry(&old));
    assert_eq!(count(&h, "posture unknown"), 21);
    assert!(h.query_by_label_contains("CUI lockdown is").is_none());
    hover(&mut h, "posture unknown");
    assert!(has(&h, "This engine did not report a CUI posture"));
}

/// CREATOR-210: a refused, unreachable or unreadable registry is one honest sentence.
#[test]
fn registry_error_state() {
    let refused = r#"{"ok":false,"error":"The Creator registry is only in the Creator build."}"#;
    let shapeless = r#"{"ok":true,"data":{"providers":"none"}}"#;
    let unreachable = Fake::default();
    unreachable.fail(REGISTRY, "connection refused");
    for engine in [
        Fake::with_registry(refused),
        Fake::with_registry(shapeless),
        Fake::with_registry("<html>"),
        unreachable,
    ] {
        let h = studio(&engine);
        h.get_by_label(
            "Creator Studio could not read its registry. Nothing is configured behind your back; \
             try Refresh.",
        );
        assert!(h.query_by_label("Audio and voice").is_none());
    }
}

/// CREATOR-212.
#[test]
fn empty_registry() {
    let empty = edited(UNLOCKED, |data| data["providers"] = json!([]));
    let h = studio(&Fake::with_registry(&empty));
    h.get_by_label("The integration registry is empty in this build.");
}

fn reading(h: &App) -> bool {
    h.query_by_label_contains("Reading the Creator registry")
        .is_some()
}

/// The tab and a reopening read again; an answer that arrives late is dropped.
#[test]
fn a_late_answer_is_dropped_and_reopening_reads_again() {
    let engine = Fake::default();
    engine.hold(REGISTRY);
    let mut h = studio(&engine);
    assert!(reading(&h));
    h.get_by_label("Integrations").click();
    h.run();
    assert_eq!(engine.count(REGISTRY), 2);
    // The newer read answers first; the older answer must not replace it.
    engine.release(1, UNLOCKED);
    h.run();
    h.get_by_label("ComfyUI");
    engine.release(0, r#"{"ok":false}"#);
    h.run();
    h.get_by_label("ComfyUI");

    h.state_mut().open = false;
    h.run();
    assert_eq!(engine.count(REGISTRY), 2, "closed: no read");
    h.state_mut().open = true;
    h.run();
    assert_eq!(engine.count(REGISTRY), 3);
    h.get_by_label("ComfyUI");
}

fn shell(engine: &Fake) -> Harness<'static, Shell> {
    let shell = Shell::new(Box::new(engine.clone()));
    let mut h = Harness::builder()
        .with_size(WIDE)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    h
}

/// A standard build, and an engine that cannot say, list neither Creator Studio nor the Design
/// editor and make no Creator call.
#[test]
fn a_standard_build_hides_creator_and_design() {
    let standard = Fake::default();
    standard.on("GET /api/build-info", &build_info(Build::Standard));
    let failed = Fake::default();
    failed.fail("GET /api/build-info", "connection refused");
    for engine in [standard, failed] {
        let h = shell(&engine);
        assert!(h.query_by_label("Creator Studio").is_none());
        assert!(h.query_by_label("Design editor").is_none());
        h.get_by_label("Settings");
        assert!(
            !engine.calls().iter().any(|c| c.0.contains("/api/creator")),
            "{:?}",
            engine.calls()
        );
    }
}

#[test]
fn a_creator_build_lists_both_and_opens_the_studio() {
    let engine = Fake::with_registry(UNLOCKED);
    engine.on("GET /api/build-info", &build_info(Build::Creator));
    let mut h = shell(&engine);
    h.get_by_label("Design editor");
    assert_eq!(engine.count(REGISTRY), 0, "nothing read until it opens");
    h.get_by_label("Creator Studio").click();
    h.run();
    h.get_by_label("Audio and voice");
    assert_eq!(engine.count(REGISTRY), 1);
}
