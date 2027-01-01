// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/personal_stats.ts` (P-KGUI.3, ADR-0336): the Personalization card's
//! stat tiles. A tile exists only when its store does; an unknown count is a dash, never 0; the
//! active KG comes first.

use egui::{Frame, Margin, RichText, ScrollArea, Ui};

/// One stat tile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatTile {
    /// Stable id (`scope:personal`, `kg:<id>`).
    pub id: String,
    /// Caption.
    pub label: String,
    /// Display-ready value; `-` is unknown.
    pub value: String,
    /// `personal`, `work`, `cui` or `kg`.
    pub tone: &'static str,
    /// Qualifier ("locked", "read only", "active").
    pub note: Option<&'static str>,
}

/// A KG as the tiles see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatKg {
    /// Id.
    pub kg_id: String,
    /// Name.
    pub name: String,
    /// Read only.
    pub read_only: bool,
    /// In use.
    pub active: bool,
}

/// Compartment counts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScopeCounts {
    /// Personal.
    pub personal: f64,
    /// Work.
    pub work: f64,
    /// CUI.
    pub cui: f64,
}

/// What a CUI vault is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CuiVault {
    /// No store on disk: no tile.
    Absent,
    /// Exists, locked.
    Locked,
    /// Exists, unlocked.
    Unlocked,
}

/// The tiles in display order.
pub fn personal_stat_tiles(
    counts: Option<ScopeCounts>,
    cui: CuiVault,
    kgs: &[StatKg],
    kg_pages: &dyn Fn(&str) -> Option<f64>,
) -> Vec<StatTile> {
    let n = |v: Option<f64>| v.map_or_else(|| "-".to_owned(), super::js_num);
    let mut tiles = vec![
        StatTile {
            id: "scope:personal".into(),
            label: "Personal".into(),
            value: n(counts.map(|c| c.personal)),
            tone: "personal",
            note: None,
        },
        StatTile {
            id: "scope:work".into(),
            label: "Work".into(),
            value: n(counts.map(|c| c.work)),
            tone: "work",
            note: None,
        },
    ];
    if cui != CuiVault::Absent {
        let open = cui == CuiVault::Unlocked;
        tiles.push(StatTile {
            id: "scope:cui".into(),
            label: "CUI".into(),
            value: n(counts.filter(|_| open).map(|c| c.cui)),
            tone: "cui",
            note: (!open).then_some("locked"),
        });
    }
    let mut sorted: Vec<&StatKg> = kgs.iter().collect();
    sorted.sort_by_key(|k| !k.active);
    for k in sorted {
        let name = k.name.trim();
        tiles.push(StatTile {
            id: format!("kg:{}", k.kg_id),
            label: if name.is_empty() {
                "Untitled KG".to_owned()
            } else {
                name.to_owned()
            },
            value: n(kg_pages(&k.kg_id).filter(|p| p.is_finite())),
            tone: "kg",
            note: if k.active {
                Some("active")
            } else {
                k.read_only.then_some("read only")
            },
        });
    }
    tiles
}

/// The tile strip: scrolls sideways, each label one line with its full text on hover.
pub fn personal_stats_ui(ui: &mut Ui, tiles: &[StatTile]) {
    ScrollArea::horizontal()
        .id_salt("pscope-counts")
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for t in tiles {
                    Frame::group(ui.style())
                        .inner_margin(Margin::same(6))
                        .show(ui, |ui| {
                            ui.set_width(96.0);
                            ui.vertical(|ui| {
                                ui.label(RichText::new(t.value.as_str()).strong().size(16.0));
                                let tip = t.note.map_or_else(
                                    || t.label.clone(),
                                    |n| format!("{} ({n})", t.label),
                                );
                                ui.add(egui::Label::new(t.label.as_str()).truncate())
                                    .on_hover_text(tip);
                                if let Some(n) = t.note {
                                    ui.label(RichText::new(n).italics().weak());
                                }
                            });
                        });
                }
            });
        });
}
