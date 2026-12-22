// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use crate::js;
use std::collections::HashMap;

const DEFAULT_FUNCTIONS_URL: &str = "https://us-central1-lucid-agent.cloudfunctions.net";
const DEFAULT_SIGNIN_URL: &str = "https://lucid-agent.web.app/signin";
const DEFAULT_FIREBASE_API_KEY: &str = "AIzaSyC0YWHhH0BXGQawz7kZxLqUdBbfvGwubYE";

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
    let get = |k: &str| env.get(k).map(String::as_str).filter(|v| !v.is_empty());
    let mode = js::trim(env.get("LUCID_MARKET_MODE").map_or("", String::as_str)).to_lowercase();
    match mode.as_str() {
        "off" => {
            return MarketBootConfig {
                mode: Some(MarketMode::Off),
                ..Default::default()
            };
        }
        "stub" => {
            return MarketBootConfig {
                mode: Some(MarketMode::Stub),
                ..Default::default()
            };
        }
        _ => {}
    }
    MarketBootConfig {
        mode: Some(MarketMode::Firebase),
        functions_base_url: Some(
            get("LUCID_MARKET_FUNCTIONS_URL")
                .unwrap_or(DEFAULT_FUNCTIONS_URL)
                .trim_end_matches('/')
                .to_string(),
        ),
        sign_in_url: Some(
            get("LUCID_MARKET_SIGNIN_URL")
                .unwrap_or(DEFAULT_SIGNIN_URL)
                .to_string(),
        ),
        firebase_api_key: Some(
            get("LUCID_FIREBASE_API_KEY")
                .unwrap_or(DEFAULT_FIREBASE_API_KEY)
                .to_string(),
        ),
    }
}
