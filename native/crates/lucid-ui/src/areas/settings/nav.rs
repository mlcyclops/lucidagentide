// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Settings window's navigation data (`desktop/renderer/settings_nav.ts`, P-SETUX.1, ADR-0615):
//! the category map, the deep-link resolver and the search. Pure: no egui, no engine.
//!
//! Ids are the original's strings (`"vault"`, `"security"`), so deep links and saved preferences
//! read the same in both apps.

/// Which surface Settings opens as (`window` by default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum SettingsLayout {
    /// A large window with the categories on the left.
    #[default]
    Window,
    /// A full-height panel on the right with the categories in a row on top.
    Panel,
}

impl SettingsLayout {
    /// The original's value (`"window"` or `"panel"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::Panel => "panel",
        }
    }
}

/// `SETTINGS_LAYOUT_KEY` and `SETTINGS_CAT_KEY` of `settings_nav.ts`.
pub(super) const LAYOUT_KEY: &str = "lucid.settings.layout";
pub(super) const CAT_KEY: &str = "lucid.settings.category";

/// `parseSettingsLayout`: `"panel"` is the panel, anything else (case-sensitive) the window.
pub fn parse_settings_layout(raw: &str) -> SettingsLayout {
    if raw == "panel" {
        SettingsLayout::Panel
    } else {
        SettingsLayout::Window
    }
}

/// One category of the left-hand list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct SettingsCategory {
    /// Stable id (`"security"`).
    pub id: &'static str,
    /// One-line label.
    pub label: &'static str,
    /// Kit icon name.
    pub icon: &'static str,
    /// The nav tip's description.
    pub blurb: &'static str,
}

/// One card of a category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct SettingsSection {
    /// Stable card id (`"vault"`), also the deep-link target.
    pub sec: &'static str,
    /// The category it lives in.
    pub cat: &'static str,
    /// Card title.
    pub title: &'static str,
    /// The muted text after the title (may be empty).
    pub sub: &'static str,
    /// Extra search words.
    pub keywords: &'static [&'static str],
    /// A helper strip with no header of its own (the `AskSage` quota bar): drawn, never listed or
    /// searched.
    pub unlisted: bool,
}

const fn cat(
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    blurb: &'static str,
) -> SettingsCategory {
    SettingsCategory {
        id,
        label,
        icon,
        blurb,
    }
}

/// Every category, in nav order.
pub const SETTINGS_CATEGORIES: &[SettingsCategory] = &[
    cat("overview", "Overview", "gauge", "What's connected"),
    cat(
        "workspace",
        "Workspace & profile",
        "folder",
        "Folder, name, personalization",
    ),
    cat(
        "models",
        "Models & providers",
        "spark",
        "Providers, gateway, local models",
    ),
    cat(
        "connectors",
        "Connectors",
        "plugins",
        "MCP servers and remote agents",
    ),
    cat("knowledge", "Knowledge", "graph", "Semantic search"),
    cat(
        "security",
        "Security & secrets",
        "shield",
        "Vault, .env import, whitelist",
    ),
    cat("voice", "Voice", "volume", "Read aloud and dictation"),
    cat(
        "appearance",
        "Appearance",
        "eye",
        "Theme, background, layout",
    ),
    cat("developer", "Developer", "logs", "Logs and diagnostics"),
];

const fn sec(
    sec: &'static str,
    cat: &'static str,
    title: &'static str,
    sub: &'static str,
    keywords: &'static [&'static str],
) -> SettingsSection {
    SettingsSection {
        sec,
        cat,
        title,
        sub,
        keywords,
        unlisted: false,
    }
}

/// Every card, in display order within its category.
pub const SETTINGS_SECTIONS: &[SettingsSection] = &[
    sec(
        "overview",
        "overview",
        "What's connected",
        "status at a glance",
        &["status", "connected", "overview", "health", "summary"],
    ),
    sec(
        "workspace",
        "workspace",
        "Workspace",
        "folder, clone, git",
        &[
            "folder",
            "project",
            "repo",
            "repository",
            "clone",
            "git",
            "token",
            "pat",
            "recent",
            "browse",
            "directory",
        ],
    ),
    sec(
        "profile",
        "workspace",
        "Profile",
        "name and work email",
        &[
            "name",
            "username",
            "email",
            "attribution",
            "identity",
            "role",
            "account",
        ],
    ),
    sec(
        "personal",
        "workspace",
        "Personalization",
        "private, encrypted, opt-in",
        &[
            "memory",
            "knowledge graph",
            "kg",
            "passphrase",
            "import",
            "history",
            "chatgpt",
            "claude",
            "gemini",
            "cui",
            "unlock",
            "windows hello",
            "touch id",
        ],
    ),
    sec(
        "providers",
        "models",
        "Providers",
        "U.S. frontier, key or OAuth",
        &[
            "api key",
            "oauth",
            "sign in",
            "login",
            "anthropic",
            "claude",
            "openai",
            "chatgpt",
            "gemini",
            "google",
            "grok",
            "xai",
            "copilot",
            "azure",
            "bedrock",
            "vertex",
            "model",
            "account",
        ],
    ),
    sec(
        "asksage",
        "models",
        "AskSage gov gateway",
        "accredited proxy",
        &[
            "asksage",
            "gov",
            "government",
            "cui",
            "lockdown",
            "gateway",
            "datasets",
            "persona",
            "rag",
            "civ",
        ],
    ),
    SettingsSection {
        sec: "asksageQuota",
        cat: "models",
        title: "AskSage monthly tokens",
        sub: "",
        keywords: &[],
        unlisted: true,
    },
    sec(
        "localProviders",
        "models",
        "Local Providers",
        "self-hosted, Ollama, vLLM, VPN",
        &[
            "local",
            "self-hosted",
            "ollama",
            "vllm",
            "lm studio",
            "llama",
            "offline",
            "air-gap",
            "endpoint",
            "tool output window",
        ],
    ),
    sec(
        "others",
        "models",
        "More providers",
        "third-party, non-U.S., custom",
        &[
            "third-party",
            "openrouter",
            "mistral",
            "deepseek",
            "custom",
            "open models",
        ],
    ),
    sec(
        "sovereignty",
        "models",
        "Restricted-origin models",
        "data sovereignty",
        &[
            "china",
            "sovereignty",
            "restricted",
            "qwen",
            "deepseek",
            "acknowledge",
        ],
    ),
    sec(
        "subagents",
        "models",
        "Subagents",
        "per-call model",
        &["subagent", "task", "delegate", "per call", "model"],
    ),
    sec(
        "judgment",
        "models",
        "Judgment",
        "Jev and your models",
        &[
            "judge", "judgment", "jev", "typesafe", "verdict", "ban list",
        ],
    ),
    sec(
        "compression",
        "models",
        "Token compression",
        "headroom, on-device",
        &["headroom", "compression", "tokens", "context", "savings"],
    ),
    sec(
        "mcpQuick",
        "connectors",
        "Quick connect",
        "official MCP servers",
        &[
            "mcp", "connect", "catalog", "github", "slack", "notion", "linear", "cloud", "saas",
            "social", "official", "oauth",
        ],
    ),
    sec(
        "mcp",
        "connectors",
        "MCP connectors",
        "model context protocol",
        &[
            "mcp",
            "server",
            "connector",
            "tools",
            "sse",
            "http",
            "bearer",
            "token",
        ],
    ),
    sec(
        "agents",
        "connectors",
        "Remote agents",
        "hermes, openclaw, ACP firewall",
        &["remote", "agent", "hermes", "openclaw", "acp", "firewall"],
    ),
    sec(
        "browserRelay",
        "connectors",
        "Chrome browser relay",
        "drive your own Chrome",
        &[
            "chrome",
            "browser",
            "relay",
            "extension",
            "native messaging",
            "native host",
            "intune",
            "sh.omp.browser",
            "extension id",
            "allowlist",
        ],
    ),
    sec(
        "embeddings",
        "knowledge",
        "Semantic search",
        "knowledge RAG, your own embeddings",
        &[
            "embeddings",
            "semantic",
            "rag",
            "vector",
            "ollama",
            "nomic",
            "reindex",
            "knowledge",
        ],
    ),
    sec(
        "vault",
        "security",
        "Credential vault",
        "names only, encrypted backup",
        &[
            "vault",
            "credentials",
            "secrets",
            "keys",
            "rotate",
            "backup",
            "dpapi",
            "keychain",
        ],
    ),
    sec(
        "vaultDest",
        "security",
        "Vault destinations (Enterprise)",
        "push and pull secrets",
        &[
            "vault",
            "destination",
            "enterprise",
            "hashicorp",
            "azure key vault",
            "aws secrets",
            "push",
            "pull",
        ],
    ),
    sec(
        "vaultEnv",
        "security",
        "Import from .env",
        "workspace secrets, names only",
        &[".env", "env", "dotenv", "import", "secrets"],
    ),
    sec(
        "whitelist",
        "security",
        "Network Whitelist",
        "domains, IPs, trust-scoped",
        &[
            "network",
            "whitelist",
            "allowlist",
            "domain",
            "ip",
            "cidr",
            "egress",
            "firewall",
        ],
    ),
    sec(
        "voice",
        "voice",
        "Voice",
        "TTS, STT, ElevenLabs",
        &[
            "voice",
            "speech",
            "tts",
            "stt",
            "dictation",
            "read aloud",
            "elevenlabs",
            "whisper",
            "microphone",
            "mic",
        ],
    ),
    sec(
        "theme",
        "appearance",
        "Theme",
        "light and dark",
        &["theme", "dark", "light", "color", "season", "holiday"],
    ),
    sec(
        "appearance",
        "appearance",
        "Chat background",
        "personalize",
        &["background", "image", "wallpaper", "ambient", "flashlight"],
    ),
    sec(
        "chatScroll",
        "appearance",
        "Chat scrolling",
        "follow, agent switching",
        &["scroll", "follow", "spoke", "switch"],
    ),
    sec(
        "workingStatus",
        "appearance",
        "Working status",
        "one line, details, estimate",
        &["status", "progress", "estimate", "eta", "footer"],
    ),
    sec(
        "notifications",
        "appearance",
        "Notifications",
        "needs you, sound, per kind",
        &[
            "notifications",
            "notify",
            "needs you",
            "bell",
            "sound",
            "approval",
            "stuck",
            "finished",
            "done",
            "alert",
        ],
    ),
    sec(
        "miniLucid",
        "appearance",
        "Mini Lucid",
        "the prompt-bar mascot",
        &["mascot", "mini", "lucid", "suggestions", "sight"],
    ),
    sec(
        "floatingAgents",
        "appearance",
        "Floating Agents",
        "buddies over the composers",
        &["buddy", "floating", "agents", "ideas", "suggestions"],
    ),
    sec(
        "trivia",
        "appearance",
        "Trivia Wire",
        "status-bar game",
        &["trivia", "game", "ticker", "points"],
    ),
    sec(
        "settingsLayout",
        "appearance",
        "Settings window",
        "window or side panel",
        &["settings", "layout", "flyout", "panel", "window", "dialog"],
    ),
    sec(
        "developer",
        "developer",
        "Developer",
        "logs, diagnostics",
        &["developer", "logs", "diagnostics", "debug", "telemetry"],
    ),
];

/// `isSettingsCat`: whether `v` names a category (case-sensitive).
pub fn is_settings_cat(v: &str) -> bool {
    SETTINGS_CATEGORIES.iter().any(|c| c.id == v)
}

/// `parseSettingsCat`: the category `raw` names, if it names one.
pub fn parse_settings_cat(raw: &str) -> Option<&'static str> {
    SETTINGS_CATEGORIES
        .iter()
        .find(|c| c.id == raw)
        .map(|c| c.id)
}

/// `settingsCategory`: the category with id `cat`.
pub fn settings_category(cat: &str) -> Option<&'static SettingsCategory> {
    SETTINGS_CATEGORIES.iter().find(|c| c.id == cat)
}

/// The section with id `sec`.
pub fn section(sec: &str) -> Option<&'static SettingsSection> {
    SETTINGS_SECTIONS.iter().find(|s| s.sec == sec)
}

/// `sectionsOf`: the sections of `cat`, in display order (unlisted ones included: they draw).
pub fn sections_of(cat: &str) -> impl Iterator<Item = &'static SettingsSection> + '_ {
    SETTINGS_SECTIONS.iter().filter(move |s| s.cat == cat)
}

/// Where a deep link lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct SettingsTarget {
    /// The category to show.
    pub cat: &'static str,
    /// The card to expand and scroll to, if the target named one.
    pub sec: Option<&'static str>,
}

/// `resolveSettingsTarget`: a card id resolves to its category and that card; a category id to
/// the category alone; anything unknown to the Overview (never a blank pane).
pub fn resolve_settings_target(target: &str) -> SettingsTarget {
    if let Some(s) = section(target) {
        return SettingsTarget {
            cat: s.cat,
            sec: Some(s.sec),
        };
    }
    SettingsTarget {
        cat: parse_settings_cat(target).unwrap_or("overview"),
        sec: None,
    }
}

/// `searchSettings`: listed sections whose title, sub, keywords or category label contain EVERY
/// whitespace-separated word of `query` (case-insensitive). Title matches rank first (title
/// starting with the first word, then title holding every word), then the rest; display order
/// breaks ties. An empty query has no results.
pub fn search_settings(query: &str) -> Vec<&'static SettingsSection> {
    let q = query.to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    let Some(first) = words.first() else {
        return Vec::new();
    };
    let mut hits: Vec<(u8, usize, &'static SettingsSection)> = Vec::new();
    for (i, s) in SETTINGS_SECTIONS.iter().enumerate() {
        if s.unlisted {
            continue;
        }
        let title = s.title.to_lowercase();
        let label = settings_category(s.cat).map_or(String::new(), |c| c.label.to_lowercase());
        let mut hay = vec![title.clone(), s.sub.to_lowercase()];
        hay.extend(s.keywords.iter().map(|k| (*k).to_owned()));
        hay.push(label);
        let hay = hay.join(" \u{0} ");
        if !words.iter().all(|w| hay.contains(w)) {
            continue;
        }
        let rank = if title.starts_with(first) {
            0
        } else if words.iter().all(|w| title.contains(w)) {
            1
        } else {
            2
        };
        hits.push((rank, i, s));
    }
    hits.sort_by_key(|&(rank, i, _)| (rank, i));
    hits.into_iter().map(|(_, _, s)| s).collect()
}
