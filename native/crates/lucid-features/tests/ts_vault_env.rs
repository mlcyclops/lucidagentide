// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/vault_env.ts` has no tests of its own; these describe what the port does.

mod vault_common;

use std::process::Command;

use lucid_models::local_providers::{
    LocalAuthKind, LocalModelDef, LocalProviderApi, LocalProviderDef, Zone,
};
use lucid_vault::engine_vault::{VaultKind, VaultSource};
use lucid_vault::meetings_hub::MEETING_HUB_CRED_REF;
use lucid_vault::vault_store::VaultPut;
use vault_common::Engine;

fn provider(id: &str, reference: &str, url: &str) -> LocalProviderDef {
    LocalProviderDef {
        id: id.to_owned(),
        name: id.to_owned(),
        omp_provider: id.to_owned(),
        base_url: url.to_owned(),
        api: LocalProviderApi::OpenaiCompletions,
        auth_kind: LocalAuthKind::Bearer,
        vault_ref: Some(reference.to_owned()),
        header_name: None,
        zone: Zone::Internal,
        enclave: None,
        models: vec![LocalModelDef {
            id: "m".to_owned(),
            name: None,
            context_window: None,
            max_tokens: None,
            reasoning: None,
            vision: None,
            supports_tools: None,
            compat: None,
        }],
        enabled: true,
        created_at: 1.0,
        updated_at: 1.0,
    }
}

#[test]
fn char_vault_env_each_credential_has_its_name_and_the_hub_bearer_none() {
    let e = Engine::new();
    e.put("figma_pat", "figma-FAKE");
    e.put("git_pat_github_com", "ghp-FAKE");
    e.put("cred_apikey_1_a", "target-FAKE");
    e.put("cred_apikey_2_b", "embeddings-FAKE");
    e.put(MEETING_HUB_CRED_REF, "hub-FAKE");
    {
        let mut s = e.settings.lock().unwrap();
        s.creator_vault_refs = vec!["cred_apikey_1_a".into(), "not_there".into()];
        s.embeddings_enabled = true;
        s.embeddings_auth_kind = "bearer".into();
        s.embeddings_vault_ref = Some("cred_apikey_2_b".into());
    }
    let report = e.env.refresh();
    assert_eq!(
        report.names,
        [
            "LUCID_CREATOR_TARGET_CRED_APIKEY_1_A",
            "LUCID_EMBEDDINGS_KEY",
            "LUCID_FIGMA_TOKEN",
            "LUCID_GIT_PAT_GITHUB_COM"
        ]
    );
    assert!(report.meeting_hub);
    assert_eq!(e.hub.token(), "hub-FAKE");
    assert_eq!(
        e.env.get("LUCID_FIGMA_TOKEN").as_deref(),
        Some("figma-FAKE")
    );
    let mut child = Command::new("x");
    e.env.apply_to(&mut child);
    assert!(child.get_envs().all(|(_, v)| v.unwrap() != "hub-FAKE"));
    let shown = format!("{:?} {report:?}", e.env);
    assert!(!shown.contains("-FAKE"), "{shown}");
}

#[test]
fn char_vault_env_the_host_of_a_git_token_goes_out_beside_it() {
    let e = Engine::new();
    let put = |reference: &str, host: Option<&str>, label: &str| {
        let put = VaultPut {
            host,
            label: Some(label),
            ..VaultPut::new(reference, "tok-FAKE", VaultKind::Pat, VaultSource::Typed)
        };
        e.store.put(&put).unwrap();
    };
    put(
        "git_pat_git_acme_dev",
        Some("git.acme.dev:8443"),
        "x (other.host)",
    );
    put("git_pat_github_com", None, "GitHub token (github.com)");
    put("git_pat_gitlab_com", None, "GitLab token (other.example)");
    assert_eq!(
        e.env.refresh().names,
        [
            "LUCID_GIT_HOST_GIT_ACME_DEV",
            "LUCID_GIT_LABEL_HOST_GITHUB_COM",
            "LUCID_GIT_PAT_GITHUB_COM",
            "LUCID_GIT_PAT_GITLAB_COM",
            "LUCID_GIT_PAT_GIT_ACME_DEV"
        ]
    );
    let get = |n: &str| e.env.get(n);
    assert_eq!(
        get("LUCID_GIT_HOST_GIT_ACME_DEV").as_deref(),
        Some("git.acme.dev:8443")
    );
    assert_eq!(
        get("LUCID_GIT_LABEL_HOST_GITHUB_COM").as_deref(),
        Some("github.com")
    );
    assert_eq!(
        e.env.redact_names([]),
        "LUCID_GIT_PAT_GITHUB_COM,LUCID_GIT_PAT_GITLAB_COM,LUCID_GIT_PAT_GIT_ACME_DEV"
    );
    // Both go together.
    e.store.delete("git_pat_git_acme_dev").unwrap();
    e.env.refresh();
    assert_eq!(get("LUCID_GIT_HOST_GIT_ACME_DEV"), None);
}

#[test]
fn char_vault_env_a_deleted_credential_goes_and_one_of_the_start_stays() {
    let e = Engine::started_with(&[("LUCID_FIGMA_TOKEN", "start"), ("KEPT", "k")], "");
    assert_eq!(e.env.get("LUCID_FIGMA_TOKEN").as_deref(), Some("start"));
    e.env.refresh();
    assert_eq!(e.env.get("LUCID_FIGMA_TOKEN").as_deref(), Some("start"));
    e.put("figma_pat", "vault");
    e.env.refresh();
    assert_eq!(e.env.get("LUCID_FIGMA_TOKEN").as_deref(), Some("vault"));
    e.store.delete("figma_pat").unwrap();
    e.env.refresh();
    assert_eq!(e.env.get("LUCID_FIGMA_TOKEN"), None);
    let mut child = Command::new("x");
    e.env.apply_to(&mut child);
    let envs: Vec<_> = child.get_envs().collect();
    assert_eq!(envs, [("LUCID_FIGMA_TOKEN".as_ref(), None)]);
    assert_eq!(e.env.get("KEPT").as_deref(), Some("k"));
}

#[test]
fn char_vault_env_an_unreadable_vault_changes_nothing() {
    let e = Engine::new();
    e.put("figma_pat", "vault");
    e.env.refresh();
    std::fs::write(e.scratch.vault().join("secrets.v1.json"), "{}").unwrap();
    let report = e.env.refresh();
    assert!(report.problem.is_some());
    assert_eq!(report.names.len(), 0);
    assert_eq!(e.env.get("LUCID_FIGMA_TOKEN").as_deref(), Some("vault"));
}

#[test]
fn char_vault_env_a_new_pairing_is_kept_until_the_vault_has_one() {
    let e = Engine::started_with(&[], "of the start");
    e.put(MEETING_HUB_CRED_REF, "in the vault");
    // At the first look the vault's replaces the one of the start.
    e.env.refresh();
    assert_eq!(e.hub.token(), "in the vault");
    // Paired again, not stored yet.
    e.hub.set_token("fresh");
    e.env.refresh();
    assert_eq!(e.hub.token(), "fresh");
    e.put(MEETING_HUB_CRED_REF, "fresh");
    e.env.refresh();
    e.store.delete(MEETING_HUB_CRED_REF).unwrap();
    e.env.refresh();
    assert_eq!(e.hub.token(), "");
}

#[test]
fn char_vault_env_a_key_of_the_start_is_trusted_only_for_the_host_it_was_for() {
    let name = "LUCID_LP_BOX_KEY";
    let e = Engine::started_with(&[(name, "start-FAKE")], "");
    let at = |url: &str| {
        e.settings.lock().unwrap().local_providers = vec![provider("box", "cred_a", url)];
        e.env.refresh()
    };
    let first = at("http://127.0.0.1:8000/v1");
    assert_eq!(first.local_providers, ["box"]);
    assert_eq!(e.env.refresh().local_providers, ["box"], "every time");
    assert_eq!(e.env.get(name).as_deref(), Some("start-FAKE"));
    let models = || std::fs::read_to_string(e.scratch.0.join("models.yml")).unwrap();
    assert!(models().contains("127.0.0.1:8000") && !models().contains("start-FAKE"));
    // Another host: the key does not go there.
    let moved = at("http://10.0.0.9:8000/v1");
    assert_eq!(moved.local_providers.len(), 0);
    assert_eq!(e.env.get(name), None);
    // Until the vault has one.
    e.put("cred_a", "vault-FAKE");
    assert_eq!(at("http://10.0.0.9:8000/v1").names, [name]);
    assert_eq!(e.env.get(name).as_deref(), Some("vault-FAKE"));
}

#[test]
fn char_vault_env_the_names_to_hide_are_those_whose_value_is_the_vaults() {
    let e = Engine::started_with(&[("OPENAI_API_KEY", "same"), ("GROQ_API_KEY", "mine")], "");
    e.put("key:OPENAI_API_KEY", "same");
    e.put("key:GROQ_API_KEY", "other");
    e.put("figma_pat", "f");
    e.env.refresh();
    assert_eq!(
        e.env.redact_names(["WS_NAME"]),
        "LUCID_FIGMA_TOKEN,OPENAI_API_KEY,WS_NAME"
    );
}
