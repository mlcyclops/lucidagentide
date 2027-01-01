// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Settings as a part of the engine holds them, and why one was not saved.

use std::fmt;

use crate::change::{Object, diff};
use crate::vault_names::{TakenOut, VaultError, has_plain, take_out, with_plain, without_names};
use crate::{FileError, json};

/// The settings with their secrets filled in (`keys`, `accounts.*[].key`, `mcpServers[].token`,
/// `collabTurnCredential`), and what they were loaded from. A save sends or writes the difference between the two.
#[derive(Clone)]
pub struct Settings {
    /// The settings, to read and to change.
    pub values: Object,
    loaded: Option<Loaded>,
}

#[derive(Clone)]
struct Loaded {
    /// As in the file.
    file: Object,
    /// With the secrets.
    shown: Object,
}

/// Without the values, which include secrets.
impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("keys", &self.values.keys().collect::<Vec<_>>())
            .field("loaded", &self.loaded.is_some())
            .finish()
    }
}

impl Settings {
    /// Settings that were not loaded. There is nothing to compare them with, so saving them is an error.
    pub fn unloaded(values: Object) -> Self {
        Self {
            values,
            loaded: None,
        }
    }

    pub(crate) fn loaded(file: Object, shown: Object) -> Self {
        Self {
            values: shown.clone(),
            loaded: Some(Loaded { file, shown }),
        }
    }

    /// Whether the file they were loaded from holds a secret itself.
    pub(crate) fn holds_plain(&self) -> bool {
        self.loaded.as_ref().is_some_and(|l| has_plain(&l.file))
    }

    /// What was loaded, and the settings with their secrets taken out. This uses them up: whoever saves again loads
    /// again, so that the difference is taken from what is in the file.
    pub(crate) fn take_out(self) -> Result<(Object, TakenOut), SaveError> {
        let loaded = self.loaded.ok_or(SaveError::NotLoaded)?;
        let taken = take_out(&self.values, &loaded.file, &loaded.shown)
            .map_err(|_| SaveError::EntryWithoutId)?;
        Ok((loaded.file, taken))
    }

    /// Whether a save of these settings would store or take away a secret.
    pub(crate) fn changes_a_secret(&self) -> bool {
        self.loaded.as_ref().is_some_and(|l| {
            take_out(&self.values, &l.file, &l.shown)
                .is_ok_and(|t| !t.entries.is_empty() || !t.keys.is_empty())
        })
    }

    /// [`Self::take_out`] for a file that keeps the secrets itself.
    pub(crate) fn keep_in(self) -> Result<(Object, Object), SaveError> {
        let values = self.values.clone();
        let (loaded, taken) = self.take_out()?;
        Ok((loaded, with_plain(&values, &taken)))
    }

    /// Sets back what differs between `before` and `after`, where these settings still hold the value of `after`.
    pub(crate) fn undo(&mut self, before: &Object, after: &Object) {
        let here = without_names(&self.values);
        for change in diff(&without_names(after), &without_names(before)) {
            let still = crate::change::Change {
                to: change.from.clone(),
                ..change.clone()
            };
            if still.is_in(&here) {
                change.apply(&mut self.values);
            }
        }
    }

    /// Whether both hold the same settings.
    pub fn same_as(&self, other: &Self) -> bool {
        json::same(&self.values.clone().into(), &other.values.clone().into())
    }
}

/// A save that did not even start. Nothing was changed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SaveError {
    /// The object was not loaded.
    #[error("these settings were not loaded, so there is nothing to compare them with")]
    NotLoaded,
    /// The process only reads settings.
    #[error("this process only reads the settings")]
    ReadOnly,
    /// The settings file cannot be read or written.
    #[error("the settings file: {0}")]
    File(#[from] FileError),
    /// A secret changed and there is no usable vault.
    #[error("the vault cannot store the secret: {0}")]
    Vault(#[from] VaultError),
    /// An entry with a new secret has no id to name the secret by.
    #[error("an account or MCP server with a new secret has no id")]
    EntryWithoutId,
    /// The file still holds a secret of this setting itself; the owner moves it into the vault first.
    #[error("the settings file still holds a secret of `{0}`; it has to move into the vault first")]
    PlainSecret(String),
    /// More than one message can carry.
    #[error("the change is too large")]
    TooLarge,
}
