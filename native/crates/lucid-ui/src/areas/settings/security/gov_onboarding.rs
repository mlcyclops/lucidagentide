// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/gov_onboarding.ts` (P-GOVCUI.1): the first-run Government / CUI
//! step, plus the two dialogs `app.ts` builds around it (`promptForGovCuiIfNeeded`,
//! `promptGovSetup`, `app.ts:5452-5545`). Cosmetic onboarding: the real control is lockdown and
//! the engine's fail-closed clamp.

use egui::{RichText, Ui};
use lucid_ui_kit::widgets::{button, secret_field, text_field, tooltip};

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

/// The saves "Set up CUI mode" performs.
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

/// The question dialog body (`app.ts:5452-5476`). Returns the answer once clicked.
pub fn gov_question_ui(ui: &mut Ui) -> Option<GovAnswer> {
    ui.label(
        RichText::new("Do you handle Government CUI?")
            .strong()
            .size(16.0),
    );
    ui.label("Are you a Government or GovCon user who works with CUI (Controlled Unclassified Information)? If so, LUCID can route every turn through the accredited AskSage gov gateway and hide commercial providers - so nothing you type reaches a commercial model. Not handling CUI? Choose standard use; you can switch on gov lockdown any time in Settings.");
    let mut out = None;
    ui.spacing_mut().item_spacing.y = 8.0;
    if tooltip(
        button(ui, "Yes - set up CUI (gov) mode"),
        "Route through AskSage gov gateway (lockdown). We'll help you get a token.",
    )
    .clicked()
    {
        out = Some(GovAnswer::Yes);
    }
    if tooltip(
        button(ui, "No - standard use"),
        "Use any connected provider. Turn on gov lockdown later if you need it.",
    )
    .clicked()
    {
        out = Some(GovAnswer::No);
    }
    out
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
/// opens it, as the original does.
pub struct GovSetupDialog {
    key: String,
    base: String,
    error: bool,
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
            .finish()
    }
}

impl Default for GovSetupDialog {
    fn default() -> Self {
        Self {
            key: String::new(),
            base: CIV_ASKSAGE_BASE.to_owned(),
            error: false,
        }
    }
}

impl GovSetupDialog {
    /// Whether the empty-key error shows.
    pub fn error_shown(&self) -> bool {
        self.error
    }

    /// Draws the dialog body; returns the outcome once a button is clicked.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> Option<GovSetupOutcome> {
        ui.label(RichText::new("Set up CUI (gov) mode").strong().size(16.0));
        ui.label("Lockdown routes every turn through the accredited AskSage gov gateway and hides commercial providers. You just need your AskSage API key.");
        ui.label(RichText::new("How to get your AskSage API token").strong());
        for (i, s) in ASKSAGE_TOKEN_STEPS.iter().enumerate() {
            ui.label(format!("{}. {s}", i + 1));
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (label, url) in [
                ("Open AskSage", ASKSAGE_ACCOUNT_URL),
                ("Docs", ASKSAGE_DOCS_URL),
            ] {
                if tooltip(button(ui, label), url).clicked() && ctx.open_external(url).is_err() {
                    ctx.toast(lucid_ui_kit::widgets::ToastOpts::new("Link refused", url));
                }
            }
        });
        let w = ui.available_width().min(420.0);
        ui.label("AskSage API key");
        let before = self.key.clone();
        ui.add_sized([w, 24.0], |ui: &mut Ui| {
            secret_field(ui, &mut self.key, "AskSage API key")
        });
        if self.key != before {
            self.error = false;
        }
        ui.label("Gov (CIV) routing endpoint (prefilled for you)");
        ui.add_sized([w, 24.0], |ui: &mut Ui| {
            text_field(ui, &mut self.base, "Gov (CIV) routing endpoint")
        });
        // The original draws U+2192 arrows here; the kit font has no arrow glyph, so ">" stands in.
        ui.label(format!("This lives in Settings > AskSage gov gateway > \"{LOCKDOWN_LABEL}\". We'll take you there so you know where it is."));
        if self.error {
            ui.colored_label(ui.visuals().error_fg_color, "Paste your AskSage API key to turn on lockdown, or choose \u{201c}I'll add it later\u{201d}.");
        }
        let mut out = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if button(ui, "I'll add it later").clicked() {
                out = Some(GovSetupOutcome::Later(plan_gov_setup("", &self.base)));
            }
            if button(ui, "Save & turn on Lockdown").clicked() {
                let plan = plan_gov_setup(&self.key, &self.base);
                if plan.enable_lockdown {
                    out = Some(GovSetupOutcome::Save(plan));
                } else {
                    self.error = true;
                }
            }
        });
        out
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
