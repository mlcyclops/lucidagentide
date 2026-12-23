// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which environment variable names a vault secret may take (port of `env_name_policy.ts`). Every path
//! that turns a vault entry into an environment variable asks here.
//!
//! A reserved name steers the process, the agent runtime, the network path or LUCID, so setting it would
//! change what runs or where traffic goes. The one exception is a name Settings > Providers configures:
//! the user typed it there.
//!
//! Stricter than the original: the `STRICTER_*` names are reserved as well, and every `CARGO_` name
//! that is not a registry token.

use std::collections::BTreeSet;

use crate::vault_types::is_env_name;

const RESERVED_PREFIXES: [&str; 10] = [
    "LUCID_",
    "OMP_",
    "PI_",
    "BUN_",
    "NODE_",
    "GIT_",
    "PYTHON",
    "SSL_CERT_",
    "DYLD_",
    "LD_",
];
const RESERVED_NAMES: [&str; 17] = [
    "PATH",
    "PATHEXT",
    "HOME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "SYSTEMROOT",
    "WINDIR",
    "COMSPEC",
    "TEMP",
    "TMP",
    "TMPDIR",
    "SHELL",
    "BASH_ENV",
    "ENV",
    "PROMPT_COMMAND",
    "NO_PROXY",
];
const RESERVED_SUFFIXES: [&str; 3] = ["_PROXY", "_BASE_URL", "_ENDPOINT"];

const STRICTER_PREFIXES: [&str; 4] = ["NPM_CONFIG_", "ELECTRON_", "CORECLR_", "LUA_INIT"];
const STRICTER_NAMES: [&str; 51] = [
    "ANTHROPIC_CUSTOM_HEADERS",
    "AWS_CONFIG_FILE",
    "BASHOPTS",
    "BROWSER",
    "CLASSPATH",
    "DOCKER_HOST",
    "DOTNET_STARTUP_HOOKS",
    "EDITOR",
    "GCONV_PATH",
    "GNUMAKEFLAGS",
    "GOENV",
    "GOFLAGS",
    "GOPROXY",
    "GOTOOLCHAIN",
    "GRADLE_OPTS",
    "JAVA_HOME",
    "_JAVA_OPTIONS",
    "JAVA_TOOL_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "KUBECONFIG",
    "LESSCLOSE",
    "LESSOPEN",
    "MAKEFILES",
    "MAKEFLAGS",
    "MANPAGER",
    "MAVEN_OPTS",
    "OPENAI_TTS_URL",
    "OPENSSL_CONF",
    "OPENSSL_ENGINES",
    "OPENSSL_MODULES",
    "PAGER",
    "PERL5DB",
    "PERL5LIB",
    "PERL5OPT",
    "PHP_INI_SCAN_DIR",
    "PIP_CONFIG_FILE",
    "PS4",
    "PSMODULEPATH",
    "RUBYLIB",
    "RUBYOPT",
    "RUSTC",
    "RUSTC_WORKSPACE_WRAPPER",
    "RUSTC_WRAPPER",
    "RUSTFLAGS",
    "SHELLOPTS",
    "SSH_ASKPASS",
    "SSLKEYLOGFILE",
    "SUDO_ASKPASS",
    "VISUAL",
    "XDG_CONFIG_HOME",
    "ZDOTDIR",
];
const STRICTER_SUFFIXES: [&str; 5] = ["_API_BASE", "_BROWSER", "_EDITOR", "_INDEX_URL", "_PAGER"];
const STRICTER_INFIXES: [&str; 1] = ["_ENDPOINT_URL"];

/// The primary key env of every provider in `auth_status.ts` (`GATEWAY`, `MAJORS`, `OTHERS`).
const PROVIDER_KEY_ENVS: [&str; 18] = [
    "ASKSAGE_API_KEY",
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "ANTHROPIC_API_KEY",
    "XAI_API_KEY",
    "AZURE_OPENAI_API_KEY",
    "GOOGLE_CLOUD_API_KEY",
    "PERPLEXITY_API_KEY",
    "AWS_BEARER_TOKEN_BEDROCK",
    "OPENROUTER_API_KEY",
    "DEEPSEEK_API_KEY",
    "MOONSHOT_API_KEY",
    "QWEN_PORTAL_API_KEY",
    "ZAI_API_KEY",
    "MINIMAX_API_KEY",
    "GROQ_API_KEY",
    "ELEVENLABS_API_KEY",
    "TYPESAFE_API_KEY",
];
/// The extra fields of those providers.
const PROVIDER_FIELD_ENVS: [&str; 13] = [
    "AZURE_OPENAI_AUTH_MODE",
    "AZURE_OPENAI_CLIENT_ID",
    "AZURE_OPENAI_RESOURCE_NAME",
    "AZURE_OPENAI_BASE_URL",
    "AZURE_OPENAI_API_VERSION",
    "AZURE_OPENAI_DEPLOYMENT_NAME_MAP",
    "GOOGLE_CLOUD_PROJECT",
    "GOOGLE_CLOUD_LOCATION",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "NODE_EXTRA_CA_CERTS",
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_REGION",
];

/// True for a name no vault secret may set for a session or the engine. Matched in any letter case,
/// because Windows env names are.
pub fn is_reserved_env_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    let prefixed = |all: &[&str]| all.iter().any(|p| n.starts_with(p));
    let suffixed = |all: &[&str]| all.iter().any(|s| n.ends_with(s));
    prefixed(&RESERVED_PREFIXES)
        || prefixed(&STRICTER_PREFIXES)
        || RESERVED_NAMES.contains(&n.as_str())
        || STRICTER_NAMES.contains(&n.as_str())
        || suffixed(&RESERVED_SUFFIXES)
        || suffixed(&STRICTER_SUFFIXES)
        || n.contains("_CA_")
        || STRICTER_INFIXES.iter().any(|i| n.contains(i))
        || (n.starts_with("CARGO_") && !is_cargo_registry_token(&n))
}

/// The `CARGO_` names that hold a credential; every other one configures the build.
fn is_cargo_registry_token(n: &str) -> bool {
    n == "CARGO_REGISTRY_TOKEN" || (n.starts_with("CARGO_REGISTRIES_") && n.ends_with("_TOKEN"))
}

/// The provider key slots (`key:<ENV>`): the only names an agent may store as a global env secret.
pub fn provider_key_envs() -> BTreeSet<&'static str> {
    BTreeSet::from(PROVIDER_KEY_ENVS)
}

/// Every env name Settings > Providers configures: the primary keys plus each provider's extra fields.
pub fn provider_config_envs() -> BTreeSet<&'static str> {
    PROVIDER_KEY_ENVS
        .into_iter()
        .chain(PROVIDER_FIELD_ENVS)
        .collect()
}

/// May the engine put the vault's `key:<name>` value into its own environment, which every later child
/// inherits?
pub fn may_hold_global_env(name: &str) -> bool {
    is_env_name(name)
        && (!is_reserved_env_name(name)
            || PROVIDER_KEY_ENVS.contains(&name)
            || PROVIDER_FIELD_ENVS.contains(&name))
}

/// May a workspace-scoped secret (`ws:`) be injected into a session's env under `name`?
pub fn may_hold_workspace_env(name: &str) -> bool {
    is_env_name(name) && !is_reserved_env_name(name)
}
