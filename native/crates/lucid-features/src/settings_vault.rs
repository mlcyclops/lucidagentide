// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The settings file and the vault together: the owner of `lucid-gui.json` keeps its secrets in the engine's
//! vault, and the vault destinations keep their list in the settings.

use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;

use lucid_settings::owner::Owner;
use lucid_settings::vault_names::{Secret, Vault, VaultError};
use lucid_vault::engine_vault::{VaultDelta, VaultSource};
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

impl Vault for SettingsVault {
    fn read(&self) -> Result<BTreeMap<String, Secret>, VaultError> {
        let read = self.0.vault().read();
        if let Some(why) = read.problem {
            return Err(VaultError(why));
        }
        let all = read.entries.iter();
        Ok(all
            .map(|(name, e)| (name.clone(), Secret::new(e.value.expose())))
            .collect())
    }

    fn write(&self, changes: &[(String, Option<Secret>)]) -> Result<(), VaultError> {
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
        let written = self.0.vault().update(delta);
        let written = written.map_err(|e| VaultError(e.to_string()))?;
        if let Some(kept) = written.set_aside {
            crate::note(format_args!(
                "[vault] a vault that did not open is kept as {}",
                kept.display()
            ));
        }
        Ok(())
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
