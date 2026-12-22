// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Golden vectors for the plugin catalog from the TypeScript spec
//! (native/fixtures/lucid-ui/skills_plugins/catalog/gen.ts).

use lucid_ui::areas::skills_plugins::catalog::{
    self as c, AddonAction, AddonFacts, CageOrUei, CardAction, CardFacts, ChipTone, DrawerTab,
    Entitlement, EntitlementState, GovAccessStatus, InstalledFacts, Sale, Source,
};

include!("skills_plugins_catalog_golden/data.rs");

fn ent(i: usize) -> Option<Entitlement> {
    ENTS[i].map(
        |(pack_id, state, expires_at, latest, credits, until)| Entitlement {
            pack_id: pack_id.into(),
            state: match state {
                "active" => EntitlementState::Active,
                "expired" => EntitlementState::Expired,
                _ => EntitlementState::None,
            },
            expires_at: expires_at.map(Into::into),
            latest_version: latest.map(Into::into),
            credits_remaining: credits,
            credits_until: until.map(Into::into),
        },
    )
}

fn inst(i: Inst) -> Option<InstalledFacts> {
    i.map(|(version, source, signed)| InstalledFacts {
        id: "herd".into(),
        version: version.into(),
        source: if source == "catalog" {
            Source::Catalog
        } else {
            Source::Private
        },
        signed,
    })
}

fn card_str(a: &CardAction) -> String {
    match a {
        CardAction::Visit { url, label } => format!("visit|{url}|{label}"),
        CardAction::ComingSoon => "coming-soon".into(),
        CardAction::Signin => "signin".into(),
        CardAction::RequestAccess { declined } => format!("request-access|{declined}"),
        CardAction::AccessPending => "access-pending".into(),
        CardAction::Buy { price } => format!("buy|{price}"),
        CardAction::Install => "install".into(),
        CardAction::Installing => "installing".into(),
        CardAction::Open => "open".into(),
        CardAction::OpenWorld => "open-world".into(),
        CardAction::Update { to } => format!("update|{to}"),
        CardAction::Owned { credits } => {
            format!("owned|{}", credits.map_or("null".into(), |n| n.to_string()))
        }
        CardAction::Redeem => "redeem".into(),
        other => panic!("unmapped {other:?}"),
    }
}

fn premium(id: &str) -> &'static c::PremiumPlugin {
    c::PREMIUM_PLUGINS
        .iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| panic!("no premium plugin {id}"))
}

#[test]
fn tables_match_the_ts_order() {
    let p: Vec<_> = c::PREMIUM_PLUGINS.iter().map(|p| p.id).collect();
    assert_eq!(p, PREMIUM_IDS);
    let f: Vec<_> = c::FREE_PLUGINS.iter().map(|p| p.id).collect();
    assert_eq!(f, FREE_IDS);
}

#[test]
fn decide_card_action_matches_ts() {
    for &(id, signed_in, ei, si, gov, installed, busy, now, want, label, meta) in CARDS {
        let (e, s) = (ent(ei), ent(si));
        let f = CardFacts {
            signed_in,
            entitlement: e.as_ref(),
            sponsor: s.as_ref(),
            gov: GovAccessStatus::parse(gov),
            installed_version: installed,
            busy,
            now_iso: now,
        };
        let a = c::decide_card_action(premium(id), &f);
        let ctx = format!(
            "{id} signed_in={signed_in} ent={ei} sponsor={si} gov={gov} inst={installed:?} busy={busy}"
        );
        assert_eq!(card_str(&a), want, "{ctx}");
        assert_eq!(c::card_action_label(&a), label, "{ctx}");
        if let CardAction::Owned { credits } = a {
            assert_eq!(c::owned_pack_meta(credits), meta, "{ctx}");
        }
    }
}

#[test]
fn sponsor_credits_matches_ts() {
    for &(i, now, want) in SPONSOR {
        assert_eq!(
            c::sponsor_credits(ent(i).as_ref(), now),
            want,
            "ent {i} at {now}"
        );
    }
}

#[test]
fn is_newer_version_matches_ts() {
    for &(a, b, want) in NEWER {
        assert_eq!(c::is_newer_version(a, b), want, "{a:?} vs {b:?}");
    }
}

#[test]
fn decide_addon_action_matches_ts() {
    for &(listed, offered, installed, busy, want, label) in ADDONS {
        let i = inst(installed);
        let a = c::decide_addon_action(&AddonFacts {
            listed,
            offered_version: offered,
            installed: i.as_ref(),
            busy,
        });
        let got = match &a {
            AddonAction::Checking => "checking".into(),
            AddonAction::NotOffered => "not-offered".into(),
            AddonAction::Install { version } => format!("install|{version}"),
            AddonAction::Installing => "installing".into(),
            AddonAction::Open => "open".into(),
            AddonAction::Update { from, to } => format!("update|{from}|{to}"),
            other => panic!("unmapped {other:?}"),
        };
        let ctx = format!("listed={listed} offered={offered:?} inst={installed:?} busy={busy}");
        assert_eq!(got, want, "{ctx}");
        assert_eq!(c::addon_action_label(&a), label, "{ctx}");
    }
}

#[test]
fn provenance_and_store_version_match_ts() {
    for &(installed, tone, label, store) in PROVENANCE {
        let i = inst(installed);
        assert_eq!(
            c::store_installed_version(i.as_ref()),
            store,
            "{installed:?}"
        );
        if let Some(i) = &i {
            let chip = c::provenance_chip(i);
            assert_eq!(chip.label, label);
            assert_eq!(
                chip.tone,
                if tone == "ok" {
                    ChipTone::Ok
                } else {
                    ChipTone::Warn
                },
                "{label}"
            );
        }
    }
}

#[test]
fn small_pure_fns_match_ts() {
    for &(fields, q, want) in QUERY {
        assert_eq!(c::matches_query(fields, q), want, "{q:?} over {fields:?}");
    }
    let sorted: Vec<_> = c::sort_free(c::FREE_PLUGINS).iter().map(|p| p.id).collect();
    assert_eq!(sorted, SORTED_FREE);
    let ties: Vec<_> = TIE_NAMES
        .iter()
        .map(|&name| c::FreePlugin {
            name,
            ..c::FREE_PLUGINS[1]
        })
        .collect();
    let tie_sorted: Vec<_> = c::sort_free(&ties).iter().map(|p| p.name).collect();
    assert_eq!(tie_sorted, TIE_SORTED);
    for &(n, want) in DOWNLOADS {
        assert_eq!(c::fmt_downloads(n), want, "{n:?}");
    }
    for &(t, want) in TIERS {
        assert_eq!(c::parse_tier_pref(t).as_str(), want, "{t:?}");
    }
    assert_eq!(DrawerTab::default(), DrawerTab::Premium);
    for &(raw, want) in CAGE {
        let got = match c::parse_cage_or_uei(raw) {
            Ok(CageOrUei::Blank) => "blank".into(),
            Ok(CageOrUei::Cage(v)) => format!("cage|{v}"),
            Ok(CageOrUei::Uei(v)) => format!("uei|{v}"),
            Err(e) => format!("error|{e}"),
            Ok(other) => panic!("unmapped {other:?}"),
        };
        assert_eq!(got, want, "{raw:?}");
    }
    for &(id, want) in PRICE_LABELS.iter().filter(|(id, _)| !id.is_empty()) {
        let Sale::Sold(terms) = premium(id).sale else {
            panic!("{id} is not sold")
        };
        assert_eq!(c::price_label(&terms), want, "{id}");
    }
    let synthetic: Vec<_> = PRICE_LABELS
        .iter()
        .filter(|(id, _)| id.is_empty())
        .map(|r| r.1)
        .collect();
    let mk = |billing, per_license| c::SoldTerms {
        lookup_key: "",
        available: true,
        price: "$1",
        billing,
        per_license,
        quote_url: None,
    };
    let monthly = Some(c::Billing::Monthly);
    let per = [mk(None, true), mk(monthly, false), mk(monthly, true)].map(|t| c::price_label(&t));
    assert_eq!(per.as_slice(), synthetic);
    for &(id, world, bundle) in KINDS {
        assert_eq!(
            (c::is_world_plugin(premium(id)), c::is_bundle(premium(id))),
            (world, bundle),
            "{id}"
        );
    }
    for &(g, want) in GATES {
        assert_eq!(c::gate_text(g), Some(want), "{g}");
    }
    assert_eq!(c::gate_text("nope"), None);
}
