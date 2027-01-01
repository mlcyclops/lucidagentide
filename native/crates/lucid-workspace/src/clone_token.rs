// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which host a clone token goes to (the token rules of `desktop/workspace.ts`, ADR-0846): one host
//! decision for every token, typed, saved or from the environment, the host the URL parser reads.
//!
//! The clone itself is not ported. Whoever ports it asks `clone_token` which token goes with a
//! clone, runs git with `clone_command`, and on a refused redirect (`git_saw_redirect`) first
//! lets git try the address with `.git`, then asks `follow_same_origin`.

use std::collections::BTreeMap;
use std::fmt;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::LazyLock;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use lucid_base::git_url::{
    breaks_address, git_label_host_env_name, git_saved_host_env_name, git_token_env_name,
    parse_git_remote, token_host,
};
use regex::{Regex, RegexBuilder};
use url::Url;

use crate::js::{js_number, js_trim};

/// What the user is told when a typed token came without its host.
const NO_HOST_NOTE: &str =
    "The typed token was not used: the request did not say which host it was typed for.";
const DASH: &str = "A repository address or host cannot start with \"-\".";
/// Said when the saved general token is not for the host.
const GENERAL_ONLY: &str = "The saved general token is only for github.com, gitlab.com and Azure DevOps, so it was not sent to this host. Save a token for this host.";

/// The user name a token goes with: every host accepts it beside one.
const TOKEN_USER: &str = "x-access-token";

/// True for a user name that is itself a token, which an address carries without a password.
fn is_token_name(user: &str) -> bool {
    [
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "glpat-",
    ]
    .iter()
    .any(|start| user.starts_with(start))
        || user.encode_utf16().count() >= 40
}

/// What a clone authenticates with: a token, or the user and password of the address.
#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    user: String,
    password: String,
}

/// Prints neither.
impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Login")
    }
}

impl Login {
    /// A typed, saved or environment token.
    pub fn token(token: &str) -> Self {
        Self {
            user: TOKEN_USER.to_owned(),
            password: token.to_owned(),
        }
    }

    /// The Basic credential.
    fn basic(&self) -> String {
        STANDARD.encode(format!("{}:{}", self.user, self.password))
    }

    /// The parts no message may show.
    fn secrets(&self) -> impl Iterator<Item = &str> {
        let user = Some(self.user.as_str()).filter(|u| is_token_name(u));
        [Some(self.password.as_str()), user]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
    }
}

/// What happens to a token typed in a form.
#[derive(Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct TypedToken {
    /// The token to use.
    pub token: Option<String>,
    /// The clone is refused with this, before anything runs.
    pub refuse: Option<String>,
    /// Said when the clone fails.
    pub note: Option<&'static str>,
}

/// Prints no token.
impl fmt::Debug for TypedToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TypedToken")
            .field("used", &self.token.is_some())
            .field("refuse", &self.refuse)
            .field("note", &self.note)
            .finish()
    }
}

/// A token typed in a form is used only for the https host it was typed for (`pat_host`, host and
/// port, lower case). Another host is refused, naming both. A request that does not name the host
/// does not use the typed token and says why.
pub fn typed_clone_token(url: &str, pat: Option<&str>, pat_host: Option<&str>) -> TypedToken {
    let token = js_trim(pat.unwrap_or_default());
    let Some(host) = token_host(url).filter(|_| !token.is_empty()) else {
        return TypedToken::default();
    };
    let Some(typed_for) = pat_host.filter(|h| !h.is_empty()) else {
        return TypedToken {
            note: Some(NO_HOST_NOTE),
            ..TypedToken::default()
        };
    };
    let typed_for = js_trim(typed_for).to_lowercase();
    if typed_for != host {
        return TypedToken {
            refuse: Some(format!(
                "The token was typed for {typed_for}, so it is not sent to {host}. Type it again for {host}."
            )),
            ..TypedToken::default()
        };
    }
    TypedToken {
        token: Some(token.to_owned()),
        ..TypedToken::default()
    }
}

fn is_visualstudio(host: &str) -> bool {
    host.strip_suffix(".visualstudio.com").is_some_and(|name| {
        !name.is_empty()
            && name
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    })
}

/// True for the public hosts the general token (`LUCID_GIT_PAT`, the Settings token) is for.
pub fn general_token_host(url: &str) -> bool {
    token_host(url).is_some_and(|h| {
        matches!(h.as_str(), "github.com" | "gitlab.com" | "dev.azure.com") || is_visualstudio(&h)
    })
}

/// The first `max` UTF-16 units; half a surrogate pair cut off at the end reads as U+FFFD.
fn first_units(s: &str, max: usize) -> String {
    String::from_utf16_lossy(&s.encode_utf16().take(max).collect::<Vec<_>>())
}

/// The `host[:port]` a CI variable names (a bare host or a URL), lower case.
fn named_host(value: Option<&str>) -> Option<String> {
    let value = js_trim(value?);
    if value.is_empty() {
        return None;
    }
    let lower = value.to_ascii_lowercase();
    let url = if lower.starts_with("http://") || lower.starts_with("https://") {
        Url::parse(value)
    } else {
        Url::parse(&format!("https://{value}"))
    }
    .ok()?;
    let host = url.host_str()?.to_lowercase();
    Some(
        url.port()
            .map_or_else(|| host.clone(), |port| format!("{host}:{port}")),
    )
}

fn trimmed<'a>(env: &'a BTreeMap<String, String>, name: &str) -> &'a str {
    js_trim(env.get(name).map_or("", String::as_str))
}

/// The token saved under this host's vault name, when it was saved for this address. A token stored
/// with its host (and port) is compared exactly; an older one is used only where its label or its
/// vault name gives this host.
fn saved_token<'a>(url: &str, host: &str, env: &'a BTreeMap<String, String>) -> Option<&'a str> {
    let token = trimmed(env, &git_token_env_name(host));
    if token.is_empty() {
        return None;
    }
    let saved = trimmed(env, &git_saved_host_env_name(host)).to_lowercase();
    let fits = if saved.is_empty() {
        let labelled = trimmed(env, &git_label_host_env_name(host)).to_lowercase();
        if labelled.is_empty() {
            // Otherwise the clone asks for a token for this host, and saving it stores the host.
            !host.contains(['-', '_'])
        } else {
            labelled == host
        }
    } else {
        token_host(url).is_some_and(|at| at == saved)
    };
    fits.then_some(token)
}

fn is_https(url: &str) -> bool {
    url.get(..8)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
}

/// A git-host token from the environment, chosen by the address's host. The token saved for this host
/// comes first; CI tokens go only to their provider's public host or to the host the CI names, and
/// the general token only to the public hosts.
pub fn host_token_for_url(url: &str, env: &BTreeMap<String, String>) -> Option<String> {
    if !is_https(url) {
        return None;
    }
    let host = parse_git_remote(url)?.host;
    if let Some(token) = saved_token(url, &host, env) {
        return Some(token.to_owned());
    }
    let at = token_host(url);
    let named = |var: &str| at.is_some() && named_host(env.get(var).map(String::as_str)) == at;
    let at_is = |name: &str| at.as_deref() == Some(name);
    // GITHUB_SERVER_URL naming a server sends GitHub CI tokens to that server only, whatever GH_HOST
    // says.
    let github_ci = match named_host(env.get("GITHUB_SERVER_URL").map(String::as_str)) {
        Some(server) => at.as_ref() == Some(&server),
        None => at_is("github.com") || named("GH_HOST"),
    };
    let ci: &[&str] = if github_ci {
        &["GITHUB_TOKEN", "GH_TOKEN", "LUCID_GITHUB_TOKEN"]
    } else if at_is("gitlab.com") || named("CI_SERVER_URL") {
        &["GITLAB_TOKEN", "LUCID_GITLAB_TOKEN"]
    } else if at_is("dev.azure.com")
        || at.as_deref().is_some_and(is_visualstudio)
        || named("SYSTEM_COLLECTIONURI")
    {
        &[
            "AZURE_DEVOPS_EXT_PAT",
            "AZURE_DEVOPS_PAT",
            "SYSTEM_ACCESSTOKEN",
            "LUCID_AZURE_DEVOPS_TOKEN",
        ]
    } else {
        &[]
    };
    let general: &[&str] = if general_token_host(url) {
        &["LUCID_GIT_PAT"]
    } else {
        &[]
    };
    ci.iter()
        .chain(general)
        .map(|name| trimmed(env, name))
        .find(|v| !v.is_empty())
        .map(str::to_owned)
}

/// The line a failed clone adds when a token is saved under this address's vault name but not for
/// this address: it asks for a token for this host.
pub fn saved_token_note(url: &str, env: &BTreeMap<String, String>) -> Option<String> {
    let host = parse_git_remote(url)?.host;
    if !is_https(url)
        || trimmed(env, &git_token_env_name(&host)).is_empty()
        || saved_token(url, &host, env).is_some()
    {
        return None;
    }
    let saved = env.get(&git_saved_host_env_name(&host));
    let other = saved
        .filter(|v| !v.is_empty())
        .or_else(|| env.get(&git_label_host_env_name(&host)));
    let other = js_trim(other.map_or("", String::as_str)).to_lowercase();
    Some(if other.is_empty() {
        format!(
            "The token saved under this host's name was saved without its host, so it was not used. Save a token for {host} again."
        )
    } else {
        format!(
            "The token saved under this host's name is for {other}, so it was not used. Save a token for {host} again."
        )
    })
}

/// The token a clone authenticates with: one the engine chose or checked (`given`, https only),
/// else the environment's token for the host.
pub fn resolve_clone_token(
    url: &str,
    given: Option<&str>,
    env: &BTreeMap<String, String>,
) -> Option<String> {
    let given = js_trim(given.unwrap_or_default());
    if !given.is_empty() && is_https(url) {
        return Some(given.to_owned());
    }
    host_token_for_url(url, env)
}

/// What is refused before anything runs.
///
/// # Errors
///
/// The sentence for the user.
pub fn check_clone_address(url: &str) -> Result<(), &'static str> {
    static SCHEMES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(https?://|git@|ssh://)").expect("static pattern compiles"));
    static DASHED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:(?i-u:ssh)://)?(?:[^@/:]*@)?-").expect("static pattern compiles")
    });
    let url = js_trim(url);
    if !SCHEMES.is_match(url) {
        return Err(if url.starts_with('-') {
            DASH
        } else {
            "Enter an https:// or git@ repo URL."
        });
    }
    let web = url.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    });
    if web && parse_git_remote(url).is_none() {
        return Err(
            "This is not a plain repository address. Paste it as the host's Clone button shows it.",
        );
    }
    if DASHED.is_match(url) {
        return Err(DASH);
    }
    Ok(())
}

/// The decision for one clone.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct CloneToken {
    /// What to send.
    pub login: Option<Login>,
    /// Said before the error when the clone fails.
    pub note: Option<String>,
}

/// Prints no token.
impl fmt::Debug for CloneToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloneToken")
            .field("used", &self.login.is_some())
            .field("note", &self.note)
            .finish()
    }
}

/// `decodeURIComponent`, or the text as it is where that would refuse it.
fn decode_component(s: &str) -> String {
    let mut parts = s.split('%');
    let mut out = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        let byte = part
            .get(..2)
            .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        let Some(byte) = byte else {
            return s.to_owned();
        };
        out.push(byte);
        out.extend_from_slice(part.as_bytes().get(2..).unwrap_or_default());
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
}

/// An http(s) address without its user and password, which git never sees, and the login they held. A
/// user name alone counts only when it is a token: Azure and Bitbucket put a plain user name in their
/// clone address. Such a token is sent like any other, as the password: GitHub and GitLab both document
/// it so, and GitLab refuses a token given as the user name. Other addresses come back as they are: ssh
/// needs its user.
pub fn address_login(url: &str) -> (String, Option<Login>) {
    static LOGIN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^((?i-u:https?)://)([^/?#]*)@([^/?#@]*)([/?#].*)?$")
            .expect("static pattern compiles")
    });
    // With a backslash or white space the host could read differently; the address is refused as it stands.
    let Some(found) = LOGIN
        .captures(url)
        .filter(|_| !url.contains(breaks_address))
    else {
        return (url.to_owned(), None);
    };
    let part = |at| found.get(at).map_or("", |m| m.as_str());
    let (user, password) = part(2).split_once(':').unwrap_or((part(2), ""));
    let (user, password) = (decode_component(user), decode_component(password));
    let login = if password.is_empty() {
        is_token_name(&user).then(|| Login::token(&user))
    } else {
        Some(Login { user, password })
    };
    (format!("{}{}{}", part(1), part(3), part(4)), login)
}

/// An address as a message shows it: without a password, a query or, over http(s), a user.
pub fn shown_address(url: &str) -> String {
    static WEB: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^((?i-u:https?)://).*@").expect("static pattern compiles"));
    static OTHER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^((?i-u:[a-z][a-z0-9+.-]*)://[^:@/]*):[^/]*@")
            .expect("static pattern compiles")
    });
    let lower = url.to_ascii_lowercase();
    let bare = if lower.starts_with("http:") || lower.starts_with("https:") {
        WEB.replace(url, "${1}")
    } else {
        OTHER.replace(url, "${1}@")
    };
    bare.split(['?', '#']).next().unwrap_or_default().to_owned()
}

/// True when both addresses name one repository: host, owner and name, whatever the case, `.git` and
/// scheme. Between http(s) addresses the port counts too: another port is another server. An address the
/// parser cannot read is compared as written.
pub fn same_repository(origin: &str, asked: &str) -> bool {
    let place = |url: &str| {
        let lower = url.to_ascii_lowercase();
        let web = lower.starts_with("http://") || lower.starts_with("https://");
        named_host(web.then_some(url))
    };
    if let (Some(a), Some(b)) = (place(origin), place(asked))
        && a != b
    {
        return false;
    }
    let name = |url| {
        parse_git_remote(url).map(|r| format!("{}/{}/{}", r.host, r.owner, r.repo).to_lowercase())
    };
    match (name(origin), name(asked)) {
        (Some(a), Some(b)) => a == b,
        _ => address_login(origin).0 == asked,
    }
}

/// Which token goes with a clone of `url`, `pat` being typed in a form for the host `pat_host`.
///
/// # Errors
///
/// The clone is refused before anything runs; the sentence for the user.
pub fn clone_token(
    url: &str,
    pat: Option<&str>,
    pat_host: Option<&str>,
    env: &BTreeMap<String, String>,
) -> Result<CloneToken, String> {
    let (url, login) = address_login(js_trim(url));
    let url = url.as_str();
    let typed = typed_clone_token(url, pat, pat_host);
    if let Some(refuse) = typed.refuse {
        return Err(refuse);
    }
    check_clone_address(url).map_err(|why| match typed.note {
        Some(note) => format!("{note} {why}"),
        None => why.to_owned(),
    })?;
    // A token typed in the form wins over the login of the address.
    let login = login.filter(|_| typed.token.is_none());
    let saved = (typed.token.is_none() && login.is_none())
        .then(|| saved_token_note(url, env))
        .flatten();
    let login = login_for(url, login, typed.token.as_deref(), env);
    let note = match (typed.note, saved) {
        (Some(typed), Some(saved)) => Some(format!("{typed} {saved}")),
        (typed, saved) => typed.map(str::to_owned).or(saved),
    };
    Ok(CloneToken { login, note })
}

/// The login of the address, over https only, else the token [`resolve_clone_token`] gives.
fn login_for(
    url: &str,
    address: Option<Login>,
    given: Option<&str>,
    env: &BTreeMap<String, String>,
) -> Option<Login> {
    address
        .filter(|_| is_https(url))
        .or_else(|| resolve_clone_token(url, given, env).map(|t| Login::token(&t)))
}

/// The token a clone request of the window carries.
#[derive(Clone, Copy)]
#[expect(clippy::exhaustive_enums, reason = "the two forms of the request")]
pub enum Pat<'a> {
    /// `pat`, typed in a form for the host `patHost`.
    Typed(Option<&'a str>, Option<&'a str>),
    /// `pat` marked `patSaved`: the general token of Settings.
    Saved(Option<&'a str>),
}

/// Prints no token.
impl fmt::Debug for Pat<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Typed(..) => "Pat::Typed",
            Self::Saved(_) => "Pat::Saved",
        })
    }
}

/// What one clone request of the window runs with.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct ClonePlan {
    /// The address, trimmed.
    pub url: String,
    /// The token and what is said when the clone fails.
    pub token: CloneToken,
}

/// Prints no token and no address: one can hold a login.
impl fmt::Debug for ClonePlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClonePlan")
            .field("token", &self.token)
            .finish_non_exhaustive()
    }
}

/// The clone of `POST /api/workspace/clone`: [`clone_token`] for a typed token, and for the saved general
/// token, which goes to its public hosts only.
///
/// # Errors
/// The clone is refused before anything runs; the sentence for the user.
pub fn clone_plan(
    given_url: &str,
    pat: Pat<'_>,
    env: &BTreeMap<String, String>,
) -> Result<ClonePlan, String> {
    let (url, login) = address_login(js_trim(given_url));
    let url = url.as_str();
    let token = match pat {
        // `clone_token` reads the login itself, from the address as given.
        Pat::Typed(pat, pat_host) => clone_token(given_url, pat, pat_host, env)?,
        Pat::Saved(pat) => {
            let given = pat.filter(|p| !p.is_empty());
            let used = given.filter(|_| general_token_host(url));
            let unused = (given.is_some() && used.is_none()).then_some(GENERAL_ONLY);
            check_clone_address(url).map_err(|why| match unused {
                Some(lead) => format!("{lead} {why}"),
                None => why.to_owned(),
            })?;
            let note = (login.is_none() && used.is_none())
                .then(|| saved_token_note(url, env))
                .flatten();
            CloneToken {
                login: login_for(url, login, used, env),
                note: match (unused, note) {
                    (Some(lead), Some(note)) => Some(format!("{lead} {note}")),
                    (lead, note) => lead.map(str::to_owned).or(note),
                },
            }
        }
    };
    Ok(ClonePlan {
        url: url.to_owned(),
        token,
    })
}

/// The folder name of a clone of `url` (`repoNameFromUrl`): its last part without `.git`, only letters,
/// digits, `.`, `_` and `-`, no dot at either end, else `repo`.
pub fn repo_name_from_url(url: &str) -> String {
    let cut = url.len().checked_sub(4);
    let url = match cut.and_then(|at| url.get(at..).map(|end| (at, end))) {
        Some((at, end)) if end.eq_ignore_ascii_case(".git") => &url[..at],
        _ => url,
    };
    let last = url
        .rsplit_once(['\\', '/', ':'])
        .map_or("", |(_, last)| last);
    let safe: String = last
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    match safe.trim_matches('.') {
        "" => "repo".to_owned(),
        name => name.to_owned(),
    }
}

/// `scheme://host[:port]` of an http(s) address (default port dropped), lower case.
fn origin_of(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    matches!(url.scheme(), "http" | "https")
        .then(|| url.origin().ascii_serialization().to_lowercase())
}

/// The log line naming the folders that killed clones into `folder` left beside it. They are not deleted.
pub fn leftovers_note(folder: &Path) -> Option<String> {
    let prefix = format!(".{}.clone-", folder.file_name()?.to_str()?);
    let parent = folder.parent()?;
    let mut left: Vec<String> = std::fs::read_dir(parent)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| {
            name.strip_prefix(&prefix).is_some_and(|random| {
                random.len() == 12
                    && random
                        .bytes()
                        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            })
        })
        .collect();
    left.sort();
    (!left.is_empty()).then(|| {
        format!(
            "clone: folders of an unfinished clone, not deleted, in {}: {}",
            parent.display(),
            left.join(", ")
        )
    })
}

/// The `git clone` arguments and what is added to git's environment. With a login, the auth header
/// reaches git through `GIT_CONFIG_*`, never its arguments and never the cloned repository's config;
/// it is scoped to the address's own origin and redirects are off. Entries already in `base` keep
/// their numbers.
pub fn clone_command(
    url: &str,
    dest: &str,
    login: Option<&Login>,
    base: &BTreeMap<String, String>,
) -> (Vec<String>, BTreeMap<String, String>) {
    let argv = vec!["clone".to_owned(), url.to_owned(), dest.to_owned()];
    let mut env = BTreeMap::new();
    let Some(login) = login else {
        return (argv, env);
    };
    // `parseInt(x, 10) || 0`, never below 0.
    let given = base.get("GIT_CONFIG_COUNT").map_or("", |v| js_trim(v));
    let digits = given.strip_prefix('+').unwrap_or(given);
    let digits = digits
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap_or_default();
    let first = if digits.is_empty() {
        0
    } else {
        format!("{:.0}", js_number(digits)).parse().unwrap_or(0_u64)
    };
    let origin = origin_of(url).unwrap_or_default();
    let settings = [
        (
            format!("http.{origin}/.extraHeader"),
            format!("Authorization: Basic {}", login.basic()),
        ),
        ("http.followRedirects".to_owned(), "false".to_owned()),
        (
            format!("http.{origin}/.followRedirects"),
            "false".to_owned(),
        ),
        (format!("http.{url}.followRedirects"), "false".to_owned()),
    ];
    let count = first.saturating_add(4);
    env.insert("GIT_CONFIG_COUNT".to_owned(), count.to_string());
    for (at, (key, value)) in (first..).zip(settings) {
        env.insert(format!("GIT_CONFIG_KEY_{at}"), key);
        env.insert(format!("GIT_CONFIG_VALUE_{at}"), value);
    }
    (argv, env)
}

/// True when git stopped at a redirect, judged by git's own message, never by a number elsewhere.
pub fn git_saw_redirect(stderr: &str) -> bool {
    static SAW: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i-u)The requested URL returned error: 30[1278]\b|unable to update url base from redirection",
        )
        .expect("static pattern compiles")
    });
    SAW.is_match(stderr)
}

/// JavaScript `encodeURIComponent`.
fn encode_component(s: &str) -> String {
    let mut out = String::new();
    for byte in s.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            // Writing to a `String` cannot fail.
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Every spelling of a token or login that can show up in a URL, a header or a message.
fn login_forms(login: &Login) -> Vec<String> {
    // The header first: the encoding of a secret alone can be the end of it.
    let mut forms = vec![login.basic()];
    for secret in login.secrets() {
        let hex = secret.bytes().fold(String::new(), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        });
        forms.extend([
            secret.to_owned(),
            encode_component(secret),
            hex,
            STANDARD.encode(secret),
        ]);
    }
    forms
}

/// A host name holds only some of a token's characters, so a long run of them counts too.
fn holds_login(text: &str, login: &Login) -> bool {
    let text = text.to_lowercase();
    let pieces = login.secrets().flat_map(|secret| {
        secret
            .to_lowercase()
            .split(|c: char| {
                !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
            })
            .filter(|p| p.len() >= 6)
            .map(str::to_owned)
            .collect::<Vec<_>>()
    });
    login_forms(login)
        .iter()
        .map(|f| f.to_lowercase())
        .chain(pieces)
        .any(|f| text.contains(&f))
}

/// Never lets a token or login, in any spelling a URL or header gives it, survive into a message.
pub fn redact(text: &str, login: Option<&Login>) -> String {
    let mut out = text.to_owned();
    for form in login.map(login_forms).iter().flatten() {
        let pattern = RegexBuilder::new(&regex::escape(form))
            .case_insensitive(true)
            .size_limit(usize::MAX)
            .build();
        out = match pattern {
            Ok(pattern) => pattern.replace_all(&out, "***").into_owned(),
            // A token too large to search for: nothing of the message is kept.
            Err(_) => return "***".to_owned(),
        };
    }
    out
}

/// A server's answer to one request.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Answer {
    /// HTTP status.
    pub status: u16,
    /// Its `Location` header.
    pub location: Option<String>,
}

/// Where a redirected repository is.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the three TS answers")]
pub enum Followed {
    /// It was not a redirect after all: git's own error stands.
    NotRedirected,
    /// Clone this address.
    Moved(String),
    /// The sentence for the user.
    Refused(String),
}

/// Prints no address: one can hold a login.
impl fmt::Debug for Followed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Followed::NotRedirected => f.write_str("NotRedirected"),
            Followed::Moved(_) => f.write_str("Moved"),
            Followed::Refused(why) => f.debug_tuple("Refused").field(why).finish(),
        }
    }
}

/// The final address of a repository the server redirects (a rename), asked with the token only on
/// the address's own origin: at most 4 redirects and the final answer. `ask` sends one GET to the
/// address with the given `Authorization` value, follows nothing, and gives up after 10 seconds.
pub fn follow_same_origin(
    url: &str,
    login: &Login,
    ask: &dyn Fn(&str, &str) -> Result<Answer, String>,
) -> Followed {
    let cannot = || {
        let why = "The server moved this repository to an address git cannot clone.";
        Followed::Refused(why.to_owned())
    };
    let Some(origin) = origin_of(url) else {
        return cannot();
    };
    let auth = format!("Basic {}", login.basic());
    let mut at = format!(
        "{}/info/refs?service=git-upload-pack",
        url.trim_end_matches('/')
    );
    for step in 0..5 {
        let answer = match ask(&at, &auth) {
            Ok(answer) => answer,
            Err(why) => {
                return Followed::Refused(redact(
                    &format!(
                        "Could not reach {origin} to follow the move: {why}. If the repository moved, paste its new address directly."
                    ),
                    Some(login),
                ));
            }
        };
        let location = answer.location.filter(|l| !l.is_empty());
        let Some(location) = location.filter(|_| (300..400).contains(&answer.status)) else {
            if step == 0 {
                return Followed::NotRedirected;
            }
            let last = at
                .rsplit_once("/info/refs")
                .filter(|(_, rest)| rest.is_empty() || rest.starts_with('?'))
                .map_or(at.as_str(), |(before, _)| before);
            return if last == at || holds_login(last, login) {
                cannot()
            } else {
                Followed::Moved(last.to_owned())
            };
        };
        let Ok(next) = Url::parse(&at).and_then(|base| base.join(&location)) else {
            return cannot();
        };
        let next_origin = origin_of(next.as_str());
        if next_origin.as_ref() != Some(&origin) {
            let place = next_origin.unwrap_or_else(|| format!("a {}: address", next.scheme()));
            return Followed::Refused(if holds_login(&place, login) {
                "The server sends this repository to another host than the one the token is for."
                    .to_owned()
            } else {
                format!(
                    "The server sends this repository to {place}, another place than the one the token is for. Clone that address directly if you trust it."
                )
            });
        }
        at = next.into();
    }
    Followed::Refused("The server redirected this repository too many times.".to_owned())
}

/// git's stderr as a short message the user can act on.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a flag of the source function"
)]
pub fn clone_error_hint(stderr: &str, had_token: bool, ssh: bool) -> String {
    static AUTH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i-u)authentication failed|could not read (?:username|password)|terminal prompts disabled|invalid username or password|403|permission denied|repository not found|fatal: could not read")
            .expect("static pattern compiles")
    });
    static KEY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i-u)host key verification failed|permission denied \(publickey|no such identity|could not resolve hostname|passphrase|batch mode")
            .expect("static pattern compiles")
    });
    // git's advice for a failed checkout names a folder that is removed with the failed clone.
    static ADVICE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^You can inspect what was checked out.*\r?\n(?:and retry.*\r?\n?)?")
            .expect("static pattern compiles")
    });
    let said = ADVICE.replace(stderr, "");
    let said = js_trim(&said);
    let auth = AUTH.is_match(said);
    let hint = if ssh && (auth || KEY.is_match(said)) {
        format!(
            "SSH authentication failed. This remote needs an ssh key this machine can use without a prompt. Add the key to your agent (ssh-add), or paste the https:// URL instead and use a personal access token. {said}"
        )
    } else if auth && had_token {
        format!(
            "Authentication failed. The configured git token was rejected (check it has access to this private repo; sending it needs git 2.31 or newer). {said}"
        )
    } else if auth {
        format!(
            "Authentication failed. This looks like a private repo. Paste a personal access token in the form (GitHub: repo \u{b7} GitLab: read_repository \u{b7} Azure DevOps: Code read), or clone via the agent (which uses your saved git credentials). {said}"
        )
    } else {
        said.to_owned()
    };
    let hint = first_units(&hint, 400);
    if hint.is_empty() {
        "git clone failed".to_owned()
    } else {
        hint
    }
}
