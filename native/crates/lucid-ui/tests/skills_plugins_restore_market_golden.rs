// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Golden vectors for restore.rs and market.rs from the TypeScript spec
//! (native/fixtures/lucid-ui/skills_plugins/restore_market/gen.ts).

use std::collections::{HashMap, HashSet};

use lucid_ui::areas::skills_plugins::catalog::{Entitlement, EntitlementState};
use lucid_ui::areas::skills_plugins::market::{
    DriveScope, ImportLineInput, ImportState, MarketBootConfig, MarketMode, PackSignInState,
    PendingCheckout, TokenRecord, build_sign_in_url, choose_market_mode, format_import_line,
    pack_sign_in_copy, parse_auth_callback, should_resume_checkout,
};
use lucid_ui::areas::skills_plugins::restore::{
    EntitlementAnswer, HealthRef, HealthStatus, NamedKind, Pending, PluginKind, RepairView,
    RestoreFacts, name_list, newest_repair_at, not_entitled_copy, not_in_store_copy, parse_id_list,
    pending_copy, plan_restore, purchase_noun, repaired_copy, restorable_store_item, restored_copy,
    unseen_repairs,
};

/// An entitlement answer as the generator writes it.
enum A {
    Record(&'static str, Option<&'static str>),
    NoRecord,
    Unreachable,
}

struct Plan {
    items: &'static [(&'static str, &'static str)],
    signed_in: bool,
    store_reachable: bool,
    ents: &'static [(&'static str, A)],
    given_up: &'static [&'static str],
    manual: bool,
    want: [&'static [&'static str]; 5],
}

struct Rec {
    id_token: &'static str,
    email: Option<&'static str>,
    expires_at: f64,
    refresh_token: Option<&'static str>,
    drive_token: Option<&'static str>,
    drive_expires_at: Option<f64>,
}

struct Imp {
    state: &'static str,
    m: u64,
    t: u64,
    l: u64,
    b: u64,
    updated: Option<f64>,
    cancel: Option<f64>,
    now: f64,
    pct: u32,
    line: &'static str,
    done: bool,
    stalled: bool,
}

/// (copy fn, (name, kind) items, title, desc).
type CopyRow = (
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static str,
    &'static str,
);
/// ((id, at) repairs, seen marker, unseen ids, newest marker).
type RepairRow = (
    &'static [(&'static str, &'static str)],
    Option<&'static str>,
    &'static [&'static str],
    Option<&'static str>,
);
/// (base, email, redirect, drive, want).
type UrlRow = (
    Option<&'static str>,
    Option<&'static str>,
    &'static str,
    bool,
    &'static str,
);

include!("skills_plugins_restore_market_golden/data.rs");

fn kind(s: &str) -> PluginKind {
    PluginKind::parse(s).expect("generator writes known kinds")
}

fn state(s: &str) -> EntitlementState {
    match s {
        "active" => EntitlementState::Active,
        "expired" => EntitlementState::Expired,
        _ => EntitlementState::None,
    }
}

#[test]
fn restorable_store_item_matches_ts() {
    for (id, want) in RESTORABLE {
        assert_eq!(restorable_store_item(id).map(|p| p.name), *want, "{id}");
    }
}

#[test]
fn plan_restore_matches_ts() {
    for (i, c) in PLAN.iter().enumerate() {
        let items: Vec<HealthRef> = c
            .items
            .iter()
            .map(|(id, s)| HealthRef {
                id: (*id).to_owned(),
                status: HealthStatus::parse(s).expect("known status"),
            })
            .collect();
        let entitlements: HashMap<String, EntitlementAnswer> = c
            .ents
            .iter()
            .map(|(id, a)| {
                let a = match a {
                    A::Record(s, exp) => EntitlementAnswer::Record(Entitlement {
                        pack_id: (*id).to_owned(),
                        state: state(s),
                        expires_at: exp.map(str::to_owned),
                        ..Entitlement::default()
                    }),
                    A::NoRecord => EntitlementAnswer::NoRecord,
                    A::Unreachable => EntitlementAnswer::Unreachable,
                };
                ((*id).to_owned(), a)
            })
            .collect();
        let facts = RestoreFacts {
            signed_in: c.signed_in,
            store_reachable: c.store_reachable,
            entitlements,
            now_iso: NOW.to_owned(),
            given_up: c
                .given_up
                .iter()
                .map(|s| (*s).to_owned())
                .collect::<HashSet<_>>(),
            manual: c.manual,
        };
        let p = plan_restore(&items, &facts);
        let got = [
            &p.install,
            &p.signin,
            &p.offline,
            &p.not_entitled,
            &p.not_in_store,
        ];
        for (g, w) in got.iter().zip(c.want) {
            assert_eq!(g.as_slice(), w, "case {i}");
        }
    }
}

#[test]
fn noun_and_name_list_match_ts() {
    for (kinds, want) in NOUN {
        let k: Vec<PluginKind> = kinds.iter().map(|s| kind(s)).collect();
        assert_eq!(purchase_noun(&k), *want, "{kinds:?}");
    }
    for (names, max, want) in NAMES {
        assert_eq!(name_list(names, *max), *want, "{names:?} {max}");
    }
}

#[test]
fn restore_copy_matches_ts() {
    for (f, items, title, desc) in COPY {
        let nk: Vec<NamedKind> = items
            .iter()
            .map(|(n, k)| NamedKind {
                name: (*n).to_owned(),
                kind: kind(k),
            })
            .collect();
        let names: Vec<&str> = items.iter().map(|(n, _)| *n).collect();
        let c = match *f {
            "restored" => restored_copy(&nk),
            "repaired" => repaired_copy(&nk),
            "pending_signed_out" => pending_copy(&names, Pending::SignedOut),
            "pending_offline" => pending_copy(&names, Pending::Offline),
            "not_entitled" => not_entitled_copy(&names),
            "not_in_store" => not_in_store_copy(&names),
            other => panic!("unknown copy fn {other}"),
        };
        assert_eq!(
            (c.title.as_str(), c.desc.as_str()),
            (*title, *desc),
            "{f} {names:?}"
        );
        assert!(!c.desc.contains(['\u{2014}', '\u{2013}']), "no dashes");
    }
}

#[test]
fn repairs_and_id_list_match_ts() {
    for (list, seen, unseen, newest) in REPAIRS {
        let r: Vec<RepairView> = list
            .iter()
            .map(|(id, at)| RepairView {
                id: (*id).to_owned(),
                name: (*id).to_owned(),
                kind: PluginKind::World,
                version: "1.0.0".to_owned(),
                at: (*at).to_owned(),
            })
            .collect();
        let got: Vec<&str> = unseen_repairs(&r, *seen)
            .iter()
            .map(|x| x.id.as_str())
            .collect();
        assert_eq!(got, *unseen, "{list:?} {seen:?}");
        assert_eq!(newest_repair_at(&r, *seen), *newest, "{list:?} {seen:?}");
    }
    for (raw, want) in ID_LIST {
        assert_eq!(parse_id_list(*raw), *want, "{raw:?}");
    }
}

#[test]
fn market_boot_matches_ts() {
    let mode = |s: &str| match s {
        "firebase" => MarketMode::Firebase,
        "stub" => MarketMode::Stub,
        _ => MarketMode::Off,
    };
    for (present, m, base, want) in MODE {
        let cfg = MarketBootConfig {
            mode: m.map(mode),
            functions_base_url: base.map(str::to_owned),
            sign_in_url: None,
        };
        assert_eq!(
            choose_market_mode(present.then_some(&cfg)),
            mode(want),
            "{m:?} {base:?}"
        );
    }
    for (base, email, redirect, drive, want) in SIGN_IN_URL {
        let d = if *drive {
            DriveScope::Yes
        } else {
            DriveScope::No
        };
        assert_eq!(
            build_sign_in_url(*base, *email, redirect, d),
            *want,
            "{base:?}"
        );
    }
}

#[test]
fn parse_auth_callback_matches_ts() {
    for (url, want) in AUTH {
        let want = want.as_ref().map(|r| TokenRecord {
            id_token: r.id_token.to_owned(),
            email: r.email.map(str::to_owned),
            expires_at: r.expires_at,
            refresh_token: r.refresh_token.map(str::to_owned),
            drive_token: r.drive_token.map(str::to_owned),
            drive_expires_at: r.drive_expires_at,
        });
        assert_eq!(parse_auth_callback(url, AUTH_NOW), want, "{url}");
    }
}

#[test]
fn pack_cta_matches_ts() {
    assert!(
        !RESUME_NULL && !should_resume_checkout(None, 1.0),
        "null never resumes"
    );
    for (null, id, started, now, want) in RESUME {
        let p = PendingCheckout {
            pack_id: (*id).to_owned(),
            pack_name: "P".to_owned(),
            started_at: *started,
        };
        assert_eq!(
            should_resume_checkout((!null).then_some(&p), *now),
            *want,
            "{id:?} {started} {now}"
        );
    }
    for (st, name, reason, title, desc) in PACK_COPY {
        let s = match *st {
            "pending" => PackSignInState::Pending,
            "resumed" => PackSignInState::Resumed,
            _ => PackSignInState::Blocked,
        };
        let c = pack_sign_in_copy(s, name, *reason);
        assert_eq!(
            (c.title.as_str(), c.desc.as_str()),
            (*title, *desc),
            "{st} {name:?} {reason:?}"
        );
    }
}

#[test]
fn import_line_matches_ts() {
    for v in IMPORT {
        let state = match v.state {
            "running" => ImportState::Running,
            "done" => ImportState::Done,
            "failed" => ImportState::Failed,
            _ => ImportState::Cancelled,
        };
        let r = format_import_line(&ImportLineInput {
            state,
            messages: v.m,
            total_messages: v.t,
            learned: v.l,
            blocked: v.b,
            updated_at: v.updated,
            cancel_requested_at: v.cancel,
            now: v.now,
        });
        assert_eq!(
            (r.pct, r.line.as_str(), r.done, r.stalled),
            (v.pct, v.line, v.done, v.stalled),
            "{}",
            v.line
        );
    }
}

#[test]
fn an_auth_link_with_a_port_is_refused() {
    // `URL.host` in market_auth.ts includes the port, so `auth:1234` is not `auth`.
    assert_eq!(
        parse_auth_callback("lucid://auth:1234?token=t", AUTH_NOW),
        None
    );
}

#[test]
fn token_record_debug_hides_every_token() {
    let t = parse_auth_callback(
        "lucid://auth?token=SECRET-ID&refresh=SECRET-R&drive_token=SECRET-D",
        AUTH_NOW,
    )
    .expect("record");
    let shown = format!("{t:?}");
    assert!(!shown.contains("SECRET"), "{shown}");
}
