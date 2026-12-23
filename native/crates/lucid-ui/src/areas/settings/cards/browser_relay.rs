// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Chrome browser relay" card (`desktop/renderer/browser_relay_settings.ts`): what
//! `GET /api/browser-relay/status` says about the per-user native-messaging host, the extension id
//! to allowlist, and Install / Repair (`POST /api/browser-relay/install`). The engine
//! (`desktop/browser_relay_host.ts`) does the work and enforces managed policy.

use std::borrow::Cow;

use egui::{Button, Label, RichText, Sense, Ui, vec2};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button};
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, Load, arr, b, ready, s};
use super::mcp::note;
use super::{Card, CardReq};
use crate::areas::{AreaCtx, EngineCall};

const STATUS: &str = "/api/browser-relay/status";
const INSTALL: &str = "/api/browser-relay/install";
const LOAD_ERROR: &str = "The browser relay status could not be loaded.";
const NOT_INSTALLED: &str = "Browser relay was not installed";
const NO_ANSWER: &str = "The engine did not answer. Try again in a moment.";
const ADMIN_HELP: &str = "Intune: allow the extension id above and the native host sh.omp.browser in Chrome policy; no firewall port is needed, the relay port is assigned by the OS on loopback.";

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(BrowserRelay {
        status: Fetch::new(STATUS),
        install: Call::default(),
    })
}

#[derive(Debug)]
struct BrowserRelay {
    status: Fetch,
    install: Call,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Ok,
    Warn,
    Off,
}

/// `data` of a status reply, when the engine sent one.
fn data(load: &Load) -> Option<&Value> {
    match load {
        Load::Ready(v) if b(v, "ok") => v.get("data").filter(|d| d.is_object()),
        _ => None,
    }
}

/// The status lines, most important first (`brhLines`).
fn lines(st: &Value) -> Vec<(Tone, String)> {
    let mut out = Vec::new();
    let policy = &st["policy"];
    if b(policy, "managed") {
        let (tone, text) = match s(policy, "mode") {
            "off" => (
                Tone::Warn,
                "Your organization has switched the browser relay off.",
            ),
            "auto" => (
                Tone::Ok,
                "Your organization installs the browser relay for you.",
            ),
            _ => (
                Tone::Ok,
                "Your organization lets you install the browser relay.",
            ),
        };
        out.push((tone, text.to_owned()));
        if !s(policy, "extensionDir").is_empty() {
            out.push((Tone::Ok, "The extension folder is fixed by your organization, so its extension id is the same on every machine.".to_owned()));
        }
    }
    let state = s(st, "state");
    if state == "unsupported" {
        let platform = s(st, "platform");
        out.push((
            Tone::Off,
            format!("The browser relay is not available on {platform}."),
        ));
        return out;
    }
    let host = s(st, "hostName");
    out.push(match state {
        "unregistered" => (
            Tone::Off,
            "The Chrome native host is not registered for this user.".to_owned(),
        ),
        "ready" => (
            Tone::Ok,
            format!("The Chrome native host {host} is registered for this user."),
        ),
        _ => (
            Tone::Warn,
            format!("The Chrome native host {host} is registered but needs repair."),
        ),
    });
    let strings = |key| arr(st, key).iter().filter_map(Value::as_str);
    out.extend(strings("problems").map(|p| (Tone::Warn, p.to_owned())));
    if st["launcherTarget"].is_array() {
        let target = strings("launcherTarget").collect::<Vec<_>>().join(" ");
        out.push(if b(st, "launcherGated") {
            (Tone::Ok, format!("The host launcher runs {target} (LUCID's gated launcher: side-panel sessions pass the security gate)."))
        } else {
            (Tone::Warn, format!("The host launcher runs {target}."))
        });
    }
    if b(st, "registered") {
        let n = arr(st, "allowedExtensionIds").len();
        let plural = if n == 1 { "" } else { "s" };
        let (tone, which) = if b(st, "extensionIdAllowed") {
            (Tone::Ok, ", including the one below")
        } else {
            (Tone::Warn, " and not the one below")
        };
        out.push((
            tone,
            format!("Chrome admits {n} extension id{plural}{which}."),
        ));
    }
    let dir = s(st, "extensionDir");
    out.push(if b(st, "extensionInstalled") {
        (Tone::Ok, format!("Extension folder: {dir} (installed)"))
    } else {
        (
            Tone::Off,
            format!("Extension folder: {dir} (not installed)"),
        )
    });
    let endpoints = strings("endpoints")
        .map(|e| {
            e.strip_prefix("http://")
                .or_else(|| e.strip_prefix("https://"))
                .unwrap_or(e)
        })
        .collect::<Vec<_>>();
    out.push(if !endpoints.is_empty() {
        (
            Tone::Ok,
            format!("Relay listening on {}.", endpoints.join(", ")),
        )
    } else if state == "ready" {
        (Tone::Off, "No relay is running yet: Chrome starts the host once the extension connects. In Chrome, load the extension folder above (chrome://extensions, Load unpacked) one time.".to_owned())
    } else {
        (Tone::Off, "No relay is running.".to_owned())
    });
    out
}

/// The header's muted text: the answer in a few words.
fn header(st: &Value) -> Option<&'static str> {
    Some(match s(st, "state") {
        "ready" if arr(st, "endpoints").is_empty() => "registered \u{b7} gated",
        "ready" => "registered \u{b7} relay running",
        "unsupported" => "not available here",
        "unregistered" => "not installed",
        "needs-repair" => "needs repair",
        _ => return None,
    })
}

/// Install the first time, Repair once something is registered.
fn button_label(st: &Value) -> &'static str {
    if s(st, "state") == "unregistered" {
        "Install"
    } else {
        "Repair"
    }
}

/// The toast for an install reply (`install` in the original): the engine's own reason when it
/// refused (403) or failed, else that it did not answer.
fn outcome(reply: Result<Value, String>) -> ToastOpts {
    let failed = |why: String, ms| {
        ToastOpts::new(NOT_INSTALLED, why)
            .tone(ToastTone::Danger)
            .timeout(ms)
    };
    match reply {
        Ok(v) if b(&v, "ok") && v["data"].is_object() => {
            let d = &v["data"];
            let mut t = ToastOpts::new("Browser relay installed", s(d, "message")).timeout(6000.0);
            t.meta = Some(format!("Extension id {}", s(d, "extensionId")));
            t
        }
        Ok(v) if !s(&v, "error").is_empty() => failed(s(&v, "error").to_owned(), 8000.0),
        Ok(_) => failed(NO_ANSWER.to_owned(), 6000.0),
        // `ApiError::Status` words the body's `error` after the status code.
        Err(why) => match why
            .split_once("answered HTTP ")
            .and_then(|(_, r)| r.split_once(": "))
        {
            Some((_, reason)) => failed(reason.to_owned(), 8000.0),
            None => failed(NO_ANSWER.to_owned(), 6000.0),
        },
    }
}

impl Card for BrowserRelay {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if !matches!(self.status.state(), Load::Failed(_))
            && ready(ui, self.status.state()).is_none()
        {
            return;
        }
        let Some(st) = data(self.status.state()) else {
            ui.label(RichText::new(LOAD_ERROR).color(ui.visuals().warn_fg_color));
            return;
        };
        let p = ctx.palette();
        for (tone, text) in lines(st) {
            let dot = match tone {
                Tone::Ok => "green",
                Tone::Warn => "amber",
                Tone::Off => "txt-4",
            };
            let dot = p.color(dot).unwrap_or(ui.visuals().weak_text_color());
            ui.horizontal_top(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(7.0, 16.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.5, dot);
                ui.vertical(|ui| ui.add(Label::new(text).wrap()));
            });
        }
        let mut chrome = None;
        if b(st, "supported") {
            let id = s(st, "extensionId");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Extension id").weak());
                ui.add(Label::new(RichText::new(id).monospace()).truncate())
                    .on_hover_text("Chrome derives this from the extension folder, so it stays the same until the folder changes. Allowlist it in Chrome policy.");
                if button(ui, "Copy")
                    .on_hover_text("Copy the extension id for your Chrome policy.")
                    .clicked()
                {
                    ui.ctx().copy_text(id.to_owned());
                    // egui cannot report a refused clipboard, so there is no failure toast.
                    ctx.toast(
                        ToastOpts::new("Copied", "The extension id is on your clipboard.")
                            .timeout(2200.0),
                    );
                }
            });
            let busy = self.install.busy();
            let on = !busy && s(&st["policy"], "mode") != "off";
            let label = if busy {
                "Working\u{2026}"
            } else {
                button_label(st)
            };
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(on, Button::new(label))
                    .on_hover_text("Writes the extension folder and registers the Chrome native host for this user. Chrome is not touched.")
                    .clicked()
                {
                    chrome = Some(false);
                }
                if ui
                    .add_enabled(on, Button::new("Install and open in Chrome"))
                    .on_hover_text("Does the same, then loads the extension into Chrome. This can restart Chrome.")
                    .clicked()
                {
                    chrome = Some(true);
                }
            });
        }
        note(ui, ADMIN_HELP);
        if let Some(load) = chrome {
            let body = json!({ "loadIntoChrome": load }).to_string();
            self.install.send(ctx, EngineCall::post(INSTALL, body));
            ui.ctx().request_repaint();
        }
    }

    /// Reads the status while the card is still collapsed, for the header's sub.
    fn shown(&mut self, ctx: &AreaCtx<'_>) -> bool {
        self.status.poll(ctx);
        true
    }

    /// Lands an install reply even with Settings closed, then reads the status again.
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(reply) = self.install.poll() {
            ctx.toast(outcome(reply));
            self.status.reload(ctx);
        }
    }

    /// Kept only while an install is under way; otherwise a reopen reads the status afresh.
    fn reopen(&mut self) -> bool {
        self.install.busy()
    }

    fn sub(&self) -> Option<Cow<'static, str>> {
        data(self.status.state())
            .and_then(header)
            .map(Cow::Borrowed)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::{Tone, button_label, header, lines};

    #[test]
    fn lines_sub_and_button_match_the_typescript_builders() {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/lucid-ui/settings/browser_relay"
        );
        let read = |name: &str| -> Value {
            let text = std::fs::read_to_string(format!("{dir}/{name}.json")).expect("fixture");
            serde_json::from_str(&text).expect("json")
        };
        let golden = read("golden");
        for (name, want) in golden.as_object().expect("states") {
            let st = &read(name)["data"];
            let got = lines(st)
                .into_iter()
                .map(|(tone, text)| {
                    let tone = match tone {
                        Tone::Ok => "ok",
                        Tone::Warn => "warn",
                        Tone::Off => "off",
                    };
                    serde_json::json!([tone, text])
                })
                .collect::<Vec<_>>();
            assert_eq!(Value::Array(got), want["lines"], "{name}");
            assert_eq!(header(st), want["sub"].as_str(), "{name}");
            assert_eq!(
                button_label(st),
                want["button"].as_str().expect("button"),
                "{name}"
            );
        }
    }
}
