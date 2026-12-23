// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Probing and declaring endpoints (rows CREATOR-213, 215, 217..219, 314, 355..357, 361..372). The
//! probe answers in `registry_probed.json` were written by `desktop/creator_probe.ts`.

#[expect(dead_code, reason = "each Creator test crate uses its own part")]
mod creator_fake;

use creator_fake::{
    App, Fake, LOCKED, REGISTRY, TALL, UNLOCKED, count, has, studio, studio_sized, toasts,
};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::creator::CreatorArea;
use lucid_ui_kit::widgets::ToastTone;
use serde_json::{Value, json};

const PROBED: &str = include_str!("../src/areas/creator/fixtures/registry_probed.json");
const PROBE: &str = "POST /api/creator/probe";
const DECLARE: &str = "POST /api/creator/endpoint";

/// The probe route's answer: `{registry, jobs, stats}`.
fn probe_reply(registry: &str) -> String {
    let v: Value = serde_json::from_str(registry).expect("fixture");
    json!({ "ok": true, "data": { "registry": v["data"], "jobs": [] } }).to_string()
}

fn disabled(h: &App, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

/// CREATOR-213, 217: probing shows what is running, then reads the registry again.
#[test]
fn probe_everything_and_probe_one() {
    for (button, body, busy) in [
        (
            "Probe everything",
            json!({}),
            "Probing every declared provider...",
        ),
        (
            "Probe ComfyUI",
            json!({ "providerId": "comfyui" }),
            "Probing comfyui...",
        ),
    ] {
        let engine = Fake::with_registry(UNLOCKED);
        engine.hold(PROBE);
        let mut h = studio(&engine);
        h.get_by_label(button).click();
        h.run();
        assert_eq!(engine.bodies(PROBE), [body]);
        h.get_by_label(busy);
        assert!(
            h.query_by_label("ComfyUI").is_none(),
            "the list is replaced"
        );

        engine.on(REGISTRY, PROBED);
        engine.release(0, &probe_reply(PROBED));
        h.run();
        assert_eq!(engine.count(REGISTRY), 2);
        h.get_by_label("ComfyUI");
        assert_eq!(
            toasts(&h),
            [(
                "Probe complete".to_owned(),
                "2 provider(s) proved a capability. Anything unproven stays unusable.".to_owned(),
                ToastTone::Ok
            )]
        );
    }
}

#[test]
fn a_probe_that_did_not_run_says_why() {
    let cases = [
        (
            Some(r#"{"ok":false,"error":"Creator probes are only in the Creator build."}"#),
            "Creator probes are only in the Creator build.",
        ),
        (Some(r#"{"ok":false}"#), "That probe did not run."),
        (None, "The probe service did not answer."),
    ];
    for (reply, words) in cases {
        let engine = Fake::with_registry(UNLOCKED);
        match reply {
            Some(reply) => engine.on(PROBE, reply),
            None => engine.fail(PROBE, "connection refused"),
        }
        let mut h = studio(&engine);
        h.get_by_label("Probe everything").click();
        h.run();
        assert_eq!(
            toasts(&h),
            [("Probe".to_owned(), words.to_owned(), ToastTone::Danger)]
        );
        h.get_by_label("ComfyUI");
    }
}

/// An answer that lands after the studio closed still tells the user.
#[test]
fn a_probe_finishing_after_close_still_toasts() {
    let engine = Fake::with_registry(UNLOCKED);
    engine.hold(PROBE);
    let mut h = studio(&engine);
    h.get_by_label("Probe everything").click();
    h.run();
    h.state_mut().open = false;
    h.run();
    engine.release(0, &probe_reply(PROBED));
    h.run();
    assert_eq!(toasts(&h).len(), 1);
}

/// CREATOR-217, 219: under lockdown a refused provider cannot be probed and says why; declaring its
/// endpoint stays possible.
#[test]
fn lockdown_refuses_the_probe() {
    let engine = Fake::with_registry(LOCKED);
    let mut h = studio(&engine);
    assert!(disabled(&h, "Probe ElevenLabs"));
    assert!(!disabled(&h, "Probe ComfyUI"));
    h.get_by_label(
        "Refused under CUI lockdown: ElevenLabs is a cloud service with no CUI authorization, so \
         it is refused under CUI lockdown.",
    );
    h.get_by_label("Probe ElevenLabs").click();
    h.run();
    assert_eq!(engine.count(PROBE), 0);
    h.get_by_label("Probe ElevenLabs").hover();
    h.run_steps(8);
    assert!(has(
        &h,
        "Probe refused: CUI lockdown refuses contacting this provider."
    ));
    assert!(!disabled(&h, "Endpoints ElevenLabs"));
}

/// CREATOR-218, 314, 361, 363..372: each answer shows its state, age, latency and the engine's own
/// sentence; the rest say they were never probed.
#[test]
fn probe_lines() {
    let engine = Fake::with_registry(PROBED);
    // 30 s after the fixture's clock.
    let h = studio_sized(CreatorArea::with_clock(1_791_468_030_000.0), &engine, TALL);
    for label in [
        "proven",
        "credential refused",
        "no answer",
        "not on disk",
        "nothing proven",
        "not probed",
    ] {
        assert!(count(&h, label) >= 1, "{label}");
    }
    assert_eq!(count(&h, "30s ago \u{b7} 6ms"), 8);
    for detail in [
        "Built into the renderer: no endpoint, no credential, no network.",
        "http://127.0.0.1:8188 refused the credential.",
        "No ElevenLabs API key is present in this build's vault or environment.",
        "http://127.0.0.1:7880/v1/models answered; proven: tts.",
        "No Blender executable is declared yet.",
        "Whistle assets are not staged on this engine.",
        "http://127.0.0.1:9999 did not answer.",
        "http://127.0.0.1:8600 answered, but not as the dgx-vision service.",
    ] {
        h.get_by_label(detail);
    }
    assert_eq!(
        count(
            &h,
            "Not probed yet. Probe to find out what this install can actually do."
        ),
        21 - 8
    );
}

/// CREATOR-215: "Connect" without a declaration, "Endpoints" with one, neither for a built-in.
#[test]
fn connect_or_endpoints() {
    let mut h = studio(&Fake::with_registry(UNLOCKED));
    h.get_by_label("Endpoints ComfyUI");
    h.get_by_label("Connect Suno");
    assert!(h.query_by_label_contains("Connect three.js").is_none());
    assert!(h.query_by_label_contains("Endpoints three.js").is_none());
    h.get_by_label("Connect Suno").click();
    h.run();
    h.get_by_label("Connect suno");
    h.get_by_label_contains("LUCID stores a DECLARATION only");
}

fn open_dialog(engine: &Fake) -> App {
    let mut h = studio(engine);
    h.get_by_label("Endpoints ComfyUI").click();
    h.run();
    h.get_by_label("Connect comfyui");
    h
}

fn type_into(h: &mut App, label: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, label).focus();
    h.run();
    h.get_by_role_and_label(Role::TextInput, label)
        .type_text(text);
    h.run();
}

/// CREATOR-355: only what was filled in is sent; one argument per line.
#[test]
fn saving_a_declaration() {
    let engine = Fake::with_registry(UNLOCKED);
    engine.on(DECLARE, r#"{"ok":true,"data":{}}"#);
    let mut h = open_dialog(&engine);
    type_into(&mut h, "Label", "  Spark box ");
    type_into(&mut h, "Base URL", "http://10.0.0.21:8188");
    type_into(&mut h, "Vault credential name", "comfyui_token");
    h.get_by_role_and_label(Role::MultilineTextInput, "Arguments (one per line)")
        .focus();
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, "Arguments (one per line)")
        .type_text("C:\\Program Files\\x.js\n\n --port 1 ");
    h.run();
    h.get_by_label(
        "This endpoint runs on a DGX host inside the CUI enclave (the lockdown allows it).",
    )
    .click();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    assert_eq!(
        engine.bodies(DECLARE),
        [json!({ "endpoint": {
            "providerId": "comfyui",
            "enabled": true,
            "id": "comfyui-local",
            "label": "Spark box",
            "baseUrl": "http://10.0.0.21:8188",
            "vaultRef": "comfyui_token",
            "zone": "local",
            "args": ["C:\\Program Files\\x.js", "--port 1"],
            "enclave": true,
        }})]
    );
    assert_eq!(
        toasts(&h),
        [(
            "Declaration saved".to_owned(),
            "Stored by reference. Add the secret itself in the vault.".to_owned(),
            ToastTone::Ok
        )]
    );
    assert_eq!(engine.count(REGISTRY), 2);
    assert!(h.query_by_label("Connect comfyui").is_none());
}

/// CREATOR-356, 357: the engine's refusal is shown verbatim, and a pasted secret reaches neither
/// `Debug` nor a toast.
#[test]
fn a_refused_declaration_shows_the_engines_words_and_leaks_nothing() {
    const SECRET: &str = "sk-SECRETMARKER0123456789";
    // `validateCreatorEndpoint`, creator_registry.ts.
    let words = "baseUrl must be a valid URL; a secret looks pasted into label - store it in the \
                 vault and reference it by name";
    let engine = Fake::with_registry(UNLOCKED);
    engine.on(DECLARE, &json!({ "ok": false, "error": words }).to_string());
    let mut h = open_dialog(&engine);
    type_into(&mut h, "Label", SECRET);
    let debug = format!("{:?}", h.state().area);
    assert!(debug.contains("dialog"), "{debug}");
    assert!(!debug.contains("SECRETMARKER"), "{debug}");
    h.get_by_label("Save").click();
    h.run();
    assert_eq!(
        toasts(&h),
        [("Refused".to_owned(), words.to_owned(), ToastTone::Danger)]
    );
    assert!(!format!("{:?}", h.state().toasts).contains("SECRETMARKER"));
    assert!(!format!("{:?}", h.state().area).contains("SECRETMARKER"));
    assert_eq!(engine.count(REGISTRY), 1, "nothing was stored");
}

#[test]
fn cancel_and_escape_send_nothing() {
    let engine = Fake::with_registry(UNLOCKED);
    let mut h = open_dialog(&engine);
    h.get_by_label("Cancel").click();
    h.run();
    assert!(h.query_by_label("Connect comfyui").is_none());
    h.get_by_label("Endpoints ComfyUI").click();
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Connect comfyui").is_none());
    assert_eq!(engine.count(DECLARE), 0);
}
