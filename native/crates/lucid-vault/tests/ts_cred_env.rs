// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/cred_env.ts` has no TS tests: one test per branch of its source. Fake secrets only.

use std::collections::BTreeMap;

use lucid_vault::cred_env::*;

/// Refs map to a value, to nothing, or (`Err`) to a failing read.
struct Source {
    creds: BTreeMap<&'static str, Result<Option<&'static str>, ()>>,
    refs_fail: bool,
}

impl Source {
    fn new(creds: &[(&'static str, &'static str)]) -> Source {
        Source {
            creds: creds.iter().map(|(r, v)| (*r, Ok(Some(*v)))).collect(),
            refs_fail: false,
        }
    }
}

impl CredSource for Source {
    fn refs(&self) -> Result<Vec<String>, CredSourceError> {
        if self.refs_fail {
            return Err(CredSourceError);
        }
        Ok(self.creds.keys().map(|r| (*r).to_owned()).collect())
    }
    fn read(&self, reference: &str) -> Result<Option<String>, CredSourceError> {
        match self.creds.get(reference) {
            None => Ok(None),
            Some(Ok(v)) => Ok(v.map(str::to_owned)),
            Some(Err(())) => Err(CredSourceError),
        }
    }
}

fn pairs(env: &CredEnv) -> Vec<(&str, &str)> {
    env.iter().collect()
}

const EMBED: EmbeddingsAuth<'static> = EmbeddingsAuth {
    enabled: true,
    auth_kind: "bearer",
    vault_ref: Some("embed_key"),
};

#[test]
fn char_cred_env_every_known_ref_maps_to_its_env_var() {
    let src = Source::new(&[
        ("figma_pat", "fake-figma"),
        ("git_pat", "fake-git"),
        ("git_pat_github_com", "fake-gh"),
        ("meeting_hub_token", "fake-hub"),
        ("embed_key", "fake-embed"),
        ("unrelated", "fake-other"),
    ]);
    assert_eq!(
        pairs(&cred_env_plan(&src, Some(&EMBED))),
        [
            ("LUCID_EMBEDDINGS_KEY", "fake-embed"),
            ("LUCID_FIGMA_TOKEN", "fake-figma"),
            ("LUCID_GIT_PAT", "fake-git"),
            ("LUCID_GIT_PAT_GITHUB_COM", "fake-gh"),
            ("LUCID_MEETING_HUB_TOKEN", "fake-hub"),
        ]
    );
    assert_eq!(MEETING_HUB_ENV, "LUCID_MEETING_HUB_TOKEN");
}

#[test]
fn char_cred_env_empty_missing_and_failing_reads_are_absent_and_never_block_the_rest() {
    let mut src = Source::new(&[("figma_pat", ""), ("meeting_hub_token", "fake-hub")]);
    src.creds.insert("git_pat", Err(()));
    src.creds.insert("git_pat_a_com", Err(()));
    src.creds.insert("git_pat_b_com", Ok(None));
    assert_eq!(
        pairs(&cred_env_plan(&src, None)),
        [("LUCID_MEETING_HUB_TOKEN", "fake-hub")]
    );
}

#[test]
fn char_cred_env_a_failing_ref_listing_only_drops_the_host_scoped_tokens() {
    let mut src = Source::new(&[("git_pat", "fake-git"), ("git_pat_a_com", "fake-a")]);
    src.refs_fail = true;
    assert_eq!(
        pairs(&cred_env_plan(&src, None)),
        [("LUCID_GIT_PAT", "fake-git")]
    );
}

#[test]
fn char_cred_env_the_embeddings_key_needs_enabled_a_ref_and_a_bearer_or_apikey_kind() {
    let src = Source::new(&[("embed_key", "fake-embed"), ("", "fake-empty-ref")]);
    let planned = |e: EmbeddingsAuth<'_>| {
        cred_env_plan(&src, Some(&e))
            .get("LUCID_EMBEDDINGS_KEY")
            .is_some()
    };
    assert!(planned(EMBED));
    assert!(planned(EmbeddingsAuth {
        auth_kind: "apikey",
        ..EMBED
    }));
    assert!(!planned(EmbeddingsAuth {
        enabled: false,
        ..EMBED
    }));
    assert!(!planned(EmbeddingsAuth {
        auth_kind: "basic",
        ..EMBED
    }));
    assert!(!planned(EmbeddingsAuth {
        auth_kind: "none",
        ..EMBED
    }));
    assert!(!planned(EmbeddingsAuth {
        vault_ref: None,
        ..EMBED
    }));
    assert!(!planned(EmbeddingsAuth {
        vault_ref: Some(""),
        ..EMBED
    }));
    assert!(!planned(EmbeddingsAuth {
        vault_ref: Some("nope"),
        ..EMBED
    }));
}

#[test]
fn char_cred_env_the_creator_target_env_name_upper_cases_and_replaces_per_utf16_unit() {
    assert_eq!(
        creator_target_env_name("cred_apikey-1.x"),
        "LUCID_CREATOR_TARGET_CRED_APIKEY_1_X"
    );
    assert_eq!(
        creator_target_env_name("a\u{1f600}\u{df}"),
        "LUCID_CREATOR_TARGET_A__SS"
    );
}

#[test]
fn char_cred_env_debug_names_the_variables_and_never_the_values() {
    let env = cred_env_plan(&Source::new(&[("figma_pat", "sk-fake-PRINTME")]), None);
    let shown = format!("{env:?}");
    assert!(shown.contains("LUCID_FIGMA_TOKEN"), "{shown}");
    assert!(!shown.contains("PRINTME"), "{shown}");
    assert_eq!(env.into_map().len(), 1);
}

#[test]
fn char_cred_env_the_hub_bearer_is_taken_out_before_the_map_reaches_another_child() {
    let src = Source::new(&[
        ("figma_pat", "fake-figma"),
        ("meeting_hub_token", "fake-hub"),
    ]);
    let mut env = cred_env_plan(&src, None);
    assert_eq!(env.take_meeting_hub().as_deref(), Some("fake-hub"));
    assert_eq!(env.take_meeting_hub(), None);
    assert_eq!(
        env.into_map().into_keys().collect::<Vec<_>>(),
        ["LUCID_FIGMA_TOKEN"]
    );
}
