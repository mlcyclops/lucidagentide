// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#![expect(
    clippy::assert_is_empty,
    reason = "the TS asserts emptiness directly (toEqual([]) / toBe(0)); kept 1:1 in the port test"
)]

use lucid_base::git_url::{
    GIT_CRED_LEGACY_REF, GIT_CRED_PREFIX, GitProvider, git_auth_hint, git_cred_ref,
    git_env_name_from_ref, git_host_slug, git_token_env_name, parse_git_remote, provider_label,
};
use serde_json::{Value, json};

fn remote_json(raw: &str) -> Value {
    match parse_git_remote(raw) {
        None => Value::Null,
        Some(r) => json!({
            "host": r.host,
            "scheme": r.scheme.as_str(),
            "provider": r.provider.as_str(),
            "repo": r.repo,
            "owner": r.owner,
        }),
    }
}

fn provider(s: &str) -> GitProvider {
    match s {
        "github" => GitProvider::Github,
        "gitlab" => GitProvider::Gitlab,
        "azure" => GitProvider::Azure,
        "bitbucket" => GitProvider::Bitbucket,
        "other" => GitProvider::Other,
        _ => panic!("unknown provider {s}"),
    }
}

#[test]
fn diff_git_url() {
    let fx = super::common::fixture();
    let cases = fx["git_url"].as_array().expect("git_url cases");
    assert!(!cases.is_empty());
    for c in cases {
        let f = c["fn"].as_str().unwrap();
        let input = &c["input"];
        let s = input.as_str().unwrap_or_default();
        let got = match f {
            "parseGitRemote" => remote_json(s),
            "gitHostSlug" => json!(git_host_slug(s)),
            "gitCredRef" => json!(git_cred_ref(s)),
            "gitTokenEnvName" => json!(git_token_env_name(s)),
            "gitEnvNameFromRef" => json!(git_env_name_from_ref(s)),
            "providerLabel" => json!(provider_label(provider(s))),
            "gitAuthHint" => json!(git_auth_hint(&parse_git_remote(s).unwrap())),
            "constants" => json!({
                "GIT_CRED_PREFIX": GIT_CRED_PREFIX,
                "GIT_CRED_LEGACY_REF": GIT_CRED_LEGACY_REF,
            }),
            other => panic!("unknown fn {other}"),
        };
        assert_eq!(got, c["output"], "{f}({input})");
    }
}
