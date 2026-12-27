// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Entering the LUCID Agent role as pure decisions (`desktop/renderer/agent_flow.ts`): the
//! provider-isolated Regular/Max tier pick, the one-gap readiness checklist and the exit-time
//! model restore, plus the slice of `model_families.ts` they read. The crate has no regex, so
//! each pattern is spelled out as string checks, with the TS pattern quoted above it.

/// A model picker option (`ModelOptionLike`).
#[derive(Debug, Clone, Default)]
pub struct ModelOption {
    /// The model id, often `provider/model`.
    pub value: String,
    /// The route that serves it, for bare ids.
    pub provider: Option<String>,
}

/// `AgentModelTier`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Tier {
    /// Opus or Luna first.
    Regular,
    /// Fable 5+ or Astra 6+ first.
    Max,
}

const TIER_PROVIDERS: [&str; 20] = [
    "anthropic",
    "openai",
    "openai-codex",
    "google",
    "gemini",
    "google-antigravity",
    "google-gemini-cli",
    "google-vertex",
    "vertex",
    "azure",
    "azure-openai",
    "xai",
    "xai-oauth",
    "grok",
    "github-copilot",
    "openrouter",
    "asksage",
    "asksage-anthropic",
    "asksage-openai",
    "asksage-google",
];

/// `word` occurs with a `before` char (or the start) ahead and an `after` char (or the end) behind.
fn token(s: &str, word: &str, before: &str, after: &str) -> bool {
    s.match_indices(word).any(|(i, _)| {
        let pre = s[..i].chars().next_back();
        let post = s[i + word.len()..].chars().next();
        pre.is_none_or(|c| before.contains(c)) && post.is_none_or(|c| after.contains(c))
    })
}

/// `familyOf(value).id`, first match wins.
fn family(v: &str) -> &'static str {
    let l = v.to_lowercase();
    let gpt_o = l
        .match_indices("gpt-o")
        .any(|(i, _)| l[i + 5..].starts_with(|c: char| c.is_ascii_digit()));
    if l.contains("claude") || l.contains("fable") {
        "claude"
    } else if gpt_o {
        "gpt-o"
    } else if l.contains("gpt") {
        "gpt"
    } else if l.contains("gemini") {
        "gemini"
    } else if l.contains("grok") {
        "grok"
    } else if l.starts_with("apple/") {
        "apple"
    } else if l.ends_with("rag") && token(&l, "rag", "/-", "") {
        "rag"
    } else {
        "other"
    }
}

/// `gptVersion`: `/gpt-(\d+(?:\.\d+)?)/i`.
fn gpt_version(s: &str) -> Option<f64> {
    s.match_indices("gpt-").find_map(|(i, _)| {
        let rest = &s[i + 4..];
        let int = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        if int == 0 {
            return None;
        }
        let frac = rest[int..]
            .strip_prefix('.')
            .map(|f| f.find(|c: char| !c.is_ascii_digit()).unwrap_or(f.len()))
            .filter(|&n| n > 0)
            .map_or(0, |n| n + 1);
        rest[..int + frac].parse().ok()
    })
}

/// `capabilityTier`: 2 flagship, 1 balanced, 0 small.
fn capability_tier(value: &str) -> u8 {
    let s = value
        .split_once('/')
        .map_or(value, |(_, b)| b)
        .to_lowercase();
    // /\bmini|nano|lite|flash|haiku|oss|spark|hydrogen|-8b|-7b/
    let mini = s.match_indices("mini").any(|(i, _)| {
        s[..i]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
    });
    let small = [
        "nano", "lite", "flash", "haiku", "oss", "spark", "hydrogen", "-8b", "-7b",
    ];
    if mini || small.iter().any(|w| s.contains(w)) {
        return 0;
    }
    if gpt_version(&s).is_some_and(|v| v >= 5.0) {
        return 2;
    }
    let big = [
        "opus", "pro", "max", "fable", "mythos", "ultra", "grok", "gpt-o",
    ];
    // /gemini-\d+(?:\.\d+)?-(?:argon|neon)/
    let gem = s.match_indices("gemini-").any(|(i, _)| {
        let r = s[i + 7..].trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
        r.len() < s.len() - i - 7 && (r.starts_with("-argon") || r.starts_with("-neon"))
    });
    if big.iter().any(|w| s.contains(w)) || gem {
        2
    } else {
        1
    }
}

/// `isAuxiliaryModel` (embedding and reranker ids included).
fn is_auxiliary(value: &str) -> bool {
    let l = value.to_lowercase();
    let emb = ["bge", "gte", "e5", "all-minilm", "paraphrase-multilingual"];
    ["tab_flash", "tab_jump", "auto-review", "embed", "rerank"]
        .iter()
        .any(|w| l.contains(w))
        || emb.iter().any(|w| token(&l, w, "/:_-", "-:._"))
}

fn tier_family(v: &str) -> &'static str {
    family(v)
}

fn tier_provider(value: &str, provider: Option<&str>) -> String {
    if let Some((p, _)) = value.split_once('/') {
        return p.to_owned();
    }
    if let Some(p) = provider.filter(|p| !p.is_empty()) {
        return p.to_owned();
    }
    let l = value.to_lowercase();
    let o_digit = l
        .strip_prefix('o')
        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()));
    match () {
        () if l.starts_with("claude-") => "anthropic",
        () if l.starts_with("gpt-") || o_digit => "openai",
        () if l.starts_with("gemini-") => "google",
        () if l.starts_with("grok-") => "xai",
        () => "",
    }
    .to_owned()
}

/// `tierVersion`: the version right after a known family prefix, hyphenated minors included.
fn tier_version(value: &str) -> Vec<u32> {
    let l = value.to_lowercase();
    let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    for (i, _) in l.char_indices() {
        let rest = &l[i..];
        let mut heads: Vec<usize> = Vec::new();
        if let Some(r) = rest.strip_prefix("claude-") {
            for m in ["opus-", "sonnet-", "haiku-", "fable-", "mythos-"] {
                if r.starts_with(m) {
                    heads.push(7 + m.len());
                }
            }
            heads.push(7);
        }
        if rest.starts_with("gpt-o") {
            heads.push(5);
        }
        for p in ["gpt-", "gemini-", "grok-"] {
            if rest.starts_with(p) {
                heads.push(p.len());
            }
        }
        for h in heads {
            let mut s = &rest[h..];
            let n = digits(s);
            if n == 0 {
                continue;
            }
            let mut out = vec![s[..n].parse().unwrap_or(u32::MAX)];
            s = &s[n..];
            loop {
                if let Some(r) = s.strip_prefix('.').filter(|r| digits(r) > 0) {
                    let n = digits(r);
                    out.push(r[..n].parse().unwrap_or(u32::MAX));
                    s = &r[n..];
                } else if let Some(r) = s.strip_prefix('-').filter(|r| (1..=2).contains(&digits(r)))
                {
                    let n = digits(r);
                    out.push(r[..n].parse().unwrap_or(0));
                    s = &r[n..];
                } else {
                    return out;
                }
            }
        }
    }
    Vec::new()
}

fn newer(c: &[u32], b: &[u32]) -> bool {
    for i in 0..c.len().max(b.len()) {
        let (x, y) = (
            c.get(i).copied().unwrap_or(0),
            b.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x > y;
        }
    }
    false
}

/// `resolveAgentTierModel`: the model for `tier` inside the current route and family, or `None`
/// to keep the current one.
pub fn resolve_agent_tier_model(
    options: &[ModelOption],
    current: &str,
    tier: Tier,
) -> Option<String> {
    let cur_opt = options.iter().find(|o| o.value == current);
    let provider = tier_provider(current, cur_opt.and_then(|o| o.provider.as_deref()));
    let fam = tier_family(current);
    if provider.is_empty()
        || !TIER_PROVIDERS.contains(&provider.as_str())
        || fam == "other"
        || fam == "rag"
    {
        return None;
    }
    let mut best: Option<&ModelOption> = None;
    let (mut best_pref, mut best_ver) = (-1i8, Vec::new());
    for o in options {
        if tier_provider(&o.value, o.provider.as_deref()) != provider
            || tier_family(&o.value) != fam
        {
            continue;
        }
        if is_auxiliary(&o.value)
            || capability_tier(&o.value) != 2
            || token(&o.value.to_lowercase(), "fast", "-_/", "-_.")
        {
            continue;
        }
        let ver = tier_version(&o.value);
        let Some(&major) = ver.first() else { continue };
        let l = o.value.to_lowercase();
        let tok = |w: &str| token(&l, w, "-/", "-.");
        let preferred = match tier {
            Tier::Regular => tok("opus") || tok("luna"),
            Tier::Max => (tok("fable") && major >= 5) || (tok("astra") && major >= 6),
        };
        if tier == Tier::Regular && !preferred && cur_opt.is_some() {
            continue;
        }
        let pref = i8::from(preferred);
        if pref > best_pref
            || (pref == best_pref
                && (newer(&ver, &best_ver) || (o.value == current && !newer(&best_ver, &ver))))
        {
            best = Some(o);
            best_pref = pref;
            best_ver = ver;
        }
    }
    best.filter(|b| b.value != current).map(|b| b.value.clone())
}

/// `ReadySignals`.
#[derive(Debug, Clone, Copy)]
pub struct ReadySignals {
    /// Chat providers with a usable credential.
    pub providers: u32,
    /// The selected TTS engine is ready.
    pub tts_ready: bool,
    /// Some STT is reachable.
    pub stt_ready: bool,
    /// The personal KG store.
    pub vault: Vault,
}

/// The personal Knowledge Graph store (`PersonalStatus.configured` / `.unlocked`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Vault {
    /// Not set up.
    Missing,
    /// Set up and locked.
    Locked,
    /// Set up and unlocked.
    Unlocked,
}

/// Whether this session already offered the vault (`nextGap`'s `vaultAskedAlready`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Offer {
    /// Not offered yet.
    NotYet,
    /// Offered once; never nag twice.
    Made,
}

/// Which surface fixes a gap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FixAt {
    /// Provider Hub.
    Hub,
    /// Voice settings.
    Voice,
    /// Knowledge.
    Knowledge,
}

/// `ReadyItem`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadyItem {
    /// `provider`, `tts`, `stt` or `vault`.
    pub id: &'static str,
    /// Satisfied.
    pub ok: bool,
    /// A true gap; the vault is an offer.
    pub required: bool,
    /// Card title.
    pub title: &'static str,
    /// Card hint.
    pub hint: &'static str,
    /// Where the fix lives.
    pub action: FixAt,
    /// The fix button.
    pub action_label: &'static str,
}

/// `readinessChecklist`, in fix order.
pub fn readiness_checklist(s: ReadySignals) -> [ReadyItem; 4] {
    let vc = s.vault != Vault::Missing;
    [
        ReadyItem {
            id: "provider",
            ok: s.providers > 0,
            required: true,
            title: "Connect a model provider",
            hint: "LUCID needs at least one connected provider to think. One click in the Provider Hub.",
            action: FixAt::Hub,
            action_label: "Open Provider Hub",
        },
        // PORT-QUIRK: the TS hint carries " - " as a dash; kept as plain hyphen text.
        ReadyItem {
            id: "tts",
            ok: s.tts_ready,
            required: true,
            title: "Give LUCID a voice",
            hint: "The selected speech engine can't speak yet. Pick or configure one in the Voice card - offline Kokoro needs no key.",
            action: FixAt::Voice,
            action_label: "Open Voice settings",
        },
        ReadyItem {
            id: "stt",
            ok: s.stt_ready,
            required: true,
            title: "Let LUCID hear you",
            hint: "No speech-to-text is reachable. The bundled offline Whisper starts with one click in the Voice card.",
            action: FixAt::Voice,
            action_label: "Open Voice settings",
        },
        ReadyItem {
            id: "vault",
            ok: s.vault == Vault::Unlocked,
            required: false,
            title: if vc {
                "Unlock your Knowledge Graph?"
            } else {
                "Set up your Knowledge Graph?"
            },
            hint: if vc {
                "Your encrypted personal graph is locked. Unlock it so LUCID remembers what matters to you."
            } else {
                "An encrypted, on-device memory of durable facts about you. Optional - takes a minute."
            },
            action: FixAt::Knowledge,
            action_label: if vc { "Unlock" } else { "Set it up" },
        },
    ]
}

/// `nextGap`: the first required gap, else the vault offer once, else `None`.
pub fn next_gap(items: &[ReadyItem], offer: Offer) -> Option<&ReadyItem> {
    items.iter().find(|i| i.required && !i.ok).or_else(|| {
        items
            .iter()
            .find(|i| i.id == "vault" && !i.ok && offer == Offer::NotYet)
    })
}

/// `restoreModel`: the prior model when it changed and is still offered.
pub fn restore_model(prior: &str, current: &str, options: &[ModelOption]) -> Option<String> {
    (prior != current && options.iter().any(|o| o.value == prior)).then(|| prior.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(v: &[&str]) -> Vec<ModelOption> {
        v.iter()
            .map(|s| ModelOption {
                value: (*s).into(),
                provider: None,
            })
            .collect()
    }
    fn r(o: &[ModelOption], cur: &str, t: Tier) -> Option<String> {
        resolve_agent_tier_model(o, cur, t)
    }
    fn s(x: &str) -> String {
        x.into()
    }
    use Tier::{Max, Regular};

    #[test]
    fn regular_prefers_opus_or_luna() {
        let a = m(&[
            "anthropic/claude-fable-5.1",
            "anthropic/claude-opus-4-8",
            "anthropic/claude-opus-5",
        ]);
        assert_eq!(
            r(&a, &a[0].value, Regular),
            Some(s("anthropic/claude-opus-5"))
        );
        let c = m(&[
            "openai-codex/gpt-6-astra",
            "openai-codex/gpt-5.6-luna",
            "openai-codex/gpt-5.6-terra",
        ]);
        assert_eq!(
            r(&c, &c[0].value, Regular),
            Some(s("openai-codex/gpt-5.6-luna"))
        );
        let o = m(&[
            "anthropic/claude-opus-5",
            "anthropic/claude-opus-5-5",
            "anthropic/claude-fable-5.1",
        ]);
        assert_eq!(
            r(&o, &o[2].value, Regular),
            Some(s("anthropic/claude-opus-5-5"))
        );
        let so = m(&[
            "anthropic/claude-sonnet-5-5",
            "anthropic/claude-opus-5-5",
            "anthropic/claude-fable-5.1",
        ]);
        assert_eq!(
            r(&so, &so[0].value, Regular),
            Some(s("anthropic/claude-opus-5-5"))
        );
        assert_eq!(
            r(&so, &so[2].value, Regular),
            Some(s("anthropic/claude-opus-5-5"))
        );
    }

    #[test]
    fn max_prefers_fable_and_astra() {
        let o = m(&[
            "anthropic/claude-opus-5",
            "anthropic/claude-fable-5",
            "anthropic/claude-fable-5.1",
            "openai-codex/gpt-5.6-luna",
            "openai-codex/gpt-6-astra",
        ]);
        assert_eq!(
            r(&o, &o[0].value, Max),
            Some(s("anthropic/claude-fable-5.1"))
        );
        assert_eq!(
            r(&o, "openai-codex/gpt-5.6-luna", Max),
            Some(s("openai-codex/gpt-6-astra"))
        );
        assert_eq!(
            r(
                &m(&["anthropic/claude-fable-4", "anthropic/claude-opus-5"]),
                "anthropic/claude-fable-4",
                Max
            ),
            Some(s("anthropic/claude-opus-5"))
        );
        assert_eq!(
            r(
                &m(&["openai/gpt-5-astra", "openai/gpt-6"]),
                "openai/gpt-5-astra",
                Max
            ),
            Some(s("openai/gpt-6"))
        );
        let six = m(&[
            "openai-codex/gpt-6-astra",
            "openai-codex/gpt-6-sol",
            "openai-codex/gpt-6-luna",
            "openai-codex/gpt-5.6-luna",
        ]);
        assert_eq!(
            r(&six, "openai-codex/gpt-6-astra", Regular),
            Some(s("openai-codex/gpt-6-luna"))
        );
        assert_eq!(
            r(&six, "openai-codex/gpt-6-sol", Regular),
            Some(s("openai-codex/gpt-6-luna"))
        );
        assert_eq!(
            r(&six, "openai-codex/gpt-6-luna", Max),
            Some(s("openai-codex/gpt-6-astra"))
        );
        assert_eq!(
            r(&six, "openai-codex/gpt-6-sol", Max),
            Some(s("openai-codex/gpt-6-astra"))
        );
    }

    #[test]
    fn never_crosses_routes_or_families() {
        let o = m(&[
            "openai-codex/gpt-5.6-luna",
            "openai/gpt-6-astra",
            "asksage-openai/gpt-6-astra",
            "anthropic/claude-fable-5",
        ]);
        assert_eq!(r(&o, &o[0].value, Max), None);
        assert_eq!(
            r(&o, "asksage-openai/gpt-5.6-luna", Max),
            Some(s("asksage-openai/gpt-6-astra"))
        );
        assert_eq!(
            r(
                &m(&["openai/gpt-6-astra"]),
                "openai-codex/gpt-5.6-luna",
                Max
            ),
            None
        );
        let or = m(&[
            "openrouter/anthropic/claude-opus-5",
            "openrouter/anthropic/claude-fable-5.1",
            "openrouter/openai/gpt-10-astra",
        ]);
        assert_eq!(r(&or, &or[0].value, Max), Some(s(&or[1].value)));
        let gov = m(&[
            "asksage-google/google-claude-sonnet-5",
            "asksage-google/google-claude-opus-5",
            "asksage-google/google-gemini-10-pro",
        ]);
        assert_eq!(r(&gov, &gov[0].value, Regular), Some(s(&gov[1].value)));
    }

    #[test]
    fn numeric_versions_and_dates() {
        let majors = m(&["anthropic/claude-fable-9", "anthropic/claude-fable-10"]);
        assert_eq!(r(&majors, &majors[0].value, Max), Some(s(&majors[1].value)));
        let minors = m(&["anthropic/claude-fable-5.9", "anthropic/claude-fable-5.10"]);
        assert_eq!(r(&minors, &minors[0].value, Max), Some(s(&minors[1].value)));
        let hyph = m(&["anthropic/claude-opus-4-8", "anthropic/claude-opus-4-10"]);
        assert_eq!(r(&hyph, &hyph[0].value, Regular), Some(s(&hyph[1].value)));
        let dated = m(&[
            "anthropic/claude-fable-5-2026-09-20",
            "anthropic/claude-fable-5-20260920",
            "anthropic/claude-fable-5",
        ]);
        assert_eq!(r(&dated, &dated[2].value, Max), None);
        assert_eq!(r(&dated, &dated[0].value, Max), None);
        let mut more = dated.clone();
        more.push(ModelOption {
            value: "anthropic/claude-fable-5.1".into(),
            provider: None,
        });
        assert_eq!(
            r(&more, &dated[0].value, Max),
            Some(s("anthropic/claude-fable-5.1"))
        );
    }

    #[test]
    fn flagship_fallback_skips_small_and_fast() {
        let g = m(&[
            "google/gemini-4-pro",
            "google/gemini-10-flash",
            "google/gemini-3-pro",
        ]);
        assert_eq!(r(&g, &g[1].value, Max), Some(s(&g[0].value)));
        let o = m(&[
            "openai/gpt-6",
            "openai/gpt-10-mini",
            "openai/gpt-11-fast",
            "openai/gpt-5.6-luna",
        ]);
        assert_eq!(r(&o, &o[3].value, Max), Some(s(&o[0].value)));
        let a = m(&[
            "anthropic/claude-opus-5",
            "anthropic/claude-haiku-10",
            "anthropic/claude-sonnet-5",
        ]);
        assert_eq!(r(&a, &a[2].value, Max), Some(s(&a[0].value)));
    }

    #[test]
    fn provider_metadata_and_unknowns() {
        let p = |v: &str, pr: &str| ModelOption {
            value: v.into(),
            provider: Some(pr.into()),
        };
        let o = [
            p("gpt-5.6-luna", "openai-codex"),
            p("gpt-6-astra", "openai"),
            p("gpt-7-astra", "openai-codex"),
        ];
        assert_eq!(r(&o, &o[0].value, Max), Some(s(&o[2].value)));
        let o2 = [
            p("openai-codex/gpt-5.6-luna", "openai"),
            p("openai/gpt-6-astra", "openai"),
        ];
        assert_eq!(r(&o2, "openai-codex/gpt-5.6-luna", Max), None);
        assert_eq!(
            r(
                &m(&["claude-opus-5", "claude-fable-5.1"]),
                "claude-opus-5",
                Max
            ),
            Some(s("claude-fable-5.1"))
        );
        for t in [Regular, Max] {
            assert_eq!(
                r(
                    &m(&["local/claude-opus-5", "local/claude-fable-6"]),
                    "local/claude-opus-5",
                    t
                ),
                None
            );
            assert_eq!(
                r(
                    &m(&["custom/model-9", "custom/model-10"]),
                    "custom/model-9",
                    t
                ),
                None
            );
        }
        assert_eq!(
            r(
                &m(&["google/gemini-3-flash", "google/gemini-4-pro"]),
                "google/gemini-3-flash",
                Regular
            ),
            None
        );
        let acc = m(&["anthropic/claude-opus-5", "anthropic/claude-sonnet-5"]);
        assert_eq!(
            r(&acc, "anthropic/claude-sonnet-5", Max),
            Some(s("anthropic/claude-opus-5"))
        );
        assert_eq!(r(&acc, "anthropic/claude-opus-5", Max), None);
        assert_eq!(r(&[], "anthropic/claude-opus-5", Max), None);
        assert_eq!(
            r(
                &m(&["openai/codex-auto-review", "openai/gpt-10-mini"]),
                "openai/gpt-5",
                Max
            ),
            None
        );
    }

    #[test]
    fn one_gap_at_a_time() {
        let good = ReadySignals {
            providers: 1,
            tts_ready: true,
            stt_ready: true,
            vault: Vault::Unlocked,
        };
        let gap = |sg: ReadySignals, asked| {
            next_gap(&readiness_checklist(sg), asked).map(|i| (i.id, i.action_label))
        };
        assert_eq!(
            gap(
                ReadySignals {
                    providers: 0,
                    tts_ready: false,
                    stt_ready: false,
                    ..good
                },
                Offer::NotYet
            ),
            Some(("provider", "Open Provider Hub"))
        );
        assert_eq!(
            gap(
                ReadySignals {
                    tts_ready: false,
                    stt_ready: false,
                    ..good
                },
                Offer::NotYet
            )
            .map(|g| g.0),
            Some("tts")
        );
        assert_eq!(
            gap(
                ReadySignals {
                    stt_ready: false,
                    ..good
                },
                Offer::NotYet
            )
            .map(|g| g.0),
            Some("stt")
        );
        assert_eq!(
            gap(
                ReadySignals {
                    vault: Vault::Locked,
                    ..good
                },
                Offer::NotYet
            ),
            Some(("vault", "Unlock"))
        );
        assert_eq!(
            gap(
                ReadySignals {
                    vault: Vault::Locked,
                    ..good
                },
                Offer::Made
            ),
            None
        );
        assert_eq!(
            gap(
                ReadySignals {
                    vault: Vault::Missing,
                    ..good
                },
                Offer::NotYet
            ),
            Some(("vault", "Set it up"))
        );
        assert_eq!(gap(good, Offer::NotYet), None);
    }

    #[test]
    fn non_ascii_ids_do_not_panic() {
        let o = m(&[
            "anthropic/claude-opus-5-\u{3b2}",
            "anthropic/claude-fable-5.1-\u{e9}t\u{e9}",
        ]);
        assert_eq!(
            r(&o, &o[0].value, Max),
            Some(s("anthropic/claude-fable-5.1-\u{e9}t\u{e9}"))
        );
    }

    #[test]
    fn restore_prior_model() {
        let o = m(&["anthropic/claude-opus-4-8", "openai-codex/gpt-5.6-terra"]);
        assert_eq!(
            restore_model(
                "anthropic/claude-opus-4-8",
                "openai-codex/gpt-5.6-terra",
                &o
            ),
            Some(s("anthropic/claude-opus-4-8"))
        );
        assert_eq!(
            restore_model("anthropic/claude-opus-4-8", "anthropic/claude-opus-4-8", &o),
            None
        );
        assert_eq!(
            restore_model("gone/model", "openai-codex/gpt-5.6-terra", &o),
            None
        );
    }
}
