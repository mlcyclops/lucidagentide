// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure rules behind Push now and Steer on a staged chip (port of the P-PUSH.PAR1 half of
//! `desktop/renderer/queue_model.ts`, with its `queue_model.test.ts` cases).

use std::hash::{BuildHasher as _, Hasher as _};

/// `WORKTREES_DIR_SUFFIX`.
const WORKTREES_DIR_SUFFIX: &str = ".lucid-worktrees";

/// `mainCheckoutCwd`: the source's main checkout, every `<repo>.lucid-worktrees/<name>` pair folded back to
/// `<repo>`, the rest of the path kept.
pub(crate) fn main_checkout_cwd(cwd: &str) -> String {
    let sep = if cwd.contains('\\') { "\\" } else { "/" };
    let mut parts: Vec<String> = cwd.split(['\\', '/']).map(str::to_owned).collect();
    loop {
        let k = (0..parts.len().saturating_sub(1)).rev().find(|&i| {
            let seg = parts[i].to_lowercase();
            seg.len() > WORKTREES_DIR_SUFFIX.len()
                && seg.ends_with(WORKTREES_DIR_SUFFIX)
                && !parts[i + 1].is_empty()
        });
        let Some(k) = k else { return parts.join(sep) };
        let base = parts[k][..parts[k].len() - WORKTREES_DIR_SUFFIX.len()].to_owned();
        parts.splice(k..k + 2, [base]);
    }
}

/// `pushLaneName`: `<source>-push-<n>`, the smallest n no live lane uses; a push lane does not stack suffixes.
pub(crate) fn push_lane_name(source: &str, existing: &[&str]) -> String {
    let raw = source.trim();
    let lower = raw.to_ascii_lowercase();
    // `/-push-\d+$/i`
    let base = lower
        .rfind("-push-")
        .filter(|&at| {
            let digits = &raw[at + 6..];
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
        })
        .map_or(raw, |at| &raw[..at]);
    let base = if base.is_empty() { "lane" } else { base };
    let taken: Vec<String> = existing.iter().map(|n| n.trim().to_lowercase()).collect();
    // One of the first `existing.len() + 1` names is free.
    (1..=existing.len() + 1)
        .map(|n| format!("{base}-push-{n}"))
        .find(|name| !taken.contains(&name.to_lowercase()))
        .unwrap_or_default()
}

/// `parallelPushPrompt` for a lane source.
pub(crate) fn parallel_push_prompt(
    name: &str,
    cwd: &str,
    branch: &str,
    path: &str,
    text: &str,
) -> String {
    let src_cwd = if cwd.is_empty() {
        "the main checkout of this repo"
    } else {
        cwd
    };
    let at = if path.is_empty() {
        String::new()
    } else {
        format!(" at {path}")
    };
    format!(
        "[LUCID parallel push] Another agent (agent \"{name}\") is still working on its own task in {src_cwd}. You are a separate agent in your own git worktree of the same repo{at}, on branch {branch}. Complete the request below independently on your branch. Do not edit files in, commit to, or run commands against the other agent's checkout.\n\n{text}"
    )
}

/// `parallelPushNotice(...).desc` for a lane source.
pub(crate) fn parallel_push_notice(
    src: &str,
    lane: &str,
    branch: Option<&str>,
    busy: Source,
) -> String {
    let wt = branch.map_or_else(
        || "in its own worktree".to_owned(),
        |b| format!("in its own worktree (branch {b})"),
    );
    if busy == Source::Busy {
        format!(
            "{src} is still working on its current task. Your request is being actioned in parallel by a new agent, {lane}, {wt}."
        )
    } else {
        format!(
            "{src} is not running a turn right now. Your request is being actioned by a new agent, {lane}, {wt}."
        )
    }
}

/// `parallelPushRefusal(...).desc` on a lane card (`canSteer: false`): the item stays staged with the reason.
pub(crate) fn parallel_push_refusal(reason: &str, code: Option<&str>, images: usize) -> String {
    let r = reason.trim();
    let r = r.strip_suffix('.').unwrap_or(r);
    let why = r.chars().next().map_or_else(
        || "The engine did not answer.".to_owned(),
        |f| format!("{}{}.", f.to_uppercase(), &r[f.len_utf8()..]),
    );
    if code == Some("no-repo") {
        let it = if images > 0 {
            "A steer note cannot carry images, so it"
        } else {
            "It"
        };
        return format!("{why} {it} stays staged and runs as the next turn.");
    }
    format!("{why} It stays staged and runs as the next turn.")
}

/// Whether the source lane runs a turn as the push starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// Mid-turn.
    Busy,
    /// Not running a turn.
    Idle,
}

/// `newStageId`: 32 hex characters, fresh per stage request (P-FLEET.STAGE1 makes a retried request stage once).
pub(crate) fn new_stage_id() -> String {
    let word = || {
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
    };
    format!("{:016x}{:016x}", word(), word())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_checkout_like_ts() {
        assert_eq!(main_checkout_cwd("C:\\work\\repo"), "C:\\work\\repo");
        assert_eq!(main_checkout_cwd(""), "");
        assert_eq!(
            main_checkout_cwd("C:\\work\\repo.lucid-worktrees\\api-3f2a1b\\desktop\\renderer"),
            "C:\\work\\repo\\desktop\\renderer"
        );
        assert_eq!(
            main_checkout_cwd("/home/u/repo.lucid-worktrees/main-push-1-aa11bb/src"),
            "/home/u/repo/src"
        );
        assert_eq!(
            main_checkout_cwd("/w/repo.lucid-worktrees/a-1.lucid-worktrees/b-2/x"),
            "/w/repo/x"
        );
        assert_eq!(
            main_checkout_cwd("/w/repo.lucid-worktrees"),
            "/w/repo.lucid-worktrees"
        );
    }

    #[test]
    fn push_names() {
        assert_eq!(push_lane_name("api", &[]), "api-push-1");
        assert_eq!(push_lane_name("api-push-1", &["API-push-1"]), "api-push-2");
        assert_eq!(push_lane_name("  ", &[]), "lane-push-1");
    }

    #[test]
    fn notices_and_refusals() {
        assert_eq!(
            parallel_push_refusal("spawn refused.", None, 0),
            "Spawn refused. It stays staged and runs as the next turn."
        );
        assert_eq!(
            parallel_push_refusal("", Some("no-repo"), 2),
            "The engine did not answer. A steer note cannot carry images, so it stays staged and runs as the next turn."
        );
        assert!(
            parallel_push_notice("api", "api-push-1", Some("b"), Source::Busy)
                .ends_with("api-push-1, in its own worktree (branch b).")
        );
        assert!(
            parallel_push_prompt("api", "/r", "b", "/r.lucid-worktrees/x", "do it")
                .ends_with("checkout.\n\ndo it")
        );
        assert_eq!(new_stage_id().len(), 32);
    }
}
