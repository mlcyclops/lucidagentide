// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The plugin catalog model, ported from `desktop/renderer/plugin_catalog.ts`.
//!
//! Pure data and pure decisions: the drawer renders and wires, this module decides. The data tables live in
//! `table.rs`, generated from the TypeScript by `native/fixtures/lucid-ui/skills_plugins/catalog/gen.ts`.
//! The entitlement rules it leans on (`harness/market/entitlement.ts`) are ported here too.

use std::cmp::Ordering;

mod table;

pub use table::{
    BLACK_ARROW, FREE_PLUGINS, GATE_TEXT, MEETING_HUB_QUOTE_URL, PATRON_PACK_ID,
    PLUGIN_LICENSE_NAME, PLUGIN_LICENSE_URL, PREMIUM_PLUGINS, SPONSOR_CREDITS, SPONSOR_PACK_ID,
    SPONSOR_PICKS, WORLD_PACKS_GROUP, WORLDS_GROUP,
};

/// Which half of PREMIUM a card is listed under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PluginSection {
    /// Civilian apps.
    Civilian,
    /// Government apps: bought only with approved access.
    Government,
}

/// Palette token a generated poster is tinted with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PosterTone {
    /// `--accent-rgb`.
    Accent,
    /// `--cyan-rgb`.
    Cyan,
    /// `--green-rgb`.
    Green,
    /// `--amber-rgb`.
    Amber,
    /// `--blue-rgb`.
    Blue,
    /// `--violet-rgb`.
    Violet,
}

/// How a card's poster is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Poster {
    /// A bundled `<id>-poster.webp`.
    Webp,
    /// Drawn from `glyph` and `tone`.
    Generated,
}

/// How a card's picture is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginMedia {
    /// A bundled `<id>-loop.mp4` plays over the poster while visible (TS `loop`).
    pub looped: bool,
    /// The poster kind.
    pub poster: Poster,
    /// Icon word of the generated poster.
    pub glyph: &'static str,
    /// Tint of the generated poster.
    pub tone: PosterTone,
}

/// A subscription billing period; absent means one-time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Billing {
    /// Billed monthly.
    Monthly,
}

/// The terms of a card sold through LUCID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoldTerms {
    /// Stripe lookup key, resolved server-side.
    pub lookup_key: &'static str,
    /// The package is built, signed and verified; else Coming soon.
    pub available: bool,
    /// The price label (never drawn in the Rust app).
    pub price: &'static str,
    /// `Some(Monthly)` for a subscription, `None` for one-time.
    pub billing: Option<Billing>,
    /// Priced per license.
    pub per_license: bool,
    /// Where a team asks for a quote (https).
    pub quote_url: Option<&'static str>,
}

/// How a premium card is sold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Sale {
    /// Sold through LUCID.
    Sold(SoldTerms),
    /// Never sold here: the card opens `href` in the system browser.
    LinkOut {
        /// The external page.
        href: &'static str,
        /// The button text.
        link_label: &'static str,
        /// The partner that sells it, if any.
        partner: Option<&'static str>,
    },
}

/// One PREMIUM card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PremiumPlugin {
    /// Stable id, also the entitlement id.
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Short kicker line.
    pub kicker: &'static str,
    /// The pitch paragraph.
    pub pitch: &'static str,
    /// The "With LUCID Agent" line.
    pub lucid: &'static str,
    /// Its section.
    pub section: PluginSection,
    /// Its picture.
    pub media: PluginMedia,
    /// The heading it is listed under instead of its section's.
    pub group: Option<&'static str>,
    /// How it is sold.
    pub sale: Sale,
}

/// A FREE row's status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FreeStatus {
    /// Pinned to the top.
    Featured,
    /// LUCID already ships it.
    BuiltIn,
    /// On the roadmap.
    Planned,
    /// An optional add-on installed on request.
    AddOn,
}

/// One line of an add-on's how-to sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddonStep {
    /// The command to type.
    pub command: &'static str,
    /// What it does.
    pub what: &'static str,
}

/// One FREE card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FreePlugin {
    /// Stable id.
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// One line: what it does.
    pub desc: &'static str,
    /// The upstream project.
    pub repo: Option<&'static str>,
    /// Category label.
    pub category: &'static str,
    /// Verified community downloads.
    pub downloads: Option<u64>,
    /// Canonical order.
    pub rank: u32,
    /// Status.
    pub status: FreeStatus,
    /// The "With LUCID Agent" line.
    pub lucid: &'static str,
    /// Poster glyph.
    pub glyph: &'static str,
    /// Poster tone.
    pub tone: PosterTone,
    /// An add-on's how-to sheet (empty when absent).
    pub how_to: &'static [AddonStep],
    /// The add-on serves a read-only page.
    pub page: bool,
}

/// The drawer's tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum DrawerTab {
    /// PREMIUM, where every open lands.
    #[default]
    Premium,
    /// FREE.
    Free,
    /// INSTALLED.
    Installed,
}

impl DrawerTab {
    /// The TS string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Premium => "premium",
            Self::Free => "free",
            Self::Installed => "installed",
        }
    }
}

/// Where an installed package came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Source {
    /// The LUCID store.
    Catalog,
    /// A private file.
    Private,
    /// The engine named no source this build knows: neither the store's nor removable.
    Unknown,
}

/// The engine's `GET /api/plugins` row facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledFacts {
    /// Package id.
    pub id: String,
    /// Installed version.
    pub version: String,
    /// Provenance.
    pub source: Source,
    /// Signed by the publisher.
    pub signed: bool,
}

/// A chip tone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChipTone {
    /// Good.
    Ok,
    /// Warning.
    Warn,
}

/// An Installed row's provenance chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProvenanceChip {
    /// Tone.
    pub tone: ChipTone,
    /// Label.
    pub label: &'static str,
}

/// An install gate (ADR-0462).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PluginGate {
    /// Manifest invalid.
    Manifest,
    /// Checksum mismatch.
    Hash,
    /// Untrusted signature.
    Signature,
    /// Authenticode failure.
    Authenticode,
    /// Scanner refusal.
    Scan,
    /// Download failure.
    Download,
    /// Private install refused.
    Private,
}

impl PluginGate {
    /// Parse the TS string.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "manifest" => Self::Manifest,
            "hash" => Self::Hash,
            "signature" => Self::Signature,
            "authenticode" => Self::Authenticode,
            "scan" => Self::Scan,
            "download" => Self::Download,
            "private" => Self::Private,
            _ => return None,
        })
    }
}

/// An entitlement record's state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum EntitlementState {
    /// Active.
    Active,
    /// Expired.
    Expired,
    /// None.
    #[default]
    None,
}

/// The backend's (user, pack) entitlement (`harness/market/entitlement.ts`), the fields decisions read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entitlement {
    /// Pack or plugin id.
    pub pack_id: String,
    /// State.
    pub state: EntitlementState,
    /// ISO lapse date.
    pub expires_at: Option<String>,
    /// Newest published package version.
    pub latest_version: Option<String>,
    /// Sponsor pack's unspent world credits.
    pub credits_remaining: Option<f64>,
    /// ISO date the credits lapse.
    pub credits_until: Option<String>,
}

/// Government access status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum GovAccessStatus {
    /// Never asked.
    #[default]
    None,
    /// Waiting.
    Pending,
    /// Approved.
    Approved,
    /// Declined.
    Declined,
}

impl GovAccessStatus {
    /// Fail-closed parse: anything unknown is `None`.
    #[must_use]
    pub fn parse(s: &str) -> Self {
        match s {
            "pending" => Self::Pending,
            "approved" => Self::Approved,
            "declined" => Self::Declined,
            _ => Self::None,
        }
    }
}

/// The fail-closed pack decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PackAction {
    /// Must sign in.
    Signin,
    /// Buy it.
    Checkout,
    /// Owned.
    Pull,
}

/// A JS-truthy optional string.
fn present(s: Option<&str>) -> Option<&str> {
    s.filter(|s| !s.is_empty())
}

/// True only for an active, unexpired entitlement.
#[must_use]
pub fn is_entitled(ent: Option<&Entitlement>, now_iso: &str) -> bool {
    let Some(e) = ent else { return false };
    if e.state != EntitlementState::Active {
        return false;
    }
    present(e.expires_at.as_deref()).is_none_or(|x| x > now_iso)
}

/// Signed out: signin; entitled: pull; else checkout.
#[must_use]
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors the TS AuthState { signedIn }"
)]
pub fn decide_pack_action(signed_in: bool, ent: Option<&Entitlement>, now_iso: &str) -> PackAction {
    if !signed_in {
        PackAction::Signin
    } else if is_entitled(ent, now_iso) {
        PackAction::Pull
    } else {
        PackAction::Checkout
    }
}

/// The price line of a sold card (never drawn in the Rust app).
#[must_use]
pub fn price_label(p: &SoldTerms) -> String {
    if p.billing != Some(Billing::Monthly) {
        return format!("One-time {}", p.price);
    }
    format!(
        "{}/mo{}",
        p.price,
        if p.per_license { " per license" } else { "" }
    )
}

/// Featured first, then rank, then name.
#[must_use]
pub fn sort_free(list: &[FreePlugin]) -> Vec<&FreePlugin> {
    let mut v: Vec<&FreePlugin> = list.iter().collect();
    v.sort_by(|a, b| {
        (b.status == FreeStatus::Featured)
            .cmp(&(a.status == FreeStatus::Featured))
            .then(a.rank.cmp(&b.rank))
            .then_with(|| locale_compare(a.name, b.name))
    });
    v
}

/// Case-insensitive substring filter; a blank query keeps everything.
#[must_use]
pub fn matches_query(fields: &[&str], query: &str) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty() || fields.iter().any(|f| f.to_lowercase().contains(&q))
}

/// `6_487_654` -> "6.5M", `412_000` -> "412K", `None` -> "".
#[must_use]
pub fn fmt_downloads(n: Option<u64>) -> String {
    match n {
        None | Some(0) => String::new(),
        Some(n) if n >= 1_000_000 => {
            // JS toFixed(1) on the double n / 1e6: Rust's {:.1} rounds the same exact binary value, except on an
            // exact decimal tie (x.x5 is exact only for quarters), where JS picks the larger and Rust picks even.
            #[expect(
                clippy::as_conversions,
                clippy::cast_precision_loss,
                reason = "mirrors JS Number division"
            )]
            let x = n as f64 / 1_000_000.0;
            let tie = n % 250_000 == 0 && (n / 250_000) % 2 == 1;
            let s = format!("{:.1}", if tie { x + 0.01 } else { x });
            format!("{}M", s.strip_suffix(".0").unwrap_or(&s))
        }
        Some(n) if n >= 1_000 => format!("{}K", (n + 500) / 1_000),
        Some(n) => n.to_string(),
    }
}

/// A tab from `data-plg-tier`; anything else is PREMIUM.
#[must_use]
pub fn parse_tier_pref(raw: Option<&str>) -> DrawerTab {
    match raw {
        Some("free") => DrawerTab::Free,
        Some("installed") => DrawerTab::Installed,
        _ => DrawerTab::Premium,
    }
}

/// The version a store card counts as installed: only a store install.
#[must_use]
pub fn store_installed_version(p: Option<&InstalledFacts>) -> Option<&str> {
    p.filter(|p| p.source == Source::Catalog)
        .map(|p| p.version.as_str())
}

/// The provenance chip on an Installed row.
#[must_use]
pub fn provenance_chip(p: &InstalledFacts) -> ProvenanceChip {
    match (p.source, p.signed) {
        (Source::Catalog, _) => ProvenanceChip {
            tone: ChipTone::Ok,
            label: "LUCID store",
        },
        (Source::Private | Source::Unknown, true) => ProvenanceChip {
            tone: ChipTone::Ok,
            label: "Private, signed by TECHLEAD 187 LLC",
        },
        (Source::Private | Source::Unknown, false) => ProvenanceChip {
            tone: ChipTone::Warn,
            label: "Private, unsigned",
        },
    }
}

/// The plain-language reason for an install gate given as its TS string.
#[must_use]
pub fn gate_text(gate: &str) -> Option<&'static str> {
    let g = PluginGate::parse(gate)?;
    GATE_TEXT.iter().find(|(k, _)| *k == g).map(|(_, t)| *t)
}

/// `v?MAJOR.MINOR.PATCH(-PRE)?` parsed like the TS regex.
fn parse_version(v: &str) -> Option<([f64; 3], &str)> {
    let v = v.trim();
    let v = v.strip_prefix('v').unwrap_or(v);
    let (core, pre) = match v.split_once('-') {
        Some((c, p)) => {
            if p.is_empty()
                || !p
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
            {
                return None;
            }
            (c, p)
        }
        None => (v, ""),
    };
    let mut n = [0.0; 3];
    let mut parts = core.split('.');
    for slot in &mut n {
        let p = parts.next()?;
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *slot = p.parse().ok()?;
    }
    parts.next().is_none().then_some((n, pre))
}

/// Is `candidate` a strictly newer release than `installed`? An unparseable side is never newer.
#[must_use]
pub fn is_newer_version(candidate: Option<&str>, installed: Option<&str>) -> bool {
    let (Some(a), Some(b)) = (
        parse_version(candidate.unwrap_or("")),
        parse_version(installed.unwrap_or("")),
    ) else {
        return false;
    };
    for i in 0..3 {
        match a.0[i].partial_cmp(&b.0[i]) {
            Some(Ordering::Equal) => {}
            o => return o == Some(Ordering::Greater),
        }
    }
    if a.1 == b.1 {
        return false;
    }
    if a.1.is_empty() {
        return true;
    }
    if b.1.is_empty() {
        return false;
    }
    locale_compare_numeric(a.1, b.1) == Ordering::Greater
}

/// ICU-root-like ordering class: punctuation, then digits, then letters.
fn class(c: char) -> u8 {
    if c.is_ascii_digit() {
        1
    } else if c.is_alphanumeric() {
        2
    } else {
        0
    }
}

/// A small `localeCompare` stand-in: class, then case-folded char, then lowercase-first case tie-break.
/// With `numeric`, digit runs compare by value.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one private helper behind two named wrappers"
)]
fn compare_with(a: &str, b: &str, numeric: bool) -> Ordering {
    let tok = |s: &str| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for c in s.chars() {
            match out.last_mut() {
                Some(t)
                    if numeric && c.is_ascii_digit() && t.chars().all(|x| x.is_ascii_digit()) =>
                {
                    t.push(c);
                }
                _ => out.push(c.to_string()),
            }
        }
        out
    };
    let (ta, tb) = (tok(a), tok(b));
    for (x, y) in ta.iter().zip(&tb) {
        let (cx, cy) = (
            x.chars().next().unwrap_or(' '),
            y.chars().next().unwrap_or(' '),
        );
        let ord = class(cx).cmp(&class(cy)).then_with(|| {
            if numeric && class(cx) == 1 {
                let (x, y) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                x.len().cmp(&y.len()).then_with(|| x.cmp(y))
            } else {
                x.to_lowercase().cmp(&y.to_lowercase())
            }
        });
        if ord != Ordering::Equal {
            return ord;
        }
    }
    ta.len().cmp(&tb.len()).then_with(|| {
        // Lowercase sorts before uppercase on a case-only difference.
        b.cmp(a)
    })
}

fn locale_compare(a: &str, b: &str) -> Ordering {
    compare_with(a, b, false)
}

fn locale_compare_numeric(a: &str, b: &str) -> Ordering {
    compare_with(a, b, true)
}

/// What a premium card's one button does right now.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CardAction {
    /// Open the link-out page.
    Visit {
        /// The page.
        url: String,
        /// The button text.
        label: String,
    },
    /// Not on sale yet.
    ComingSoon,
    /// Must sign in.
    Signin,
    /// Ask for Government access.
    RequestAccess {
        /// A previous request was declined.
        declined: bool,
    },
    /// Government access pending.
    AccessPending,
    /// Buy it.
    Buy {
        /// The price label (never drawn).
        price: String,
    },
    /// Install the entitled package.
    Install,
    /// Work in flight.
    Installing,
    /// Open the installed plugin.
    Open,
    /// Open an installed world in Visualize.
    OpenWorld,
    /// A newer version is published.
    Update {
        /// The newer version.
        to: String,
    },
    /// An owned world pack (terminal).
    Owned {
        /// Sponsor credits left; `None` for Patron Class.
        credits: Option<u32>,
    },
    /// Unlock a world with a Sponsor credit.
    Redeem,
}

/// Is this card a Lucid Agent World?
#[must_use]
pub fn is_world_plugin(p: &PremiumPlugin) -> bool {
    p.group == Some(WORLDS_GROUP)
}

/// Is this card a Lucid Agent World Pack?
#[must_use]
pub fn is_bundle(p: &PremiumPlugin) -> bool {
    p.group == Some(WORLD_PACKS_GROUP)
}

/// The Sponsor pack's spendable world credits right now (fail-closed: missing is 0).
#[must_use]
pub fn sponsor_credits(ent: Option<&Entitlement>, now_iso: &str) -> u32 {
    if !is_entitled(ent, now_iso) {
        return 0;
    }
    let Some(e) = ent else { return 0 };
    if present(e.credits_until.as_deref()).is_some_and(|u| u <= now_iso) {
        return 0;
    }
    match e.credits_remaining {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "finite, positive, floored; saturates"
        )]
        Some(n) if n.is_finite() && n > 0.0 => n.floor() as u32,
        _ => 0,
    }
}

/// What a premium card can see.
#[derive(Clone, Copy, Debug)]
pub struct CardFacts<'a> {
    /// Signed in to the store.
    pub signed_in: bool,
    /// The (user, plugin) entitlement.
    pub entitlement: Option<&'a Entitlement>,
    /// The Sponsor pack's entitlement.
    pub sponsor: Option<&'a Entitlement>,
    /// Government access status.
    pub gov: GovAccessStatus,
    /// Locally installed version.
    pub installed_version: Option<&'a str>,
    /// Work in flight.
    pub busy: bool,
    /// Now, ISO.
    pub now_iso: &'a str,
}

/// The card state machine (ADR-0461/0463/0465); see the TS for the ordering rules.
#[must_use]
pub fn decide_card_action(p: &PremiumPlugin, f: &CardFacts<'_>) -> CardAction {
    let s = match p.sale {
        Sale::LinkOut {
            href, link_label, ..
        } => {
            return CardAction::Visit {
                url: href.to_owned(),
                label: link_label.to_owned(),
            };
        }
        Sale::Sold(s) => s,
    };
    if !s.available {
        return CardAction::ComingSoon;
    }
    let decision = decide_pack_action(f.signed_in, f.entitlement, f.now_iso);
    if is_bundle(p) {
        return match decision {
            PackAction::Signin => CardAction::Signin,
            PackAction::Pull => CardAction::Owned {
                credits: (p.id == SPONSOR_PACK_ID)
                    .then(|| sponsor_credits(f.entitlement, f.now_iso)),
            },
            PackAction::Checkout => CardAction::Buy {
                price: s.price.to_owned(),
            },
        };
    }
    if f.busy {
        return CardAction::Installing;
    }
    if let Some(installed) = present(f.installed_version) {
        if decision == PackAction::Pull
            && let Some(latest) = present(f.entitlement.and_then(|e| e.latest_version.as_deref()))
            && is_newer_version(Some(latest), Some(installed))
        {
            return CardAction::Update {
                to: latest.to_owned(),
            };
        }
        return if is_world_plugin(p) {
            CardAction::OpenWorld
        } else {
            CardAction::Open
        };
    }
    match decision {
        PackAction::Signin => return CardAction::Signin,
        PackAction::Pull => return CardAction::Install,
        PackAction::Checkout => {}
    }
    if p.section == PluginSection::Government && f.gov != GovAccessStatus::Approved {
        return if f.gov == GovAccessStatus::Pending {
            CardAction::AccessPending
        } else {
            CardAction::RequestAccess {
                declined: f.gov == GovAccessStatus::Declined,
            }
        };
    }
    if is_world_plugin(p) && sponsor_credits(f.sponsor, f.now_iso) > 0 {
        return CardAction::Redeem;
    }
    CardAction::Buy {
        price: s.price.to_owned(),
    }
}

/// The button text for each state.
#[must_use]
pub fn card_action_label(a: &CardAction) -> String {
    match a {
        CardAction::Visit { label, .. } => label.clone(),
        CardAction::ComingSoon => "Coming soon".into(),
        CardAction::Signin => "Sign in to buy".into(),
        CardAction::RequestAccess { declined: true } => "Request again".into(),
        CardAction::RequestAccess { declined: false } => "Request access".into(),
        CardAction::AccessPending => "Access pending".into(),
        CardAction::Buy { price } => format!("Buy {price}"),
        CardAction::Install => "Install".into(),
        CardAction::Installing => "Installing".into(),
        CardAction::Open => "Open".into(),
        CardAction::OpenWorld => "Open in Visualize".into(),
        CardAction::Update { to } => format!("Update to {to}"),
        CardAction::Owned { .. } => "Owned".into(),
        CardAction::Redeem => "Use a credit".into(),
    }
}

/// The foot meta of an owned world pack, from its `credits`.
#[must_use]
pub fn owned_pack_meta(credits: Option<u32>) -> String {
    match credits {
        None => "Every world unlocked".into(),
        Some(0) => "No world credits left".into(),
        Some(1) => "1 world credit left".into(),
        Some(n) => format!("{n} world credits left"),
    }
}

/// What an optional add-on's card offers right now.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AddonAction {
    /// Before the first answer.
    Checking,
    /// This build ships none.
    NotOffered,
    /// Install the offered version.
    Install {
        /// Offered version.
        version: String,
    },
    /// Work in flight.
    Installing,
    /// Open (and Remove beside it).
    Open,
    /// A strictly newer package is offered.
    Update {
        /// Installed version.
        from: String,
        /// Offered version.
        to: String,
    },
}

/// What an add-on card can see.
#[derive(Clone, Copy, Debug)]
pub struct AddonFacts<'a> {
    /// The engine's list answered at least once.
    pub listed: bool,
    /// The version this build offers.
    pub offered_version: Option<&'a str>,
    /// The installed package (any source).
    pub installed: Option<&'a InstalledFacts>,
    /// Work in flight.
    pub busy: bool,
}

/// The add-on card's state (ADR-0541, ADR-0563).
#[must_use]
pub fn decide_addon_action(f: &AddonFacts<'_>) -> AddonAction {
    if f.busy {
        return AddonAction::Installing;
    }
    let offered = present(f.offered_version);
    if let Some(i) = f.installed {
        return match offered {
            Some(o) if is_newer_version(Some(o), Some(&i.version)) => AddonAction::Update {
                from: i.version.clone(),
                to: o.to_owned(),
            },
            _ => AddonAction::Open,
        };
    }
    if !f.listed {
        return AddonAction::Checking;
    }
    offered.map_or(AddonAction::NotOffered, |v| AddonAction::Install {
        version: v.to_owned(),
    })
}

/// The add-on button text.
#[must_use]
pub fn addon_action_label(a: &AddonAction) -> &'static str {
    match a {
        AddonAction::Checking => "Checking",
        AddonAction::NotOffered => "Not in this build",
        AddonAction::Install { .. } => "Install",
        AddonAction::Installing => "Installing",
        AddonAction::Open => "Open",
        AddonAction::Update { .. } => "Update",
    }
}

/// The parsed "CAGE or UEI" field.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CageOrUei {
    /// Blank (allowed).
    Blank,
    /// A 5-character CAGE code.
    Cage(String),
    /// A 12-character UEI.
    Uei(String),
}

/// Split the single "CAGE or UEI" field; `Err` holds the inline error text.
///
/// # Errors
/// Anything but blank, 5 or 12 ASCII alphanumerics.
pub fn parse_cage_or_uei(raw: &str) -> Result<CageOrUei, &'static str> {
    let v = raw.trim().to_uppercase();
    if v.is_empty() {
        return Ok(CageOrUei::Blank);
    }
    let alnum = v
        .bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    match v.len() {
        5 if alnum => Ok(CageOrUei::Cage(v)),
        12 if alnum => Ok(CageOrUei::Uei(v)),
        _ => Err("Enter a 5-character CAGE code or a 12-character UEI."),
    }
}
