// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/env_name_policy.ts` has no TS tests: one test per branch of its source.

use lucid_vault::env_name_policy::*;
use lucid_vault::vault_types::is_env_name;

#[test]
fn char_env_name_policy_every_reserved_prefix_in_any_case() {
    for name in [
        "LUCID_X",
        "omp_x",
        "Pi_X",
        "BUN_INSTALL",
        "node_extra_ca_certs",
        "GIT_SSH_COMMAND",
        "PYTHONPATH",
        "python",
        "SSL_CERT_FILE",
        "DYLD_INSERT_LIBRARIES",
        "ld_preload",
    ] {
        assert!(is_reserved_env_name(name), "{name}");
    }
}

#[test]
fn char_env_name_policy_exact_names_reserve_only_the_whole_name() {
    for name in [
        "NODE_OPTIONS",
        "PATH",
        "path",
        "PATHEXT",
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "SystemRoot",
        "WINDIR",
        "ComSpec",
        "TEMP",
        "TMP",
        "TMPDIR",
        "SHELL",
        "BASH_ENV",
        "ENV",
        "PROMPT_COMMAND",
        "NO_PROXY",
    ] {
        assert!(is_reserved_env_name(name), "{name}");
    }
    for name in ["HOMEPAGE", "ENVIRONMENT", "MY_PATH", "SHELLY", "XTMP"] {
        assert!(!is_reserved_env_name(name), "{name}");
    }
}

#[test]
fn char_env_name_policy_suffix_and_infix_patterns() {
    for name in [
        "HTTPS_PROXY",
        "openai_base_url",
        "AWS_ENDPOINT",
        "MY_CA_BUNDLE",
        "x_ca_",
    ] {
        assert!(is_reserved_env_name(name), "{name}");
    }
    for name in [
        "PROXY",
        "PROXY_USER",
        "BASE_URL",
        "ENDPOINT",
        "CA_BUNDLE",
        "STRIPE_SECRET_KEY",
        "",
    ] {
        assert!(!is_reserved_env_name(name), "{name}");
    }
}

#[test]
fn char_env_name_policy_an_env_name_is_an_ascii_identifier_of_at_most_128() {
    assert!(is_env_name("A"));
    assert!(is_env_name("_a1"));
    assert!(is_env_name(&"A".repeat(128)));
    for bad in ["", "1A", "A-B", "A B", "A=B", "A\n", "\u{e9}", "A\0"] {
        assert!(!is_env_name(bad), "{bad:?}");
    }
    assert!(!is_env_name(&"A".repeat(129)));
}

#[test]
fn char_env_name_policy_key_envs_are_the_primary_ones_config_envs_add_the_fields() {
    let keys = provider_key_envs();
    let all = provider_config_envs();
    assert!(keys.contains("OPENAI_API_KEY"));
    assert!(keys.contains("AWS_BEARER_TOKEN_BEDROCK"));
    assert!(!keys.contains("AZURE_OPENAI_BASE_URL"));
    assert!(all.contains("AZURE_OPENAI_BASE_URL"));
    assert!(all.contains("NODE_EXTRA_CA_CERTS"));
    assert!(keys.is_subset(&all));
    assert!(!keys.contains(""));
}

#[test]
fn char_env_name_policy_the_engine_may_hold_a_reserved_name_only_when_settings_configures_it() {
    assert!(may_hold_global_env("STRIPE_SECRET_KEY"));
    assert!(may_hold_global_env("AZURE_OPENAI_BASE_URL"));
    assert!(may_hold_global_env("NODE_EXTRA_CA_CERTS"));
    assert!(!may_hold_global_env("NODE_OPTIONS"));
    assert!(!may_hold_global_env("OPENAI_BASE_URL"));
    // The exception matches the configured spelling only.
    assert!(!may_hold_global_env("node_extra_ca_certs"));
    assert!(!may_hold_global_env("not a name"));
}

#[test]
fn char_env_name_policy_a_workspace_secret_never_takes_a_reserved_name() {
    assert!(may_hold_workspace_env("STRIPE_SECRET_KEY"));
    assert!(may_hold_workspace_env("OPENAI_API_KEY"));
    assert!(!may_hold_workspace_env("NODE_EXTRA_CA_CERTS"));
    assert!(!may_hold_workspace_env("AZURE_OPENAI_BASE_URL"));
    assert!(!may_hold_workspace_env("PATH"));
    assert!(!may_hold_workspace_env("1BAD"));
}

#[test]
fn char_env_name_policy_stricter_than_the_original() {
    for name in [
        "NPM_CONFIG_REGISTRY",
        "electron_run_as_node",
        "BASHOPTS",
        "BROWSER",
        "CLASSPATH",
        "DOTNET_STARTUP_HOOKS",
        "EDITOR",
        "GCONV_PATH",
        "GOFLAGS",
        "JAVA_TOOL_OPTIONS",
        "JDK_JAVA_OPTIONS",
        "_JAVA_OPTIONS",
        "LESSCLOSE",
        "LESSOPEN",
        "MAKEFLAGS",
        "OPENSSL_CONF",
        "OPENSSL_ENGINES",
        "OPENSSL_MODULES",
        "PAGER",
        "PERL5DB",
        "PERL5LIB",
        "perl5opt",
        "PS4",
        "PSModulePath",
        "RUBYLIB",
        "RUBYOPT",
        "RUSTC",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
        "RUSTFLAGS",
        "SHELLOPTS",
        "SSH_ASKPASS",
        "SSLKEYLOGFILE",
        "SUDO_ASKPASS",
        "VISUAL",
        "XDG_CONFIG_HOME",
        "ZDOTDIR",
        "OPENAI_API_BASE",
        "AWS_ENDPOINT_URL",
        "AWS_ENDPOINT_URL_S3",
        "CARGO_BUILD_RUSTC_WRAPPER",
        "CARGO_BUILD_RUSTC",
        "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_RUSTFLAGS",
        "cargo_home",
        "CARGO_REGISTRIES_MINE_CREDENTIAL_PROVIDER",
        "GNUMAKEFLAGS",
        "MAKEFILES",
        "MANPAGER",
        "GH_PAGER",
        "AWS_PAGER",
        "GH_BROWSER",
        "KUBE_EDITOR",
        "GOENV",
        "GOTOOLCHAIN",
        "GOPROXY",
        "MAVEN_OPTS",
        "GRADLE_OPTS",
        "JAVA_HOME",
        "PIP_INDEX_URL",
        "PIP_EXTRA_INDEX_URL",
        "PIP_CONFIG_FILE",
        "UV_INDEX_URL",
        "CORECLR_ENABLE_PROFILING",
        "CORECLR_PROFILER_PATH",
        "DOCKER_HOST",
        "KUBECONFIG",
        "AWS_CONFIG_FILE",
        "LUA_INIT",
        "LUA_INIT_5_4",
        "PHP_INI_SCAN_DIR",
        "ANTHROPIC_CUSTOM_HEADERS",
        "OPENAI_TTS_URL",
    ] {
        assert!(is_reserved_env_name(name), "{name}");
        assert!(!may_hold_global_env(name), "{name}");
        assert!(!may_hold_workspace_env(name), "{name}");
    }
    // Ordinary secrets stay storable.
    for name in [
        "DATABASE_URL",
        "NPM_TOKEN",
        "CARGO_REGISTRY_TOKEN",
        "CARGO_REGISTRIES_MINE_TOKEN",
        "PIP_TOKEN",
        "JAVA_HOME_TOKEN",
        "GH_TOKEN",
        "RUSTUP_TOKEN",
        "EDITOR_API_KEY",
        "API_BASE",
    ] {
        assert!(may_hold_workspace_env(name), "{name}");
    }
}
