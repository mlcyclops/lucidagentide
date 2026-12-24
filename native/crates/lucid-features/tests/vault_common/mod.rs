// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the tests of the vault's modules share: a vault over a fake key store, and an engine environment.
//! Fake secrets, temporary files.

#![allow(
    dead_code,
    unreachable_pub,
    unused_imports,
    clippy::allow_attributes,
    clippy::unwrap_used,
    clippy::missing_panics_doc,
    reason = "each test file uses a part of it"
)]

#[path = "../../../lucid-vault/tests/common/mod.rs"]
pub mod common;

use std::sync::{Arc, Mutex};

pub use common::{FileStore, Scratch, bun, output};
use lucid_features::vault_env::{EnvSettings, VaultEnv};
use lucid_vault::engine_vault::{EngineVault, VaultKind, VaultSource};
use lucid_vault::fips_crypto::FipsCrypto;
use lucid_vault::meetings_hub::{
    HubRequest, HubResponse, HubTransport, HubTransportError, MeetingHub,
};
use lucid_vault::secret_fallback::HostEnv;
use lucid_vault::vault_store::{VaultPut, VaultStore};

struct NoHub;

impl HubTransport for NoHub {
    fn send(&self, _: &HubRequest) -> Result<HubResponse, HubTransportError> {
        Err(HubTransportError)
    }
}

/// One engine: its vault, its environment and its settings, all in one scratch folder.
pub struct Engine {
    pub scratch: Scratch,
    pub store: Arc<VaultStore>,
    pub hub: Arc<MeetingHub>,
    pub env: Arc<VaultEnv>,
    pub settings: Arc<Mutex<EnvSettings>>,
    pub host: HostEnv,
}

impl Engine {
    pub fn new() -> Engine {
        Engine::started_with(&[], "")
    }

    /// An engine whose process was started with these variables and this Meeting Hub bearer.
    pub fn started_with(vars: &[(&str, &str)], bearer: &str) -> Engine {
        Engine::with_crypto(vars, bearer, common::crypto())
    }

    pub fn with_crypto(vars: &[(&str, &str)], bearer: &str, crypto: Arc<FipsCrypto>) -> Engine {
        let scratch = Scratch::new("vaultenv");
        let host = HostEnv {
            env: vars
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            home: scratch.0.to_str().unwrap().to_owned(),
            ..HostEnv::current()
        };
        let keys = FileStore::new(&scratch.0.join("master.bin"));
        let vault = EngineVault::with_store(&scratch.vault(), crypto, Some(Box::new(keys)));
        let store = Arc::new(VaultStore::new(vault));
        let hub = Arc::new(MeetingHub::new(Arc::new(NoHub), host.clone(), bearer));
        let settings = Arc::new(Mutex::new(EnvSettings::default()));
        let read = Arc::clone(&settings);
        let env = VaultEnv::new(
            Arc::clone(&store),
            Arc::clone(&hub),
            host.clone(),
            scratch.0.join("models.yml"),
            move || read.lock().unwrap().clone(),
        );
        Engine {
            scratch,
            store,
            hub,
            env: Arc::new(env),
            settings,
            host,
        }
    }

    pub fn put(&self, reference: &str, value: &str) {
        let put = VaultPut::new(reference, value, VaultKind::Apikey, VaultSource::Typed);
        self.store.put(&put).expect("stored");
    }

    pub fn get(&self, reference: &str) -> Option<String> {
        Some(self.store.get(reference)?.expose().to_owned())
    }
}
