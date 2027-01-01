// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/managed`: the organization's policy as the window shows it.

use lucid_base::mcp_catalog::McpCatalogEntry;
use lucid_policy::managed_config::{
    ManagedConfig, Policy, managed_asksage_only, managed_locks, managed_mcp_catalog,
    managed_mcp_listed,
};
use serde_json::{Value, json};

use super::{Asked, Routed, SettingsGroup, done};

/// The value at `path` of the policy as JSON; `None` when it is absent.
pub(super) fn at(policy: Option<&ManagedConfig>, path: &[&str]) -> Option<Value> {
    Some(policy?.get(path)?.into())
}

#[expect(clippy::unnecessary_wraps, reason = "it is a `Route`")]
pub(super) fn managed(group: &SettingsGroup, _asked: &Asked<'_>) -> Routed {
    let loaded = group.policy();
    let config = loaded.policy.config();
    let locks = managed_locks(config);
    let catalog: Vec<Value> = managed_mcp_catalog(config)
        .iter()
        .map(McpCatalogEntry::to_json)
        .collect();
    let mut data = json!({
        "managed": config.is_some(),
        "orgName": config.and_then(ManagedConfig::org_name).unwrap_or_default(),
        "attribution": at(config, &["attribution"]),
        "asksageOnly": managed_asksage_only(config),
        "locks": {
            "exec": locks.exec,
            "egress": locks.egress,
            "loop": locks.r#loop,
            "models": locks.models,
            "collab": locks.collab,
        },
        "mcpCatalog": catalog,
        "mcpListed": managed_mcp_listed(config),
        "damaged": null,
    });
    if let Policy::Unusable { source, reason } = &loaded.policy {
        data["damaged"] = json!(source);
        data["reason"] = json!(reason);
    }
    data["ignoredVariablePath"] = json!(loaded.ignored_variable);
    Ok(done(data))
}
