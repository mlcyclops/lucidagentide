// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Chrome browser relay" card (`desktop/renderer/browser_relay_settings.ts`): what
//! `GET /api/browser-relay/status` says about the per-user native-messaging host, the extension id
//! to allowlist, and Install / Repair (`POST /api/browser-relay/install`). The engine
//! (`desktop/browser_relay_host.ts`) does the work and enforces managed policy.

use std::borrow::Cow;

use egui::{Align, Layout, Role, Sense, Ui, WidgetInfo, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::{Button, ButtonKind};
use lucid_ui_kit::type_scale::{LABEL, SMALL};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, Load, arr, b, ready, s};
use super::super::form::{icon_btn, note, note_icon};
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
        // The engine's own sentence, when it has one (an install that leaves the host to the installed LUCID).
        let own = Some(s(st, "note")).filter(|n| !n.is_empty());
        let platform = || {
            format!(
                "The browser relay is not available on {}.",
                s(st, "platform")
            )
        };
        out.push((Tone::Off, own.map_or_else(platform, str::to_owned)));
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

/// `.brh-lines`: a colored dot and its sentence per line.
fn status_lines(ui: &mut Ui, lines: &[(Tone, String)]) {
    let l = look(ui.ctx());
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 5.0);
        for (tone, text) in lines {
            let (dot, ink) = match tone {
                Tone::Ok => (l.green, l.txt_2),
                Tone::Warn => (l.amber, l.amber_txt),
                Tone::Off => (l.txt_4, l.txt_2),
            };
            ui.horizontal_top(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(7.0, 18.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.5, dot);
                let width = ui.available_width();
                let mut job = SMALL.line(1.5).job(ui.ctx(), text, ink, width);
                job.wrap.break_anywhere = !text.contains(' ');
                // A row does not wrap a label on its own.
                ui.add(egui::Label::new(job).wrap());
            });
        }
    });
}

impl Card for BrowserRelay {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if !matches!(self.status.state(), Load::Failed(_))
            && ready(ui, self.status.state()).is_none()
        {
            return;
        }
        let Some(st) = data(self.status.state()) else {
            note_icon(ui, "shield", LOAD_ERROR);
            return;
        };
        status_lines(ui, &lines(st));
        let mut chrome = None;
        if b(st, "supported") {
            let l = look(ui.ctx());
            let id = s(st, "extensionId");
            let size = vec2(ui.available_width(), 26.0);
            let copy = Button::new("Copy").icon("copy");
            let room = copy.measure(ui) + 8.0;
            let copied = ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                LABEL.line_label(ui, "Extension id", l.txt_3);
                let w = (ui.available_width() - room).max(40.0);
                let g = LABEL.mono().one_line(ui.ctx(), id, l.accent_2, w);
                let r = ui.add(egui::Label::new(g).selectable(true));
                r.widget_info(|| WidgetInfo::labeled(Role::Label, true, id));
                tooltip(r, "Extension id|Chrome derives this from the extension folder, so it stays the same until the folder changes. Allowlist it in Chrome policy.");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let r = ui.add(copy);
                    tooltip(r, "Copy|Copy the extension id for your Chrome policy.").clicked()
                }).inner
            });
            if copied.inner {
                ui.ctx().copy_text(id.to_owned());
                // egui cannot report a refused clipboard, so there is no failure toast.
                ctx.toast(
                    ToastOpts::new("Copied", "The extension id is on your clipboard.")
                        .timeout(2200.0),
                );
            }
            let busy = self.install.busy();
            let on = !busy && s(&st["policy"], "mode") != "off";
            let label = if busy {
                "Working\u{2026}"
            } else {
                button_label(st)
            };
            ui.add_enabled_ui(on, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                    let r = icon_btn(ui, "download", label, ButtonKind::Ok);
                    let tip = format!("{label}|Writes the extension folder and registers the Chrome native host for this user. Chrome is not touched.");
                    if tooltip(r, &tip).clicked() {
                        chrome = Some(false);
                    }
                    let both = "Install and open in Chrome";
                    let r = icon_btn(ui, "link", both, ButtonKind::Default);
                    if tooltip(r, "Install and open in Chrome|Does the same, then loads the extension into Chrome. This can restart Chrome.").clicked() {
                        chrome = Some(true);
                    }
                });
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
    fn shown(&mut self, _ui: &Ui, ctx: &AreaCtx<'_>) -> bool {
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
    fn an_install_that_offers_no_host_says_so_in_the_engine_s_words() {
        let st = serde_json::json!({ "state": "unsupported", "supported": false, "platform": "linux", "policy": {},
            "note": "This preview does not install the browser relay. The installed LUCID does." });
        let said: Vec<_> = lines(&st).into_iter().map(|(_, text)| text).collect();
        assert_eq!(
            said,
            ["This preview does not install the browser relay. The installed LUCID does."]
        );
        assert_eq!(header(&st), Some("not available here"));
    }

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
