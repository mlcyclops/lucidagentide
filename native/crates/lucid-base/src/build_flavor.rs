// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The two build flavors and the composer's UI modes (port of `desktop/build_flavor.ts`).
//!
//! Anything unrecognized is the STANDARD build: a typo can never silently unlock Creator surfaces.

use std::collections::HashMap;

use serde_json::Value;

use crate::build_capabilities::BuildCapability;
use crate::jsnode::js_trim;

/// Closed set. A third flavor is a deliberate contract change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum BuildFlavor {
    /// The standard build, TS `"agent"`.
    Agent,
    /// The Creator build, TS `"creator"`.
    Creator,
}

impl BuildFlavor {
    /// The wire spelling used by the TS original.
    pub fn as_str(self) -> &'static str {
        match self {
            BuildFlavor::Agent => "agent",
            BuildFlavor::Creator => "creator",
        }
    }
}

/// Every flavor, TS `BUILD_FLAVORS`.
pub const BUILD_FLAVORS: [BuildFlavor; 2] = [BuildFlavor::Agent, BuildFlavor::Creator];

/// The composer's execution mode. `Creator` exists only in a Creator build; its security posture is
/// identical to `Agent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum UiMode {
    /// Full agent mode, TS `"agent"`.
    Agent,
    /// Creator mode (Creator build only), TS `"creator"`.
    Creator,
    /// Ask before acting, TS `"ask"`.
    Ask,
    /// Plan only, TS `"plan"`.
    Plan,
}

impl UiMode {
    /// The wire spelling used by the TS original.
    pub fn as_str(self) -> &'static str {
        match self {
            UiMode::Agent => "agent",
            UiMode::Creator => "creator",
            UiMode::Ask => "ask",
            UiMode::Plan => "plan",
        }
    }
}

/// Every UI mode, TS `UI_MODES`.
pub const UI_MODES: [UiMode; 4] = [UiMode::Agent, UiMode::Creator, UiMode::Ask, UiMode::Plan];

/// Which Creator surfaces this build carries. Absent, not disabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the TS BuildFeatures record of independent boolean flags"
)]
pub struct BuildFeatures {
    /// Creator composer mode is available.
    pub creator_mode: bool,
    /// The integration registry is available.
    pub integration_registry: bool,
    /// Local monitoring is available.
    pub local_monitoring: bool,
    /// The CPU/GPU odometer is available.
    pub cpu_gpu_odometer: bool,
    /// The Creator library is available.
    pub creator_library: bool,
}

/// Static identity of one build flavor, TS `BuildFlavorInfo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildFlavorInfo {
    /// Which flavor this describes.
    pub flavor: BuildFlavor,
    /// True for the Creator build.
    pub creator_build: bool,
    /// electron-builder appId. Drives userData, the single-instance lock, and the NSIS install GUID.
    pub app_id: &'static str,
    /// Product name used by electron-builder.
    pub product_name: &'static str,
    /// Name shown to the user.
    pub display_name: &'static str,
    /// Installer/artifact filename stem.
    pub artifact_stem: &'static str,
    /// Native control-plane port. Two flavors never share one.
    pub default_port: u16,
    /// Default browser relay port.
    pub default_relay_port: u16,
    /// Default local Whisper port.
    pub default_whisper_port: u16,
    /// Deep-link scheme. Creator must NOT claim `lucid`.
    pub auth_protocol: &'static str,
    /// Which Creator surfaces this build carries.
    pub features: BuildFeatures,
}

const AGENT_FEATURES: BuildFeatures = BuildFeatures {
    creator_mode: false,
    integration_registry: false,
    local_monitoring: false,
    cpu_gpu_odometer: false,
    creator_library: false,
};

const CREATOR_FEATURES: BuildFeatures = BuildFeatures {
    creator_mode: true,
    integration_registry: true,
    local_monitoring: true,
    cpu_gpu_odometer: true,
    creator_library: true,
};

/// `static`, not `const`: [`flavor_info`] hands out references to these exact items.
pub static AGENT_FLAVOR: BuildFlavorInfo = BuildFlavorInfo {
    flavor: BuildFlavor::Agent,
    creator_build: false,
    app_id: "com.lucidagentide.desktop",
    product_name: "LucidAgentIDE",
    display_name: "Lucid Agent",
    artifact_stem: "LucidAgent",
    default_port: 5319,
    default_relay_port: 8790,
    default_whisper_port: 9111,
    auth_protocol: "lucid",
    features: AGENT_FEATURES,
};

/// The Creator build's identity.
pub static CREATOR_FLAVOR: BuildFlavorInfo = BuildFlavorInfo {
    flavor: BuildFlavor::Creator,
    creator_build: true,
    app_id: "com.lucidcreator.desktop",
    product_name: "LucidCreator",
    display_name: "Lucid Creator",
    artifact_stem: "LucidCreator",
    default_port: 5320,
    default_relay_port: 8791,
    default_whisper_port: 9112,
    auth_protocol: "lucid-creator",
    features: CREATOR_FEATURES,
};

/// JS `typeof raw === "string" ? raw.trim().toLowerCase() : ""`.
fn trimmed_lower(raw: &Value) -> String {
    raw.as_str()
        .map_or_else(String::new, |s| js_trim(s).to_lowercase())
}

/// Anything unrecognized is the standard build.
pub fn normalize_build_flavor(raw: &Value) -> BuildFlavor {
    if trimmed_lower(raw) == "creator" {
        BuildFlavor::Creator
    } else {
        BuildFlavor::Agent
    }
}

/// The static identity of a flavor, TS `flavorInfo`.
pub fn flavor_info(flavor: BuildFlavor) -> &'static BuildFlavorInfo {
    match flavor {
        BuildFlavor::Creator => &CREATOR_FLAVOR,
        BuildFlavor::Agent => &AGENT_FLAVOR,
    }
}

/// Resolution order (P-PORTGUARD.4, ADR-0458): the packaged package.json's `lucidBuildFlavor` first,
/// then the env var, then the standard build. A non-string package flavor is ignored.
#[expect(
    clippy::implicit_hasher,
    reason = "tests call this with None, so a generic hasher could not be inferred"
)]
pub fn resolve_build_flavor(
    env: Option<&HashMap<String, String>>,
    package_flavor: Option<&Value>,
) -> BuildFlavor {
    if let Some(p) = package_flavor
        .and_then(Value::as_str)
        .map(js_trim)
        .filter(|p| !p.is_empty())
    {
        return normalize_build_flavor(&Value::from(p));
    }
    if let Some(e) = env
        .and_then(|e| e.get("LUCID_BUILD_FLAVOR"))
        .map(|s| js_trim(s))
        .filter(|e| !e.is_empty())
    {
        return normalize_build_flavor(&Value::from(e));
    }
    BuildFlavor::Agent
}

/// Normalize a wire value. `creator` is accepted ONLY in a Creator build; anywhere else it folds to `agent`.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "signature mirrors the TS normalizeUiMode(raw, creatorBuild: boolean)"
)]
pub fn normalize_ui_mode(raw: &Value, creator_build: bool) -> UiMode {
    match trimmed_lower(raw).as_str() {
        "plan" => UiMode::Plan,
        "ask" => UiMode::Ask,
        "creator" if creator_build => UiMode::Creator,
        _ => UiMode::Agent,
    }
}

/// The omp session mode, TS `"default" | "plan"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum OmpMode {
    /// omp's default mode, TS `"default"`.
    Default,
    /// omp plan mode, TS `"plan"`.
    Plan,
}

impl OmpMode {
    /// The wire spelling used by the TS original.
    pub fn as_str(self) -> &'static str {
        match self {
            OmpMode::Default => "default",
            OmpMode::Plan => "plan",
        }
    }
}

/// The permission posture, TS `"auto" | "ask"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirrored from the TS union"
)]
pub enum PermissionMode {
    /// Tools run without asking, TS `"auto"`.
    Auto,
    /// Every tool call asks first, TS `"ask"`.
    Ask,
}

impl PermissionMode {
    /// The wire spelling used by the TS original.
    pub fn as_str(self) -> &'static str {
        match self {
            PermissionMode::Auto => "auto",
            PermissionMode::Ask => "ask",
        }
    }
}

/// The omp session mode and permission posture a UI mode maps to. Creator is identical to Agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiModePosture {
    /// The omp session mode.
    pub omp_mode: OmpMode,
    /// The permission posture.
    pub permission_mode: PermissionMode,
}

/// The omp mode and permission posture for a UI mode, TS `uiModePosture`.
pub fn ui_mode_posture(mode: UiMode) -> UiModePosture {
    match mode {
        UiMode::Plan => UiModePosture {
            omp_mode: OmpMode::Plan,
            permission_mode: PermissionMode::Auto,
        },
        UiMode::Ask => UiModePosture {
            omp_mode: OmpMode::Default,
            permission_mode: PermissionMode::Ask,
        },
        UiMode::Agent | UiMode::Creator => UiModePosture {
            omp_mode: OmpMode::Default,
            permission_mode: PermissionMode::Auto,
        },
    }
}

/// What `GET /api/build-info` returns. Local diagnostics only: it NEVER carries a credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildInfoView {
    /// This build's flavor.
    pub flavor: BuildFlavor,
    /// True for the Creator build.
    pub creator_build: bool,
    /// electron-builder appId.
    pub app_id: String,
    /// Product name used by electron-builder.
    pub product_name: String,
    /// Name shown to the user.
    pub display_name: String,
    /// App version.
    pub version: String,
    /// The flavor's default control-plane port.
    pub default_port: u16,
    /// The port this instance actually listens on.
    pub port: u16,
    /// Deep-link scheme.
    pub auth_protocol: String,
    /// Root of the app's data folder.
    pub data_root: String,
    /// The real crash dump folder ("" when unknown).
    pub crash_dump_dir: String,
    /// The settings file path.
    pub settings_file: String,
    /// The personal data folder.
    pub personal_dir: String,
    /// Which vault this build uses (always its own flavor).
    pub vault_scope: BuildFlavor,
    /// Which Creator surfaces this build carries.
    pub features: BuildFeatures,
    /// The engine's `process.platform`.
    pub platform: String,
    /// The port this instance was moved OFF at launch because it was busy.
    pub port_rolled_from: Option<u16>,
    /// What held the original port ("" when unknown).
    pub port_roll_holder: String,
    /// The build-time capability list.
    pub capabilities: Vec<BuildCapability>,
}

/// The per-process facts [`build_info_view`] merges in, TS `BuildRuntimeInfo`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BuildRuntimeInfo {
    /// App version.
    pub version: String,
    /// The port this instance listens on.
    pub port: u16,
    /// Root of the app's data folder.
    pub data_root: String,
    /// The crash dump folder, None when unknown.
    pub crash_dump_dir: Option<String>,
    /// The settings file path.
    pub settings_file: String,
    /// The personal data folder.
    pub personal_dir: String,
    /// The engine's `process.platform`.
    pub platform: String,
    /// The port this instance was moved off at launch, if any.
    pub port_rolled_from: Option<u16>,
    /// What held the original port, if known.
    pub port_roll_holder: Option<String>,
    /// The build-time capability list, if known.
    pub capabilities: Option<Vec<BuildCapability>>,
}

/// TS `buildInfoView`: the `GET /api/build-info` payload for a flavor and runtime.
pub fn build_info_view(info: &BuildFlavorInfo, runtime: &BuildRuntimeInfo) -> BuildInfoView {
    BuildInfoView {
        flavor: info.flavor,
        creator_build: info.creator_build,
        app_id: info.app_id.to_string(),
        product_name: info.product_name.to_string(),
        display_name: info.display_name.to_string(),
        version: runtime.version.clone(),
        default_port: info.default_port,
        port: runtime.port,
        auth_protocol: info.auth_protocol.to_string(),
        data_root: runtime.data_root.clone(),
        crash_dump_dir: runtime.crash_dump_dir.clone().unwrap_or_default(),
        settings_file: runtime.settings_file.clone(),
        personal_dir: runtime.personal_dir.clone(),
        vault_scope: info.flavor,
        features: info.features,
        platform: runtime.platform.clone(),
        port_rolled_from: runtime.port_rolled_from,
        port_roll_holder: runtime.port_roll_holder.clone().unwrap_or_default(),
        capabilities: runtime.capabilities.clone().unwrap_or_default(),
    }
}
