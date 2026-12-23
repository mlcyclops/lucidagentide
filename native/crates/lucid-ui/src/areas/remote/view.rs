// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the Session Share screen draws (`app.ts` `shareBodyHtml`): relay setup, ready, and live
//! with its invite links and roster.

use egui::{
    Align, Button, CornerRadius, Frame, Label, Layout, RichText, ScrollArea, Sense, Ui, vec2,
};
use lucid_api::remote::{CollabParticipant, CollabRelay, CollabShareStatus};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{ToastOpts, button, one_line_label, text_field_hint};

use super::links::{self, Invite};
use super::share::{Busy, Share};
use crate::areas::AreaCtx;

/// The column's widest line.
const WIDTH: f32 = 660.0;

const UNREACHABLE: &str = "Couldn't reach the backend. Is the GUI server running?";

pub(super) fn draw(ui: &mut Ui, ctx: &AreaCtx<'_>, share: &mut Share) {
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_width(WIDTH.min(ui.available_width()));
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.label(RichText::new("Session Share").heading().strong());
            note(
                ui,
                "Broadcast this session live to a guest, end to end encrypted. Guests can watch; letting a guest drive is not in this app yet.",
            );
            if !ctx.engine().is_running() {
                warn(ui, ctx.palette(), UNREACHABLE);
            } else if share.live() {
                live(ui, ctx, share);
            } else {
                idle(ui, ctx, share);
            }
            ui.add_space(6.0);
            note(ui, "Remote agents and meetings are not in this app yet.");
        });
}

fn idle(ui: &mut Ui, ctx: &AreaCtx<'_>, share: &mut Share) {
    if let Some(why) = &share.unread {
        // What is shared is unknown, so there is no Start.
        warn(ui, ctx.palette(), &format!("{UNREACHABLE} {why}"));
        return;
    }
    let Some(status) = &share.status else {
        note(ui, "Loading\u{2026}");
        return;
    };
    match status.relay.clone() {
        Some(relay) if !share.form.changing => ready(ui, ctx, share, &relay),
        _ => setup(ui, ctx, share),
    }
}

fn setup(ui: &mut Ui, ctx: &AreaCtx<'_>, share: &mut Share) {
    let configured = share.status.as_ref().is_some_and(|s| s.relay.is_some());
    card(ui, |ui| {
        ui.label(RichText::new("Relay setup").strong());
        if !configured {
            note(
                ui,
                "No relay is configured yet. Use your own self-hosted relay for a sovereign, air-gapped posture, or opt into the public one.",
            );
        }
        ui.label("Self-hosted relay URL");
        text_field_hint(
            ui,
            &mut share.form.url,
            "Self-hosted relay URL",
            "wss://relay.your-org.internal",
        );
        ui.checkbox(
            &mut share.form.public_opt_in,
            "Use the public relay (my.omp.sh) instead - fine for a quick demo, not for sensitive work.",
        );
        if let Some(error) = &share.form.error {
            warn(ui, ctx.palette(), error);
        }
        ui.horizontal_wrapped(|ui| {
            let idle = share.busy.is_none();
            let label = if share.busy == Some(Busy::Saving) {
                "Saving\u{2026}"
            } else {
                "Save relay"
            };
            if ui.add_enabled(idle, Button::new(label)).clicked() {
                share.save_relay(ctx);
            }
            if configured && button(ui, "Keep current relay").clicked() {
                share.form.changing = false;
                share.form.error = None;
            }
        });
    });
}

fn ready(ui: &mut Ui, ctx: &AreaCtx<'_>, share: &mut Share, relay: &CollabRelay) {
    let gated = relay.gated == Some(true);
    card(ui, |ui| {
        one_line_label(ui, &format!("Relay ready: {}", relay.label));
        note(ui, source_tag(&relay.source));
        if button(ui, "Change relay").clicked() {
            share.form.changing = true;
        }
    });
    card(ui, |ui| {
        if gated {
            warn(
                ui,
                ctx.palette(),
                "This relay needs a signed-in account, and signing in is not in this app yet. Change to a self-hosted relay, or share from the Electron app.",
            );
            return;
        }
        note(
            ui,
            "Starting a share opens an end-to-end-encrypted room and broadcasts this session live. You can stop any time.",
        );
        let starting = share.busy == Some(Busy::Starting);
        if ui
            .add_enabled(share.busy.is_none(), Button::new("Start sharing"))
            .clicked()
        {
            share.start(ctx);
        }
        if starting {
            note(ui, "Opening the room\u{2026}");
            note(
                ui,
                &format!("Connecting to {} and minting your invite", relay.label),
            );
        }
    });
}

fn live(ui: &mut Ui, ctx: &AreaCtx<'_>, share: &mut Share) {
    let Some(status) = &share.status else {
        return;
    };
    let palette = ctx.palette();
    if share.unread.is_some() {
        warn(
            ui,
            palette,
            "Couldn't reach the engine; the share may still be live.",
        );
    }
    header(ui, palette, status);
    invite(ui, ctx, status);
    roster(ui, &status.participants);
    let stopping = share.busy == Some(Busy::Stopping);
    let label = if stopping {
        "Stopping\u{2026}"
    } else {
        "Stop sharing"
    };
    if ui
        .add_enabled(share.busy.is_none(), Button::new(label))
        .clicked()
    {
        share.stop(ctx);
    }
}

fn header(ui: &mut Ui, palette: &Palette, status: &CollabShareStatus) {
    let relay = status
        .relay_label
        .as_deref()
        .unwrap_or_else(|| source_tag(status.relay_source.as_deref().unwrap_or_default()));
    ui.horizontal(|ui| {
        let (dot, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
        let green = palette
            .color("green")
            .unwrap_or_else(|| ui.visuals().text_color());
        ui.painter().circle_filled(dot.center(), 4.0, green);
        one_line_label(ui, &format!("Live \u{b7} {relay}"));
    });
}

fn invite(ui: &mut Ui, ctx: &AreaCtx<'_>, status: &CollabShareStatus) {
    let browser = [&status.browser_link, &status.browser_view_link]
        .into_iter()
        .find_map(|l| l.as_deref().filter(|l| !l.is_empty()))
        .unwrap_or_default();
    let Invite { phone, desktop } =
        links::classify(browser, status.view_link.as_deref().unwrap_or_default());
    card(ui, |ui| {
        ui.label(RichText::new("Invite link").strong());
        match phone {
            Some(phone) => {
                ui.label("View-only invite link \u{b7} send this to a phone or browser");
                link_row(
                    ui,
                    ctx,
                    phone.url,
                    "Copy phone link",
                    "Invite link \u{b7} phone link",
                    "Text or AirDrop it to your phone - it opens in a browser.",
                );
                if phone.lan_only {
                    note(
                        ui,
                        "This is a local-network address, so it opens only on a phone on the same Wi-Fi / VPN.",
                    );
                }
            }
            None => note(ui, "No phone link yet - this room only has a desktop link."),
        }
        if let Some(url) = desktop {
            ui.label("Desktop only \u{b7} paste into another LUCID, don't open on a phone");
            link_row(
                ui,
                ctx,
                url,
                "Copy desktop link",
                "Invite link \u{b7} desktop link",
                "Paste into another LUCID desktop. Don't open it on a phone.",
            );
        }
        note(
            ui,
            "Send this to someone running LUCID. It carries the room key end-to-end - the relay can never read the session. Anyone with the link can watch; stop + reshare to rotate.",
        );
    });
}

fn link_row(ui: &mut Ui, ctx: &AreaCtx<'_>, url: &str, action: &str, what: &str, then: &str) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, action).clicked() {
                ui.ctx().copy_text(url.to_owned());
                // egui cannot report a refused clipboard, so there is no failure toast.
                ctx.toast(ToastOpts::new(format!("{what} copied"), then).timeout(1800.0));
            }
            ui.add_space(4.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(Label::new(RichText::new(url).monospace()).truncate());
            });
        });
    });
}

fn roster(ui: &mut Ui, people: &[CollabParticipant]) {
    card(ui, |ui| {
        ui.label(RichText::new(format!("Participants ({})", people.len())).strong());
        if people.is_empty() {
            note(ui, "Waiting for someone to join\u{2026}");
        }
        for person in people {
            let access = person
                .extra
                .get("access")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("view");
            // The name is the guest's own text: plain, one line.
            one_line_label(ui, &format!("{} \u{b7} {access}", person.name));
        }
    });
}

/// The chip beside a relay's name (`relaySourceTag`).
fn source_tag(source: &str) -> &'static str {
    match source {
        "lucid" => "TechLead 187 LLC relay",
        "public" => "public relay",
        "embedded" => "no third party",
        _ => "self-hosted relay",
    }
}

fn card(ui: &mut Ui, body: impl FnOnce(&mut Ui)) {
    Frame::group(ui.style())
        .corner_radius(CornerRadius::same(9))
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
}

/// A wrapped paragraph in the weak color.
fn note(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).weak()).wrap());
}

fn warn(ui: &mut Ui, palette: &Palette, text: &str) {
    let color = palette
        .color("amber")
        .unwrap_or_else(|| ui.visuals().warn_fg_color);
    ui.add(Label::new(RichText::new(text).color(color)).wrap());
}
