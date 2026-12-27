// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure half against the TS goldens (`native/fixtures/lucid-ui/jobs/about/about.json`,
//! written by `export_about.ts` from the TS itself), plus the placement rules.

use egui::{Rect, pos2, vec2};
use lucid_ui_kit::widgets::format::esc;
use serde_json::Value as Json;

use super::model::{
    self, CardSpot, HighlightKind, UpdatePhase, UpdateState, WhatsNewDecision, WhatsNewInput,
    is_newer_version, latest_notes, notes_since, place_card, release_notes, safe_link,
    should_show_whats_new,
};

const GOLD: &str = include_str!("../../../../../../fixtures/lucid-ui/jobs/about/about.json");

fn cases(name: &str) -> Vec<(Vec<Json>, Json)> {
    let all = serde_json::from_str::<Json>(GOLD).expect("about.json parses");
    let list = all[name].as_array().unwrap_or_else(|| panic!("no {name}"));
    assert!(!list.is_empty(), "{name} has cases");
    list.iter()
        .map(|c| {
            (
                c["args"].as_array().cloned().unwrap_or_default(),
                c["output"].clone(),
            )
        })
        .collect()
}

fn versions(ns: &[&model::ReleaseNotes]) -> Json {
    ns.iter().map(|n| Json::from(n.version.as_str())).collect()
}

#[test]
fn shell_307_manifest_is_bundled() {
    let notes = release_notes();
    assert_eq!(notes.len(), 13);
    assert!(notes.iter().any(|n| n.quiet));
    assert!(
        notes
            .iter()
            .flat_map(|n| &n.highlights)
            .any(|h| h.kind == HighlightKind::World)
    );
}

#[test]
fn is_newer_version_matches_ts() {
    for (a, want) in cases("is_newer_version") {
        let got = is_newer_version(a[0].as_str().unwrap_or(""), a[1].as_str().unwrap_or(""));
        assert_eq!(Json::from(got), want, "{a:?}");
    }
}

#[test]
fn shell_307_latest_and_since_match_ts() {
    for (a, want) in cases("latest_notes") {
        assert_eq!(
            versions(&latest_notes(a[0].as_str().unwrap_or(""), release_notes())),
            want,
            "{a:?}"
        );
    }
    for (a, want) in cases("notes_since") {
        let got = notes_since(a[0].as_str(), a[1].as_str().unwrap_or(""), release_notes());
        assert_eq!(versions(&got), want, "{a:?}");
    }
}

#[test]
fn shell_308_launch_decision_matches_ts() {
    for (a, want) in cases("should_show_whats_new") {
        let i = &a[0];
        let input = WhatsNewInput {
            seen: i["seen"].as_str(),
            current: i["current"].as_str().unwrap_or(""),
            first_run: i["firstRun"].as_bool().unwrap_or(false),
            onboarding_active: i["onboardingActive"].as_bool().unwrap_or(false),
            notice_shown_this_launch: i["noticeShownThisLaunch"].as_bool().unwrap_or(false),
        };
        let got = match should_show_whats_new(&input, release_notes()) {
            WhatsNewDecision::Show => "show",
            WhatsNewDecision::Record => "record",
            WhatsNewDecision::Wait => "wait",
            WhatsNewDecision::None => "none",
        };
        assert_eq!(Json::from(got), want, "{i}");
    }
}

#[test]
fn shell_306_whats_new_content_matches_ts() {
    for (a, want) in cases("whats_new") {
        let notes = notes_since(a[0].as_str(), a[1].as_str().unwrap_or(""), release_notes());
        let sub = notes
            .first()
            .map(|n| format!("v{} \u{00B7} {}", esc(&n.version), esc(&n.title)))
            .unwrap_or_default();
        assert_eq!(Json::from(sub), want["sub"], "{a:?}");
        let mut groups = Vec::new();
        let (mut tags, mut ids, mut links) = (Vec::new(), Vec::new(), Vec::new());
        for (label, kind) in [
            ("New features", HighlightKind::Feature),
            ("Agent Worlds", HighlightKind::World),
        ] {
            let before = ids.len();
            for n in &notes {
                for h in n.highlights.iter().filter(|h| h.kind == kind) {
                    tags.push(Json::from(format!("New in v{}", n.version)));
                    ids.push(Json::from(h.id.as_str()));
                    if let Some(u) = h.learn_more.as_deref().filter(|u| safe_link(u)) {
                        links.push(Json::from(u));
                    }
                }
            }
            if ids.len() > before {
                groups.push(Json::from(label));
            }
        }
        assert_eq!(Json::from(groups), want["groups"], "{a:?}");
        assert_eq!(Json::from(tags), want["tags"], "{a:?}");
        assert_eq!(Json::from(ids), want["ids"], "{a:?}");
        assert_eq!(Json::from(links), want["links"], "{a:?}");
    }
}

#[test]
fn shell_309_hint_text_matches_ts() {
    let (_, want) = &cases("whats_new_hint")[0];
    assert_eq!(want["title"], model::WHATS_NEW_HINT_TITLE);
    assert_eq!(want["desc"], model::WHATS_NEW_HINT_DESC);
}

#[test]
fn safe_link_only_our_sites() {
    assert!(safe_link("https://lucid-agents.com/x"));
    assert!(safe_link("https://docs.lucid-agents.com/agents/"));
    for bad in [
        "http://lucid-agents.com/",
        "https://lucid-agents.com.evil/",
        "https://evil.com/lucid-agents.com/",
        "https://www.lucid-agents.com/",
    ] {
        assert!(!safe_link(bad), "{bad}");
    }
}

#[test]
fn shell_310_card_text_matches_ts() {
    for (a, want) in cases("update_card") {
        let s = UpdateState::from_json(&a[0]).expect("state");
        assert_eq!(Json::from(esc(&s.title())), want["title"], "{a:?}");
        let on = UpdatePhase::ALL
            .iter()
            .find(|(p, _)| *p == s.phase)
            .map(|(_, l)| l.to_lowercase());
        assert_eq!(Json::from(vec![on.unwrap_or_default()]), want["on"]);
        assert_eq!(Json::from(s.pct()), want["pct"], "{a:?}");
        let eta = s
            .eta
            .as_deref()
            .map(|e| format!("<span class=\"upd-eta\">{}</span>", esc(e)))
            .unwrap_or_default();
        assert_eq!(
            Json::from(format!("<span>{}%</span>{eta}", s.pct())),
            want["meta"]
        );
        assert_eq!(
            s.detail.as_deref().map(esc).map_or(Json::Null, Json::from),
            want["detail"]
        );
        let choices: Vec<Json> = s.choices.iter().map(|c| Json::from(esc(c))).collect();
        assert_eq!(Json::from(choices), want["choices"]);
        let primary: Vec<Json> = if s.choices.is_empty() {
            vec![]
        } else {
            vec![Json::from("0")]
        };
        assert_eq!(
            Json::from(primary),
            want["primary"],
            "SHELL-311: the first choice is primary"
        );
    }
}

const VIEW: egui::Vec2 = egui::Vec2::new(1320.0, 860.0);
const CARD: egui::Vec2 = egui::Vec2::new(320.0, 160.0);

#[test]
fn shell_312_parks_bottom_right_with_room() {
    let s = place_card(CARD, VIEW, &[]).expect("room");
    assert_eq!(
        s,
        CardSpot {
            right: Some(18.0),
            left: None,
            bottom: 18.0
        }
    );
}

#[test]
fn shell_312_moves_above_the_composer() {
    let composer = Rect::from_min_max(pos2(300.0, 780.0), pos2(1320.0, 840.0));
    let s = place_card(CARD, VIEW, &[composer]).expect("room");
    // The lowest clear spot: above the composer (beside it there is no room on the right).
    assert_eq!(s.bottom, 860.0 - 780.0 + 18.0);
    let r = s.rect(CARD, VIEW);
    assert!(!r.intersects(composer));
}

#[test]
fn shell_312_moves_beside_ask_lucid_docked_right() {
    let dock = Rect::from_min_max(pos2(900.0, 0.0), pos2(1320.0, 860.0));
    let s = place_card(CARD, VIEW, &[dock]).expect("room");
    assert_eq!((s.right, s.bottom), (Some(1320.0 - 900.0 + 18.0), 18.0));
}

#[test]
fn shell_312_held_with_no_room_or_overlay() {
    let all = Rect::from_min_size(pos2(0.0, 0.0), VIEW);
    assert_eq!(place_card(CARD, VIEW, &[all]), None);
    // Zero-size rects (hidden controls) are ignored.
    let hidden = Rect::from_min_size(pos2(1000.0, 700.0), vec2(0.0, 0.0));
    assert!(place_card(CARD, VIEW, &[hidden]).is_some());
}

#[test]
fn prerelease_leading_zero_is_neither_newer() {
    let (a, b) = ("2.9.0-beta.07", "2.9.0-beta.7");
    assert!(!is_newer_version(a, b) && !is_newer_version(b, a));
    // Case still breaks a tie, lowercase first.
    assert!(is_newer_version("2.9.0-Beta.07", "2.9.0-beta.7"));
}
