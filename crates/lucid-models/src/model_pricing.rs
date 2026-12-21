// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Price {
    pub in_per_m: f64,
    pub out_per_m: f64,
}

pub fn list_price(model: &str) -> Price {
    todo!()
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TokenCounts {
    pub input: Option<f64>,
    pub output: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LedgerModel {
    pub model: String,
    pub tokens: Option<TokenCounts>,
    pub cost: Option<TokenCounts>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LedgerTotals {
    pub cache_hit_rate: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LedgerLike {
    pub models: Option<Vec<LedgerModel>>,
    pub totals: Option<LedgerTotals>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriceSource {
    Actual,
    List,
}

pub fn price_for(model: &str, ledger: Option<&LedgerLike>) -> (Price, PriceSource) {
    todo!()
}

pub fn assumed_cache_rate(ledger: Option<&LedgerLike>) -> f64 {
    todo!()
}
