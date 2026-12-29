// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which environment variable names a vault secret may take (port of `desktop/env_name_reserved.ts` and the rules of
//! `desktop/env_name_policy.ts`, ADR-0849). Every path that turns a vault entry into an environment variable asks
//! here. Pure: the vault keeps the user's answer beside the entry.
//!
//! A reserved name makes a program load code or options, sends traffic or a key elsewhere, or changes TLS trust or
//! key logging. A credential-shaped name needs no question. For any other name the user is asked once.

/// The three groups of names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum EnvNameGroup {
    /// Never put into an environment, except the names Settings > Providers configures in the global slot.
    Reserved,
    /// Shaped like a credential: no question.
    Credential,
    /// The user confirms the exact name once.
    Ask,
}

impl EnvNameGroup {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reserved => "reserved",
            Self::Credential => "credential",
            Self::Ask => "ask",
        }
    }
}

/// The user's answer for one name, stored with the entry (`nameAnswer`). Only the user's own actions set it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum NameAnswer {
    /// Use it in sessions.
    Sessions,
    /// Keep it in the vault only.
    NotSessions,
}

impl NameAnswer {
    /// The TS string literal, as the vault stores it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sessions => "sessions",
            Self::NotSessions => "not-sessions",
        }
    }

    /// The stored answer; anything else is no answer.
    pub fn parse(s: &str) -> Option<Self> {
        [Self::Sessions, Self::NotSessions]
            .into_iter()
            .find(|a| a.as_str() == s)
    }
}

/// What happens to a secret under a name now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum EnvNameState {
    /// It goes into the environment.
    In,
    /// It stays in the vault.
    Out,
    /// It stays in the vault until the user answers.
    Ask,
}

impl EnvNameState {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::In => "in",
            Self::Out => "out",
            Self::Ask => "ask",
        }
    }
}

const PREFIXES: [&str; 12] = [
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
    "NPM_CONFIG_",
    "ELECTRON_",
];

/// In order, for the search.
const NAMES: [&str; 177] = [
    "ANTHROPIC_CUSTOM_HEADERS",
    "APPDATA",
    "AWS_CONFIG_FILE",
    "AWS_PAGER",
    "AWS_SHARED_CREDENTIALS_FILE",
    "AZURE_CONFIG_DIR",
    "AZURE_OPENAI_RESOURCE_NAME",
    "BASHOPTS",
    "BASH_ENV",
    "BASH_LOADABLES_PATH",
    "BROWSER",
    "BUILDKIT_HOST",
    "BUNDLE_GEMFILE",
    "CC",
    "CFLAGS",
    "CLASSPATH",
    "CLAUDE_CODE_SHELL_PREFIX",
    "CLOUDSDK_CONFIG",
    "CLOUDSDK_PYTHON",
    "CMAKE_TOOLCHAIN_FILE",
    "COMPILER_PATH",
    "COMSPEC",
    "COREPACK_NPM_REGISTRY",
    "CPATH",
    "CPPFLAGS",
    "CURL_HOME",
    "CXX",
    "CXXFLAGS",
    "DEBUGINFOD_URLS",
    "DENO_AUTH_TOKENS",
    "DENO_CERT",
    "DOCKER_CERT_PATH",
    "DOCKER_CONFIG",
    "DOCKER_CONTEXT",
    "DOCKER_HOST",
    "DOCKER_TLS_VERIFY",
    "DOTNET_ADDITIONAL_DEPS",
    "DOTNET_ROOT",
    "DOTNET_STARTUP_HOOKS",
    "EDITOR",
    "ENV",
    "EXINIT",
    "FIRECRAWL_API_URL",
    "FPATH",
    "GCC_EXEC_PREFIX",
    "GCONV_PATH",
    "GEM_HOME",
    "GEM_PATH",
    "GH_BROWSER",
    "GH_PAGER",
    "GLIBC_TUNABLES",
    "GNUMAKEFLAGS",
    "GOAUTH",
    "GOCACHEPROG",
    "GOENV",
    "GOFLAGS",
    "GOINSECURE",
    "GONOPROXY",
    "GONOSUMDB",
    "GOPRIVATE",
    "GOPROXY",
    "GOROOT",
    "GOSUMDB",
    "GOTOOLCHAIN",
    "GRADLE_OPTS",
    "GRADLE_USER_HOME",
    "HOME",
    "HOSTALIASES",
    "INPUTRC",
    "JAVA_HOME",
    "JAVA_TOOL_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "KUBECONFIG",
    "KUBECTL_EXTERNAL_DIFF",
    "KUBE_EDITOR",
    "LDFLAGS",
    "LESSCLOSE",
    "LESSEDIT",
    "LESSKEY",
    "LESSOPEN",
    "LIBRARY_PATH",
    "LOCALAPPDATA",
    "LOCALDOMAIN",
    "LOCPATH",
    "MAKEFILES",
    "MAKEFLAGS",
    "MANOPT",
    "MANPAGER",
    "MAVEN_ARGS",
    "MAVEN_OPTS",
    "MFLAGS",
    "MNEMOPI_EMBEDDING_API_URL",
    "MODULE_PATH",
    "MYVIMRC",
    "NLSPATH",
    "NO_PROXY",
    "NULLCMD",
    "OLDPWD",
    "OLLAMA_HOST",
    "OPENAI_TTS_URL",
    "OPENSSL_CONF",
    "OPENSSL_CONF_INCLUDE",
    "OPENSSL_ENGINES",
    "OPENSSL_MODULES",
    "PAGER",
    "PATH",
    "PATHEXT",
    "PERL5DB",
    "PERL5LIB",
    "PERL5OPT",
    "PERL5SHELL",
    "PERLLIB",
    "PHPRC",
    "PHP_INI_SCAN_DIR",
    "PIP_CERT",
    "PIP_CONFIG_FILE",
    "PIP_EXTRA_INDEX_URL",
    "PIP_FIND_LINKS",
    "PIP_INDEX_URL",
    "PIP_TRUSTED_HOST",
    "PLAYWRIGHT_BROWSERS_PATH",
    "PROMPT_COMMAND",
    "PS0",
    "PS1",
    "PS4",
    "PSMODULEPATH",
    "PWD",
    "READNULLCMD",
    "RELAY_FIRESTORE_URL",
    "RELAY_JWKS_URL",
    "RELAY_METADATA_TOKEN_URL",
    "RES_OPTIONS",
    "RUBYLIB",
    "RUBYOPT",
    "RUSTC",
    "RUSTC_WORKSPACE_WRAPPER",
    "RUSTC_WRAPPER",
    "RUSTDOC",
    "RUSTDOCFLAGS",
    "RUSTFLAGS",
    "RUSTUP_DIST_SERVER",
    "RUSTUP_TOOLCHAIN",
    "RUSTUP_UPDATE_ROOT",
    "SCANNER_PYTHON",
    "SHELL",
    "SHELLOPTS",
    "SSH_ASKPASS",
    "SSH_AUTH_SOCK",
    "SSH_SK_PROVIDER",
    "SSLKEYLOGFILE",
    "SUDO_ASKPASS",
    "SYSTEMROOT",
    "TEMP",
    "TF_CLI_CONFIG_FILE",
    "TF_PLUGIN_CACHE_DIR",
    "TMP",
    "TMPDIR",
    "USERPROFILE",
    "UV_CONFIG_FILE",
    "UV_DEFAULT_INDEX",
    "UV_EXTRA_INDEX_URL",
    "UV_FIND_LINKS",
    "UV_INDEX",
    "UV_INDEX_URL",
    "UV_INSECURE_HOST",
    "UV_PYTHON",
    "VIMINIT",
    "VIMRUNTIME",
    "VISUAL",
    "WGETRC",
    "WINDIR",
    "XDG_CONFIG_HOME",
    "YARN_NPM_REGISTRY_SERVER",
    "YARN_RC_FILENAME",
    "YARN_YARN_PATH",
    "ZDOTDIR",
    "_JAVA_OPTIONS",
];

/// Credential names under a reserved prefix: setup-node's npm token, a git token, `LaunchDarkly`'s SDK key.
const FREE: [&str; 3] = ["NODE_AUTH_TOKEN", "GIT_TOKEN", "LD_SDK_KEY"];

/// The primary key of every provider Settings lists (`GATEWAY`, `MAJORS`, `OTHERS` of `desktop/auth_status.ts`).
const PROVIDER_KEYS: [&str; 18] = [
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
const PROVIDER_FIELDS: [&str; 13] = [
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

/// The provider key slots: the only names an agent's request may store for every workspace.
pub fn provider_key_envs() -> impl Iterator<Item = &'static str> {
    PROVIDER_KEYS.into_iter()
}

/// Every name Settings > Providers configures: the primary keys and each provider's extra fields.
pub fn provider_config_envs() -> impl Iterator<Item = &'static str> {
    PROVIDER_KEYS.into_iter().chain(PROVIDER_FIELDS)
}

fn is_provider_config_env(name: &str) -> bool {
    PROVIDER_KEYS.contains(&name) || PROVIDER_FIELDS.contains(&name)
}

/// Is this an environment variable name the vault takes (`isEnvName`)?
pub fn is_env_name(name: &str) -> bool {
    name.len() <= 128
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && name.bytes().next().is_some_and(|b| !b.is_ascii_digit())
}

/// Families of names, each from one documentation page of its tool. `n` is in capitals.
fn in_reserved_family(n: &str) -> bool {
    // LUA_INIT, LUA_PATH and LUA_CPATH with their _5_x forms.
    let lua = |rest: &str| {
        ["INIT", "PATH", "CPATH"].iter().any(|v| {
            rest.strip_prefix(v).is_some_and(|version| {
                let mut parts = version.split('_');
                let number = |p: Option<&str>| {
                    p.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
                };
                version.is_empty()
                    || (parts.next() == Some("")
                        && number(parts.next())
                        && number(parts.next())
                        && parts.next().is_none())
            })
        })
    };
    // Every CARGO_ name configures the build, except the registry tokens.
    let cargo = |rest: &str| {
        let token = rest == "REGISTRY_TOKEN"
            || rest
                .strip_prefix("REGISTRIES_")
                .and_then(|r| r.strip_suffix("_TOKEN"))
                .is_some_and(|registry| !registry.is_empty());
        !token
    };
    let dotnet = |rest: &str| rest.starts_with("PROFILER") || rest.starts_with("ENABLE_PROFILING");
    n.strip_prefix("LUA_").is_some_and(lua)
        || n.strip_prefix("CARGO_").is_some_and(cargo)
        || n.strip_prefix("CORECLR_").is_some_and(dotnet)
        || n.strip_prefix("COR_").is_some_and(dotnet)
        || n.strip_prefix("CGO_").is_some_and(|r| r.contains("FLAGS"))
        || n.strip_prefix("PLAYWRIGHT_").is_some_and(|r| {
            r == "DOWNLOAD_HOST" || (r.len() > 14 && r.ends_with("_DOWNLOAD_HOST"))
        })
        || n.starts_with("TF_CLI_ARGS")
        || n.starts_with("CLOUDSDK_API_ENDPOINT_OVERRIDES_")
}

/// True for a name no vault secret may set for a session or the engine. Matched in any letter case, because Windows
/// names are.
pub fn is_reserved_env_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    let n = n.as_str();
    let endings = [
        "_PROXY",
        "_BASE_URL",
        "_ENDPOINT",
        "_API_BASE",
        "_INCLUDE_PATH",
    ];
    !FREE.contains(&n)
        && (PREFIXES.iter().any(|p| n.starts_with(p))
            || NAMES.binary_search(&n).is_ok()
            || endings.iter().any(|e| n.ends_with(e))
            || n.contains("_CA_")
            || n.contains("_ENDPOINT_URL")
            || in_reserved_family(n))
}

/// A name that is, or ends in `_`, KEY, TOKEN, SECRET, PASSWORD or PASSWD, and a few more (`CREDENTIAL_NAME`).
fn is_credential_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    let last = n.rsplit('_').next().unwrap_or_default();
    matches!(last, "KEY" | "TOKEN" | "SECRET" | "PASSWORD" | "PASSWD")
        || n.ends_with("_PWD")
        || n.ends_with("_ACCESS_KEY_ID")
        || matches!(n.as_str(), "PGPASSWORD" | "SECRET_KEY_BASE")
}

/// The group of a name.
pub fn env_name_group(name: &str) -> EnvNameGroup {
    if is_reserved_env_name(name) {
        EnvNameGroup::Reserved
    } else if is_credential_name(name) {
        EnvNameGroup::Credential
    } else {
        EnvNameGroup::Ask
    }
}

/// The line the request dialog and the `.env` import show for a name that is not shaped like a credential.
pub fn unusual_secret_name_text(name: &str) -> Option<String> {
    (!is_credential_name(name)).then(|| {
        format!(
            "{name} is not a usual name for a secret. Allow it only if you know this program needs it."
        )
    })
}

/// May a secret of one workspace (`ws:`) go into a session under `name`, given the user's stored answer? A text that is
/// no variable name never does.
pub fn workspace_name_state(name: &str, answer: Option<NameAnswer>) -> EnvNameState {
    if !is_env_name(name) {
        return EnvNameState::Out;
    }
    match (env_name_group(name), answer) {
        (EnvNameGroup::Reserved, _) | (EnvNameGroup::Ask, Some(NameAnswer::NotSessions)) => {
            EnvNameState::Out
        }
        (EnvNameGroup::Credential, _) | (EnvNameGroup::Ask, Some(NameAnswer::Sessions)) => {
            EnvNameState::In
        }
        (EnvNameGroup::Ask, None) => EnvNameState::Ask,
    }
}

/// The provider fields that need the user's yes: the reserved names, and the file Google credentials are read from.
fn needs_yes(name: &str) -> bool {
    is_reserved_env_name(name) || name == "GOOGLE_APPLICATION_CREDENTIALS"
}

/// The same for a secret saved for every workspace (`key:<name>`). A name Settings > Providers configures needs no
/// answer, except one that steers where the provider's traffic goes or which file is trusted (a reserved name, or the file Google credentials are read
/// from): that one
/// goes in with the user's yes, which Settings gives when the user saves the field, and a value from a restore, a pull
/// or an agent's request is asked once.
pub fn global_name_state(name: &str, answer: Option<NameAnswer>) -> EnvNameState {
    match (is_provider_config_env(name), answer) {
        (false, _) => workspace_name_state(name, answer),
        (true, Some(NameAnswer::Sessions)) => EnvNameState::In,
        (true, _) if !needs_yes(name) => EnvNameState::In,
        (true, Some(NameAnswer::NotSessions)) => EnvNameState::Out,
        (true, None) => EnvNameState::Ask,
    }
}

/// May the workspace slot hold `name` at all (after the user's yes, for a name that asks)?
pub fn may_hold_workspace_env(name: &str) -> bool {
    is_env_name(name) && !is_reserved_env_name(name)
}

/// May the global slot hold `name` at all?
pub fn may_hold_global_env(name: &str) -> bool {
    is_provider_config_env(name) || may_hold_workspace_env(name)
}

/// Does the user's click on a question answer this entry? Only when the entry still holds the name the question showed
/// and still waits: a question covers exactly what it listed, and a name is asked once. `state` is the entry's state in
/// its slot now.
pub fn answer_applies(shown: &str, held: &str, state: EnvNameState) -> bool {
    shown == held && state == EnvNameState::Ask
}
