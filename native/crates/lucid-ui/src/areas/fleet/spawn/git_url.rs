// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Clone URL parsing for the new-agent form (`desktop/git_url.ts`): `parseGitRemote`,
//! `providerLabel` and `gitAuthHint`. Pure, holds no credential: a `user:password@` prefix is
//! dropped, never carried into a field.

/// `GitProvider`. `Other` covers self-hosted servers and anything unrecognized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Provider {
    /// github.com and `github.*` hosts.
    Github,
    /// gitlab.com and `gitlab.*` hosts.
    Gitlab,
    /// Azure DevOps.
    Azure,
    /// Bitbucket.
    Bitbucket,
    /// Anything else.
    Other,
}

/// How a clone authenticates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scheme {
    /// A token header.
    Https,
    /// The user's ssh keys.
    Ssh,
}

/// `GitRemote`: a parsed clone URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Remote {
    /// Lowercase host, port stripped.
    pub(crate) host: String,
    /// How a clone authenticates.
    pub(crate) scheme: Scheme,
    /// Recognized provider.
    pub(crate) provider: Provider,
    /// Last path segment without `.git`; never empty.
    pub(crate) repo: String,
    /// The path before the repo, or "".
    pub(crate) owner: String,
}

fn host_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}

/// `[^/@]*@` then `host(:digits)?/rest`, the tail of `HTTPS_RE` and `SSH_URL_RE`.
fn url_tail(s: &str) -> Option<(&str, &str)> {
    let at_end = s.find(['/', '@']);
    let s = match at_end {
        Some(i) if s.as_bytes().get(i) == Some(&b'@') => s.get(i + 1..)?,
        _ => s,
    };
    let hl = s.find(|c: char| !host_char(c)).unwrap_or(s.len());
    let (host, mut r) = s.split_at(hl);
    if host.is_empty() {
        return None;
    }
    if let Some(p) = r.strip_prefix(':') {
        let d = p.find(|c: char| !c.is_ascii_digit()).unwrap_or(p.len());
        if d == 0 {
            return None;
        }
        r = p.get(d..)?;
    }
    let rest = r.strip_prefix('/')?;
    (!rest.is_empty()).then_some((host, rest))
}

/// `SCP_RE`: `[user@]host(:digits)?:path` with a dotted host, so a drive letter never matches.
fn scp(s: &str) -> Option<(&str, &str)> {
    let s = match s.split_once('@') {
        Some((u, r)) if !u.is_empty() && u.chars().all(host_char) => r,
        _ => s,
    };
    let hl = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-')))
        .unwrap_or(s.len());
    let host = s.get(..hl)?;
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|l| l.is_empty()) {
        return None;
    }
    let r = s.get(hl..)?.strip_prefix(':')?;
    // `(?::\d+)?:` - the regex backtracks, so a digit run is a port only when a ':' follows it.
    let d = r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len());
    let path = match r.get(d..).and_then(|t| t.strip_prefix(':')) {
        Some(p) if d > 0 && !p.is_empty() && !p.starts_with('/') => p,
        _ => r,
    };
    (!path.is_empty() && !path.starts_with('/')).then_some((host, path))
}

fn provider_of(host: &str) -> Provider {
    let named = |n: &str| host.starts_with(&format!("{n}.")) || host.contains(&format!(".{n}."));
    if named("github") {
        Provider::Github
    } else if named("gitlab") {
        Provider::Gitlab
    } else if host == "dev.azure.com"
        || host == "ssh.dev.azure.com"
        || host.ends_with(".visualstudio.com")
    {
        Provider::Azure
    } else if host == "bitbucket.org" || host.ends_with(".bitbucket.org") {
        Provider::Bitbucket
    } else {
        Provider::Other
    }
}

fn strip_prefix_ci<'a>(s: &'a str, p: &str) -> Option<&'a str> {
    let head = s.get(..p.len())?;
    head.eq_ignore_ascii_case(p)
        .then(|| s.get(p.len()..))
        .flatten()
}

/// `parseGitRemote`: a clone URL, or `None` when the text is not one.
pub(crate) fn parse_git_remote(raw: &str) -> Option<Remote> {
    let url = raw.trim();
    let (scheme, host, rest) = if let Some((h, r)) = strip_prefix_ci(url, "https://")
        .or_else(|| strip_prefix_ci(url, "http://"))
        .and_then(url_tail)
    {
        (Scheme::Https, h, r)
    } else if let Some((h, r)) = strip_prefix_ci(url, "ssh://").and_then(url_tail) {
        (Scheme::Ssh, h, r)
    } else {
        let (h, r) = scp(url)?;
        (Scheme::Ssh, h, r)
    };
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let segs: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    let (last, owner) = segs.split_last()?;
    let repo = match last
        .len()
        .checked_sub(4)
        .and_then(|i| last.get(i..).map(|t| (i, t)))
    {
        Some((i, t)) if t.eq_ignore_ascii_case(".git") => last.get(..i).unwrap_or(""),
        _ => last,
    };
    if repo.is_empty() {
        return None;
    }
    let host = host.to_ascii_lowercase();
    Some(Remote {
        provider: provider_of(&host),
        host,
        scheme,
        repo: repo.to_owned(),
        owner: owner.join("/"),
    })
}

/// `gitCredRef`: the vault ref holding this host's token (`git_pat_github_com`), "" for an
/// unusable host. The slug is `gitHostSlug`: lowercase, non-alphanumeric runs to `_`, trimmed,
/// at most 100 chars.
pub(crate) fn git_cred_ref(host: &str) -> String {
    let mut slug = String::new();
    for ch in host.to_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            slug.push(ch);
        } else if !slug.ends_with('_') {
            slug.push('_');
        }
    }
    let slug: String = slug.trim_matches('_').chars().take(100).collect();
    if slug.is_empty() {
        slug
    } else {
        format!("git_pat_{slug}")
    }
}

/// `providerLabel`.
pub(crate) fn provider_label(p: Provider) -> &'static str {
    match p {
        Provider::Github => "GitHub",
        Provider::Gitlab => "GitLab",
        Provider::Azure => "Azure DevOps",
        Provider::Bitbucket => "Bitbucket",
        Provider::Other => "Git",
    }
}

/// `gitAuthHint`: which credential this remote needs, in one line.
pub(crate) fn git_auth_hint(r: &Remote) -> String {
    if r.scheme == Scheme::Ssh {
        return "SSH: authenticated by the ssh keys already on this machine - no token needed."
            .to_owned();
    }
    match r.provider {
        Provider::Github => "Private repo? A GitHub personal access token (classic: repo; fine-grained: Contents read).".to_owned(),
        Provider::Gitlab => "Private repo? A GitLab personal access token with read_repository.".to_owned(),
        Provider::Azure => "Private repo? An Azure DevOps personal access token with Code (Read).".to_owned(),
        Provider::Bitbucket => "Private repo? A Bitbucket app password with Repositories read.".to_owned(),
        Provider::Other => format!("Private repo? A personal access token for {}.", r.host),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(host: &str, scheme: Scheme, provider: Provider, repo: &str, owner: &str) -> Remote {
        Remote {
            host: host.into(),
            scheme,
            provider,
            repo: repo.into(),
            owner: owner.into(),
        }
    }

    #[test]
    fn https_remotes_parse_with_git_and_query_stripped() {
        use Provider::*;
        let h = Scheme::Https;
        assert_eq!(
            parse_git_remote("https://github.com/acme/widgets.git"),
            Some(r("github.com", h, Github, "widgets", "acme"))
        );
        assert_eq!(
            parse_git_remote("https://gitlab.com/group/sub/thing"),
            Some(r("gitlab.com", h, Gitlab, "thing", "group/sub"))
        );
        assert_eq!(
            parse_git_remote("https://dev.azure.com/org/project/_git/repo").map(|x| x.provider),
            Some(Azure)
        );
        assert_eq!(
            parse_git_remote("https://acme.visualstudio.com/proj/_git/repo").map(|x| x.provider),
            Some(Azure)
        );
        assert_eq!(
            parse_git_remote("https://GitHub.com/A/B?tab=readme#x"),
            Some(r("github.com", h, Github, "B", "A"))
        );
    }

    #[test]
    fn both_ssh_spellings_parse_as_ssh() {
        use Provider::*;
        let s = Scheme::Ssh;
        assert_eq!(
            parse_git_remote("git@github.com:acme/widgets.git"),
            Some(r("github.com", s, Github, "widgets", "acme"))
        );
        assert_eq!(
            parse_git_remote("ssh://git@ssh.dev.azure.com/v3/org/project/repo"),
            Some(r("ssh.dev.azure.com", s, Azure, "repo", "v3/org/project"))
        );
        assert_eq!(
            parse_git_remote("ssh://git@gitlab.example.com:2222/team/app.git"),
            Some(r("gitlab.example.com", s, Gitlab, "app", "team"))
        );
    }

    #[test]
    fn self_hosted_by_name_else_other() {
        let p = |u: &str| parse_git_remote(u).map(|x| x.provider);
        assert_eq!(
            p("https://gitlab.mycorp.com/team/app.git"),
            Some(Provider::Gitlab)
        );
        assert_eq!(
            p("https://github.mycorp.com/team/app.git"),
            Some(Provider::Github)
        );
        assert_eq!(
            p("https://bitbucket.org/team/app.git"),
            Some(Provider::Bitbucket)
        );
        assert_eq!(
            p("https://code.internal.example/team/app.git"),
            Some(Provider::Other)
        );
    }

    #[test]
    fn a_local_path_is_never_a_remote() {
        for s in [
            "C:\\Users\\me\\src\\repo",
            "D:/work/repo",
            "/home/me/src/repo",
            "./relative/repo",
            "localhost:repo.git",
            "",
            "just some words",
            "https://github.com/",
        ] {
            assert_eq!(parse_git_remote(s), None, "{s}");
        }
    }

    #[test]
    fn cred_ref_per_host() {
        assert_eq!(git_cred_ref("github.com"), "git_pat_github_com");
        assert_eq!(git_cred_ref("dev.azure.com"), "git_pat_dev_azure_com");
        assert_eq!(
            git_cred_ref("gitlab.my-corp.example"),
            "git_pat_gitlab_my_corp_example"
        );
        assert_eq!(git_cred_ref(""), "");
        assert_eq!(git_cred_ref("..."), "");
    }

    #[test]
    fn embedded_credentials_are_discarded() {
        let got = parse_git_remote("https://someone:ghp_secrettoken@github.com/acme/widgets.git");
        assert_eq!(
            got,
            Some(r(
                "github.com",
                Scheme::Https,
                Provider::Github,
                "widgets",
                "acme"
            ))
        );
        assert!(!format!("{got:?}").contains("ghp_secrettoken"));
    }

    #[test]
    fn matches_the_ts_golden() {
        let golden =
            include_str!("../../../../../../fixtures/lucid-ui/fleet/spawn/git_url_golden.tsv");
        for line in golden.lines() {
            let (input, want) = line.split_once('\t').expect("input\\texpected");
            let got = parse_git_remote(input).map(|x| {
                let scheme = if x.scheme == Scheme::Https {
                    "https"
                } else {
                    "ssh"
                };
                let label = provider_label(x.provider);
                format!(
                    "{}|{scheme}|{label}|{}|{}|{}",
                    x.host,
                    x.repo,
                    x.owner,
                    git_auth_hint(&x)
                )
            });
            assert_eq!(got.as_deref().unwrap_or("null"), want, "input {input:?}");
        }
    }
}
