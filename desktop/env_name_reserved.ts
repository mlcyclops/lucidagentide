// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/env_name_reserved.ts
//
// The reserved environment variable names (ADR-0849), with no imports so the engine (env_name_policy.ts)
// and the renderer (the vault card) read the one list. A reserved name makes a program load code or
// options, sends traffic or a key elsewhere, or changes TLS trust or key logging. Matched in any letter
// case. CARGO_* is reserved except the registry tokens; NODE_AUTH_TOKEN, GIT_TOKEN and LD_SDK_KEY are free.
// desktop/fixtures/policy_cases/env_names.json holds the cases both engines check.

const PREFIXES = ["LUCID_", "OMP_", "PI_", "BUN_", "NODE_", "GIT_", "PYTHON", "SSL_CERT_", "DYLD_", "LD_", "NPM_CONFIG_", "ELECTRON_"];

const NAMES = (
  "PATH PATHEXT HOME USERPROFILE APPDATA LOCALAPPDATA SYSTEMROOT WINDIR COMSPEC TEMP TMP TMPDIR SHELL BASH_ENV ENV " +
  "PROMPT_COMMAND NO_PROXY PWD OLDPWD " +
  "ANTHROPIC_CUSTOM_HEADERS AWS_PAGER GH_BROWSER GH_PAGER GNUMAKEFLAGS BASH_LOADABLES_PATH CLAUDE_CODE_SHELL_PREFIX CLOUDSDK_PYTHON COREPACK_NPM_REGISTRY GLIBC_TUNABLES " +
  "GOAUTH GOCACHEPROG GOROOT MODULE_PATH NULLCMD READNULLCMD PERL5SHELL PIP_FIND_LINKS SSH_SK_PROVIDER " +
  "UV_FIND_LINKS UV_INSECURE_HOST SCANNER_PYTHON AZURE_OPENAI_RESOURCE_NAME MNEMOPI_EMBEDDING_API_URL FIRECRAWL_API_URL " +
  "OPENAI_TTS_URL RELAY_FIRESTORE_URL RELAY_JWKS_URL RELAY_METADATA_TOKEN_URL " +
  "AWS_CONFIG_FILE BUNDLE_GEMFILE AWS_SHARED_CREDENTIALS_FILE AZURE_CONFIG_DIR BASHOPTS BROWSER BUILDKIT_HOST " +
  "CC CFLAGS " +
  "CLASSPATH CLOUDSDK_CONFIG CMAKE_TOOLCHAIN_FILE " +
  "COMPILER_PATH CPATH CPPFLAGS CURL_HOME CXX CXXFLAGS " +
  "DEBUGINFOD_URLS DENO_AUTH_TOKENS DENO_CERT DOCKER_CERT_PATH DOCKER_CONFIG DOCKER_CONTEXT " +
  "DOCKER_HOST DOCKER_TLS_VERIFY DOTNET_ADDITIONAL_DEPS DOTNET_ROOT DOTNET_STARTUP_HOOKS EDITOR EXINIT " +
  "FPATH GCC_EXEC_PREFIX GCONV_PATH GEM_HOME GEM_PATH GOENV GOFLAGS GOINSECURE GONOPROXY GONOSUMDB " +
  "GOPRIVATE GOPROXY GOSUMDB GOTOOLCHAIN GRADLE_OPTS GRADLE_USER_HOME HOSTALIASES INPUTRC JAVA_HOME " +
  "JAVA_TOOL_OPTIONS JDK_JAVA_OPTIONS KUBECONFIG KUBECTL_EXTERNAL_DIFF KUBE_EDITOR LDFLAGS LESSCLOSE " +
  "LESSEDIT LESSKEY LESSOPEN LIBRARY_PATH LOCALDOMAIN LOCPATH MAKEFILES MAKEFLAGS MANOPT MANPAGER " +
  "MAVEN_ARGS MAVEN_OPTS MFLAGS MYVIMRC NLSPATH OLLAMA_HOST OPENSSL_CONF OPENSSL_CONF_INCLUDE " +
  "OPENSSL_ENGINES OPENSSL_MODULES PAGER PERL5DB PERL5LIB PERL5OPT PERLLIB PHPRC PHP_INI_SCAN_DIR PIP_CERT " +
  "PIP_CONFIG_FILE PIP_EXTRA_INDEX_URL PIP_INDEX_URL PIP_TRUSTED_HOST PLAYWRIGHT_BROWSERS_PATH " +
  "PS0 PS1 PS4 PSMODULEPATH RES_OPTIONS RUBYLIB RUBYOPT RUSTC " +
  "RUSTC_WORKSPACE_WRAPPER RUSTC_WRAPPER RUSTDOC RUSTDOCFLAGS RUSTFLAGS RUSTUP_DIST_SERVER " +
  "RUSTUP_TOOLCHAIN RUSTUP_UPDATE_ROOT SHELLOPTS SSH_ASKPASS SSH_AUTH_SOCK SSLKEYLOGFILE SUDO_ASKPASS " +
  "TF_CLI_CONFIG_FILE TF_PLUGIN_CACHE_DIR UV_CONFIG_FILE UV_DEFAULT_INDEX UV_EXTRA_INDEX_URL " +
  "UV_INDEX UV_INDEX_URL UV_PYTHON VIMINIT VIMRUNTIME VISUAL WGETRC XDG_CONFIG_HOME " +
  "YARN_NPM_REGISTRY_SERVER YARN_RC_FILENAME YARN_YARN_PATH ZDOTDIR _JAVA_OPTIONS"
).split(" ");

/** Families, each from one documentation page: Lua (manual: LUA_INIT, LUA_PATH, LUA_CPATH and their _5_x
 *  forms), cgo (go command: CGO_*FLAGS), gcc (*_INCLUDE_PATH), Terraform (TF_CLI_ARGS and TF_CLI_ARGS_<cmd>),
 *  .NET profilers (CORECLR_* / COR_PROFILER*, CORECLR_ENABLE_PROFILING), gcloud
 *  (CLOUDSDK_API_ENDPOINT_OVERRIDES_<API>), Playwright (PLAYWRIGHT_[<BROWSER>_]DOWNLOAD_HOST). */
const FAMILIES = [
  "^LUA_(INIT|PATH|CPATH)(_\\d+_\\d+)?$", "^CGO_\\w*FLAGS", "_INCLUDE_PATH$", "^TF_CLI_ARGS", "^(CORECLR|COR)_(PROFILER|ENABLE_PROFILING)",
  "^CLOUDSDK_API_ENDPOINT_OVERRIDES_", "^PLAYWRIGHT_(\\w+_)?DOWNLOAD_HOST$",
];

const RESERVED_ENV_RE = new RegExp(
  `^(${PREFIXES.join("|")})|^CARGO_(?!REGISTRY_TOKEN$|REGISTRIES_\\w+_TOKEN$)|^(${NAMES.join("|")})$|${FAMILIES.join("|")}|_PROXY$|_BASE_URL$|_ENDPOINT$|_API_BASE$|_CA_|_ENDPOINT_URL`,
  "i",
);
/** Credential names under a reserved prefix: setup-node's npm token, a git token, LaunchDarkly's SDK key. */
const FREE = /^(NODE_AUTH_TOKEN|GIT_TOKEN|LD_SDK_KEY)$/i;

/** True for a name no vault secret may set for a session or the engine (see the header). */
export function isReservedEnvName(name: string): boolean {
  return !FREE.test(name) && RESERVED_ENV_RE.test(name);
}

/** The endings of a credential-shaped name that child_env.ts scrubs from a child's env. */
export const KEY_SHAPE = /(_API_KEY|_TOKEN|_SECRET|_SECRET_KEY|_PASSWORD|_ACCESS_KEY|_ACCESS_KEY_ID)$/i;

/** ADR-0849: names that count as a credential and need no question (unless reserved): a name that is, or
 *  ends in `_`, KEY, TOKEN, SECRET, PASSWORD or PASSWD, one ending in _PWD or _ACCESS_KEY_ID, PGPASSWORD and
 *  SECRET_KEY_BASE. */
export const CREDENTIAL_NAME = /((^|_)(KEY|TOKEN|SECRET|PASSWORD|PASSWD)|_PWD|_ACCESS_KEY_ID|^PGPASSWORD|^SECRET_KEY_BASE)$/i;

/** The line the request dialog and the .env import show for a name not shaped like a credential, else "". */
export function unusualSecretNameText(name: string): string {
  return CREDENTIAL_NAME.test(name) ? "" : `${name} is not a usual name for a secret. Allow it only if you know this program needs it.`;
}

/** ADR-0849, the three groups: a reserved name is "reserved", a credential-shaped one "credential", any
 *  other name "ask" (the user confirms it once). */
export function envNameGroup(name: string): "reserved" | "credential" | "ask" {
  return isReservedEnvName(name) ? "reserved" : CREDENTIAL_NAME.test(name) ? "credential" : "ask";
}

/** ADR-0849: may a secret under `name` go into a session, given the user's stored answer ("sessions" /
 *  "not-sessions")? A reserved name never; a credential-shaped name always; any other name after the user
 *  said "sessions", and "ask" while there is no answer yet. */
export function workspaceNameState(name: string, answer?: string): "in" | "out" | "ask" {
  const group = envNameGroup(name);
  if (group === "reserved") return "out";
  if (group === "credential" || answer === "sessions") return "in";
  return answer === "not-sessions" ? "out" : "ask";
}
