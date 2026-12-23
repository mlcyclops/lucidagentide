// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Integrations list (`creator_studio.ts` `creatorIntegrationsHtml` and `providerRowHtml`):
//! providers by group, each with its posture, state and capabilities as the engine reported them.

use egui::{
    Align, Color32, Frame, Label, Layout, Response, RichText, Role, Sense, Stroke, TextStyle,
    TextWrapMode, Ui, WidgetInfo, WidgetText, vec2,
};
use lucid_api::creator::{
    CapabilityView, CreatorStudioView, CuiVerdictView, ProbeResultView, ProviderStatusView,
};
use lucid_ui_kit::widgets::{button, tooltip};

use super::probe;
use crate::areas::AreaCtx;

/// What a press in the list asks the area to do.
#[derive(Debug)]
pub(super) enum Action {
    /// Probe one provider, or every declared one (`None`).
    Probe(Option<String>),
    /// Declare an endpoint of this provider.
    Endpoint(String),
}

/// The groups in the order they are drawn, with their headings (`GROUP_LABEL`).
const GROUPS: [(&str, &str); 6] = [
    ("audio", "Audio and voice"),
    ("video", "Image and video"),
    ("3d", "3D and scenes"),
    ("cad", "CAD and drawings"),
    ("game", "Game engines"),
    ("testing", "Testing"),
];
const EMPTY: &str = "The integration registry is empty in this build.";
const PROBE_HINT: &str = "A probe reports what a provider PROVED, and only that becomes usable.";
const FOOT: &str = "A label is a promise about DOCUMENTED surfaces, not a guess. LUCID probes a \
                    provider before it calls one, and it never automates a vendor's web product or \
                    an unofficial reseller.";
const CONSENT_TIP: &str = "Consent required|Voice cloning, voice conversion, and \
                           identity-preserving dubbing need recorded consent from the speaker \
                           before any reference audio is used.";

/// The CUI lockdown as the engine enforces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lockdown {
    On,
    Off,
}

impl Lockdown {
    /// An engine that says nothing reads as off, as Electron reads it (`view.cui?.lockdown === true`).
    pub(super) fn of(view: &CreatorStudioView) -> Self {
        if view.cui.as_ref().is_some_and(|c| c.lockdown) {
            Self::On
        } else {
            Self::Off
        }
    }
}

/// Whether a chip is tinted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fill {
    Outline,
    Tinted,
}

/// `STATE_LABEL`; an unknown state is shown as sent.
fn state_label(state: &str) -> &str {
    match state {
        "needs-credential" => "needs a credential",
        "needs-endpoint" => "needs an endpoint",
        "built-in" => "built in",
        other => other,
    }
}

/// `STATUS_LABEL` and `STATUS_TIP` of a capability status.
fn status_words(status: &str) -> (&str, &'static str) {
    match status {
        "available" => (
            "available",
            "An official documented surface backs this today.",
        ),
        "planned" => ("planned", "Mapped in the Creator roadmap; not wired yet."),
        "product-ui-only" => (
            "vendor app only",
            "The vendor exposes this only inside its own web product, so LUCID will not pretend \
             to drive it.",
        ),
        "unverified-endpoint" => (
            "bring your endpoint",
            "No public self-serve API is published, so you supply the base URL and credential and \
             LUCID probes before it calls anything.",
        ),
        other => (other, ""),
    }
}

/// The chip every provider row carries (`postureChip`): where content goes, and what the lockdown
/// decided. No verdict from the engine is "posture unknown", never an allow.
struct Posture {
    label: &'static str,
    /// Palette token.
    color: &'static str,
    tip: String,
}

fn posture(cui: Option<&CuiVerdictView>, lockdown: Lockdown) -> Posture {
    let known = cui.and_then(|c| {
        let (label, color, detail) = match c.posture.as_str() {
            "on-device" => (
                "on-device",
                "green-txt",
                "Runs on this workstation (in the renderer, a local process, or a loopback \
                 service you run).",
            ),
            "enclave" => (
                "DGX enclave",
                "blue-txt",
                "Runs on a DGX host attested as a CUI enclave (imported from the Private AI \
                 Platform or declared by you).",
            ),
            "cloud" => (
                "cloud",
                "amber-txt",
                "A vendor service off this workstation and outside the DGX enclave.",
            ),
            _ => return None,
        };
        let verdict = match (lockdown, c.allowed) {
            (Lockdown::Off, _) => "CUI lockdown is off.".to_owned(),
            (Lockdown::On, true) => format!("Allowed under CUI lockdown: {}", c.reason),
            (Lockdown::On, false) => format!("Refused under CUI lockdown: {}", c.reason),
        };
        Some(Posture {
            label,
            color,
            tip: format!("{label}|{detail} {verdict}"),
        })
    });
    known.unwrap_or(Posture {
        label: "posture unknown",
        color: "txt-4",
        tip: "Posture unknown|This engine did not report a CUI posture for the provider."
            .to_owned(),
    })
}

/// The palette color `token`, or the theme's weak text color.
fn color(ui: &Ui, ctx: &AreaCtx<'_>, token: &str) -> Color32 {
    ctx.palette()
        .color(token)
        .unwrap_or_else(|| ui.visuals().weak_text_color())
}

/// A small pill that never wraps and, unlike a framed label, moves to the next row whole.
fn chip(ui: &mut Ui, text: &str, color: Color32, fill: Fill) -> Response {
    let pad = vec2(7.0, 2.0);
    let galley = WidgetText::from(RichText::new(text).small()).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        TextStyle::Small,
    );
    let (rect, resp) = ui.allocate_exact_size(galley.size() + 2.0 * pad, Sense::hover());
    if ui.is_rect_visible(rect) {
        let fill = match fill {
            Fill::Tinted => color.gamma_multiply(0.16),
            Fill::Outline => Color32::TRANSPARENT,
        };
        ui.painter().rect(
            rect,
            rect.height() / 2.0,
            fill,
            Stroke::new(1.0, color.gamma_multiply(0.45)),
            egui::StrokeKind::Inside,
        );
        ui.painter().galley(rect.min + pad, galley, color);
    }
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    resp
}

/// `capChipHtml`: filled when the capability is usable now.
fn capability(ui: &mut Ui, ctx: &AreaCtx<'_>, c: &CapabilityView, usable: &[String]) {
    let on = c.status == "available" && usable.contains(&c.id);
    let token = match (c.status.as_str(), on) {
        (_, true) => "green-txt",
        ("available", false) => "txt-2",
        ("unverified-endpoint", false) => "amber-txt",
        _ => "txt-4",
    };
    let fill = if on { Fill::Tinted } else { Fill::Outline };
    let resp = chip(ui, &c.id, color(ui, ctx, token), fill);
    if on {
        // Color alone does not say it to a screen reader.
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{} (usable)", c.id)));
    }
    let (status, tip) = status_words(&c.status);
    tooltip(
        resp,
        &format!("{} \u{b7} {status}|{} {tip}", c.id, c.detail),
    );
}

/// The row's buttons (`data-creator-probe`, `data-creator-endpoint`), then the name in what is left.
fn header(ui: &mut Ui, p: &ProviderStatusView) -> Option<Action> {
    let refused = p.cui.as_ref().is_some_and(|c| !c.allowed);
    let mut action = None;
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // Declaring stays possible while refused: an enclave declaration is what clears it.
            if p.state != "built-in" {
                let text = if p.endpoint_count > 0 {
                    "Endpoints"
                } else {
                    "Connect"
                };
                let resp = button(ui, text);
                let label = format!("{text} {}", p.name);
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
                if resp.clicked() {
                    action = Some(Action::Endpoint(p.id.clone()));
                }
            }
            let resp = ui.add_enabled_ui(!refused, |ui| button(ui, "Probe")).inner;
            let label = format!("Probe {}", p.name);
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, !refused, &label));
            if resp.clicked() {
                action = Some(Action::Probe(Some(p.id.clone())));
            }
            if refused {
                resp.on_disabled_hover_text(
                    "Probe refused: CUI lockdown refuses contacting this provider.",
                );
            } else {
                tooltip(
                    resp,
                    "Probe|Ask this provider what it can actually do. Only what the answer PROVES \
                     becomes usable.",
                );
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(
                    Label::new(RichText::new(&p.name).strong())
                        .truncate()
                        .show_tooltip_when_elided(true),
                );
            });
        });
    });
    action
}

fn chips(ui: &mut Ui, ctx: &AreaCtx<'_>, p: &ProviderStatusView, lockdown: Lockdown) {
    ui.horizontal_wrapped(|ui| {
        let chip_of = posture(p.cui.as_ref(), lockdown);
        let tone = color(ui, ctx, chip_of.color);
        tooltip(chip(ui, chip_of.label, tone, Fill::Outline), &chip_of.tip);
        let tone = color(
            ui,
            ctx,
            match p.state.as_str() {
                "ready" => "green-txt",
                "built-in" => "blue-txt",
                "needs-credential" | "needs-endpoint" => "amber-txt",
                _ => "txt-2",
            },
        );
        chip(ui, state_label(&p.state), tone, Fill::Outline);
        if p.endpoint_count > 0 {
            let tone = color(ui, ctx, "txt-3");
            let configured = format!("{} configured", p.endpoint_count);
            chip(ui, &configured, tone, Fill::Outline);
        }
        if p.consent_required {
            let tone = color(ui, ctx, "red-txt");
            tooltip(chip(ui, "consent", tone, Fill::Outline), CONSENT_TIP);
        }
    });
}

fn row(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    p: &ProviderStatusView,
    proof: Option<&ProbeResultView>,
    lockdown: Lockdown,
    now: f64,
) -> Option<Action> {
    let refusal = p.cui.as_ref().filter(|c| !c.allowed);
    let edge = if refusal.is_some() {
        color(ui, ctx, "amber").gamma_multiply(0.6)
    } else {
        ui.visuals().widgets.noninteractive.bg_stroke.color
    };
    Frame::group(ui.style())
        .stroke(Stroke::new(1.0, edge))
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let action = header(ui, p);
            chips(ui, ctx, p, lockdown);
            if let Some(cui) = refusal {
                let tone = color(ui, ctx, "amber-txt");
                let text = format!("Refused under CUI lockdown: {}", cui.reason);
                ui.add(Label::new(RichText::new(text).color(tone)).wrap());
            }
            let note = color(ui, ctx, "txt-3");
            ui.add(Label::new(RichText::new(&p.note).color(note)).wrap());
            probe::line(ui, ctx, proof, now);
            ui.horizontal_wrapped(|ui| {
                for c in &p.capabilities {
                    capability(ui, ctx, c, &p.usable);
                }
            });
            action
        })
        .inner
}

/// Draws the providers by group, or the empty state. `now` (epoch ms) ages the probe answers.
pub(super) fn show(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    view: &CreatorStudioView,
    now: f64,
) -> Option<Action> {
    if view.providers.is_empty() {
        ui.add(Label::new(EMPTY).wrap());
        return None;
    }
    let mut action = None;
    if button(ui, "Probe everything").clicked() {
        action = Some(Action::Probe(None));
    }
    ui.add(Label::new(RichText::new(PROBE_HINT).small().weak()).wrap());
    let lockdown = Lockdown::of(view);
    let probes = view.probes.as_deref().unwrap_or_default();
    for (group, heading) in GROUPS {
        let mut rows = view
            .providers
            .iter()
            .filter(|p| p.group == group)
            .peekable();
        if rows.peek().is_none() {
            continue;
        }
        ui.add_space(6.0);
        ui.label(RichText::new(heading).strong().weak());
        for p in rows {
            let proof = probes.iter().find(|r| r.provider_id == p.id);
            // Every provider id is unique, so its chips and tooltips keep their own state.
            let inner = ui.push_id(&p.id, |ui| row(ui, ctx, p, proof, lockdown, now));
            action = inner.inner.or(action);
        }
    }
    ui.add_space(6.0);
    ui.add(Label::new(RichText::new(FOOT).small().weak()).wrap());
    action
}
