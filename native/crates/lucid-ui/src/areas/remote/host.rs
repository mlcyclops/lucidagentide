// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! "Host the relay here": the engine's embedded relay on this device (`shareRelayServeHtml`).
//!
//! The engine decides what may bind (managed policy, `authorizeRelayBind`); this only asks and
//! shows its answer. The toggle reflects the engine's `running`, never the press.

use std::sync::{Arc, Mutex, PoisonError};

use egui::{ComboBox, Ui};
use lucid_api::remote::CollabRelayServeStatus;
use lucid_ui_kit::look::look;
use lucid_ui_kit::type_scale::{CAPTION, SMALL};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde::Deserialize;
use serde_json::{Value, json};

use super::dock::{First, Sections};
use super::share::{ACT_WITHIN, Answer, NO_ANSWER, READ_WITHIN, answer};
use super::view::{Part, caution, check, fields_label, input, serve_hint, text};
use crate::areas::{AreaCtx, EngineCall};

const STATUS: &str = "/api/collab/relay/status";
const SERVE: &str = "/api/collab/relay/serve";
const DEFAULT_PORT: u16 = 8790;
const LOOPBACK: &str = "127.0.0.1";
const LOOPBACK_LABEL: &str = "127.0.0.1 - this machine only";
const CUSTOM: &str = "Custom address\u{2026}";
const BAD_PORT: &str = "Enter a port from 1 to 65535.";

#[derive(Debug)]
enum Reply {
    /// A status read, stamped with the generation it was asked in.
    Status(u64, Answer),
    /// The answer to a toggle, with what was asked.
    Served(Toggle, Answer),
}

/// What the toggle asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Toggle {
    Host,
    StopHosting,
}

/// One bind address the engine offers.
#[derive(Debug, Clone, Deserialize)]
struct Address {
    #[serde(rename = "address")]
    ip: String,
    #[serde(default)]
    family: String,
    #[serde(default)]
    kind: String,
    label: String,
}

/// What the picker offers, the default first: routable before loopback, IPv4 before IPv6,
/// otherwise the engine's order (`orderBindAddresses`).
fn ordered(status: &CollabRelayServeStatus) -> Vec<Address> {
    let mut list: Vec<Address> = status
        .addresses
        .iter()
        .flatten()
        .filter_map(|v| Address::deserialize(v).ok())
        .collect();
    if list.is_empty() {
        list.push(Address {
            ip: LOOPBACK.into(),
            family: "IPv4".into(),
            kind: "loopback".into(),
            label: LOOPBACK_LABEL.into(),
        });
    }
    list.sort_by_key(|a| (a.kind == "loopback", a.family == "IPv6"));
    list
}

/// Where to bind.
#[derive(Debug, Default, PartialEq, Eq)]
enum Choice {
    /// The first address offered.
    #[default]
    First,
    Listed(String),
    Custom,
}

#[derive(Debug)]
pub(super) struct Host {
    status: Option<CollabRelayServeStatus>,
    choice: Choice,
    custom: String,
    port: String,
    error: Option<&'static str>,
    busy: bool,
    /// The custom field was just chosen: give it the keyboard.
    focus_custom: bool,
    generation: u64,
    polling: bool,
    /// When the status or a toggle was last asked for; `None` asks at once.
    asked_at: Option<f64>,
    inbox: Arc<Mutex<Vec<Reply>>>,
}

impl Default for Host {
    fn default() -> Self {
        Self {
            status: None,
            choice: Choice::First,
            custom: String::new(),
            port: DEFAULT_PORT.to_string(),
            error: None,
            busy: false,
            focus_custom: false,
            generation: 0,
            polling: false,
            asked_at: None,
            inbox: Arc::default(),
        }
    }
}

impl Host {
    fn send(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        wrap: impl FnOnce(Answer) -> Reply + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            call,
            Box::new(move |r| {
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(wrap(answer(r)));
            }),
        );
    }

    /// Reads the status when it is due: on opening, on [`Self::refresh`] and after a toggle.
    /// Returns when to come back.
    pub(super) fn poll(&mut self, ctx: &AreaCtx<'_>) -> Option<f64> {
        let now = ctx.time();
        let waiting = self.busy || self.polling;
        if let Some(asked) = self.asked_at {
            let within = if self.busy { ACT_WITHIN } else { READ_WITHIN };
            if !waiting {
                return None;
            }
            if now < asked + within {
                return Some(asked + within);
            }
            if self.busy {
                failed(ctx, "The relay did not change", NO_ANSWER.to_owned());
            }
            self.busy = false;
            self.generation += 1;
        }
        self.polling = true;
        self.asked_at = Some(now);
        let generation = self.generation;
        self.send(ctx, EngineCall::get(STATUS), move |a| {
            Reply::Status(generation, a)
        });
        Some(now + READ_WITHIN)
    }

    /// Reads the status again.
    pub(super) fn refresh(&mut self) {
        if !self.busy {
            self.generation += 1;
            self.polling = false;
            self.asked_at = None;
        }
    }

    /// Applies the replies that came in. `Some` when a toggle was answered, so the share's relay
    /// may have changed; `Some(true)` when hosting started.
    pub(super) fn land(&mut self, ctx: &AreaCtx<'_>) -> Option<bool> {
        let replies =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        let mut toggled = None;
        for reply in replies {
            match reply {
                Reply::Status(generation, a) => {
                    if generation != self.generation {
                        continue;
                    }
                    self.polling = false;
                    // An unread status hides the card: nothing it says would be known true.
                    self.status = a.ok().and_then(|d| parse(d).ok());
                }
                Reply::Served(asked, a) => {
                    self.busy = false;
                    self.asked_at = None;
                    toggled = Some(false);
                    let title = match asked {
                        Toggle::Host => "Couldn't host the relay",
                        Toggle::StopHosting => "Couldn't stop the relay",
                    };
                    match a.and_then(parse) {
                        Ok(status) => {
                            if asked == Toggle::Host && status.running {
                                toggled = Some(true);
                                ctx.toast(
                                    ToastOpts::new(
                                        "Relay hosting on this device",
                                        format!("Live on {} - new shares use it.", bound(&status)),
                                    )
                                    .timeout(3000.0),
                                );
                            }
                            self.status = Some(status);
                        }
                        Err(why) => failed(ctx, title, why),
                    }
                }
            }
        }
        toggled
    }

    /// The engine is not running: the relay it last described died with it.
    pub(super) fn forget(&mut self) {
        self.status = None;
        self.busy = false;
        self.refresh();
    }

    fn serve(&mut self, ctx: &AreaCtx<'_>, asked: Toggle, addresses: &[Address]) {
        let host = match &self.choice {
            Choice::First => addresses.first().map(|a| a.ip.as_str()),
            Choice::Listed(a) => Some(a.as_str()),
            Choice::Custom => Some(self.custom.trim()),
        }
        .filter(|h| !h.is_empty())
        .unwrap_or(LOOPBACK);
        let port = match self.port.trim().parse::<u16>() {
            Ok(port) if port != 0 => port,
            // The engine ignores the port when stopping, so a bad one must not block it.
            _ if asked == Toggle::StopHosting => DEFAULT_PORT,
            _ => {
                self.error = Some(BAD_PORT);
                return;
            }
        };
        self.error = None;
        let body =
            json!({ "enabled": asked == Toggle::Host, "host": host, "port": port }).to_string();
        self.busy = true;
        self.generation += 1;
        self.polling = false;
        self.asked_at = Some(ctx.time());
        self.send(ctx, EngineCall::post(SERVE, body), move |a| {
            Reply::Served(asked, a)
        });
    }

    /// The "Host the relay here" section, folded at first; nothing until the engine answered.
    pub(super) fn draw(&mut self, ui: &mut Ui, sections: &mut Sections<'_>, ctx: &AreaCtx<'_>) {
        let Some(status) = self.status.clone() else {
            return;
        };
        let title = "Host the relay here";
        sections.show(ui, "sec-serve", title, First::Folded, |ui| {
            self.body(ui, ctx, &status);
        });
    }

    fn body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, status: &CollabRelayServeStatus) {
        let org = status.managed.org.as_deref().unwrap_or("your organization");
        if !status.managed.allow_serve {
            caution(
                ui,
                &format!("Hosting a relay on this device is disabled by {org}."),
            );
            return;
        }
        let locked = status.managed.locked;
        let mut on = status.running;
        let addresses = ordered(status);
        ui.add_enabled_ui(!locked && !self.busy, |ui| {
            let words = [
                Part::Strong("Host the relay on this device"),
                Part::Plain(" - no third party ever touches your session, even encrypted."),
            ];
            if check(ui, &mut on, &words) {
                let asked = if on {
                    Toggle::Host
                } else {
                    Toggle::StopHosting
                };
                self.serve(ctx, asked, &addresses);
            }
        });
        if status.running {
            let l = look(ui.ctx());
            let live = format!(
                "Relay live on {} \u{b7} new shares use this device.",
                bound(status)
            );
            ui.add_space(9.0);
            text(ui, SMALL, l.green, &[Part::Plain(&live)]);
        } else {
            ui.add_enabled_ui(!locked && !self.busy, |ui| self.address(ui, &addresses));
            serve_hint(ui);
        }
        if let Some(error) = self.error {
            caution(ui, error);
        }
        if locked {
            let l = look(ui.ctx());
            ui.add_space(9.0);
            text(
                ui,
                CAPTION,
                l.txt_3,
                &[Part::Plain(&format!("Managed by {org}"))],
            );
        }
    }

    /// "Reachable at": the address picker, the port and the custom address.
    fn address(&mut self, ui: &mut Ui, addresses: &[Address]) {
        fields_label(ui, "Reachable at");
        let shown = match &self.choice {
            Choice::Custom => CUSTOM,
            Choice::First => addresses
                .first()
                .map_or(LOOPBACK_LABEL, |a| a.label.as_str()),
            Choice::Listed(value) => addresses
                .iter()
                .find(|a| a.ip == *value)
                .map_or(value.as_str(), |a| a.label.as_str()),
        }
        .to_owned();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            // `.share-port`: 78 px at the right, the picker takes the rest.
            let room = (ui.available_width() - 78.0 - 7.0).max(120.0);
            let combo = ComboBox::from_id_salt("share-bind")
                .width(room)
                .truncate()
                .selected_text(shown);
            let picked = combo.show_ui(ui, |ui| {
                // The popup rows would otherwise sit closer than boxes may (ADR-0633).
                ui.spacing_mut().item_spacing.y = 6.0;
                for a in addresses {
                    let listed = Choice::Listed(a.ip.clone());
                    ui.selectable_value(&mut self.choice, listed, &a.label);
                }
                if ui
                    .selectable_label(self.choice == Choice::Custom, CUSTOM)
                    .clicked()
                {
                    self.choice = Choice::Custom;
                    self.focus_custom = true;
                }
            });
            ui.ctx().accesskit_node_builder(picked.response.id, |node| {
                node.set_label("Bind address");
            });
            ui.add(input(&mut self.port, "Port").width(78.0));
        });
        if self.choice == Choice::Custom {
            ui.add_space(7.0);
            let hint = "wss host / IP (e.g. 0.0.0.0 for all interfaces)";
            let field = ui.add(input(&mut self.custom, "Custom bind address").hint(hint));
            if std::mem::take(&mut self.focus_custom) {
                field.request_focus();
            }
        }
    }
}

fn failed(ctx: &AreaCtx<'_>, title: &str, why: String) {
    ctx.toast(
        ToastOpts::new(title, why)
            .tone(ToastTone::Danger)
            .timeout(5000.0),
    );
}

fn parse(data: Value) -> Result<CollabRelayServeStatus, String> {
    serde_json::from_value(data).map_err(|_| "The engine's relay status was not readable.".into())
}

/// `host:port` of a running relay.
fn bound(status: &CollabRelayServeStatus) -> String {
    format!(
        "{}:{}",
        status.hostname.as_deref().unwrap_or_default(),
        status.port.unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_routable_ipv4_address_is_the_default_and_loopback_is_last() {
        let status: CollabRelayServeStatus = serde_json::from_value(json!({
            "running": false,
            "managed": {"locked": false, "allowServe": true},
            "addresses": [
                {"address": "127.0.0.1", "family": "IPv4", "kind": "loopback", "label": "l"},
                {"address": "fd00::2", "family": "IPv6", "kind": "lan", "label": "six"},
                {"address": "100.64.0.2", "family": "IPv4", "kind": "vpn", "label": "vpn"},
                {"address": "192.168.1.5", "family": "IPv4", "kind": "lan", "label": "lan"}
            ]
        }))
        .expect("status");
        let got: Vec<_> = ordered(&status).into_iter().map(|a| a.ip).collect();
        assert_eq!(got, ["100.64.0.2", "192.168.1.5", "fd00::2", "127.0.0.1"]);
    }
}
