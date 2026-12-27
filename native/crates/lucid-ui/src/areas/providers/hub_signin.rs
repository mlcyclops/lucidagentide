// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Sign-in flows inside a hub card (`app.ts` `startProviderOauth`, `startRiskGatedOauth`,
//! `pollOauthThenRefresh`): the risk-gated warning, acceptance and paste box with the engine's
//! `SignInCopy`, the device-code boxes, the GitHub Copilot domain box, the poll verdict and its
//! toast words, plus the `AskSage` gateway note and usage bar (`secAsksage`, `quotaDisplay`).

use egui::{Align, Color32, CornerRadius, Layout, RichText, Stroke, Ui, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::form::{Span, check, rich};
use lucid_ui_kit::parts::{Button, ButtonKind, TextInput};
use lucid_ui_kit::type_scale::{NOTE, SMALL};
use lucid_ui_kit::widgets::format::fmt_num;

use super::auth::{AuthStatus, ProviderAuth, SignInCopy};
use super::hub_accounts::{Accounts, oauth_accounts_key};
use crate::areas::AreaCtx;
use crate::areas::settings::form::{bare_row, field_width, icon_btn, trail_width};

/// Seconds between poll checks.
pub const POLL_EVERY_S: f64 = 2.0;
/// Poll checks before giving up (about 5 minutes).
pub const POLL_TRIES: u32 = 150;

/// The Antigravity card's words, for a gated card the engine sent no copy for (`DEFAULT_SIGNIN_COPY`).
pub fn default_sign_in_copy() -> SignInCopy {
    SignInCopy {
        button: "Sign in with Antigravity CLI".into(),
        title: "Account risk: read this before you sign in".into(),
        accept: "I accept the risk".into(),
        proceed: "Continue to Google sign-in".into(),
        starting: "Starting Google's Antigravity CLI sign-in. The first time, LUCID also fetches Google's CLI, which can take a few minutes\u{2026}".into(),
        paste: "Google's sign-in page opened. Sign in with the Google account that has AI Pro / Ultra, approve the request, then copy the authorization code (or the full address the page ends on) and paste it below.".into(),
        waiting: "Code sent. Waiting for Google and the Antigravity CLI to finish. This card updates on its own once you are connected.".into(),
    }
}

/// The OAuth button label of a card (`provCard`).
pub fn connect_label(p: &ProviderAuth) -> String {
    if p.risk_gated {
        p.sign_in_copy
            .as_ref()
            .map_or_else(|| default_sign_in_copy().button, |c| c.button.clone())
    } else {
        "Connect via OAuth".into()
    }
}

const PROJECT_REQUIRED_HINT: &str = "Google asked for a Cloud project, which only Workspace and Enterprise accounts need. A personal Google AI Pro / Ultra account signs in with the \u{201c}Google \u{b7} Antigravity (AI Pro / Ultra)\u{201d} card and needs no Cloud project. A Workspace or Enterprise account uses the \u{201c}Google Cloud \u{b7} Gemini Enterprise\u{201d} card.";

/// A next-step sentence for a sign-in failure, or "" (`oauth_failure.ts` `oauthFailureHint`).
pub fn oauth_failure_hint(message: &str) -> &'static str {
    let m = message.to_lowercase();
    if m.contains("google_cloud_project") || m.contains("cloud project") {
        PROJECT_REQUIRED_HINT
    } else {
        ""
    }
}

/// The card's "Sign-in failed:" note, shown for 15 minutes after a failure while not connected.
pub fn failure_note(p: &ProviderAuth, now_ms: u64) -> Option<String> {
    let e = p.oauth_error.as_ref().filter(|_| !p.oauth_active)?;
    if now_ms.saturating_sub(e.at) >= 15 * 60_000 {
        return None;
    }
    let hint = oauth_failure_hint(&e.message);
    let body = [e.message.as_str(), hint]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    Some(format!("Sign-in failed: {body}"))
}

/// The card a login id belongs to; a device alias lands on the card it belongs to.
pub fn provider_card_of<'a>(a: &'a AuthStatus, oauth_id: &str) -> Option<&'a ProviderAuth> {
    a.all()
        .find(|x| x.oauth_id == oauth_id || x.device_oauth_id.as_deref() == Some(oauth_id))
}

/// What a sign-in attempt is judged against, taken when it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Baseline {
    /// When it started, epoch milliseconds.
    pub at: u64,
    /// The provider's OAuth accounts key.
    pub accounts: String,
    /// The provider was connected already ("Add another account").
    pub was_active: bool,
}

impl Baseline {
    /// The baseline of `oauth_id` against the hub's snapshot.
    pub fn of(auth: &AuthStatus, accts: &Accounts, oauth_id: &str, at: u64) -> Self {
        let prov = provider_card_of(auth, oauth_id);
        Self {
            at,
            accounts: prov.map_or_else(String::new, |p| oauth_accounts_key(accts.get(&p.id))),
            was_active: prov.is_some_and(|p| p.oauth_active),
        }
    }
}

/// How a poll check ended; `None` from [`poll_verdict`] means keep polling.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Verdict {
    /// The broker exited without a credential: title and body of the persistent toast.
    Failed(String, String),
    /// The sign-in landed: title and body of the toast.
    Landed(String, String),
}

/// One poll check of `oauth_id` (`pollOauthThenRefresh` `check`).
pub fn poll_verdict(
    auth: &AuthStatus,
    accts: Option<&Accounts>,
    oauth_id: &str,
    base: &Baseline,
) -> Option<Verdict> {
    let prov = provider_card_of(auth, oauth_id)?;
    if let Some(e) = prov.oauth_error.as_ref().filter(|e| e.at >= base.at) {
        let hint = oauth_failure_hint(&e.message);
        let desc = if hint.is_empty() {
            e.message.clone()
        } else {
            format!("{} {hint}", e.message)
        };
        return Some(Verdict::Failed(
            format!("{}: sign-in failed", prov.name),
            desc,
        ));
    }
    let changed = accts.is_some_and(|a| oauth_accounts_key(a.get(&prov.id)) != base.accounts);
    if !(changed || (!base.was_active && prov.oauth_active)) {
        return None;
    }
    Some(if base.was_active {
        let who = accts
            .and_then(|a| a.get(&prov.id))
            .and_then(|v| v.iter().find(|x| x.active))
            .map_or("The new account", |x| x.name.as_str());
        Verdict::Landed(
            "Account added".into(),
            format!(
                "{who} is now the {} account in use; the others are parked, one click away in Settings > Providers.",
                prov.name
            ),
        )
    } else {
        Verdict::Landed(
            "Connected - models updated".into(),
            format!("{} is ready in the model picker.", prov.name),
        )
    })
}

/// Device-code flows that paste a code back (`DEVICE_FLOW_IDS`).
pub fn is_paste_flow(oauth_id: &str) -> bool {
    oauth_id == "xai-oauth"
}

/// Show-the-code flows: provider name and device page (`SHOW_CODE_FLOW_IDS`).
pub fn show_code_flow(oauth_id: &str) -> Option<(&'static str, &'static str)> {
    (oauth_id == "openai-codex-device").then_some(("OpenAI", "auth.openai.com/codex/device"))
}

/// The `AskSage` gateway note once a key is saved (SETTINGS-096).
pub const ASKSAGE_ACTIVE: &str = "Gov gateway active - AskSage models appear in the picker, with monthly-usage and scanned personas.";
/// The `AskSage` gateway note before a key is saved.
pub const ASKSAGE_ADD_KEY: &str =
    "Add your ASKSAGE_API_KEY above to enable gov models, usage, and personas.";

/// The `AskSage` monthly usage (`quotaDisplay`): the value, the percent line, the bar fraction and
/// its palette token (green to 50%, amber to 90%, red above).
#[derive(Debug, Clone, PartialEq)]
pub struct Usage {
    /// `<used> / <limit>`.
    pub value: String,
    /// `<pct>% used · <n> left`.
    pub line: String,
    /// 0 to 1.
    pub frac: f32,
    /// Palette token of the bar.
    pub color: &'static str,
}

/// The usage figures of `/api/asksage/tokens`.
pub fn usage(used: f64, limit: f64, remaining: Option<f64>) -> Usage {
    let pct = if limit > 0.0 {
        (used / limit * 100.0).min(100.0)
    } else {
        0.0
    };
    let color = if pct > 90.0 {
        "red"
    } else if pct > 50.0 {
        "amber"
    } else {
        "green"
    };
    let mut line = format!("{}% used", js_round(pct));
    if let Some(r) = remaining {
        line = format!("{line} \u{b7} {} left", fmt_num(r));
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::as_conversions,
        reason = "0..=100"
    )]
    let frac = (pct / 100.0) as f32;
    Usage {
        value: format!("{} / {}", fmt_num(used), fmt_num(limit)),
        line,
        frac,
        color,
    }
}

/// `Math.round`: halves go up.
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// Draws the usage bar or its spinner.
pub fn usage_ui(ui: &mut Ui, ctx: &AreaCtx<'_>, u: Option<&Usage>) {
    let pal = ctx.palette();
    let col = |t: &str| pal.color(t).unwrap_or(Color32::GRAY);
    let l = look(ui.ctx());
    let head = NOTE.weight(600.0);
    let row = vec2(ui.available_width(), 20.0);
    ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
        if let Some(u) = u {
            head.mono().line_label(ui, &u.value, l.txt_2);
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            head.line_label(ui, "AskSage Monthly Token Usage", l.txt);
        });
    });
    let Some(u) = u else {
        SMALL.line_label(ui, "reading usage from the gov gateway\u{2026}", l.txt_2);
        return;
    };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(6), col("bg-sunk"));
    let mut fill = rect;
    fill.set_width(rect.width() * u.frac);
    ui.painter()
        .rect_filled(fill, CornerRadius::same(6), col(u.color));
    SMALL.line_label(ui, &u.line, l.txt_2);
}

/// Where a gated sign-in is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RiskStage {
    /// Reading the warning.
    Reading,
    /// The warning, the acceptance box.
    Warn {
        /// The engine's warning text.
        warning: String,
        /// LUCID's fixed copy, not omp's.
        fallback: bool,
        /// The box is ticked.
        accepted: bool,
    },
    /// The helper is starting.
    Starting,
    /// Browser opened; the paste box.
    Paste {
        /// The sign-in page.
        url: String,
    },
    /// Code sent.
    Waiting,
    /// Stopped: title and reason.
    Failed(String, String),
}

/// A sign-in box open in a card. `Debug` names the step only: the boxes hold one-time codes.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Flow {
    /// Risk-gated (Antigravity, AI Ultra).
    Risk(RiskStage),
    /// Paste the device code (`xAI`).
    Paste,
    /// Show the one-time code (`OpenAI` device).
    ShowCode {
        /// The reply landed.
        started: bool,
        /// The code, once printed.
        code: Option<String>,
        /// The device page.
        url: Option<String>,
        /// Set when it did not start.
        failed: Option<String>,
    },
    /// GitHub Copilot's enterprise domain box, then the broker output.
    Copilot {
        /// The broker's output, once started.
        out: Option<String>,
    },
}

impl std::fmt::Debug for Flow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Risk(_) => "Risk",
            Self::Paste => "Paste",
            Self::ShowCode { .. } => "ShowCode",
            Self::Copilot { .. } => "Copilot",
        })
    }
}

/// A click inside a flow box.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FlowAction {
    /// Accepted the risk; start the sign-in.
    Proceed,
    /// Close the box.
    Cancel,
    /// Send the pasted code.
    Submit(String),
    /// Open this page.
    Open(String),
    /// Copied to the clipboard: the toast's title and body.
    Copy(&'static str, &'static str),
    /// Start Copilot with this domain.
    Copilot(String),
}

/// Draws the open flow box of card `p`; `text` is the box's one field, cleared on submit.
#[expect(
    clippy::too_many_lines,
    reason = "one match over the flow stages, as app.ts"
)]
pub fn flow_ui(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    p: &ProviderAuth,
    flow: &mut Flow,
    text: &mut String,
) -> Option<FlowAction> {
    let pal = ctx.palette();
    let col = |t: &str| pal.color(t).unwrap_or(Color32::GRAY);
    let l = look(ui.ctx());
    let say = |ui: &mut Ui, s: &str| {
        rich(ui, &[Span::T(s)], NOTE, l.txt);
    };
    let strong = |ui: &mut Ui, s: &str, ink: Color32| {
        rich(ui, &[Span::B(s)], NOTE, ink);
    };
    let mut act = None;
    let copy = p.sign_in_copy.clone().unwrap_or_else(default_sign_in_copy);
    egui::Frame::new()
        .fill(col("amber").gamma_multiply(0.08))
        .stroke(Stroke::new(1.0, col("line")))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let field = |ui: &mut Ui, text: &mut String, name: &str, act: &mut Option<FlowAction>| {
                let w = field_width(ui, trail_width(ui, &[&[("check", "Submit")]]));
                let (r, pressed) = bare_row(
                    ui,
                    w,
                    |ui| ui.add(TextInput::new(text, name).hint(name).secret().width(w)),
                    |ui| icon_btn(ui, "check", "Submit", ButtonKind::Ok).clicked(),
                );
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if pressed || enter {
                    *act = Some(FlowAction::Submit(std::mem::take(text).trim().to_owned()));
                }
            };
            match flow {
                Flow::Risk(RiskStage::Reading) => say(ui, "Reading the account-risk warning\u{2026}"),
                Flow::Risk(RiskStage::Warn { warning, fallback, accepted }) => {
                    strong(ui, &copy.title, l.txt);
                    say(ui, warning);
                    if *fallback {
                        say(ui, "LUCID could not read omp's own warning text on this machine, so this is LUCID's fixed copy of it.");
                    }
                    check(ui, accepted, copy.accept.as_str(), copy.accept.as_str());
                    ui.horizontal(|ui| {
                        if ui.add_enabled(*accepted, Button::new(copy.proceed.as_str()).kind(ButtonKind::Ok)).clicked() {
                            act = Some(FlowAction::Proceed);
                        }
                        if ui.add(Button::new("Cancel")).clicked() {
                            act = Some(FlowAction::Cancel);
                        }
                    });
                }
                Flow::Risk(RiskStage::Starting) => say(ui, &copy.starting),
                Flow::Risk(RiskStage::Paste { url }) => {
                    strong(ui, "Finish in your browser, then paste the code here", l.txt);
                    say(ui, &copy.paste);
                    field(ui, text, "Paste the authorization code or callback address", &mut act);
                    let url = url.clone();
                    ui.horizontal(|ui| {
                        if ui.add(Button::new("Open sign-in page")).clicked() {
                            act = Some(FlowAction::Open(url.clone()));
                        }
                        if ui.add(Button::new("Copy URL")).clicked() {
                            ui.ctx().copy_text(url.clone());
                            act = Some(FlowAction::Copy("URL copied", "Paste it into your browser."));
                        }
                    });
                }
                Flow::Risk(RiskStage::Waiting) => say(ui, &copy.waiting),
                Flow::Risk(RiskStage::Failed(t, why)) => {
                    strong(ui, t.as_str(), l.red);
                    say(ui, why);
                }
                Flow::Paste => field(ui, text, "Paste device code here", &mut act),
                Flow::ShowCode { started: false, .. } => {
                    let name = show_code_flow(&p.device_oauth_id.clone().unwrap_or_default())
                        .map_or("device", |(n, _)| n);
                    say(ui, &format!("Starting the {name} device sign-in\u{2026}"));
                }
                Flow::ShowCode { code, url, failed, .. } => {
                    if let Some(why) = failed {
                        say(ui, &format!("Device sign-in did not start: {why}"));
                        return;
                    }
                    let page = show_code_flow(&p.device_oauth_id.clone().unwrap_or_default())
                        .map_or("the device page", |(_, pg)| pg);
                    strong(ui, &format!("Enter this code on {page}:"), l.txt);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(code.as_deref().unwrap_or("code not shown yet")).monospace().size(16.0).color(col("txt")));
                        if let Some(c) = code
                            && ui.add(Button::new("Copy code")).clicked()
                        {
                            ui.ctx().copy_text(c.clone());
                            act = Some(FlowAction::Copy("Code copied", "Paste it on the device page."));
                        }
                        if let Some(u) = url
                            && ui.add(Button::new("Open sign-in page")).clicked()
                        {
                            act = Some(FlowAction::Open(u.clone()));
                        }
                    });
                    say(ui, if code.is_some() {
                        "The page opened in your browser; sign in to your ChatGPT account and type the code. This card updates on its own once the credential lands."
                    } else {
                        "The helper has not printed the code yet. Click Connect with a device code again in a moment; if it never appears, use Connect via OAuth."
                    });
                }
                Flow::Copilot { out } => {
                    let name = "GitHub Enterprise domain (blank for github.com)";
                    let start = "Start Copilot sign-in";
                    let w = field_width(ui, trail_width(ui, &[&[("", start)]]));
                    let (_, pressed) = bare_row(
                        ui,
                        w,
                        |ui| ui.add(TextInput::new(text, name).hint(name).width(w)),
                        |ui| ui.add(Button::new(start).kind(ButtonKind::Ok)).clicked(),
                    );
                    if pressed {
                        act = Some(FlowAction::Copilot(text.trim().to_owned()));
                    }
                    if let Some(o) = out {
                        ui.label(RichText::new(o.as_str()).monospace().size(12.0).color(col("txt-2")));
                    }
                }
            }
        });
    act
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::areas::providers::hub_accounts::accounts_from_json;
    use serde_json::json;

    fn auth(active: Option<()>, err_at: Option<u64>) -> AuthStatus {
        let mut p = json!({ "id": "anthropic", "name": "Anthropic \u{b7} Claude", "oauthId": "anthropic", "canOauth": true, "oauthActive": active.is_some() });
        if let Some(at) = err_at {
            p["oauthError"] = json!({ "message": "requires GOOGLE_CLOUD_PROJECT", "at": at });
        }
        AuthStatus::from_json(&json!({ "majors": [p] }))
    }

    #[test]
    fn poll_verdicts_follow_app_ts() {
        let none = Accounts::default();
        let base = Baseline::of(&auth(None, None), &none, "anthropic", 1000);
        assert_eq!(
            poll_verdict(&auth(None, None), Some(&none), "anthropic", &base),
            None
        );
        assert_eq!(
            poll_verdict(&auth(None, Some(999)), Some(&none), "anthropic", &base),
            None,
            "an older failure is not this attempt's"
        );
        let Some(Verdict::Failed(t, d)) =
            poll_verdict(&auth(None, Some(1000)), None, "anthropic", &base)
        else {
            panic!("failed")
        };
        assert_eq!(t, "Anthropic \u{b7} Claude: sign-in failed");
        assert!(d.starts_with("requires GOOGLE_CLOUD_PROJECT Google asked for a Cloud project"));
        assert_eq!(
            poll_verdict(&auth(Some(()), None), None, "anthropic", &base),
            Some(Verdict::Landed(
                "Connected - models updated".into(),
                "Anthropic \u{b7} Claude is ready in the model picker.".into()
            ))
        );
        let base = Baseline::of(&auth(Some(()), None), &none, "anthropic", 1000);
        assert!(base.was_active);
        assert_eq!(
            poll_verdict(&auth(Some(()), None), Some(&none), "anthropic", &base),
            None,
            "connected alone is not landed"
        );
        let two = accounts_from_json(
            &json!({ "anthropic": [{ "id": "oauth:b", "name": "Home", "kind": "oauth", "active": true }] }),
        );
        let Some(Verdict::Landed(t, d)) =
            poll_verdict(&auth(Some(()), None), Some(&two), "anthropic", &base)
        else {
            panic!("landed")
        };
        assert_eq!(t, "Account added");
        assert!(d.starts_with("Home is now the Anthropic \u{b7} Claude account in use"));
    }

    #[test]
    fn usage_and_notes() {
        let u = usage(600.0, 1000.0, Some(400.0));
        assert_eq!(
            (u.value.as_str(), u.line.as_str(), u.color),
            ("600 / 1.0k", "60% used \u{b7} 400 left", "amber")
        );
        assert_eq!(usage(5.0, 0.0, None).line, "0% used");
        assert_eq!(usage(95.0, 100.0, None).color, "red");
        assert_eq!(usage(10.0, 100.0, None).color, "green");
        assert_eq!(oauth_failure_hint("boom"), "");
        let mut p = ProviderAuth {
            risk_gated: true,
            ..ProviderAuth::default()
        };
        assert_eq!(connect_label(&p), "Sign in with Antigravity CLI");
        p.sign_in_copy = Some(SignInCopy {
            button: "Sign in with Google (AI Ultra)".into(),
            ..SignInCopy::default()
        });
        assert_eq!(connect_label(&p), "Sign in with Google (AI Ultra)");
    }
}
