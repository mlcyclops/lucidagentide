// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/kg_header.test.ts` and `kg_packs.test.ts`.

use lucid_api::knowledge::KgListItemView;
use lucid_ui::kg_picker::{
    GraphMode, KG_PACKS, KG_PACKS_URL, KgViewState, PackLicensing, PackTier, data_menu,
    filter_kg_list, filter_kg_packs, licensing_label, no_graph_match, no_pack_match, picker_rows,
    source_badge, tier_label, view_active, view_label, views_menu,
};
use serde_json::json;

fn state(mode: GraphMode) -> KgViewState<'static> {
    KgViewState {
        relate_on: false,
        mode,
        kb_name: None,
    }
}

#[test]
fn the_label_names_the_graph() {
    assert_eq!(view_label(&state(GraphMode::Personal)), "Personal");
    assert_eq!(view_label(&state(GraphMode::Code)), "Code graph");
    assert_eq!(view_label(&state(GraphMode::Kb)), "Compiled KB");
    let relate = KgViewState {
        relate_on: true,
        ..state(GraphMode::Personal)
    };
    assert_eq!(view_label(&relate), "Personal");
}

#[test]
fn the_kb_name_becomes_the_label() {
    let named = |mode, name| KgViewState {
        kb_name: Some(name),
        ..state(mode)
    };
    assert_eq!(
        view_label(&named(GraphMode::Kb, " Backend Engineer ")),
        "Backend Engineer"
    );
    assert_eq!(view_label(&named(GraphMode::Kb, "   ")), "Compiled KB");
    assert_eq!(view_label(&named(GraphMode::Code, "Ignored")), "Code graph");
}

#[test]
fn any_non_default_mode_is_active() {
    assert!(!view_active(&state(GraphMode::Personal)), "default");
    assert!(view_active(&state(GraphMode::Code)), "code");
    assert!(view_active(&state(GraphMode::Kb)), "kb");
    let relate = KgViewState {
        relate_on: true,
        ..state(GraphMode::Personal)
    };
    assert!(view_active(&relate), "relate");
}

#[test]
fn views_menu_rows() {
    let rows = views_menu(&state(GraphMode::Personal));
    assert_eq!(rows.clone().map(|r| r.id), ["relate", "code", "kb"]);
    assert_eq!(
        rows.clone().map(|r| r.title),
        ["Relate nodes", "Code graph", "Compiled KB"]
    );
    assert_eq!(rows.clone().map(|r| r.on), [false, false, false]);
    assert_eq!(
        rows[0].desc,
        "Drag one node onto another - or click several, then Relate - to author your own relationships."
    );
    let rows = views_menu(&state(GraphMode::Code));
    assert_eq!(rows.clone().map(|r| r.on), [false, true, false]);
    assert_eq!(rows[1].title, "Code graph ✓");
}

#[test]
fn data_menu_rows() {
    let rows = data_menu();
    assert_eq!(rows.clone().map(|r| r.id), ["import", "export", "cui"]);
    assert_eq!(
        rows.clone().map(|r| r.title),
        [
            "Import chat history",
            "Export Obsidian vault",
            "CUI archive"
        ]
    );
    assert!(
        rows[0].desc.contains("scanned by the security gate"),
        "{}",
        rows[0].desc
    );
    assert!(
        rows[1].desc.contains("CUI excluded by design"),
        "{}",
        rows[1].desc
    );
    assert!(
        rows[2].desc.ends_with("(32 CFR 2002 · NARA). Audited."),
        "{}",
        rows[2].desc
    );
}

fn kg(id: &str, name: &str, kind: &str) -> KgListItemView {
    // Only packs install read-only.
    let read_only = kind == "pack";
    serde_json::from_value(
        json!({"kg_id": id, "name": name, "read_only": read_only, "source_kind": kind}),
    )
    .expect("kg")
}

fn sample() -> Vec<KgListItemView> {
    vec![
        kg("1", "My Knowledge", "manual"),
        kg("2", "Backend Engineer", "chat"),
        kg("3", "GovCon Contracts Officer", "pack"),
    ]
}

#[test]
fn list_filter() {
    let s = sample();
    let ids = |q: &str| {
        filter_kg_list(&s, q)
            .iter()
            .map(|k| k.kg_id.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(""), ["1", "2", "3"]);
    assert_eq!(ids("  "), ["1", "2", "3"]);
    assert_eq!(ids("eng"), ["2"]);
    assert_eq!(ids(" OFFICER "), ["3"]);
    assert_eq!(ids("zzz"), Vec::<&str>::new());
}

#[test]
fn badges() {
    assert_eq!(
        ["pack", "chat", "obsidian", "manual", "new"].map(source_badge),
        [Some("Pack"), Some("Chat"), Some("Obsidian"), None, None]
    );
}

#[test]
fn rows_mark_the_active_and_read_only() {
    let rows = picker_rows(&sample(), Some("1"), "");
    assert_eq!(
        rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(),
        [
            "My Knowledge ✓",
            "Backend Engineer",
            "GovCon Contracts Officer"
        ]
    );
    assert_eq!(
        rows.iter().map(|r| r.active).collect::<Vec<_>>(),
        [true, false, false]
    );
    assert_eq!(
        rows.iter().map(|r| r.read_only).collect::<Vec<_>>(),
        [false, false, true]
    );
    assert_eq!(
        rows.iter().map(|r| r.badge).collect::<Vec<_>>(),
        [None, Some("Chat"), Some("Pack")]
    );
    let rows = picker_rows(&sample(), None, "backend");
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].kg_id.as_str(), rows[0].active), ("2", false));
}

#[test]
fn empty_messages_trim_the_query() {
    assert_eq!(
        no_graph_match(" zzz "),
        "No knowledge graph matches \"zzz\""
    );
    assert_eq!(no_pack_match(" zzz "), "No KG pack matches \"zzz\"");
}

#[test]
fn the_registry_is_well_formed() {
    assert_eq!(KG_PACKS.len(), 11);
    let ids: std::collections::HashSet<_> = KG_PACKS.iter().map(|p| p.id).collect();
    assert_eq!(ids.len(), KG_PACKS.len());
    assert!(
        KG_PACKS.iter().all(|p| p.url == KG_PACKS_URL),
        "one product page"
    );
}

#[test]
fn pack_filter_reads_every_text_field() {
    assert_eq!(filter_kg_packs(KG_PACKS, "   ").len(), KG_PACKS.len());
    let has = |q: &str, id: &str| filter_kg_packs(KG_PACKS, q).iter().any(|p| p.id == id);
    assert!(has("contracts", "govcon-contracts-officer"), "name");
    assert!(has("RMF", "cmmc-rmf-security-lead"), "name, any case");
    assert!(has("Isso /", "cmmc-rmf-security-lead"), "role");
    assert!(has("source selection", "govcon-contracts-officer"), "desc");
    assert!(has("salesforce", "senior-proposal-manager"), "highlights");
    assert_eq!(filter_kg_packs(KG_PACKS, "techlead").len(), KG_PACKS.len());
    assert!(!has("zzzznope", "ml-engineer"), "no match");
}

#[test]
fn chips() {
    assert_eq!(tier_label(PackTier::FirstParty), "First-party");
    assert_eq!(tier_label(PackTier::Community), "Community");
    assert_eq!(licensing_label(PackLicensing::OneTime), "One-time");
    assert_eq!(licensing_label(PackLicensing::Subscription), "Subscription");
}
