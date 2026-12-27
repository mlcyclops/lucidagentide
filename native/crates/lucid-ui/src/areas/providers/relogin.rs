// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the re-login notice and the picker's Login row show, a pure port of
//! `desktop/renderer/relogin.ts` (P-AUTH.RELOGIN1, ADR-0640). The engine decides which sign-ins
//! were lost; this module only orders and words them.

use std::collections::HashSet;
use std::hash::BuildHasher;

use super::auth::{AuthStatus, ProviderAuth};

/// The hover tip on every Login button (`Title|Description`).
pub const LOGIN_TIP: &str = "Log in with your account|This is OAuth: you sign in on the provider's own page (Claude, ChatGPT, Gemini) and approve LUCID there. LUCID never sees your password; it gets a token you can revoke anytime, and it uses the subscription you already pay for, so no API key is needed.";

/// The product half of a card name: "Anthropic · Claude" reads "Claude".
pub fn provider_short_name(name: &str) -> &str {
    name.rfind('\u{b7}')
        .map_or(name, |i| &name['\u{b7}'.len_utf8() + i..])
        .trim()
}

fn is_version(part: &str) -> bool {
    !part.is_empty()
        && part
            .split('.')
            .all(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// A readable name for a model id: "anthropic/claude-opus-5-5" reads "Claude Opus 5.5".
pub fn human_model_id(value: &str) -> String {
    let tail = value.rfind('/').map_or(value, |i| &value[i + 1..]);
    let mut words: Vec<String> = Vec::new();
    for part in tail.split('-').filter(|p| !p.is_empty()) {
        let prev_digit = words
            .last()
            .is_some_and(|w| w.ends_with(|c: char| c.is_ascii_digit()));
        if let (true, true, Some(last)) = (is_version(part), prev_digit, words.last_mut()) {
            last.push('.');
            last.push_str(part);
        } else if part.eq_ignore_ascii_case("gpt") {
            words.push("GPT".to_owned());
        } else {
            let mut cs = part.chars();
            let first = cs.next().map(char::to_uppercase).into_iter().flatten();
            words.push(first.chain(cs).collect());
        }
    }
    words.join(" ")
}

/// Sign-ins that used to work and are gone, minus the ones dismissed this launch (by OAuth id).
pub fn relogin_targets<'a, S: BuildHasher>(
    auth: Option<&'a AuthStatus>,
    dismissed: &HashSet<String, S>,
) -> Vec<&'a ProviderAuth> {
    let Some(a) = auth else { return Vec::new() };
    a.majors
        .iter()
        .chain(&a.others)
        .chain(&a.gateway)
        .filter(|p| p.relogin.is_some() && !p.oauth_active && !dismissed.contains(&p.oauth_id))
        .collect()
}

/// A Login row entry's state, in the order the row lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum LoginState {
    /// The sign-in was lost.
    Relogin,
    /// Not signed in.
    SignedOut,
    /// Signed in.
    SignedIn,
}

impl LoginState {
    /// The TypeScript name: `relogin`, `signed-out`, `signed-in`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Relogin => "relogin",
            Self::SignedOut => "signed-out",
            Self::SignedIn => "signed-in",
        }
    }
}

/// One provider the Login row offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginChoice<'a> {
    /// The provider.
    pub provider: &'a ProviderAuth,
    /// Its state.
    pub state: LoginState,
}

/// Every main subscription sign-in plus any other lost one: lost first, then signed out, then
/// signed in (stable within a state).
pub fn login_choices(auth: Option<&AuthStatus>) -> Vec<LoginChoice<'_>> {
    let Some(a) = auth else { return Vec::new() };
    let mut out: Vec<LoginChoice<'_>> = a
        .majors
        .iter()
        .filter(|p| p.can_oauth && !p.oauth_id.is_empty())
        .chain(
            a.others
                .iter()
                .chain(&a.gateway)
                .filter(|p| p.relogin.is_some() && !p.oauth_active),
        )
        .map(|provider| LoginChoice {
            provider,
            state: if provider.oauth_active {
                LoginState::SignedIn
            } else if provider.relogin.is_some() {
                LoginState::Relogin
            } else {
                LoginState::SignedOut
            },
        })
        .collect();
    out.sort_by_key(|c| c.state);
    out
}

/// The re-login notice's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReloginCopy {
    /// Heading.
    pub title: String,
    /// Body.
    pub body: String,
}

/// The notice for `targets`. `restore_name` gives the display name of the model a single lost
/// sign-in displaced, if any.
pub fn relogin_copy(
    targets: &[&ProviderAuth],
    upgraded_from: Option<&str>,
    restore_name: impl Fn(&ProviderAuth) -> Option<String>,
) -> ReloginCopy {
    let names: Vec<&str> = targets
        .iter()
        .map(|p| provider_short_name(&p.name))
        .collect();
    let list = match names.split_last() {
        Some((last, rest)) if names.len() > 2 => format!("{} and {last}", rest.join(", ")),
        _ => names.join(" and "),
    };
    let title = format!("Log in to {list} again");
    let one = match targets {
        [p] => Some(*p),
        _ => None,
    };
    let why = if one
        .and_then(|p| p.relogin.as_ref())
        .is_some_and(|r| r.reason == "expired")
    {
        format!(
            "{} ended your saved sign-in, so its models left the picker.",
            names[0]
        )
    } else if targets.len() == 1 {
        format!("{list} is no longer signed in, so its models left the picker.")
    } else {
        format!("{list} are no longer signed in, so their models left the picker.")
    };
    let upgrade = upgraded_from
        .filter(|u| !u.is_empty())
        .map(|u| format!(" This often happens after an update (LUCID was on {u})."))
        .unwrap_or_default();
    let fix = match one.and_then(restore_name).filter(|b| !b.is_empty()) {
        Some(back) => format!(" Log in to get back to {back}."),
        None => " Logging in brings them back.".to_owned(),
    };
    ReloginCopy {
        title,
        body: format!("{why}{upgrade}{fix}"),
    }
}
