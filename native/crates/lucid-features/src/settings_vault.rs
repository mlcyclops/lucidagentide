// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The settings file and the vault together: the owner of `lucid-gui.json` keeps its secrets in the engine's
//! vault, and the vault destinations keep their list in the settings.

use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;

use lucid_settings::owner::Owner;
use lucid_settings::vault_names::{Secret, Vault, VaultChange, VaultError};
use lucid_vault::engine_vault::{VaultDelta, VaultEntries, VaultSource, VaultState};
use lucid_vault::vault_store::VaultStore;
use serde_json::Value;

use crate::vault_destinations::DestinationSettings;

const DESTINATIONS: &str = "vaultDestinations";

/// The engine's vault as the settings use it.
#[derive(Debug, Clone)]
pub struct SettingsVault(Arc<VaultStore>);

impl SettingsVault {
    /// The vault of `store`, which other parts of the engine use too.
    pub fn new(store: Arc<VaultStore>) -> SettingsVault {
        SettingsVault(store)
    }
}

/// The secrets of the vault's entries by name.
fn secrets(entries: &VaultEntries) -> BTreeMap<String, Secret> {
    let all = entries.iter();
    all.map(|(name, e)| (name.clone(), Secret::new(e.value.expose())))
        .collect()
}

/// `changes` as the vault takes them.
fn delta(changes: &[(String, Option<Secret>)]) -> VaultDelta {
    let mut delta = VaultDelta {
        source: Some(VaultSource::Typed),
        ..VaultDelta::default()
    };
    for (name, secret) in changes {
        match secret {
            Some(s) => {
                delta.set.insert(name.clone(), s.expose().into());
            }
            None => delta.del.push(name.clone()),
        }
    }
    delta
}

impl Vault for SettingsVault {
    fn read(&self) -> Result<BTreeMap<String, Secret>, VaultError> {
        let read = self.0.vault().read();
        if let Some(why) = read.problem {
            return Err(VaultError(why));
        }
        Ok(secrets(&read.entries))
    }

    fn write(&self, changes: &[(String, Option<Secret>)]) -> Result<(), VaultError> {
        let written = self.0.vault().update(delta(changes));
        let written = written.map_err(|e| VaultError(e.to_string()))?;
        if let Some(kept) = written.set_aside {
            crate::note(format_args!(
                "[vault] a vault that did not open is kept as {}",
                kept.display()
            ));
        }
        Ok(())
    }

    fn update(&self, change: &mut VaultChange<'_>) -> Result<(), VaultError> {
        let written = self
            .0
            .vault()
            .mutate_readable(|entries| delta(&change(&secrets(entries))));
        written.map(drop).map_err(|e| VaultError(e.to_string()))
    }

    fn is_there(&self) -> bool {
        self.0.vault().status().state != VaultState::Unavailable
    }

    fn opens(&self) -> bool {
        self.0.vault().status().state == VaultState::Ok
    }
}

impl DestinationSettings for Owner {
    fn load(&self) -> io::Result<Vec<Value>> {
        let settings = Owner::load(self).map_err(io::Error::other)?;
        Ok(match settings.values.get(DESTINATIONS) {
            Some(Value::Array(all)) => all.clone(),
            _ => Vec::new(),
        })
    }

    fn update(&self, change: &mut dyn FnMut(&mut Vec<Value>)) -> io::Result<()> {
        Owner::update(self, |settings| {
            let mut all = match settings.values.get(DESTINATIONS) {
                Some(Value::Array(all)) => all.clone(),
                _ => Vec::new(),
            };
            change(&mut all);
            if all.is_empty() {
                settings.values.shift_remove(DESTINATIONS);
            } else {
                settings.values.insert(DESTINATIONS.to_owned(), all.into());
            }
        })
        .map_err(io::Error::other)
    }
}
