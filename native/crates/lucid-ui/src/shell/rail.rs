// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The activity rail (`.rail`, app.ts:538): the old icons in the old order, with badges and
//! tooltips.

use egui::{CursorIcon, FontId, Rect, Response, Role, ScrollArea, Sense, Ui, WidgetInfo};
use egui::{pos2, vec2};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::tooltip;

use super::Shell;
use super::frame::{Awaiting, Inspector, Tab};
use super::paint::{self, color};
use crate::areas::skills_plugins::{ShowSurface, Surface};
use crate::areas::{AreaCtx, AreaId, ShellEvent};
use crate::old_window::{self, Place};

/// `.rail`: 54 wide, `padding: 10px 0; gap: 4px`.
pub(crate) const WIDTH: f32 = 54.0;
const PAD: f32 = 10.0;
const GAP: f32 = 4.0;
/// `.rail-btn`.
const BUTTON: f32 = 40.0;
const GLYPH: f32 = 20.0;
/// About, Search and Settings, under the flexible gap.
const FOOT: u8 = 3;

/// A button's height in a rail `height` tall. In a low window the buttons give way
/// (`flex-shrink: 1`) down to their glyph, so Settings stays in sight; the gaps do not. Only below
/// that does the rail scroll.
fn button_height(height: f32) -> f32 {
    let n = f32::from(u8::try_from(ITEMS.len()).unwrap_or(u8::MAX) + FOOT);
    // `.spacer` is one more child, so there are as many gaps as buttons.
    ((height - 2.0 * PAD - n * GAP) / n).clamp(GLYPH, BUTTON)
}

/// What a rail button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Press {
    Sidebar,
    Open(AreaId),
    Inspect(Tab),
    /// Opens the Skills and plugins overlay on its Plugins surface.
    Plugins,
    /// Session Share, a dock over the page.
    Share,
    /// Not ported: this place of the old window, or a note when that is off.
    Old(&'static str),
}

#[derive(Debug)]
struct Item {
    icon: &'static str,
    /// `Title|Description`; the title is the button's name.
    tip: &'static str,
    press: Press,
}

const fn item(icon: &'static str, tip: &'static str, press: Press) -> Item {
    Item { icon, tip, press }
}

/// Top to bottom. Remote agents, Creator Studio and Logs are hidden in the old app too, until a
/// plugin, a Creator build or developer mode brings them.
const ITEMS: &[Item] = &[
    item("sidebar", "Sessions panel|Show / hide", Press::Sidebar),
    item("chat", "Conversation", Press::Open(AreaId::Chat)),
    item(
        "shield",
        "Security|Findings, quarantine & approvals",
        Press::Inspect(Tab::Security),
    ),
    item(
        "layers",
        "Memory & context|Context window, prompt-cache savings, semantic memory",
        Press::Inspect(Tab::Memory),
    ),
    item(
        "graph",
        "Knowledge graph|Your private, encrypted personalization graph - nodes, edges, drill-down",
        Press::Open(AreaId::KnowledgeFlat),
    ),
    item(
        "calendar",
        "Meetings|What was decided, and what you owe - read live from your Lucid Meeting Hub. Nothing is stored here",
        Press::Open(AreaId::Meetings),
    ),
    item(
        "eye",
        "Preview|Open a local app/page the agent built in a sandboxed in-app browser, and send a screenshot to chat",
        Press::Open(AreaId::Preview),
    ),
    item(
        "brain",
        "Trainer|Extract expert know-how into the coverage map, then drill it with lesson-based mini-games",
        Press::Old("trainer"),
    ),
    item(
        "spark",
        "Agent Builder|Design an AI agent on a visual workflow canvas - LUCID builds the gated code for you",
        Press::Open(AreaId::AgentBuilder),
    ),
    item(
        "bulb",
        "Skills|Every agent skill - built-in, project, curated - in one directory: source, trust label, enable/disable, inspect & re-scan through the gate",
        Press::Open(AreaId::SkillsPlugins),
    ),
    item(
        "plugins",
        "Plugins|Premium LUCID apps and Lucid Agent Worlds. Free integrations (Excalidraw, Git, Obsidian, Whisper and more) are one tab over.",
        Press::Plugins,
    ),
    item(
        "report",
        "Engineering Reports|Generate a role-tailored engineering brief (with podcast audio), and browse every past loop After-Action Report + brief",
        Press::Open(AreaId::Reports),
    ),
    item(
        "shareLive",
        "Share session (live)|Invite someone to watch this session live, end-to-end encrypted through your relay - view-only",
        Press::Share,
    ),
];

/// The title of a tip.
fn name_of(tip: &str) -> &str {
    tip.split('|').next().unwrap_or(tip)
}

/// `.rail-btn` in the slot `rect`.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
fn button(ui: &Ui, p: &Palette, rect: Rect, icon: &str, tip: &str, on: bool) -> Response {
    let name = name_of(tip);
    // The slots sit 4 px apart; a press counts from 1 px inside, so no press is ambiguous.
    let hit = rect.shrink2(vec2(0.0, 1.0));
    let r = ui.interact(hit, ui.scope_id().with(("rail", name)), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
    let hot = r.hovered();
    let painter = ui.painter();
    if on {
        // `.rail-btn.active`. Its bar (`left: -10px`) lies just outside the window: only its glow
        // shows, as in the original.
        let accent = color(p, "accent");
        let (hi, lo) = if hot { (0.22, 0.11) } else { (0.16, 0.08) };
        paint::shadow(painter, rect, 11, (1, 8, 2.0), accent.gamma_multiply(0.14));
        paint::gradient(
            painter,
            rect,
            11.0,
            paint::mix(accent, hi, color(p, "bg-2")),
            paint::mix(accent, lo, color(p, "bg-1")),
        );
        let bar = Rect::from_min_max(
            pos2(rect.left() - 10.0, rect.top() + 8.0),
            pos2(rect.left() - 7.0, rect.bottom() - 8.0),
        );
        paint::shadow(painter, bar, 2, (0, 10, 0.0), accent.gamma_multiply(0.7));
        paint::gradient(painter, bar, 1.5, color(p, "accent-2"), accent);
    } else if hot {
        paint::shadow(
            painter,
            rect,
            11,
            (2, 6, 1.0),
            paint::alpha(p, "sh-rgb", 0.32),
        );
        paint::gradient(painter, rect, 11.0, color(p, "bg-3"), color(p, "bg-2"));
    }
    let ink = match (on, hot) {
        (true, _) => "accent-2",
        (false, true) => "txt",
        (false, false) => "txt-3",
    };
    // `transform: translateY(-1px) scale(1.06)`, without the motion between.
    let (lift, size) = if hot {
        (1.0, GLYPH * 1.06)
    } else {
        (0.0, GLYPH)
    };
    let at = rect.center() - vec2(0.0, lift);
    paint::icon(painter, at, size, icon, color(p, ink));
    if r.has_focus() {
        paint::focus_ring(painter, p, rect, 11);
    }
    tooltip(r.on_hover_cursor(CursorIcon::PointingHand), tip)
}

/// `.rail-btn .badge`.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
fn badge(ui: &Ui, p: &Palette, rect: Rect, text: &str, urgent: bool) {
    let (ground, ink) = if urgent {
        ("red", "on-fill")
    } else {
        ("amber", "on-amber")
    };
    let text = paint::line(ui, text, FontId::monospace(10.0), color(p, ink), 0.0, 40.0);
    let w = (text.size().x + 8.0).max(16.0);
    let pill = Rect::from_min_size(rect.right_top() + vec2(-3.0 - w, 3.0), vec2(w, 16.0));
    let painter = ui.painter();
    painter.rect_filled(pill, 8, color(p, "bg-1"));
    painter.rect_filled(pill.shrink(1.5), 7, color(p, ground));
    let x = pill.center().x - text.size().x / 2.0;
    paint::put(painter, x, pill.center().y, text);
}

/// `.rail-live-dot`: a share is live. It does not pulse: a still window costs nothing.
fn live_dot(ui: &Ui, p: &Palette, rect: Rect) {
    let at = Rect::from_min_size(rect.right_top() + vec2(-14.0, 6.0), vec2(8.0, 8.0));
    let green = color(p, "green");
    let painter = ui.painter();
    paint::shadow(painter, at, 4, (0, 8, 0.0), green);
    painter.circle_filled(at.center(), 6.0, color(p, "bg-1"));
    painter.circle_filled(at.center(), 4.0, green);
    let r = ui.interact(at, ui.scope_id().with("share-live"), Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, "A share is live"));
}

/// The badge's own tip (`#railBadge` `data-tip`), over its corner of the button.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that every caller has as a bool"
)]
fn awaiting_tip(ui: &Ui, at: Rect, n: usize, blocked: bool) {
    let title = format!("{n} item{} awaiting review", if n == 1 { "" } else { "s" });
    let what = if blocked {
        "Includes quarantined (blocked) content."
    } else {
        "Suspicious content flagged for review."
    };
    let corner = Rect::from_min_size(at.right_top() + vec2(-19.0, 3.0), vec2(16.0, 16.0));
    let r = ui.interact(corner, ui.scope_id().with("awaiting"), Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, &title));
    tooltip(
        r,
        &format!("{title}|{what} Open the Security panel to act."),
    );
}

impl Shell {
    pub(super) fn rail(&mut self, ui: &mut Ui, p: &'static Palette) {
        let rail = ui.max_rect();
        let painter = ui.painter();
        painter.rect_filled(rail, 0, color(p, "bg-1"));
        painter.vline(
            rail.right() - 0.5,
            rail.y_range(),
            egui::Stroke::new(1.0, color(p, "line-soft")),
        );
        // It steps back while the sessions are hidden, and comes forward under the pointer.
        let hovered = ui.rect_contains_pointer(rail);
        if !self.frame.sidebar_shown() && !hovered {
            ui.multiply_opacity(0.55);
        }
        let mut pressed = None;
        ScrollArea::vertical()
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink(false)
            .show(ui, |ui| {
                lucid_ui_kit::clip::report_clip(ui);
                let high = button_height(rail.height());
                let foot = f32::from(FOOT) * (high + GAP) - GAP;
                let n = f32::from(u8::try_from(ITEMS.len()).unwrap_or(u8::MAX));
                let need = 2.0 * PAD + n * (high + GAP) + GAP + foot;
                let size = vec2(WIDTH, need.max(rail.height()));
                let (all, _) = ui.allocate_exact_size(size, Sense::hover());
                let slot = |top: f32| {
                    Rect::from_min_size(
                        pos2(all.left() + (WIDTH - 1.0 - BUTTON) / 2.0, top),
                        vec2(BUTTON, high),
                    )
                };
                let mut top = all.top() + PAD;
                for i in ITEMS {
                    // Two entries open Skills and plugins; the first one is the one that lights.
                    let on = Some(i.press) == self.lit() && i.icon != "plugins";
                    let at = slot(top);
                    let r = button(ui, p, at, i.icon, i.tip, on);
                    if r.clicked() {
                        // A click leaves nothing focused: the dock gives the keys back to this.
                        if i.press == Press::Share {
                            r.request_focus();
                        }
                        pressed = Some(i);
                    }
                    if i.press == Press::Share && crate::areas::remote::is_live(ui.ctx()) {
                        live_dot(ui, p, at);
                    }
                    if i.press == Press::Inspect(Tab::Security) {
                        match self.frame.awaiting {
                            Awaiting::Nothing => {}
                            Awaiting::Unknown => badge(ui, p, at, "?", false),
                            Awaiting::Items { n, blocked } => {
                                awaiting_tip(ui, at, n, blocked);
                                let n = if n > 99 { "99+".into() } else { n.to_string() };
                                badge(ui, p, at, &n, blocked);
                            }
                        }
                    }
                    top += high + GAP;
                }
                let mut top = all.bottom() - PAD - foot;
                let ctx = AreaCtx::new(p, &self.requests, self.engine.as_ref())
                    .with_prefs(self.prefs.as_ref());
                let about = egui::UiBuilder::new().max_rect(slot(top).shrink2(vec2(2.0, 1.0)));
                ui.scope_builder(about, |ui| self.mounts.about_button(ui, &ctx));
                top += high + GAP;
                if button(ui, p, slot(top), "command", "Search|/ or Ctrl+K", false).clicked() {
                    self.frame.search.open();
                }
                top += high + GAP;
                let on = self.nav.overlay() == Some(AreaId::Settings);
                let settings = button(ui, p, slot(top), "sliders", "Settings", on);
                if settings.clicked() {
                    self.opener = Some(settings.id);
                    self.open_area(ui.ctx(), AreaId::Settings);
                }
            });
        let Some(i) = pressed else { return };
        match i.press {
            Press::Sidebar => self.toggle_sidebar(),
            Press::Open(AreaId::Chat) => {
                self.nav = super::Nav::default();
                self.frame.inspector = Inspector::Rail(self.frame.inspector.tab());
            }
            Press::Open(AreaId::SkillsPlugins) => self.press_surface(Surface::Skills),
            Press::Plugins => self.press_surface(Surface::Plugins),
            Press::Open(id) => self.open_area(ui.ctx(), id),
            Press::Inspect(tab) => self.inspect(tab),
            Press::Share => {
                let event = crate::areas::ShellEvent::of(crate::areas::remote::OpenShare);
                AreaCtx::new(p, &self.requests, self.engine.as_ref()).raise(event);
            }
            Press::Old(at) => {
                let place = Place::new(name_of(i.tip), at);
                let ctx = AreaCtx::new(p, &self.requests, self.engine.as_ref());
                old_window::open_or(&ctx, place, || old_window::missing(name_of(i.tip)));
            }
        }
    }

    /// A press on the Skills or the Plugins button shows the overlay on that surface. While the
    /// overlay shows, its backdrop takes rail presses.
    fn press_surface(&mut self, s: Surface) {
        AreaCtx::new(self.palette(), &self.requests, self.engine.as_ref())
            .raise(ShellEvent::of(ShowSurface(s)));
        self.show_area(AreaId::SkillsPlugins);
    }

    /// What is lit: the open drawer or side panel, else the open inspector tab, else the chat.
    /// Settings has its own button at the foot.
    fn lit(&self) -> Option<Press> {
        match (self.nav.overlay(), self.nav.main(), self.frame.inspector) {
            (Some(AreaId::Settings), ..) => None,
            (None, AreaId::Chat, Inspector::Open(tab)) => Some(Press::Inspect(tab)),
            (Some(id), ..) | (None, id, _) => Some(Press::Open(id)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_low_window_squeezes_the_buttons_before_the_rail_scrolls() {
        // The rail of a 900 px window, of the smallest one (600 px at 1.08), and a hopeless one.
        assert!((button_height(763.0) - 40.0).abs() < 0.01);
        assert!((button_height(485.6) - 25.1).abs() < 0.01);
        assert!((button_height(200.0) - 20.0).abs() < 0.01);
    }

    #[test]
    fn the_rail_keeps_the_old_order_and_every_name_is_unique() {
        let names: Vec<&str> = ITEMS.iter().map(|i| name_of(i.tip)).collect();
        assert_eq!(
            names,
            [
                "Sessions panel",
                "Conversation",
                "Security",
                "Memory & context",
                "Knowledge graph",
                "Meetings",
                "Preview",
                "Trainer",
                "Agent Builder",
                "Skills",
                "Plugins",
                "Engineering Reports",
                "Share session (live)",
            ]
        );
        let info = lucid_ui_kit::widgets::icons::icon_body("info");
        for i in ITEMS {
            let body = lucid_ui_kit::widgets::icons::icon_body(i.icon);
            assert_ne!(body, info, "{} has no glyph", i.icon);
        }
    }
}
