// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `GET /api/usage/limits`: the status-bar meter of `desktop/usage_meter.ts` as JSON. The parsing and the view are
//! `lucid_models::usage_meter`.

use lucid_models::usage_meter::{UsageMeterView, UsageProviderView, UsageWindowView};
use serde_json::{Value, json};

fn window(w: &UsageWindowView) -> Value {
    json!({
        "id": w.id,
        "label": w.label,
        "percent": w.percent,
        "resetsAt": w.resets_at,
        "expired": w.expired,
        "level": w.level.as_str(),
        "limit": w.limit,
        "remaining": w.remaining,
    })
}

fn provider(p: &UsageProviderView) -> Value {
    json!({
        "key": p.key,
        "provider": p.provider,
        "name": p.name,
        "auth": p.auth.as_str(),
        "model": p.model,
        "observedAt": p.observed_at,
        "ageMs": p.age_ms,
        "stale": p.stale,
        "level": p.level.as_str(),
        "peak": p.peak.as_ref().map(window),
        "windows": p.windows.iter().map(window).collect::<Vec<_>>(),
    })
}

pub(crate) fn view(view: &UsageMeterView) -> Value {
    json!({
        "providers": view.providers.iter().map(provider).collect::<Vec<_>>(),
        "level": view.level.as_str(),
    })
}
