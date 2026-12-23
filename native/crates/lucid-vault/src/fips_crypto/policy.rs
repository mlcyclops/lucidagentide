// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Who requires a FIPS 140 validated module: the slice of `desktop/managed_config.ts` this crate needs
//! (`managedRequireFipsBy`). The rest of that file belongs to `lucid-policy`.
//!
//! The answer is an OR over every source: one can add the requirement, none can take it away. A source that
//! is there but cannot be read or understood counts as requiring it.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::js;

/// A policy file larger than this is not one.
const MAX_POLICY_BYTES: u64 = 4 * 1024 * 1024;
const GPO_KEY: &str = "HKLM\\Software\\Policies\\LucidAgentIDE";

/// `security.crypto.requireFips === true` in one policy document. Only a literal `true` counts.
pub fn requires_fips(policy: &Value) -> bool {
    policy["security"]["crypto"]["requireFips"] == Value::Bool(true)
}

/// The two Group Policy values that can require FIPS. `Err` is a value that is there but cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the two values of the key")]
pub struct RegistryValues {
    /// `CryptoRequireFips` (DWORD).
    pub require_fips: Result<Option<u32>, ()>,
    /// `Json`: a whole policy document.
    pub json: Result<Option<String>, ()>,
}

impl RegistryValues {
    /// No policy key.
    pub fn absent() -> Self {
        RegistryValues {
            require_fips: Ok(None),
            json: Ok(None),
        }
    }
}

/// Does the Group Policy key require FIPS? `CryptoRequireFips` wins over the `Json` document.
pub fn registry_requires_fips(values: &RegistryValues) -> bool {
    match values.require_fips {
        Ok(Some(n)) => n != 0,
        Err(()) => true,
        Ok(None) => match &values.json {
            Ok(Some(text)) if crate::js_trim(text).is_empty() => false,
            Ok(Some(text)) => document_requires_fips(text),
            Ok(None) => false,
            Err(()) => true,
        },
    }
}

fn document_requires_fips(text: &str) -> bool {
    match js::parse_json(text.trim_start_matches('\u{feff}')) {
        Some(doc @ Value::Object(_)) => requires_fips(&doc),
        _ => true,
    }
}

fn file_requires_fips(path: &Path) -> bool {
    match crate::files::read_bounded(path, MAX_POLICY_BYTES) {
        Ok((bytes, _)) => document_requires_fips(&String::from_utf8_lossy(&bytes)),
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    }
}

/// The sources asked before each operation. The files are read every time, so a change applies at once.
#[derive(Debug, Clone)]
pub struct FipsPolicy {
    env_flag: Option<OsString>,
    machine_file: Option<PathBuf>,
    env_file: Option<PathBuf>,
    registry: bool,
}

impl FipsPolicy {
    /// This machine: `LUCID_FIPS_REQUIRED` and `LUCID_MANAGED_CONFIG` as they are now, the machine policy
    /// file and, on Windows, the Group Policy key.
    pub fn current() -> FipsPolicy {
        FipsPolicy {
            registry: cfg!(windows),
            ..FipsPolicy::new(
                std::env::var_os("LUCID_FIPS_REQUIRED"),
                Some(machine_policy_path()),
                std::env::var_os("LUCID_MANAGED_CONFIG")
                    .filter(|p| !p.is_empty())
                    .map(PathBuf::from),
            )
        }
    }

    /// Named sources and no registry: for tests, which must not depend on the machine they run on.
    pub fn new(
        env_flag: Option<OsString>,
        machine_file: Option<PathBuf>,
        env_file: Option<PathBuf>,
    ) -> FipsPolicy {
        FipsPolicy {
            env_flag,
            machine_file,
            env_file,
            registry: false,
        }
    }

    /// Every source that requires FIPS right now, in words.
    pub fn required_by(&self) -> Vec<String> {
        let mut by = Vec::new();
        if self.env_flag.as_ref().is_some_and(|v| {
            let v = v.to_string_lossy().trim().to_ascii_lowercase();
            !matches!(v.as_str(), "" | "0" | "false" | "no" | "off")
        }) {
            by.push("LUCID_FIPS_REQUIRED".to_owned());
        }
        if self.registry && registry_requires_fips(&registry_values()) {
            by.push(format!("GPO {GPO_KEY}\\CryptoRequireFips"));
        }
        if self.machine_file.as_deref().is_some_and(file_requires_fips) {
            by.push("the machine policy file security.crypto.requireFips".to_owned());
        }
        if self.env_file.as_deref().is_some_and(file_requires_fips) {
            by.push("the LUCID_MANAGED_CONFIG policy file security.crypto.requireFips".to_owned());
        }
        by
    }
}

/// The policy file only an administrator can write.
fn machine_policy_path() -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("ProgramData")
            .filter(|d| !d.is_empty())
            .map_or_else(|| PathBuf::from("C:\\ProgramData"), PathBuf::from)
            .join("LucidAgentIDE")
            .join("managed-config.json")
    } else if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/LucidAgentIDE/managed-config.json")
    } else {
        PathBuf::from("/etc/lucidagentide/managed-config.json")
    }
}

#[cfg(windows)]
fn registry_values() -> RegistryValues {
    const KEY: &str = "Software\\Policies\\LucidAgentIDE";
    RegistryValues {
        require_fips: super::cng::registry_dword(KEY, "CryptoRequireFips"),
        json: super::cng::registry_text(KEY, "Json"),
    }
}

#[cfg(not(windows))]
fn registry_values() -> RegistryValues {
    RegistryValues::absent()
}
