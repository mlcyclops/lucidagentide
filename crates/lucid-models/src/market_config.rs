// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarketMode {
    Firebase,
    Stub,
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MarketBootConfig {
    pub mode: Option<MarketMode>,
    pub functions_base_url: Option<String>,
    pub sign_in_url: Option<String>,
    pub firebase_api_key: Option<String>,
}

/// `env` is the process environment map (absent key == undefined).
pub fn market_boot_config(env: &HashMap<String, String>) -> MarketBootConfig {
    todo!()
}
