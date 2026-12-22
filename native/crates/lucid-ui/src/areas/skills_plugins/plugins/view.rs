// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the Plugins drawer: header, the Premium and Free bodies, cards and sheets. Pure
//! layout: every press comes back as an [`Act`] the drawer acts on.

use egui::accesskit::Role;
use egui::{
    Align, Align2, Button, Color32, CornerRadius, FontId, Frame, Id, Key, Label, Layout, Margin,
    Modal, Response, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, WidgetInfo, vec2,
};
use lucid_ui_kit::widgets::{icon_button, one_line_label, tooltip};

use super::super::catalog::{
    self, AddonAction, CardAction, DrawerTab, FreePlugin, FreeStatus, PluginSection, PosterTone,
    PremiumPlugin, Sale,
};
use super::{Act, Note, PluginsDrawer, Sheet, Tone};
use crate::areas::AreaCtx;

/// Gap between controls; the kit's box audit wants at least 6.
const GAP: f32 = 8.0;
/// Narrowest a card gets before the grid drops a column.
const CARD_MIN_W: f32 = 260.0;
/// Height of the generated poster tile.
const POSTER_H: f32 = 92.0;
/// Width of a sheet.
const SHEET_W: f32 = 560.0;
const CONTROL_H: f32 = 28.0;
/// The tabs, in order (`TABS`).
const TABS: [(DrawerTab, &str); 3] = [
    (DrawerTab::Premium, "Premium"),
    (DrawerTab::Free, "Free"),
    (DrawerTab::Installed, "Installed"),
];

fn tok(ctx: &AreaCtx<'_>, name: &str, fallback: Color32) -> Color32 {
    ctx.palette().color(name).unwrap_or(fallback)
}

fn muted(ctx: &AreaCtx<'_>) -> Color32 {
    tok(ctx, "txt-3", Color32::GRAY)
}

fn tone_color(ctx: &AreaCtx<'_>, t: PosterTone) -> Color32 {
    let name = match t {
        PosterTone::Accent => "accent",
        PosterTone::Cyan => "cyan",
        PosterTone::Green => "green",
        PosterTone::Amber => "amber",
        PosterTone::Blue => "blue",
        PosterTone::Violet => "violet",
    };
    tok(ctx, name, Color32::GRAY)
}

/// A button whose accessible name is `name` (the visible text stays `label`), so the many
/// "Sign in to buy" buttons are told apart by their card.
fn named_button(ui: &mut Ui, label: &str, name: &str) -> Response {
    let resp = ui.add(Button::new(label).min_size(vec2(0.0, CONTROL_H)));
    let enabled = resp.enabled();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    resp
}

/// [`named_button`], greyed out unless `on`.
fn named_button_if(ui: &mut Ui, on: Enabled, label: &str, name: &str) -> Response {
    ui.add_enabled_ui(on == Enabled::Yes, |ui| named_button(ui, label, name))
        .inner
}

/// Whether a card's one button takes presses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Enabled {
    Yes,
    No,
}

/// Draws the open drawer and any sheet; returns this frame's presses.
pub(super) fn draw(ui: &mut Ui, ctx: &AreaCtx<'_>, d: &mut PluginsDrawer) -> Vec<Act> {
    let mut acts = Vec::new();
    ui.spacing_mut().item_spacing = vec2(GAP, GAP);
    head(ui, d, &mut acts);
    ui.separator();
    ScrollArea::vertical()
        .id_salt("plg-body")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(GAP, GAP);
            match d.tab {
                DrawerTab::Installed => {
                    let q = d.query.clone();
                    d.installed_tab.ui(ui, ctx, &q);
                }
                DrawerTab::Free => free_body(ui, ctx, d, &mut acts),
                DrawerTab::Premium => premium_body(ui, ctx, d, &mut acts),
            }
        });
    if let Some(sheet) = d.sheet.as_mut() {
        sheet_ui(ui, ctx, sheet, &mut acts);
    }
    acts
}

/// `drawerShellHtml`: title, the tier toggle, the search field and the close button.
fn head(ui: &mut Ui, d: &mut PluginsDrawer, acts: &mut Vec<Act>) {
    let focus_tab = std::mem::take(&mut d.focus_tab);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Plugins").strong().size(17.0));
        ui.add_space(GAP);
        for (i, (t, label)) in TABS.iter().enumerate() {
            let on = d.tab == *t;
            let r = ui.selectable_label(on, *label);
            if on && focus_tab {
                r.request_focus();
            }
            if r.clicked() && !on {
                acts.push(Act::Tab(*t));
            }
            // Arrow keys move between the tabs, wrapping at either end (the WAI-ARIA tabs pattern).
            if r.has_focus() {
                let step = ui.input(|inp| {
                    if inp.key_pressed(Key::ArrowRight) {
                        Some(1)
                    } else if inp.key_pressed(Key::ArrowLeft) {
                        Some(TABS.len() - 1)
                    } else {
                        None
                    }
                });
                if let Some(s) = step {
                    let next = TABS[(i + s) % TABS.len()].0;
                    acts.push(Act::Tab(next));
                    d.focus_tab = true;
                }
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon_button(ui, "x", "Close plugins").clicked() {
                acts.push(Act::Close);
            }
            let w = (ui.available_width() - GAP).clamp(120.0, 280.0);
            let r = ui.add(
                TextEdit::singleline(&mut d.query)
                    .hint_text("Search plugins")
                    .desired_width(w),
            );
            ui.ctx()
                .accesskit_node_builder(r.id, |n| n.set_label("Search plugins"));
            if r.changed() {
                acts.push(Act::Search);
            }
        });
    });
}

fn lede(ui: &mut Ui, ctx: &AreaCtx<'_>, text: &str) {
    ui.label(RichText::new(text).color(tok(ctx, "txt-2", Color32::GRAY)));
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).strong().size(15.0));
}

fn empty(ui: &mut Ui, ctx: &AreaCtx<'_>, query: &str) {
    ui.label(RichText::new(format!("No plugins match \"{}\".", query.trim())).color(muted(ctx)));
}

/// Columns and card width for `avail` points.
fn columns(avail: f32) -> (usize, f32) {
    let mut cols: u16 = 1;
    while f32::from(cols + 1) * CARD_MIN_W + f32::from(cols) * GAP <= avail && cols < 12 {
        cols += 1;
    }
    let w = (avail - GAP * f32::from(cols - 1)) / f32::from(cols);
    (usize::from(cols), w.max(1.0))
}

/// `.plg-grid`: cards in rows of equal-width columns.
fn grid<T: Copy>(ui: &mut Ui, items: &[T], mut card: impl FnMut(&mut Ui, T, f32)) {
    let (cols, w) = columns(ui.available_width());
    for row in items.chunks(cols) {
        ui.horizontal_top(|ui| {
            for it in row {
                ui.vertical(|ui| {
                    ui.set_width(w);
                    card(ui, *it, w);
                });
            }
        });
    }
}

fn premium_matches(p: &PremiumPlugin, q: &str) -> bool {
    let partner = match &p.sale {
        Sale::LinkOut { partner, .. } => partner.unwrap_or_default(),
        Sale::Sold(_) => "",
    };
    catalog::matches_query(
        &[
            p.name,
            p.kicker,
            p.pitch,
            p.lucid,
            partner,
            p.group.unwrap_or_default(),
        ],
        q,
    )
}

/// The PREMIUM body (`bodyHtml`): packs, worlds, Civilian, Government.
fn premium_body(ui: &mut Ui, ctx: &AreaCtx<'_>, d: &PluginsDrawer, acts: &mut Vec<Act>) {
    let q = d.query.as_str();
    let pick = |keep: &dyn Fn(&PremiumPlugin) -> bool| -> Vec<&'static PremiumPlugin> {
        catalog::PREMIUM_PLUGINS
            .iter()
            .filter(|p| keep(p) && premium_matches(p, q))
            .collect()
    };
    let packs = pick(&|p| p.group == Some(catalog::WORLD_PACKS_GROUP));
    let civ = pick(&|p| p.section == PluginSection::Civilian && p.group.is_none());
    let worlds = pick(&|p| p.group == Some(catalog::WORLDS_GROUP));
    let gov = pick(&|p| p.section == PluginSection::Government && p.group.is_none());
    if packs.is_empty() && civ.is_empty() && worlds.is_empty() && gov.is_empty() {
        empty(ui, ctx, q);
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let c = tok(ctx, "txt-2", Color32::GRAY);
        ui.label(RichText::new("Lucid Agent World Packs and Lucid Agent Worlds for the Visualize view, then full LUCID apps that install in one click and open in a Preview tab. Each is priced on its card, one-time or monthly, under the ").color(c));
        if ui.link(catalog::PLUGIN_LICENSE_NAME).clicked() {
            acts.push(Act::External(catalog::PLUGIN_LICENSE_URL.to_owned()));
        }
        ui.label(RichText::new(".").color(c));
    });
    let card = |ui: &mut Ui, p: &'static PremiumPlugin, w: f32, acts: &mut Vec<Act>| {
        premium_card(ui, ctx, d, p, w, acts);
    };
    if !packs.is_empty() {
        heading(ui, catalog::WORLD_PACKS_GROUP);
        lede(
            ui,
            ctx,
            "Many worlds in one purchase. The worlds a pack unlocks install from their own cards.",
        );
        grid(ui, &packs, |ui, p, w| card(ui, p, w, acts));
    }
    if !worlds.is_empty() {
        heading(ui, catalog::WORLDS_GROUP);
        lede(
            ui,
            ctx,
            "Themed casts, stages, skies, throwables and storms for the Visualize view. An installed world exports as its signed package file, which imports on another machine with no internet.",
        );
        // Folded to two full rows unless unfolded or searching (`worldsGridHtml`).
        let searching = !q.trim().is_empty();
        let (cols, _) = columns(ui.available_width());
        let cap = 2 * cols;
        let capped = !searching && !d.worlds_open;
        let shown = if capped {
            &worlds[..worlds.len().min(cap)]
        } else {
            &worlds[..]
        };
        grid(ui, shown, |ui, p, w| card(ui, p, w, acts));
        if !searching && worlds.len() > cap {
            let label = if capped {
                format!("Show all {} worlds", worlds.len())
            } else {
                "Show fewer worlds".to_owned()
            };
            if ui.button(label).clicked() {
                acts.push(Act::ToggleWorlds);
            }
        }
    }
    if !civ.is_empty() {
        heading(ui, "Civilian");
        grid(ui, &civ, |ui, p, w| card(ui, p, w, acts));
    }
    if !gov.is_empty() {
        heading(ui, "Government");
        lede(
            ui,
            ctx,
            &format!(
                "Sold only after government access is verified. {} partner apps open on the partner's site.",
                catalog::BLACK_ARROW
            ),
        );
        gov_panel(ui, ctx, acts);
        grid(ui, &gov, |ui, p, w| card(ui, p, w, acts));
    }
}

/// `govPanelHtml` signed out: the only state without a store seam.
fn gov_panel(ui: &mut Ui, ctx: &AreaCtx<'_>, acts: &mut Vec<Act>) {
    panel_frame(ctx).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if named_button(ui, "Sign in", "Sign in for government access").clicked() {
                    acts.push(Act::Store);
                }
                ui.with_layout(Layout::left_to_right(Align::Center).with_main_wrap(true), |ui| {
                    ui.label("Government plugins are sold only to verified government accounts. Sign in, then request access; a verified .gov or .mil email is approved right away.");
                });
            });
        });
    });
}

fn panel_frame(ctx: &AreaCtx<'_>) -> Frame {
    Frame::new()
        .fill(tok(ctx, "bg-1", Color32::from_gray(30)))
        .stroke(Stroke::new(1.0, tok(ctx, "line", Color32::DARK_GRAY)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
}

/// The generated poster (`generatedPosterSvg`): the tone tint, rings, the glyph letter, the tag
/// and the name. Webp posters and loops do not port (no image decoding in the kit).
fn poster(ui: &mut Ui, ctx: &AreaCtx<'_>, w: f32, name: &str, tone: PosterTone) {
    let (rect, _) = ui.allocate_exact_size(vec2(w, POSTER_H), Sense::hover());
    let p = ui.painter();
    let c = tone_color(ctx, tone);
    let bg = tok(ctx, "bg-0", Color32::BLACK);
    let r = CornerRadius {
        nw: 10,
        ne: 10,
        sw: 0,
        se: 0,
    };
    p.rect_filled(rect, r, bg);
    p.rect_filled(rect, r, c.gamma_multiply(0.18));
    let center = rect.right_center() - vec2(rect.height() * 0.7, 0.0);
    for (rad, a) in [(rect.height() * 0.42, 0.45), (rect.height() * 0.32, 0.3)] {
        p.circle_stroke(center, rad, Stroke::new(1.5, c.gamma_multiply(a)));
    }
    let letter: String = name
        .chars()
        .next()
        .map(|ch| ch.to_uppercase().collect())
        .unwrap_or_default();
    p.text(
        center,
        Align2::CENTER_CENTER,
        letter,
        FontId::proportional(rect.height() * 0.4),
        c,
    );
    let left = rect.left_bottom() + vec2(12.0, -10.0);
    p.text(
        left - vec2(0.0, 18.0),
        Align2::LEFT_BOTTOM,
        "LUCID PLUGIN",
        FontId::proportional(10.0),
        muted(ctx),
    );
    let max = (center.x - rect.height() * 0.5 - left.x).max(20.0);
    let galley = p.layout_no_wrap(
        name.to_owned(),
        FontId::proportional(15.0),
        tok(ctx, "txt", Color32::WHITE),
    );
    if galley.size().x <= max {
        p.galley(left - vec2(0.0, galley.size().y), galley, Color32::WHITE);
    }
}

/// `.plg-card`: poster, name, kind line, pitch, the "With LUCID Agent" line, then `foot`.
#[expect(
    clippy::too_many_arguments,
    reason = "one card's parts, all drawn in order"
)]
fn card_frame(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    w: f32,
    name: &str,
    tone: PosterTone,
    kind: impl FnOnce(&mut Ui),
    pitch: &str,
    lucid: &str,
    foot: impl FnOnce(&mut Ui),
) {
    Frame::new()
        .fill(tok(ctx, "bg-1", Color32::from_gray(30)))
        .stroke(Stroke::new(1.0, tok(ctx, "line", Color32::DARK_GRAY)))
        .corner_radius(CornerRadius::same(10))
        .show(ui, |ui| {
            ui.set_width(w - 2.0);
            ui.spacing_mut().item_spacing = vec2(GAP, 6.0);
            poster(ui, ctx, w - 2.0, name, tone);
            Frame::new().inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(w - 26.0);
                ui.add(Label::new(RichText::new(name).strong().size(15.0)).truncate());
                ui.horizontal(kind);
                ui.label(pitch);
                ui.label(
                    RichText::new(format!("With LUCID Agent: {lucid}")).color(tok(
                        ctx,
                        "txt-2",
                        Color32::GRAY,
                    )),
                );
                foot(ui);
            });
        });
}

fn note_ui(ui: &mut Ui, ctx: &AreaCtx<'_>, n: Option<&Note>) {
    let Some(n) = n else { return };
    let c = match n.tone {
        Tone::Info => tok(ctx, "txt-2", Color32::GRAY),
        Tone::Ok => tok(ctx, "green", Color32::GREEN),
        Tone::Danger => tok(ctx, "red", Color32::RED),
    };
    ui.label(RichText::new(&n.text).color(c));
}

/// A footer row (`.plg-foot`): `meta`, then the buttons, wrapping when the card is narrow.
fn foot_row(ui: &mut Ui, ctx: &AreaCtx<'_>, meta: &str, buttons: impl FnOnce(&mut Ui)) {
    ui.horizontal_wrapped(|ui| {
        // Rows as tall as a button, so the meta text centers on them.
        ui.spacing_mut().interact_size.y = CONTROL_H;
        if !meta.is_empty() {
            ui.label(RichText::new(meta).color(muted(ctx)));
        }
        buttons(ui);
    });
}

/// `premiumCardHtml` + `premiumFootHtml`. No price is drawn (owner rule): a sold card's meta slot
/// stays empty unless it is an owned pack.
fn premium_card(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    dr: &PluginsDrawer,
    p: &'static PremiumPlugin,
    width: f32,
    acts: &mut Vec<Act>,
) {
    let (d, w) = (dr, width);
    let action = d.action_for(p);
    let a = &action;
    let installed = catalog::store_installed_version(d.row(p.id).map(|r| &r.facts)).is_some();
    let meta = match (&p.sale, &a) {
        (
            Sale::LinkOut {
                partner: Some(who), ..
            },
            _,
        ) => format!("Partner: {who}"),
        (Sale::LinkOut { .. }, _) => "Own subscription".to_owned(),
        (Sale::Sold(_), CardAction::Owned { credits }) => catalog::owned_pack_meta(*credits),
        (Sale::Sold(_), _) => String::new(),
    };
    card_frame(
        ui,
        ctx,
        w,
        p.name,
        p.media.tone,
        |ui| {
            one_line_label(ui, p.kicker);
        },
        p.pitch,
        p.lucid,
        |ui| {
            foot_row(ui, ctx, &meta, |ui| {
                if let Sale::Sold(s) = &p.sale {
                    let lic = if installed {
                        "License"
                    } else {
                        "License terms"
                    };
                    if named_button(ui, lic, &format!("{lic}: {}", p.name)).clicked() {
                        acts.push(Act::License(p.id));
                    }
                    if let Some(url) = s.quote_url {
                        let quote = named_button(
                            ui,
                            "Request a quote",
                            &format!("Request a quote: {}", p.name),
                        );
                        let tip = format!(
                            "Request a quote|Pricing for more than one {} license.",
                            p.name
                        );
                        if tooltip(quote, &tip).clicked() {
                            acts.push(Act::External(url.to_owned()));
                        }
                    }
                }
                let label = catalog::card_action_label(a);
                let on = if matches!(
                    a,
                    CardAction::Installing
                        | CardAction::AccessPending
                        | CardAction::ComingSoon
                        | CardAction::Owned { .. }
                ) {
                    Enabled::No
                } else {
                    Enabled::Yes
                };
                if named_button_if(ui, on, &label, &format!("{label}: {}", p.name)).clicked() {
                    acts.push(Act::Card(p.id));
                }
            });
            note_ui(ui, ctx, d.notes.get(p.id));
        },
    );
}

fn status_chip(s: FreeStatus) -> &'static str {
    match s {
        FreeStatus::Featured => "Featured",
        FreeStatus::BuiltIn => "Built in",
        FreeStatus::Planned => "Planned",
        FreeStatus::AddOn => "Optional add-on",
    }
}

/// A rounded pill of exactly its text's size.
fn pill(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) -> Response {
    let galley = egui::WidgetText::from(RichText::new(text).small().strong()).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let pad = vec2(7.0, 2.0);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + pad * 2.0, Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(255), bg);
    ui.painter().galley(rect.min + pad, galley, fg);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    resp
}

/// The FREE body: lede, then the sorted, filtered cards.
fn free_body(ui: &mut Ui, ctx: &AreaCtx<'_>, d: &PluginsDrawer, acts: &mut Vec<Act>) {
    lede(
        ui,
        ctx,
        "Integrations that are free with LUCID Agent: the ones already built in, optional add-ons that install only when you press Install, and the ones on the way.",
    );
    let q = d.query.as_str();
    let cards: Vec<&'static FreePlugin> = catalog::sort_free(catalog::FREE_PLUGINS)
        .into_iter()
        .filter(|p| catalog::matches_query(&[p.name, p.desc, p.category, p.lucid], q))
        .collect();
    if cards.is_empty() {
        empty(ui, ctx, q);
        return;
    }
    grid(ui, &cards, |ui, p, w| free_card(ui, ctx, d, p, w, acts));
}

/// `freeCardHtml` + `addonFootHtml`.
fn free_card(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    d: &PluginsDrawer,
    p: &'static FreePlugin,
    w: f32,
    acts: &mut Vec<Act>,
) {
    let chip_fg = tone_color(ctx, p.tone);
    card_frame(
        ui,
        ctx,
        w,
        p.name,
        p.tone,
        |ui| {
            ui.label(RichText::new(p.category).color(muted(ctx)));
            pill(
                ui,
                status_chip(p.status),
                chip_fg,
                chip_fg.gamma_multiply(0.18),
            );
        },
        p.desc,
        p.lucid,
        |ui| {
            if p.status == FreeStatus::AddOn {
                addon_foot(ui, ctx, d, p, acts);
                return;
            }
            let dl = catalog::fmt_downloads(p.downloads);
            let meta = if dl.is_empty() {
                "Free".to_owned()
            } else {
                format!("{dl} Obsidian downloads")
            };
            foot_row(ui, ctx, &meta, |ui| {
                if let Some(repo) = p.repo {
                    let r = named_button(ui, "View project", &format!("View project: {}", p.name));
                    if tooltip(r, repo).clicked() {
                        acts.push(Act::External(repo.to_owned()));
                    }
                } else {
                    let g = tok(ctx, "green", Color32::GREEN);
                    pill(ui, "In LUCID now", g, g.gamma_multiply(0.18));
                }
            });
        },
    );
}

fn addon_foot(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    d: &PluginsDrawer,
    p: &'static FreePlugin,
    acts: &mut Vec<Act>,
) {
    let a = d.addon_action_for(p.id);
    let meta = match &a {
        AddonAction::Install { version } => format!("Free, version {version}"),
        AddonAction::Update { from, to } => format!("Free, version {from}, {to} available"),
        AddonAction::NotOffered => "Free, not included in this copy".to_owned(),
        _ => "Free".to_owned(),
    };
    foot_row(ui, ctx, &meta, |ui| {
        if matches!(a, AddonAction::Open | AddonAction::Update { .. })
            && named_button(ui, "Remove", &format!("Remove: {}", p.name)).clicked()
        {
            acts.push(Act::AskRemove(p.id.to_owned()));
        }
        let label = catalog::addon_action_label(&a);
        let on = if matches!(
            a,
            AddonAction::Checking | AddonAction::NotOffered | AddonAction::Installing
        ) {
            Enabled::No
        } else {
            Enabled::Yes
        };
        if named_button_if(ui, on, label, &format!("{label}: {}", p.name)).clicked() {
            acts.push(Act::Addon(p.id));
        }
    });
    if a == AddonAction::NotOffered {
        ui.label(
            RichText::new(format!(
                "This copy of LUCID does not include the signed {} package. To install it from a package file, use the LUCID desktop app.",
                p.name
            ))
            .color(muted(ctx)),
        );
    }
    note_ui(ui, ctx, d.notes.get(p.id));
}

/// A sheet's title row with its X; true when X was pressed.
fn sheet_head(ui: &mut Ui, title: &str) -> bool {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let c = icon_button(ui, "x", "Close").clicked();
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(Label::new(RichText::new(title).strong()).truncate());
            });
            c
        })
        .inner
    })
    .inner
}

fn sheet_ui(ui: &mut Ui, ctx: &AreaCtx<'_>, sheet: &mut Sheet, acts: &mut Vec<Act>) {
    let resp = Modal::new(Id::NULL.with("lucid-plg-sheet")).show(ui.ctx(), |ui| {
        ui.set_width(SHEET_W.min(ui.ctx().content_rect().width() * 0.92));
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        match sheet {
            Sheet::License(name, version, text) => {
                let mut close = sheet_head(ui, &format!("{name} {version} license"));
                ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    ui.label(RichText::new(text.as_str()).monospace());
                });
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close |= ui.button("Close").clicked();
                        if ui.button("Published copy").clicked() {
                            acts.push(Act::External(catalog::PLUGIN_LICENSE_URL.to_owned()));
                        }
                    });
                });
                close
            }
            Sheet::AddonRunning(id) => {
                let Some(p) = super::addon(id) else { return true };
                let mut close = sheet_head(ui, &format!("{} is running", p.name));
                let page = if p.page {
                    format!(" Its live view, read only, is open in the {} Preview tab.", p.name)
                } else {
                    String::new()
                };
                ui.label(format!("It runs on this machine and keeps running after a terminal closes.{page} Use it from any terminal:"));
                for s in p.how_to {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(s.command).monospace().color(tok(ctx, "txt-code", Color32::WHITE)));
                        ui.label(s.what);
                    });
                }
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close |= ui.button("Close").clicked();
                    });
                });
                close
            }
            Sheet::Remove(_, name, delete) => {
                let mut close = sheet_head(ui, &format!("Remove {name}?"));
                ui.label("It stops if it is running, and its files are deleted from this machine.");
                ui.checkbox(delete, "Also delete its data folder");
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Remove").clicked() {
                            acts.push(Act::Remove);
                        }
                        close |= ui.button("Cancel").clicked();
                    });
                });
                close
            }
        }
    });
    if resp.inner || resp.should_close() {
        acts.push(Act::CloseSheet);
    }
}
