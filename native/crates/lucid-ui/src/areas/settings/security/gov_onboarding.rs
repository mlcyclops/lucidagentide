// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/gov_onboarding.ts` (P-GOVCUI.1): the first-run Government / CUI
//! step, plus the two dialogs `app.ts` builds around it (`promptForGovCuiIfNeeded`,
//! `promptGovSetup`, `app.ts:5452-5545`). Cosmetic onboarding: the real control is lockdown and
//! the engine's fail-closed clamp.

use egui::Ui;
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::{Button, ButtonKind, TextInput, dialog_actions, dialog_header};
use lucid_ui_kit::type_scale::{LABEL, NOTE, ROW_TITLE};

use crate::areas::AreaCtx;

/// The `AskSage` CIV (government) routing endpoint prefilled for a CUI user.
pub const CIV_ASKSAGE_BASE: &str = "https://api.civ.asksage.ai/server";
/// Where a user generates an `AskSage` API key.
pub const ASKSAGE_ACCOUNT_URL: &str = "https://asksage.ai";
/// The `AskSage` API-key documentation.
pub const ASKSAGE_DOCS_URL: &str =
    "https://docs.asksage.ai/docs/asksage-platform/getting-started/account-settings.html";
/// The steps to obtain a key.
pub const ASKSAGE_TOKEN_STEPS: [&str; 4] = [
    "Sign in to AskSage at asksage.ai (use your government / CIV tenant if your team has one).",
    "Open Settings, then switch to the Account tab.",
    "Scroll to \"Manage your API Keys\" and generate a new API key.",
    "Copy the key (treat it like a password) and paste it below.",
];
const KEY_ROOM: usize = 1024;
/// The lockdown toggle's label (`desktop/lockdown_route.ts:27`).
pub const LOCKDOWN_LABEL: &str = "CUI lockdown";

/// The next first-run action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GovOnboardingStep {
    /// Already answered.
    Skip,
    /// Policy forces gov routing: record CUI without asking.
    AutoEnable,
    /// Ask.
    Ask,
}

impl GovOnboardingStep {
    /// The wire word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Skip => "skip",
            Self::AutoEnable => "auto-enable",
            Self::Ask => "ask",
        }
    }
}

/// What the first-run step reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GovOnboardingInput {
    /// The user already answered, either way.
    pub decided: bool,
    /// Managed policy forces gov-gateway-only routing (`asksageOnly`).
    pub managed_gov_locked: bool,
}

/// Decides the first-run step: a prior answer wins, then the org mandate, else ask.
pub fn decide_gov_onboarding(input: GovOnboardingInput) -> GovOnboardingStep {
    let GovOnboardingInput {
        decided,
        managed_gov_locked,
    } = input;
    if decided {
        GovOnboardingStep::Skip
    } else if managed_gov_locked {
        GovOnboardingStep::AutoEnable
    } else {
        GovOnboardingStep::Ask
    }
}

/// The bytes of `s`, every one of them overwritten, for the caller to drop.
fn blanked(s: String) -> Vec<u8> {
    let mut bytes = s.into_bytes();
    let whole = bytes.capacity();
    bytes.clear();
    bytes.resize(whole, 0);
    // Without a reader the compiler may leave the writes out.
    std::hint::black_box(bytes)
}

/// The saves "Set up CUI mode" performs. The key is overwritten when it is dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct GovSetupPlan {
    /// Trimmed key to save, or `None` to leave it.
    pub key: Option<String>,
    /// Endpoint to persist (CIV unless edited).
    pub base_url: String,
    /// Turn lockdown on (only with a key).
    pub enable_lockdown: bool,
}

impl std::fmt::Debug for GovSetupPlan {
    /// Never prints the key: only whether one is present.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GovSetupPlan")
            .field("key", &self.key.as_ref().map(|_| "<redacted>"))
            .field("base_url", &self.base_url)
            .field("enable_lockdown", &self.enable_lockdown)
            .finish()
    }
}

impl Drop for GovSetupPlan {
    fn drop(&mut self) {
        self.key.take().map(blanked);
    }
}

impl GovSetupPlan {
    /// The body of `POST /api/auth/key`. The plan holds no key afterwards.
    pub fn take_key_body(&mut self) -> String {
        let key = self.key.take().unwrap_or_default();
        let fields = [("env", "ASKSAGE_API_KEY"), ("key", key.as_str())];
        let body = serde_json::to_string(&std::collections::BTreeMap::from(fields));
        blanked(key);
        body.unwrap_or_default()
    }
}

/// Resolves the plan from what the user typed.
pub fn plan_gov_setup(key: &str, base: &str) -> GovSetupPlan {
    let key = key.trim();
    let base = base.trim();
    GovSetupPlan {
        key: (!key.is_empty()).then(|| key.to_owned()),
        base_url: if base.is_empty() {
            CIV_ASKSAGE_BASE
        } else {
            base
        }
        .to_owned(),
        enable_lockdown: !key.is_empty(),
    }
}

/// The answer to "Do you handle Government CUI?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GovAnswer {
    /// Yes: open the setup dialog.
    Yes,
    /// No.
    No,
}

/// What the setup dialog asks the host to do.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum GovSetupOutcome {
    /// "Save & turn on Lockdown" with a key: save the plan, switch to a gov model, show the `DoD`
    /// banner, toast "CUI mode on", open Settings on the `AskSage` card.
    Save(GovSetupPlan),
    /// "I'll add it later": save the endpoint only, toast, open Settings on the `AskSage` card.
    Later(GovSetupPlan),
}

/// The "Set up CUI (gov) mode" dialog (`promptGovSetup`). The host persists the endpoint when it
/// opens it, as the original does. The typed key is overwritten when the dialog is dropped.
pub struct GovSetupDialog {
    key: String,
    base: String,
    error: bool,
    focus_key: bool,
}

impl Drop for GovSetupDialog {
    fn drop(&mut self) {
        blanked(std::mem::take(&mut self.key));
    }
}

impl std::fmt::Debug for GovSetupDialog {
    /// Never prints the typed key: only whether the field holds one.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GovSetupDialog")
            .field(
                "key",
                &if self.key.is_empty() {
                    "<empty>"
                } else {
                    "<redacted>"
                },
            )
            .field("base", &self.base)
            .field("error", &self.error)
            .field("focus_key", &self.focus_key)
            .finish()
    }
}

impl Default for GovSetupDialog {
    fn default() -> Self {
        Self {
            // Room for any key, so typing leaves no shorter copies behind.
            key: String::with_capacity(KEY_ROOM),
            base: CIV_ASKSAGE_BASE.to_owned(),
            error: false,
            focus_key: false,
        }
    }
}

impl GovSetupDialog {
    /// Whether the empty-key error shows.
    pub fn error_shown(&self) -> bool {
        self.error
    }

    /// Puts the keyboard focus on the key field in the next frame, after a save that failed.
    pub fn focus_key(&mut self) {
        self.focus_key = true;
    }

    /// Draws the dialog body; returns the outcome once a button is clicked.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> Option<GovSetupOutcome> {
        let l = look(ui.ctx());
        dialog_header(
            ui,
            "shield",
            "Set up CUI (gov) mode",
            "Lockdown routes every turn through the accredited AskSage gov gateway and hides commercial providers. You just need your AskSage API key.",
        );
        ui.spacing_mut().item_spacing.y = 7.0;
        ROW_TITLE.label(ui, "How to get your AskSage API token", l.txt);
        for (i, s) in ASKSAGE_TOKEN_STEPS.iter().enumerate() {
            NOTE.label(ui, &format!("{}. {s}", i + 1), l.txt_2);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (label, url) in [
                ("Open AskSage", ASKSAGE_ACCOUNT_URL),
                ("Docs", ASKSAGE_DOCS_URL),
            ] {
                if ui.add(Button::new(label).tip(url)).clicked() && ctx.open_external(url).is_err()
                {
                    ctx.toast(lucid_ui_kit::widgets::ToastOpts::new("Link refused", url));
                }
            }
        });
        ui.add_space(3.0);
        LABEL.label(ui, "AskSage API key", l.txt_3);
        let field = ui.add(TextInput::new(&mut self.key, "AskSage API key").secret());
        if field.changed() {
            self.error = false;
        }
        if ui.is_enabled() && std::mem::take(&mut self.focus_key) {
            field.request_focus();
        }
        LABEL.label(
            ui,
            "Gov (CIV) routing endpoint (prefilled for you)",
            l.txt_3,
        );
        ui.add(TextInput::new(&mut self.base, "Gov (CIV) routing endpoint"));
        // The original draws U+2192 arrows here; the kit font has no arrow glyph, so ">" stands in.
        let note = format!(
            "This lives in Settings > AskSage gov gateway > \"{LOCKDOWN_LABEL}\". We'll take you there so you know where it is."
        );
        NOTE.label(ui, &note, l.txt_3);
        if self.error {
            NOTE.label(ui, "Paste your AskSage API key to turn on lockdown, or choose \u{201c}I'll add it later\u{201d}.", l.red);
        }
        let buttons = [
            Button::new("I'll add it later"),
            Button::new("Save & turn on Lockdown")
                .kind(ButtonKind::Ok)
                .icon("check"),
        ];
        match dialog_actions(ui, buttons)? {
            0 => Some(GovSetupOutcome::Later(plan_gov_setup("", &self.base))),
            _ if self.key.trim().is_empty() => {
                self.error = true;
                self.focus_key = true;
                None
            }
            _ => Some(GovSetupOutcome::Save(plan_gov_setup(&self.key, &self.base))),
        }
    }
}

/// The toast after a setup outcome (`app.ts:5530-5541`).
pub fn gov_setup_toast(o: &GovSetupOutcome) -> lucid_ui_kit::widgets::ToastOpts {
    match o {
        GovSetupOutcome::Save(_) => lucid_ui_kit::widgets::ToastOpts::new(
            "CUI mode on",
            "Every turn now routes through the AskSage gov gateway. Direct providers are hidden.",
        ),
        GovSetupOutcome::Later(_) => lucid_ui_kit::widgets::ToastOpts::new(
            "Finish CUI setup in Settings",
            format!(
                "Add your AskSage API key under AskSage gov gateway, then turn on \u{201c}{LOCKDOWN_LABEL}\u{201d}."
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{blanked, plan_gov_setup};

    #[test]
    fn a_dropped_key_leaves_only_zeros() {
        let mut key = String::with_capacity(64);
        key.push_str("sk-fixture-0000");
        key.truncate(4);
        let at = key.as_ptr();
        let bytes = blanked(key);
        assert_eq!(bytes.as_ptr(), at, "the same memory");
        assert!(bytes.len() >= 64 && bytes.iter().all(|b| *b == 0));
    }

    #[test]
    fn the_key_leaves_the_plan_with_its_body() {
        let mut plan = plan_gov_setup(" k\"1\\ ", "");
        let body: serde_json::Value = serde_json::from_str(&plan.take_key_body()).expect("json");
        assert_eq!(
            body,
            serde_json::json!({ "env": "ASKSAGE_API_KEY", "key": "k\"1\\" })
        );
        assert_eq!(plan.key, None);
    }
}
