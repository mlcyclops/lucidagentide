// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the Plugins drawer: header, the Premium and Free bodies, cards and sheets. Pure
//! layout: every press comes back as an [`Act`] the drawer acts on.

use egui::accesskit::Role;
use egui::{
    Align, CornerRadius, Frame, Id, Key, Label, Layout, Margin, Modal, Response, RichText,
    ScrollArea, Sense, Shape, Stroke, StrokeKind, Ui, WidgetInfo, vec2,
};
use lucid_ui_kit::paint::{alpha, mix, paint_icon};
use lucid_ui_kit::parts::{IconButton, TextInput};
use lucid_ui_kit::type_scale::{BODY, CAPTION, LABEL, NOTE, ROW};
use lucid_ui_kit::widgets::tooltip;

use super::super::catalog::{
    self, AddonAction, CardAction, DrawerTab, FreePlugin, FreeStatus, PluginSection, Poster,
    PremiumPlugin, Sale, Source,
};
use super::look::{self, Art, Card, Enabled, Kind, tok};
use super::{Act, Note, PluginsDrawer, Sheet, Tone, from_file, installed};
use crate::areas::AreaCtx;

/// Gap between controls; the kit's box audit wants at least 6.
const GAP: f32 = 8.0;
/// Width of a sheet (`.plg-sheet`, with its padding).
const SHEET_W: f32 = 480.0;
/// Width of the licence sheet (`.plg-sheet-wide`).
const WIDE_SHEET_W: f32 = 720.0;
/// The tabs, in order (`TABS`).
const TABS: [(DrawerTab, &str); 3] = [
    (DrawerTab::Premium, "Premium"),
    (DrawerTab::Free, "Free"),
    (DrawerTab::Installed, "Installed"),
];

/// Draws the open drawer and any sheet; returns this frame's presses.
pub(super) fn draw(ui: &mut Ui, ctx: &AreaCtx<'_>, d: &mut PluginsDrawer) -> Vec<Act> {
    let mut acts = Vec::new();
    ui.spacing_mut().item_spacing = vec2(GAP, 0.0);
    head(ui, ctx, d, &mut acts);
    ScrollArea::vertical()
        .id_salt("plg-body")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin {
                    left: 18,
                    right: 18,
                    top: 14,
                    bottom: 22,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing = vec2(GAP, GAP);
                    match d.tab {
                        DrawerTab::Installed => {
                            d.installed_tab.ui(
                                ui,
                                ctx,
                                &d.pictures,
                                &d.query,
                                d.installed.as_deref(),
                                if d.list_failed {
                                    installed::ListCall::Failed
                                } else {
                                    installed::ListCall::Answered
                                },
                                &mut acts,
                            );
                        }
                        DrawerTab::Free => free_body(ui, ctx, d, &mut acts),
                        DrawerTab::Premium => premium_body(ui, ctx, d, &mut acts),
                    }
                });
        });
    if let Some(sheet) = d.sheet.as_mut() {
        sheet_ui(ui, ctx, sheet, &mut acts);
    }
    acts
}

/// `drawerShellHtml`: title, the tier toggle, the search field and the close button.
fn head(ui: &mut Ui, ctx: &AreaCtx<'_>, d: &mut PluginsDrawer, acts: &mut Vec<Act>) {
    let out = Frame::new()
        .inner_margin(Margin {
            left: 18,
            right: 14,
            top: 12,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let (icon, _) = ui.allocate_exact_size(vec2(17.0, 30.0), Sense::hover());
                let at = egui::Rect::from_center_size(icon.center(), vec2(17.0, 17.0));
                paint_icon(ui.painter(), at, "plugins", tok(ctx, "accent-2"));
                ui.add_space(-4.0);
                BODY.weight(650.0)
                    .line_label(ui, "Plugins", tok(ctx, "txt"));
                tabs(ui, ctx, d, acts);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(IconButton::new("close", "Close plugins")).clicked() {
                        acts.push(Act::Close);
                    }
                    let w = (ui.available_width() - 4.0).clamp(120.0, 300.0);
                    let r = ui.add(
                        TextInput::new(&mut d.query, "Search plugins")
                            .hint("Search plugins")
                            .width(w),
                    );
                    if r.changed() {
                        acts.push(Act::Search);
                    }
                });
            });
        });
    let rect = out.response.rect;
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, tok(ctx, "line")),
    );
}

/// `.plg-seg`: the three tiers in a trough; arrow keys move between them, wrapping at either end
/// (the WAI-ARIA tabs pattern).
fn tabs(ui: &mut Ui, ctx: &AreaCtx<'_>, d: &mut PluginsDrawer, acts: &mut Vec<Act>) {
    let focus_tab = std::mem::take(&mut d.focus_tab);
    let slot = ui.painter().add(Shape::Noop);
    let trough = Frame::new().inner_margin(Margin::same(3)).show(ui, |ui| {
        ui.horizontal(|ui| {
            // The CSS says 3; the kit's box audit asks for 6 between buttons.
            ui.spacing_mut().item_spacing.x = 6.0;
            for (i, (t, label)) in TABS.iter().enumerate() {
                let on = d.tab == *t;
                let style = CAPTION.weight(700.0).spacing(1.32).upper();
                let colour = tok(ctx, if on { "txt" } else { "txt-3" });
                let galley = style.one_line(ui.ctx(), label, colour, 200.0);
                let size = vec2(galley.size().x + 28.0, 26.0);
                let (rect, r) = ui.allocate_exact_size(size, Sense::click());
                r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, *label));
                let round = CornerRadius::same(7);
                if on {
                    let edge = mix(tok(ctx, "accent"), 0.4, tok(ctx, "line"));
                    ui.painter().rect_filled(rect, round, tok(ctx, "bg-4"));
                    ui.painter().rect_stroke(
                        rect,
                        round,
                        Stroke::new(1.0, edge),
                        StrokeKind::Inside,
                    );
                }
                look::focus_ring(ui, ctx, &r, rect, 7);
                ui.painter()
                    .galley(rect.center() - galley.size() / 2.0, galley, colour);
                if on && focus_tab {
                    r.request_focus();
                }
                if r.clicked() && !on {
                    acts.push(Act::Tab(*t));
                }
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
                        acts.push(Act::Tab(TABS[(i + s) % TABS.len()].0));
                        d.focus_tab = true;
                    }
                }
            }
        });
    });
    let round = CornerRadius::same(9);
    ui.painter().set(
        slot,
        Shape::Vec(vec![
            Shape::rect_filled(trough.response.rect, round, tok(ctx, "bg-2")),
            Shape::rect_stroke(
                trough.response.rect,
                round,
                Stroke::new(1.0, tok(ctx, "line")),
                StrokeKind::Inside,
            ),
        ]),
    );
}

/// `.plg-lede`.
pub(super) fn lede(ui: &mut Ui, ctx: &AreaCtx<'_>, text: &str) {
    ui.scope(|ui| {
        ui.set_max_width(ui.available_width().min(880.0));
        ROW.line(1.55).label(ui, text, tok(ctx, "txt-2"));
    });
}

/// `.plg-h` and its `.plg-sec-sub`.
fn section(ui: &mut Ui, ctx: &AreaCtx<'_>, title: &str, sub: Option<&str>) {
    ui.add_space(14.0);
    look::upper(
        ui,
        LABEL.mono().weight(700.0).spacing(1.84),
        title,
        tok(ctx, "accent-2"),
    );
    if let Some(sub) = sub {
        NOTE.label(ui, sub, tok(ctx, "txt-3"));
    }
    ui.add_space(2.0);
}

/// `.plg-empty`.
pub(super) fn empty_line(ui: &mut Ui, ctx: &AreaCtx<'_>, text: &str) {
    ui.add_space(30.0);
    ui.vertical_centered(|ui| {
        ROW.label(ui, text, tok(ctx, "txt-3"));
    });
}

fn empty(ui: &mut Ui, ctx: &AreaCtx<'_>, query: &str) {
    empty_line(ui, ctx, &format!("No plugins match \"{}\".", query.trim()));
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
        ui.set_max_width(ui.available_width().min(880.0));
        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
        let c = tok(ctx, "txt-2");
        ui.style_mut().override_font_id = Some(egui::FontId::proportional(13.0));
        ui.label(RichText::new("Lucid Agent World Packs and Lucid Agent Worlds for the Visualize view, then full LUCID apps that install in one click and open in a Preview tab, under the ").color(c));
        if ui.link(catalog::PLUGIN_LICENSE_NAME).clicked() {
            acts.push(Act::External(catalog::PLUGIN_LICENSE_URL.to_owned()));
        }
        ui.label(RichText::new(".").color(c));
    });
    let card = |ui: &mut Ui, p: &'static PremiumPlugin, w: f32, h: f32, acts: &mut Vec<Act>| {
        premium_card(ui, ctx, d, p, w, h, acts)
    };
    if !packs.is_empty() {
        section(
            ui,
            ctx,
            catalog::WORLD_PACKS_GROUP,
            Some(
                "Many worlds in one purchase. The worlds a pack unlocks install from their own cards.",
            ),
        );
        look::grid(ui, "packs", &packs, |ui, p, w, h| card(ui, p, w, h, acts));
    }
    if !worlds.is_empty() {
        section(
            ui,
            ctx,
            catalog::WORLDS_GROUP,
            Some(
                "Themed casts, stages, skies, throwables and storms for the Visualize view. An installed world exports as its signed package file, which imports on another machine with no internet.",
            ),
        );
        // Folded to two full rows unless unfolded or searching (`worldsGridHtml`).
        let searching = !q.trim().is_empty();
        let (cols, _) = look::columns(ui.available_width());
        let cap = 2 * cols;
        let capped = !searching && !d.worlds_open;
        let shown = if capped {
            &worlds[..worlds.len().min(cap)]
        } else {
            &worlds[..]
        };
        look::grid(ui, "worlds", shown, |ui, p, w, h| card(ui, p, w, h, acts));
        if !searching && worlds.len() > cap {
            let label = if capped {
                format!("Show all {} worlds", worlds.len())
            } else {
                "Show fewer worlds".to_owned()
            };
            if more_button(
                ui,
                ctx,
                &label,
                if capped { "chevronDown" } else { "chevron" },
            )
            .clicked()
            {
                acts.push(Act::ToggleWorlds);
            }
        }
    }
    if !civ.is_empty() {
        section(ui, ctx, "Civilian", None);
        look::grid(ui, "civilian", &civ, |ui, p, w, h| card(ui, p, w, h, acts));
    }
    if !gov.is_empty() {
        section(
            ui,
            ctx,
            "Government",
            Some(&format!(
                "Sold only after government access is verified. {} partner apps open on the partner's site.",
                catalog::BLACK_ARROW
            )),
        );
        gov_panel(ui, ctx, acts);
        look::grid(ui, "government", &gov, |ui, p, w, h| {
            card(ui, p, w, h, acts)
        });
    }
}

/// `.plg-more`: the dashed full-width button under a folded grid.
fn more_button(ui: &mut Ui, ctx: &AreaCtx<'_>, label: &str, icon_name: &str) -> Response {
    ui.add_space(6.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    let edge = if resp.hovered() {
        alpha(tok(ctx, "cyan"), 0.45)
    } else {
        tok(ctx, "line-strong")
    };
    let path = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    ui.painter()
        .extend(Shape::dashed_line(&path, Stroke::new(1.0, edge), 5.0, 4.0));
    look::focus_ring(ui, ctx, &resp, rect, 12);
    let colour = tok(ctx, if resp.hovered() { "txt" } else { "txt-2" });
    let galley = NOTE
        .weight(600.0)
        .one_line(ui.ctx(), label, colour, rect.width() - 40.0);
    let text = rect.center() - vec2(galley.size().x / 2.0 + 9.0, galley.size().y / 2.0);
    let icon = egui::Rect::from_center_size(
        egui::pos2(text.x + galley.size().x + 14.0, rect.center().y),
        vec2(13.0, 13.0),
    );
    ui.painter().galley(text, galley, colour);
    paint_icon(ui.painter(), icon, icon_name, colour);
    resp
}

/// `govPanelHtml` signed out: the only state without a store seam.
fn gov_panel(ui: &mut Ui, ctx: &AreaCtx<'_>, acts: &mut Vec<Act>) {
    let blue = tok(ctx, "blue");
    Frame::new()
        .fill(alpha(blue, 0.07))
        .stroke(Stroke::new(1.0, alpha(blue, 0.35)))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let (icon, _) = ui.allocate_exact_size(vec2(16.0, 31.0), Sense::hover());
                let at = egui::Rect::from_center_size(icon.center(), vec2(16.0, 16.0));
                paint_icon(ui.painter(), at, "shield", blue);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if look::act(ui, ctx, "Sign in", "Sign in for government access", Kind::Quiet, Enabled::Yes)
                        .clicked()
                    {
                        acts.push(Act::Store);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center).with_main_wrap(true), |ui| {
                        NOTE.line(1.5).label(
                            ui,
                            "Government plugins are sold only to verified government accounts. Sign in, then request access; a verified .gov or .mil email is approved right away.",
                            tok(ctx, "txt-2"),
                        );
                    });
                });
            });
        });
}

pub(super) fn note_ui(ui: &mut Ui, ctx: &AreaCtx<'_>, n: Option<&Note>) {
    let Some(n) = n else { return };
    let c = match n.tone {
        Tone::Info => tok(ctx, "txt-2"),
        Tone::Ok => tok(ctx, "green"),
        Tone::Danger => tok(ctx, "red-txt"),
    };
    ui.add_space(8.0);
    LABEL.line(1.45).label(ui, &n.text, c);
}

/// `premiumCardHtml` + `premiumFootHtml`. No price is drawn (owner rule): a sold card's meta slot
/// stays empty unless it is an owned pack.
#[expect(
    clippy::many_single_char_names,
    reason = "drawer, plugin, width and height, as in `look::grid`"
)]
fn premium_card(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    d: &PluginsDrawer,
    p: &'static PremiumPlugin,
    w: f32,
    h: f32,
    acts: &mut Vec<Act>,
) -> f32 {
    let action = d.action_for(p);
    let a = &action;
    let installed = d.row(p.id).is_some_and(|r| r.source == Source::Catalog);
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
    let art = match p.media.poster {
        Poster::Webp => Art::Picture(p.id, p.media.glyph, p.media.tone),
        _ => Art::Generated(p.media.glyph, p.media.tone),
    };
    let card = Card {
        id: p.id,
        name: p.name,
        art,
        kind: p.kicker,
        chip: None,
        pitch: p.pitch,
        lucid: p.lucid,
    };
    look::card(ui, ctx, &d.pictures, w, h, &card, |ui| {
        let links = |ui: &mut Ui| {
            let Sale::Sold(s) = &p.sale else { return };
            let lic = if installed {
                "License"
            } else {
                "License terms"
            };
            if look::link(ui, ctx, lic, &format!("{lic}: {}", p.name)).clicked() {
                acts.push(Act::License(p.id));
            }
            if let Some(url) = s.quote_url {
                let quote = look::link(
                    ui,
                    ctx,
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
        };
        let mut pressed = false;
        look::foot_row(ui, ctx, &meta, links, |ui| {
            let label = catalog::card_action_label(a);
            let on = !matches!(
                a,
                CardAction::Installing
                    | CardAction::AccessPending
                    | CardAction::ComingSoon
                    | CardAction::Owned { .. }
            );
            let kind = match a {
                CardAction::Install | CardAction::Open | CardAction::Owned { .. } => Kind::Go,
                CardAction::Update { .. } => Kind::Update,
                CardAction::Signin | CardAction::Visit { .. } => Kind::Quiet,
                _ => Kind::Accent,
            };
            let name = format!("{label}: {}", p.name);
            pressed = look::act(ui, ctx, &label, &name, kind, Enabled::from(on)).clicked();
        });
        if pressed {
            acts.push(Act::Card(p.id));
        }
        note_ui(ui, ctx, d.notes.get(p.id));
    })
}

fn status_chip(s: FreeStatus) -> &'static str {
    match s {
        FreeStatus::Featured => "Featured",
        FreeStatus::BuiltIn => "Built in",
        FreeStatus::Planned => "Planned",
        FreeStatus::AddOn => "Optional add-on",
    }
}

/// The FREE body: lede, then the sorted, filtered cards.
fn free_body(ui: &mut Ui, ctx: &AreaCtx<'_>, d: &PluginsDrawer, acts: &mut Vec<Act>) {
    lede(
        ui,
        ctx,
        "Integrations that are free with LUCID Agent: the ones already built in, optional add-ons that install only when you press Install, and the ones on the way.",
    );
    ui.add_space(6.0);
    let q = d.query.as_str();
    let cards: Vec<&'static FreePlugin> = catalog::sort_free(catalog::FREE_PLUGINS)
        .into_iter()
        .filter(|p| catalog::matches_query(&[p.name, p.desc, p.category, p.lucid], q))
        .collect();
    if cards.is_empty() {
        empty(ui, ctx, q);
        return;
    }
    look::grid(ui, "free", &cards, |ui, p, w, h| {
        free_card(ui, ctx, d, p, w, h, acts)
    });
}

/// `freeCardHtml` + `addonFootHtml`.
#[expect(
    clippy::many_single_char_names,
    reason = "drawer, plugin, width and height, as in `look::grid`"
)]
fn free_card(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    d: &PluginsDrawer,
    p: &'static FreePlugin,
    w: f32,
    h: f32,
    acts: &mut Vec<Act>,
) -> f32 {
    let chip = match p.status {
        FreeStatus::Featured => tok(ctx, "accent-2"),
        FreeStatus::BuiltIn => tok(ctx, "green"),
        FreeStatus::Planned => tok(ctx, "txt-3"),
        FreeStatus::AddOn => tok(ctx, "cyan"),
    };
    let card = Card {
        id: p.id,
        name: p.name,
        art: Art::Generated(p.glyph, p.tone),
        kind: p.category,
        chip: Some((status_chip(p.status), chip)),
        pitch: p.desc,
        lucid: p.lucid,
    };
    look::card(ui, ctx, &d.pictures, w, h, &card, |ui| {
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
        let mut open = None;
        look::foot_row(
            ui,
            ctx,
            &meta,
            |_| {},
            |ui| {
                if let Some(repo) = p.repo {
                    let name = format!("View project: {}", p.name);
                    let r = look::act(ui, ctx, "View project", &name, Kind::Quiet, Enabled::Yes);
                    if tooltip(r, repo).clicked() {
                        open = Some(repo);
                    }
                } else {
                    look::chip(ui, "In LUCID now", tok(ctx, "green"));
                }
            },
        );
        if let Some(repo) = open {
            acts.push(Act::External(repo.to_owned()));
        }
    })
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
    let removable = matches!(a, AddonAction::Open | AddonAction::Update { .. });
    let mut ask = false;
    let mut press = false;
    look::foot_row(
        ui,
        ctx,
        &meta,
        |ui| {
            if removable {
                ask = look::link(ui, ctx, "Remove", &format!("Remove: {}", p.name)).clicked();
            }
        },
        |ui| {
            let label = catalog::addon_action_label(&a);
            let on = !matches!(
                a,
                AddonAction::Checking | AddonAction::NotOffered | AddonAction::Installing
            );
            let kind = match a {
                AddonAction::Update { .. } => Kind::Update,
                _ => Kind::Go,
            };
            press = look::act(
                ui,
                ctx,
                label,
                &format!("{label}: {}", p.name),
                kind,
                Enabled::from(on),
            )
            .clicked();
        },
    );
    if ask {
        acts.push(Act::AskRemove(p.id.to_owned()));
    }
    if press {
        acts.push(Act::Addon(p.id));
    }
    if a == AddonAction::NotOffered {
        ui.add_space(8.0);
        LABEL.line(1.45).label(
            ui,
            &format!(
                "This copy of LUCID does not include the signed {} package. If you have the package file, install it here.",
                p.name
            ),
            tok(ctx, "txt-3"),
        );
        ui.add_space(8.0);
        let name = format!("Install from file: {}", p.name);
        if look::act(ui, ctx, "Install from file", &name, Kind::Go, Enabled::Yes).clicked() {
            acts.push(Act::PickFile);
        }
    }
    note_ui(ui, ctx, d.notes.get(p.id));
}

/// A sheet's title row with its X; true when X was pressed.
pub(super) fn sheet_head(ui: &mut Ui, title: &str) -> bool {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let c = ui.add(IconButton::new("close", "Close")).clicked();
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
        let wide = matches!(sheet, Sheet::License(..));
        let width = if wide { WIDE_SHEET_W } else { SHEET_W };
        ui.set_width(width.min(ui.ctx().content_rect().width() * 0.92));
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
                ui.label("It runs on this machine and keeps running after a terminal closes. Use it from any terminal:");
                for s in p.how_to {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(s.command).monospace().color(tok(ctx, "txt-code")));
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
            Sheet::Private(review) => from_file::sheet(ui, ctx, review, acts),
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
