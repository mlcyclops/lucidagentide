// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Profile settings (`/api/settings`): identity, attribution and the cosmetic onboarding state.

use serde::{Deserialize, Serialize};

use crate::{ApiError, Client};

/// The onboarding role. Unknown values from a newer engine read as [`UserRole::Unknown`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum UserRole {
    /// Developer (the default surfacing).
    Developer,
    /// Security.
    Security,
    /// Manager.
    Manager,
    /// Executive.
    Executive,
    /// The immersive-stage role.
    LucidAgent,
    /// A role this client does not know. Sent back as `unknown`, which the engine refuses; never a panic.
    #[serde(other, rename = "\0unknown")]
    Unknown,
}

/// Where the attribution identity comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum AttributionSource {
    /// The user's email.
    Email,
    /// The workstation hostname.
    Workstation,
    /// A source this client does not know.
    #[serde(other)]
    Unknown,
}

/// The effective code-activity attribution identity, with the managed-policy view (`settings_store.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the engine's Attribution wire shape field for field"
)]
pub struct Attribution {
    /// The identity in effect.
    pub identity: String,
    /// Where it comes from.
    pub source: AttributionSource,
    /// The stored email.
    pub email: String,
    /// The hostname.
    pub workstation: String,
    /// The user satisfied the policy.
    pub decided: bool,
    /// An organization manages the policy.
    pub managed: bool,
    /// The organization's name.
    pub org_name: String,
    /// An email is required.
    pub require_email: bool,
    /// Skipping the email is allowed.
    pub allow_skip: bool,
    /// Allowed email domains.
    pub allowed_domains: Vec<String>,
}

/// `GET /api/settings`'s `data` (`ProfileSettings`). Optional fields default when an older engine omits them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ProfileSettings {
    /// Display name.
    pub username: String,
    /// Email, or empty.
    pub email: String,
    /// Effective attribution.
    pub attribution: Option<Attribution>,
    /// The chosen role, `None` until asked.
    pub role: Option<UserRole>,
    /// The first-run tour was seen.
    #[serde(default)]
    pub tour_seen: bool,
    /// The Government/CUI answer, `None` until asked.
    pub govcon_cui: Option<bool>,
    /// The theme id, empty when never chosen.
    #[serde(default)]
    pub theme: String,
    /// The version whose What's new notes were seen.
    pub whats_new_seen: Option<String>,
}

/// One `POST /api/settings`. Only the fields set are sent; the engine applies each on its own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SettingsUpdate {
    /// Display name (`saveUsername`, `saveProfile`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Email (`saveProfile`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// Skip the email prompt (`skipEmail`): workstation attribution, when policy allows.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skip: bool,
    /// Role (`saveRole`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<UserRole>,
    /// First-run tour seen (`setTourSeen`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tour_seen: Option<bool>,
    /// What's new version seen (`setWhatsNewSeen`); the engine refuses a non-semver value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub whats_new_seen: Option<String>,
    /// Government/CUI answer (`setGovconCui`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub govcon_cui: Option<bool>,
    /// Theme id (`setTheme`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
}

impl SettingsUpdate {
    /// An update that changes nothing; set the fields you mean to send.
    pub fn new() -> Self {
        Self::default()
    }
}

impl Client {
    /// The profile settings (`getSettings`).
    ///
    /// # Errors
    ///
    /// As [`Client::get_data`].
    pub async fn settings(&self) -> Result<Option<ProfileSettings>, ApiError> {
        self.get_data("/api/settings").await
    }

    /// Apply `update` and get the settings back (`saveUsername`, `saveProfile`, `skipEmail`, `saveRole`,
    /// `setTourSeen`, `setWhatsNewSeen`, `setGovconCui`, `setTheme`).
    ///
    /// A policy refusal (corporate email required) still answers with the unchanged settings, as `post` does in
    /// `bridge.ts`; the refusal text is not surfaced.
    ///
    /// # Errors
    ///
    /// As [`Client::post_data`].
    pub async fn update_settings(
        &self,
        update: &SettingsUpdate,
    ) -> Result<Option<ProfileSettings>, ApiError> {
        self.post_data("/api/settings", update).await
    }
}
