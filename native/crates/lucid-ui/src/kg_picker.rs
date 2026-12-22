// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The knowledge graph header menus, the named-KG picker and the Role KG Packs catalog.
//!
//! Port of the pure half of `desktop/renderer/kg_header.ts` (ADR-0184, ADR-0185, ADR-0205) and
//! `desktop/renderer/kg_packs.ts` (ADR-0205). KG names are user data and stay plain text.

use lucid_api::knowledge::KgListItemView;

/// Which graph is on the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GraphMode {
    /// The personal graph.
    Personal,
    /// The workspace's code graph.
    Code,
    /// The compiled knowledge base.
    Kb,
}

/// The views dropdown's state.
#[derive(Debug, Clone, Copy)]
pub struct KgViewState<'a> {
    /// The relate tool is on (a tool on the personal graph, not a view).
    pub relate_on: bool,
    /// The graph shown.
    pub mode: GraphMode,
    /// The active KG's name.
    pub kb_name: Option<&'a str>,
}

/// The dropdown button's label.
pub fn view_label<'a>(state: &KgViewState<'a>) -> &'a str {
    match state.mode {
        GraphMode::Personal => "Personal",
        GraphMode::Code => "Code graph",
        GraphMode::Kb => state
            .kb_name
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or("Compiled KB"),
    }
}

/// Whether the button carries the active look.
pub fn view_active(state: &KgViewState<'_>) -> bool {
    state.relate_on || matches!(state.mode, GraphMode::Code | GraphMode::Kb)
}

/// One menu row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    /// The action handle.
    pub id: &'static str,
    /// The title, with ` ✓` when on.
    pub title: String,
    /// The explanation under it.
    pub desc: &'static str,
    /// It is the active option.
    pub on: bool,
}

/// The three rows of the views menu.
pub fn views_menu(state: &KgViewState<'_>) -> [MenuItem; 3] {
    let on = |is_on: bool| if is_on { " ✓" } else { "" };
    [
        MenuItem {
            id: "relate",
            title: format!("Relate nodes{}", on(state.relate_on)),
            desc: "Drag one node onto another - or click several, then Relate - to author your own relationships.",
            on: state.relate_on,
        },
        MenuItem {
            id: "code",
            title: format!("Code graph{}", on(state.mode == GraphMode::Code)),
            desc: "This workspace as a graph: files or symbols as nodes, imports and references as edges.",
            on: state.mode == GraphMode::Code,
        },
        MenuItem {
            id: "kb",
            title: format!("Compiled KB{}", on(state.mode == GraphMode::Kb)),
            desc: "Your knowledge graphs - pick, rename, or create one; each is its own page graph you read as data.",
            on: state.mode == GraphMode::Kb,
        },
    ]
}

/// The label of the AI-extraction toggle row of the Data menu.
pub const AI_EXTRACTION_TITLE: &str = "AI extraction on import";
/// Its explanation.
pub const AI_EXTRACTION_DESC: &str = "Use the model to pull richer facts + real relationships from each message. Slower, uses model quota (capped at 500 messages); off = the free, instant pass.";

/// The action rows of the Data menu (`import`, `export`, `cui`; the last one is painted as dangerous).
pub fn data_menu() -> [MenuItem; 3] {
    [
        MenuItem {
            id: "import",
            title: "Import chat history".to_string(),
            desc: "Bring in a ChatGPT, Claude, or Gemini export - every message is scanned by the security gate before anything is learned.",
            on: false,
        },
        MenuItem {
            id: "export",
            title: "Export Obsidian vault".to_string(),
            desc: "Decrypt your Personal + Work knowledge into a portable vault - notes + wikilinks, CUI excluded by design, audited.",
            on: false,
        },
        MenuItem {
            id: "cui",
            title: "CUI archive".to_string(),
            desc: "Export ONLY the CUI compartment as a CUI-marked, records-managed package with a SHA-256 manifest (32 CFR 2002 · NARA). Audited.",
            on: false,
        },
    ]
}

/// Case-insensitive substring filter over the KG name; a blank query keeps everything.
pub fn filter_kg_list<'a>(items: &'a [KgListItemView], query: &str) -> Vec<&'a KgListItemView> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        items.iter().collect()
    } else {
        items
            .iter()
            .filter(|k| k.name.to_lowercase().contains(&q))
            .collect()
    }
}

/// The origin badge; `manual` and unknown kinds carry none.
pub fn source_badge(source_kind: &str) -> Option<&'static str> {
    match source_kind {
        "pack" => Some("Pack"),
        "chat" => Some("Chat"),
        "obsidian" => Some("Obsidian"),
        _ => None,
    }
}

/// One picker row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerRow {
    /// The KG id the pick, export and rename actions carry.
    pub kg_id: String,
    /// The name, with ` ✓` when active.
    pub label: String,
    /// The origin badge.
    pub badge: Option<&'static str>,
    /// Show the read-only lock.
    pub read_only: bool,
    /// It is the active KG.
    pub active: bool,
}

/// The picker's rows after filtering.
pub fn picker_rows(
    items: &[KgListItemView],
    active_id: Option<&str>,
    query: &str,
) -> Vec<PickerRow> {
    filter_kg_list(items, query)
        .into_iter()
        .map(|k| {
            let active = active_id == Some(k.kg_id.as_str());
            PickerRow {
                kg_id: k.kg_id.clone(),
                label: format!("{}{}", k.name, if active { " ✓" } else { "" }),
                badge: source_badge(&k.source_kind),
                read_only: k.read_only,
                active,
            }
        })
        .collect()
}

/// The line shown when no KG matches.
pub fn no_graph_match(query: &str) -> String {
    format!("No knowledge graph matches \"{}\"", query.trim())
}

/// Where a pack comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PackTier {
    /// Authored by `TechLead` 187 LLC.
    FirstParty,
    /// A marketplace seller.
    Community,
}

/// How a pack is sold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PackLicensing {
    /// One purchase.
    OneTime,
    /// Subscription or seat.
    Subscription,
}

/// One catalog row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KgPack {
    /// Stable product id.
    pub id: &'static str,
    /// The name.
    pub name: &'static str,
    /// The position the pack embodies.
    pub role: &'static str,
    /// What knowledge it carries.
    pub desc: &'static str,
    /// Who wrote it.
    pub author: &'static str,
    /// Its origin.
    pub tier: PackTier,
    /// How it is sold.
    pub licensing: PackLicensing,
    /// The product page.
    pub url: &'static str,
    /// What it was seeded from.
    pub highlights: &'static str,
}

/// The public product page.
pub const KG_PACKS_URL: &str = "https://lucid-agent.web.app/";

/// The curated shelf, in registry order.
pub const KG_PACKS: &[KgPack] = &[
    KgPack {
        id: "senior-proposal-manager",
        name: "Senior Proposal Manager",
        role: "Proposal Manager / DoD RFP Compliance Lead",
        desc: "DoD RFP proposal management: Section L/M/K response patterns, compliance matrices, color-team reviews, and proposal production.",
        author: "TechLead 187 LLC",
        tier: PackTier::FirstParty,
        licensing: PackLicensing::Subscription,
        url: KG_PACKS_URL,
        highlights: "The flagship pack: seeded from a working proposal shop's RFP responses, color-team reviews, and Salesforce BD workflows.",
    },
    KgPack {
        id: "govcon-contracts-officer",
        name: "GovCon Contracts Officer",
        role: "Contracting Officer / Specialist",
        desc: "FAR/DFARS-grounded contracting: source selection, negotiation, and administration.",
        author: "TechLead 187 LLC",
        tier: PackTier::FirstParty,
        licensing: PackLicensing::OneTime,
        url: KG_PACKS_URL,
        highlights: "Seeded from curated FAR/DFARS guidance and years of contracting Q&A.",
    },
    KgPack {
        id: "cmmc-rmf-security-lead",
        name: "CMMC & RMF Security Lead",
        role: "ISSO / Security Control Assessor",
        desc: "CMMC 2.0 and NIST SP 800-171/800-53 RMF: controls, POA&Ms, and assessment objectives.",
        author: "TechLead 187 LLC",
        tier: PackTier::FirstParty,
        licensing: PackLicensing::Subscription,
        url: KG_PACKS_URL,
        highlights: "Curated control catalogs, assessment objectives, and remediation patterns.",
    },
    KgPack {
        id: "program-manager-evm",
        name: "Program Manager (EVM)",
        role: "Program / Project Manager",
        desc: "CMMI and Earned Value Management: IMS, EAC, variance analysis, and program controls.",
        author: "TechLead 187 LLC",
        tier: PackTier::FirstParty,
        licensing: PackLicensing::Subscription,
        url: KG_PACKS_URL,
        highlights: "Curated EVM formulas, IMS practices, and PM governance.",
    },
    KgPack {
        id: "cleared-software-engineer",
        name: "Cleared Software Engineer",
        role: "Software Engineer (cleared)",
        desc: "Secure SDLC for classified/air-gapped work: STIGs, secure coding, and ATO evidence.",
        author: "TechLead 187 LLC",
        tier: PackTier::FirstParty,
        licensing: PackLicensing::Subscription,
        url: KG_PACKS_URL,
        highlights: "Curated STIG guidance and secure-SDLC patterns for RMF packages.",
    },
    KgPack {
        id: "dow-dod-business-development",
        name: "Business Development Capture Manager",
        role: "Business Development / Capture Manager (DoW/DoD)",
        desc: "DoW/DoD business development and capture: pipeline shaping, teaming, gate reviews, and bid decisions.",
        author: "TechLead 187 LLC",
        tier: PackTier::FirstParty,
        licensing: PackLicensing::OneTime,
        url: KG_PACKS_URL,
        highlights: "Seeded from real capture pipelines: opportunity shaping, teaming strategy, and bid/no-bid gates.",
    },
    KgPack {
        id: "sbir-sttr-grants-pi",
        name: "SBIR/STTR & NSF Grants PI",
        role: "Principal Investigator / Grants Lead",
        desc: "SBIR/STTR and NSF grant strategy: solicitations, technical volumes, and Phase I/II execution.",
        author: "TechLead 187 LLC",
        tier: PackTier::FirstParty,
        licensing: PackLicensing::OneTime,
        url: KG_PACKS_URL,
        highlights: "Curated solicitation analysis, technical-volume patterns, and phase-transition playbooks.",
    },
    KgPack {
        id: "senior-backend-engineer",
        name: "Senior Backend Engineer",
        role: "Backend / Platform Engineer",
        desc: "Backend systems and RAG: services, data pipelines, retrieval, and reliability.",
        author: "TechLead 187 LLC",
        tier: PackTier::FirstParty,
        licensing: PackLicensing::OneTime,
        url: KG_PACKS_URL,
        highlights: "Curated service architecture, data-pipeline, and retrieval-engineering patterns.",
    },
    KgPack {
        id: "senior-frontend-uiux-engineer",
        name: "Senior Frontend Engineer (UI/UX)",
        role: "Frontend / UI-UX Engineer",
        desc: "Frontend and UI/UX: design systems, accessibility, and product interaction.",
        author: "TechLead 187 LLC",
        tier: PackTier::FirstParty,
        licensing: PackLicensing::OneTime,
        url: KG_PACKS_URL,
        highlights: "Curated design-system, accessibility, and interaction-design patterns.",
    },
    KgPack {
        id: "ml-engineer",
        name: "Machine Learning Engineer",
        role: "Machine Learning Engineer",
        desc: "ML engineering: training, evaluation, deployment, and MLOps.",
        author: "TechLead 187 LLC",
        tier: PackTier::FirstParty,
        licensing: PackLicensing::OneTime,
        url: KG_PACKS_URL,
        highlights: "Curated training, evaluation, and deployment patterns for production ML.",
    },
    KgPack {
        id: "ste-digital-engineering",
        name: "STE / Digital Engineering",
        role: "Systems / Digital Engineer",
        desc: "Digital engineering and STE: model-based systems engineering and the digital thread.",
        author: "TechLead 187 LLC",
        tier: PackTier::FirstParty,
        licensing: PackLicensing::OneTime,
        url: KG_PACKS_URL,
        highlights: "Curated MBSE practices and digital-thread engineering patterns.",
    },
];

/// Case-insensitive substring filter over name, role, desc, author and highlights.
pub fn filter_kg_packs<'a>(packs: &'a [KgPack], query: &str) -> Vec<&'a KgPack> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        packs.iter().collect()
    } else {
        packs
            .iter()
            .filter(|p| {
                p.name.to_lowercase().contains(&q)
                    || p.role.to_lowercase().contains(&q)
                    || p.desc.to_lowercase().contains(&q)
                    || p.author.to_lowercase().contains(&q)
                    || p.highlights.to_lowercase().contains(&q)
            })
            .collect()
    }
}

/// The tier chip.
pub fn tier_label(tier: PackTier) -> &'static str {
    match tier {
        PackTier::FirstParty => "First-party",
        PackTier::Community => "Community",
    }
}

/// The licensing chip.
pub fn licensing_label(licensing: PackLicensing) -> &'static str {
    match licensing {
        PackLicensing::OneTime => "One-time",
        PackLicensing::Subscription => "Subscription",
    }
}

/// The line shown when no pack matches.
pub fn no_pack_match(query: &str) -> String {
    format!("No KG pack matches \"{}\"", query.trim())
}
