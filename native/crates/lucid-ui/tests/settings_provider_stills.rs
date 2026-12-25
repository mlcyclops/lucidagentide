// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The states of the Settings provider cards that the parity rows name, each as a still, and the
//! toasts of the Local Providers rows raised from inside Settings. Fixtures as in
//! `settings_providers.rs`; the local providers are those of
//! `fixtures/lucid-ui/providers/local/local.json`.

#[path = "settings_support.rs"]
mod support;

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::settings::drawn_cards;
use lucid_ui_kit::audit::{MIN_GAP, audit_boxes, collect_boxes};
use lucid_ui_kit::theme::lucid_dark;
use serde_json::{Value, json};
use support::{FakeEngine, St, WIDE, fixture, harness, show_card};

const LOCAL: &str = include_str!("../../../fixtures/lucid-ui/providers/local/local.json");

/// What the engine sends for the AI Ultra plan (`desktop/auth_status.ts`, `GOOGLE_AI_ULTRA_NOTICE`
/// and omp's terms).
const ULTRA_WARNING: &str = "Personal accounts only. Google's pilot covers an individual Google AI Ultra plan (or a family plan manager) on a personal @gmail.com account. Workspace, Education, AI Ultra for Business, Pro and Plus accounts are not eligible. For work or commercial code, use a paid Gemini API key on the Gemini card instead.\n\nNot for confidential code. Requests on this plan follow the Gemini API Unpaid Services Terms: Google may use your prompts, code and responses to improve its products, and human reviewers may read them. LUCID's metadata-only guarantee does not cover what you send to this model, and CUI lockdown refuses it entirely.\n\nShort pilot with a small allowance. Google runs this as a pilot through 2027-01-09, from one small monthly allowance shared by every eligible app. Google's consent page names \"omp\", the runtime LUCID is built on and the app Google lists. Disconnect here or at myaccount.google.com/connections.\n\nGoogle's terms, as omp states them: Google AI Ultra requests follow the Gemini API Unpaid Services Terms: Google may use your prompts, code, and responses to improve its products, and human reviewers may read them. Don't use it for confidential code: https://ai.google.dev/gemini-api/terms#unpaid-services";

type H = Harness<'static, St>;

fn ok(data: &Value) -> String {
    json!({ "ok": true, "data": data }).to_string()
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_default()
}

/// The full provider table with an Anthropic key and two signed-in accounts.
fn auth() -> Value {
    let mut v = parse(&fixture("providers/auth-status-full.json"));
    for p in v["data"]["majors"].as_array_mut().into_iter().flatten() {
        if p["id"] == "anthropic" {
            p["keySet"] = true.into();
            p["keyLast4"] = "7fQ2".into();
            p["oauthActive"] = true.into();
            p["oauthIdentity"] = "a@example.com".into();
        }
    }
    v
}

fn engine(auth: &Value) -> FakeEngine {
    let accounts = json!({ "anthropic": [
        { "id": "oauth:a@example.com", "name": "Work", "kind": "oauth", "active": true,
          "identity": "a@example.com", "removable": true },
        { "id": "oauth:b@example.com", "name": "Home", "kind": "oauth", "active": false,
          "identity": "b@example.com", "parked": true, "removable": true }
    ] });
    FakeEngine::default()
        .get("/api/auth", &auth.to_string())
        .get("/api/accounts", &ok(&accounts))
        .get("/api/thirdparty-ack", &fixture("providers/ack-open.json"))
        .get(
            "/api/auth/login-warning?oauthId=google-ai-ultra",
            &ok(&json!({ "warning": ULTRA_WARNING, "source": "lucid" })),
        )
        .get(
            "/api/auth/login-warning?oauthId=antigravity-cli",
            &ok(&json!({ "warning": "Google may suspend the account.", "source": "omp" })),
        )
        .post(
            "/api/auth/oauth",
            &ok(
                &json!({ "started": true, "url": "https://auth.openai.com/codex/device",
                        "code": "ABCD-1234" }),
            ),
        )
        .post("/api/auth/oauth-code", &ok(&json!({ "sent": true })))
}

fn card(card: &str, engine: FakeEngine) -> H {
    let mut h = harness(lucid_dark(), WIDE, engine, |a| show_card(a, "models", card));
    // The Azure resource placeholder has a U+2192 the current font lacks.
    h.ctx
        .set_missing_glyph_policy(egui::epaint::text::MissingGlyphPolicy::Tofu);
    h.run();
    h
}

/// Scrolls the settings body until `label` stands `y` from the top of the window.
fn scroll(h: &mut H, label: &str, y: f32) {
    for _ in 0..3 {
        // The row's head, not the name inside the open row.
        let at = h.query_all_by_label(label).next().expect("label").rect();
        h.hover_at(egui::pos2(700.0, 500.0));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, y - at.top()),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        });
        h.run();
    }
}

fn press(h: &mut H, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run();
    h.get_by_label(label).click();
    h.run();
}

/// The kit's box audit over the part of the card `title` inside the scrolled body. Boxes
/// scrolled out of it keep accessibility rects that would overlap the header row.
fn audit_visible(h: &H, title: &str, name: &str) {
    let want = format!("card \"{title}\"");
    let cards = drawn_cards(&h.ctx);
    assert!(
        cards.iter().any(|(n, _, _)| *n == want),
        "{name}: no card {want}"
    );
    let body = egui::Rect::from_min_max(egui::pos2(0.0, 110.0), egui::pos2(WIDE.x, 740.0));
    let mut boxes = collect_boxes(h);
    for (n, card, _) in cards {
        if n != want {
            continue;
        }
        boxes
            .retain(|b| card.contains_rect(b.rect) && b.rect != card && body.contains_rect(b.rect));
    }
    let report = audit_boxes(&boxes, MIN_GAP);
    assert!(report.is_clean(), "{name}: {report:?}");
}

/// Audits the card `title` and snapshots the window.
fn still(h: &mut H, all: &mut SnapshotResults, title: &str, name: &str) {
    h.remove_cursor();
    h.run();
    audit_visible(h, title, name);
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(
        format!("{name}-dark-wide-after"),
        &SnapshotOptions::new().output_path(out),
    );
    all.extend(h.take_snapshot_results());
}

/// Opens the named rows of `which`, scrolls the first to the top and takes the still.
fn rows(all: &mut SnapshotResults, which: &str, names: &[&str], name: &str) {
    let mut h = card(which, engine(&auth()));
    for n in names {
        press(&mut h, n);
    }
    let title = if which == "others" {
        "More providers"
    } else {
        "Providers"
    };
    if let Some(first) = names.first() {
        scroll(&mut h, first, 120.0);
    }
    still(&mut h, all, title, name);
}

#[test]
fn evidence_rows() {
    let mut all = SnapshotResults::default();
    let p = "providers";
    rows(
        &mut all,
        p,
        &[
            "Google \u{b7} Gemini",
            "Google \u{b7} Antigravity (AI Pro / Ultra)",
            "Google \u{b7} AI Ultra plan (pilot)",
        ],
        "SETTINGS-004-settings-google-rows",
    );
    rows(
        &mut all,
        p,
        &["Azure \u{b7} OpenAI"],
        "SETTINGS-010-settings-azure",
    );
    rows(
        &mut all,
        p,
        &["Google Cloud \u{b7} Gemini Enterprise"],
        "SETTINGS-017-settings-vertex",
    );
    rows(
        &mut all,
        p,
        &["Perplexity \u{b7} Sonar", "Amazon \u{b7} Bedrock"],
        "SETTINGS-022-settings-perplexity-bedrock",
    );
    rows(
        &mut all,
        "others",
        &["DeepSeek", "Moonshot \u{b7} Kimi", "Alibaba \u{b7} Qwen"],
        "SETTINGS-029-settings-open-rows",
    );
    rows(
        &mut all,
        "others",
        &["Z.AI \u{b7} GLM", "MiniMax", "Groq"],
        "SETTINGS-032-settings-open-rows",
    );
    rows(
        &mut all,
        p,
        &["Anthropic \u{b7} Claude"],
        "SETTINGS-066-settings-accounts",
    );
    let mut h = card(
        p,
        engine(&parse(&fixture("providers/auth-status-full.json"))),
    );
    press(&mut h, "Anthropic \u{b7} Claude");
    scroll(&mut h, "Anthropic \u{b7} Claude", 120.0);
    still(
        &mut h,
        &mut all,
        "Providers",
        "SETTINGS-007-settings-anthropic",
    );
}

#[test]
fn evidence_row_states() {
    let mut all = SnapshotResults::default();

    let mut h = card("providers", engine(&auth()));
    press(&mut h, "GitHub \u{b7} Copilot");
    press(&mut h, "Connect via OAuth");
    scroll(&mut h, "GitHub \u{b7} Copilot", 120.0);
    still(
        &mut h,
        &mut all,
        "Providers",
        "SETTINGS-009-settings-copilot",
    );

    let mut h = card(
        "providers",
        engine(&parse(&fixture("providers/auth-status-full.json"))),
    );
    press(&mut h, "OpenAI \u{b7} ChatGPT");
    press(&mut h, "Connect with a device code");
    scroll(&mut h, "OpenAI \u{b7} ChatGPT", 100.0);
    still(
        &mut h,
        &mut all,
        "Providers",
        "SETTINGS-003-settings-device-code",
    );

    for (act, name) in [
        ("Rename this account", "SETTINGS-070-settings-rename"),
        ("Remove this account", "SETTINGS-071-settings-remove"),
    ] {
        let mut h = card("providers", engine(&auth()));
        press(&mut h, "Anthropic \u{b7} Claude");
        first(&mut h, act);
        scroll(&mut h, "Anthropic \u{b7} Claude", 120.0);
        still(&mut h, &mut all, "Providers", name);
    }

    let mut h = card("providers", engine(&auth()));
    press(&mut h, "Sign out of all providers");
    h.get_by_label("Sign out of all").scroll_to_me();
    h.run();
    still(
        &mut h,
        &mut all,
        "Providers",
        "SETTINGS-064-settings-sign-out",
    );

    let mut failed = auth();
    for p in failed["data"]["majors"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        if p["id"] == "google-ai-ultra" {
            p["oauthError"] = json!({ "message": "Error 403: this account needs a GOOGLE_CLOUD_PROJECT", "at": 4_000_000_000_000_u64 });
        }
    }
    let mut h = card("providers", engine(&failed));
    press(&mut h, "Google \u{b7} AI Ultra plan (pilot)");
    scroll(&mut h, "Google \u{b7} AI Ultra plan (pilot)", 120.0);
    still(
        &mut h,
        &mut all,
        "Providers",
        "SETTINGS-056-settings-failed",
    );
}

#[test]
fn evidence_risk_gated() {
    let mut all = SnapshotResults::default();
    for (row, button, name) in [
        (
            "Google \u{b7} Antigravity (AI Pro / Ultra)",
            "Sign in with Antigravity CLI",
            "SETTINGS-042-settings-antigravity",
        ),
        (
            "Google \u{b7} AI Ultra plan (pilot)",
            "Sign in with Google (AI Ultra)",
            "SETTINGS-041-settings-ultra",
        ),
    ] {
        let mut h = card("providers", engine(&auth()));
        press(&mut h, row);
        press(&mut h, button);
        scroll(&mut h, row, 100.0);
        still(&mut h, &mut all, "Providers", &format!("{name}-warning"));
        if !name.contains("ultra") {
            continue;
        }
        let v = auth();
        let copy = v["data"]["majors"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|p| p["id"] == "google-ai-ultra")
            .map(|p| p["signInCopy"].clone())
            .unwrap_or_default();
        press(&mut h, copy["accept"].as_str().unwrap_or_default());
        press(&mut h, copy["proceed"].as_str().unwrap_or_default());
        scroll(&mut h, row, 100.0);
        still(&mut h, &mut all, "Providers", "SETTINGS-047-settings-paste");
        let field = "Paste the authorization code or callback address";
        press(&mut h, field);
        h.get_by_label(field).type_text("4/abc");
        h.run();
        press(&mut h, "Submit");
        scroll(&mut h, row, 100.0);
        still(
            &mut h,
            &mut all,
            "Providers",
            "SETTINGS-048-settings-waiting",
        );
    }
}

/// The local providers of the fixture, with every reply the card's buttons need.
fn local() -> FakeEngine {
    let f = parse(LOCAL);
    let list: Vec<Value> = f["providers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| c["input"].clone())
        .collect();
    FakeEngine::default()
        .get(
            "/api/local-providers",
            &ok(&json!({ "providers": list, "saved": true })),
        )
        .post(
            "/api/local-providers",
            &ok(&json!({ "providers": list, "saved": true })),
        )
        .get(
            "/api/vault/list",
            &ok(&json!({ "entries": [{ "ref": "lpkey_lp_dgx_2" }] })),
        )
        .get("/api/result-window", &ok(&f["windows"][0]["input"]))
        .post("/api/result-window", &ok(&f["windows"][0]["input"]))
        .get("/api/model-endpoints", &ok(&f["endpoints"]["listing"]))
        .post(
            "/api/local-providers/test",
            &ok(&json!({ "reachable": true, "status": 401, "authed": true })),
        )
        .post(
            "/api/local-providers/discover",
            &ok(&json!({ "reachable": false })),
        )
}

#[test]
fn evidence_local_providers() {
    let mut all = SnapshotResults::default();
    let t = "Local Providers";

    let mut h = harness(lucid_dark(), WIDE, local(), |a| a.show_category("models"));
    scroll(&mut h, t, 400.0);
    still(&mut h, &mut all, t, "SETTINGS-431-settings-collapsed");

    let mut h = card("localProviders", local());
    scroll(&mut h, t, 90.0);
    still(&mut h, &mut all, t, "SETTINGS-437-settings-rows");
    h.query_all_by_label("Key")
        .next()
        .into_iter()
        .for_each(|n| n.click());
    h.run();
    still(&mut h, &mut all, t, "SETTINGS-447-settings-key-field");

    let mut h = card("localProviders", local());
    h.get_by_role_and_label(Role::ComboBox, "Tool output window")
        .scroll_to_me();
    h.run();
    still(&mut h, &mut all, t, "SETTINGS-452-settings-window");

    let mut h = card("localProviders", local());
    press(&mut h, "Add a local provider");
    scroll(&mut h, "Add a local provider", 90.0);
    still(&mut h, &mut all, t, "SETTINGS-455-settings-add-form");
    press(&mut h, "Qwen \u{b7} Qwen 3.8");
    scroll(&mut h, "Add a local provider", 90.0);
    still(&mut h, &mut all, t, "SETTINGS-457-settings-preset");
    h.get_by_label("Gemma \u{b7} Gemma 4").hover();
    h.run_steps(20);
    audit_visible(&h, t, "SETTINGS-458");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(
        "SETTINGS-458-settings-preset-tip-dark-wide-after",
        &SnapshotOptions::new().output_path(out),
    );
    all.extend(h.take_snapshot_results());
}

fn titles(h: &H) -> Vec<String> {
    h.state()
        .requests
        .take_toasts()
        .into_iter()
        .map(|t| t.title)
        .collect()
}

/// Clicks the first control named `label`.
fn first(h: &mut H, label: &str) {
    h.query_all_by_label(label)
        .next()
        .into_iter()
        .for_each(|n| n.scroll_to_me());
    h.run();
    h.query_all_by_label(label)
        .next()
        .into_iter()
        .for_each(|n| n.click());
    h.run();
    h.run();
}

/// SETTINGS-442, -444, -446 and -454: toast-only rows, raised from the Settings card.
#[test]
fn local_provider_toasts_in_settings() {
    let mut h = card("localProviders", local());
    titles(&h);
    first(&mut h, "Test");
    let t = titles(&h);
    assert!(t.iter().any(|t| t == "Testing connection\u{2026}"), "{t:?}");
    assert!(t.iter().any(|t| t == "Endpoint reachable"), "{t:?}");
    first(&mut h, "Discover");
    let t = titles(&h);
    assert!(
        t.iter().any(|t| t == "Asking the endpoint\u{2026}"),
        "{t:?}"
    );
    assert!(t.iter().any(|t| t == "Not reachable"), "{t:?}");
    first(&mut h, lucid_ui::areas::providers::local_ui::ENCLAVE_LABEL);
    let t = titles(&h);
    assert!(
        t.iter()
            .any(|t| t == "Marked as a DGX enclave host" || t == "Enclave attestation removed"),
        "{t:?}"
    );
    h.get_by_role_and_label(Role::ComboBox, "Tool output window")
        .scroll_to_me();
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Tool output window")
        .click();
    h.run();
    h.get_by_label("omp default (50 KB)").click();
    h.run();
    h.run();
    let t = titles(&h);
    assert!(t.iter().any(|t| t == "Tool output window saved"), "{t:?}");
}
