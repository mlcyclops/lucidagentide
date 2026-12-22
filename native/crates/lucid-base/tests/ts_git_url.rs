// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/git_url.test.ts` (8 tests).

use lucid_base::git_url::{
    GIT_CRED_LEGACY_REF, GitProvider, GitRemote, GitScheme, git_auth_hint, git_cred_ref,
    git_env_name_from_ref, git_host_slug, git_token_env_name, parse_git_remote, provider_label,
};

fn remote(
    host: &str,
    scheme: GitScheme,
    provider: GitProvider,
    repo: &str,
    owner: &str,
) -> GitRemote {
    GitRemote {
        host: host.to_string(),
        scheme,
        provider,
        repo: repo.to_string(),
        owner: owner.to_string(),
    }
}

/// Mirror of `desktop/cred_vault.ts` `isValidRef` (`/^[A-Za-z0-9_-]{1,120}$/`); `cred_vault` is outside
/// this crate, so the test carries the charset rule itself.
fn is_valid_ref(r: &str) -> bool {
    (1..=120).contains(&r.len())
        && r.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[test]
fn ts_git_url_https_remotes_parse_with_git_and_query_junk_stripped() {
    assert_eq!(
        parse_git_remote("https://github.com/acme/widgets.git"),
        Some(remote(
            "github.com",
            GitScheme::Https,
            GitProvider::Github,
            "widgets",
            "acme"
        ))
    );
    assert_eq!(
        parse_git_remote("https://gitlab.com/group/sub/thing"),
        Some(remote(
            "gitlab.com",
            GitScheme::Https,
            GitProvider::Gitlab,
            "thing",
            "group/sub"
        ))
    );
    assert_eq!(
        parse_git_remote("https://dev.azure.com/org/project/_git/repo").map(|r| r.provider),
        Some(GitProvider::Azure)
    );
    assert_eq!(
        parse_git_remote("https://acme.visualstudio.com/proj/_git/repo").map(|r| r.provider),
        Some(GitProvider::Azure)
    );
    assert_eq!(
        parse_git_remote("https://GitHub.com/A/B?tab=readme#x"),
        Some(remote(
            "github.com",
            GitScheme::Https,
            GitProvider::Github,
            "B",
            "A"
        ))
    );
}

#[test]
fn ts_git_url_both_ssh_spellings_parse_as_ssh_port_and_user_discarded() {
    assert_eq!(
        parse_git_remote("git@github.com:acme/widgets.git"),
        Some(remote(
            "github.com",
            GitScheme::Ssh,
            GitProvider::Github,
            "widgets",
            "acme"
        ))
    );
    assert_eq!(
        parse_git_remote("ssh://git@ssh.dev.azure.com/v3/org/project/repo"),
        Some(remote(
            "ssh.dev.azure.com",
            GitScheme::Ssh,
            GitProvider::Azure,
            "repo",
            "v3/org/project"
        ))
    );
    assert_eq!(
        parse_git_remote("ssh://git@gitlab.example.com:2222/team/app.git"),
        Some(remote(
            "gitlab.example.com",
            GitScheme::Ssh,
            GitProvider::Gitlab,
            "app",
            "team"
        ))
    );
}

#[test]
fn ts_git_url_self_hosted_hosts_are_recognized_by_name_anything_else_is_other_never_guessed() {
    let provider = |u: &str| parse_git_remote(u).map(|r| r.provider);
    assert_eq!(
        provider("https://gitlab.mycorp.com/team/app.git"),
        Some(GitProvider::Gitlab)
    );
    assert_eq!(
        provider("https://github.mycorp.com/team/app.git"),
        Some(GitProvider::Github)
    );
    assert_eq!(
        provider("https://bitbucket.org/team/app.git"),
        Some(GitProvider::Bitbucket)
    );
    assert_eq!(
        provider("https://code.internal.example/team/app.git"),
        Some(GitProvider::Other)
    );
}

#[test]
fn ts_git_url_a_local_path_is_never_a_remote_the_scp_like_form_demands_a_dotted_host() {
    assert_eq!(parse_git_remote("C:\\Users\\me\\src\\repo"), None);
    assert_eq!(parse_git_remote("D:/work/repo"), None);
    assert_eq!(parse_git_remote("/home/me/src/repo"), None);
    assert_eq!(parse_git_remote("./relative/repo"), None);
    assert_eq!(parse_git_remote("localhost:repo.git"), None); // no dot -> not a host we will trust
    assert_eq!(parse_git_remote(""), None);
    assert_eq!(parse_git_remote("just some words"), None);
    assert_eq!(parse_git_remote("https://github.com/"), None); // no repo segment
}

#[test]
fn ts_git_url_embedded_credentials_are_discarded_never_carried_into_the_parsed_remote() {
    let r = parse_git_remote("https://someone:ghp_secrettoken@github.com/acme/widgets.git");
    assert_eq!(
        r,
        Some(remote(
            "github.com",
            GitScheme::Https,
            GitProvider::Github,
            "widgets",
            "acme"
        ))
    );
    assert!(!format!("{r:?}").contains("ghp_secrettoken"));
}

#[test]
fn ts_git_url_host_vault_ref_env_name_round_trips_and_the_ref_is_filename_safe_for_the_vault() {
    for host in [
        "github.com",
        "dev.azure.com",
        "gitlab.my-corp.example",
        "ssh.dev.azure.com",
    ] {
        let r = git_cred_ref(host);
        assert!(is_valid_ref(&r), "{r}"); // cred_vault would reject anything else
        assert_eq!(git_env_name_from_ref(&r), Some(git_token_env_name(host)));
    }
    assert_eq!(git_host_slug("dev.azure.com"), "dev_azure_com");
    assert_eq!(git_cred_ref("github.com"), "git_pat_github_com");
    assert_eq!(git_token_env_name("github.com"), "LUCID_GIT_PAT_GITHUB_COM");
    assert_eq!(git_cred_ref(""), "");
    assert_eq!(git_token_env_name("..."), "");
}

#[test]
fn ts_git_url_the_legacy_host_agnostic_ref_is_never_read_as_a_host_scoped_one() {
    assert_eq!(GIT_CRED_LEGACY_REF, "git_pat");
    assert_eq!(git_env_name_from_ref("git_pat"), None);
    assert_eq!(git_env_name_from_ref("figma_token"), None);
    assert_eq!(git_env_name_from_ref("git_pat_"), None); // empty slug is not a host
}

#[test]
fn ts_git_url_the_auth_hint_names_the_credential_the_remote_actually_takes_keys_for_ssh_a_pat_per_provider()
 {
    let hint = |u: &str| git_auth_hint(&parse_git_remote(u).unwrap());
    assert!(hint("git@github.com:a/b.git").contains("ssh keys"));
    assert!(hint("https://github.com/a/b").contains("GitHub personal access token"));
    assert!(hint("https://gitlab.com/a/b").contains("read_repository"));
    assert!(hint("https://dev.azure.com/o/p/_git/r").contains("Azure DevOps"));
    assert!(hint("https://code.internal.example/a/b").contains("code.internal.example"));
    assert_eq!(provider_label(GitProvider::Azure), "Azure DevOps");
    assert_eq!(provider_label(GitProvider::Other), "Git");
}
