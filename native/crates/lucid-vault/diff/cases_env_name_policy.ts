// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/env_name_policy.ts. gen.ts calls the default export with its `add`.
// The two provider-env sets are generated from auth_status.ts, so a provider added there shows up here.

import { isReservedEnvName, mayHoldGlobalEnv, mayHoldWorkspaceEnv, providerConfigEnvs, providerKeyEnvs } from "../../../../desktop/env_name_policy.ts";
import type { Add } from "./gen.ts";

export default function envNamePolicyCases(add: Add): void {
  const names = [
    "", "A", "_", "1A", "A-B", "A B", "A\n", "PATH\n", "\u00e9", "a".repeat(128), "a".repeat(129),
    "LUCID_X", "lucid_x", "LUCIDX", "omp_a", "PI_A", "PIE", "BUN_A", "NODE_A", "NODE_OPTIONS", "node_extra_ca_certs", "NODE_EXTRA_CA_CERTS",
    "GIT_DIR", "GITHUB_TOKEN", "PYTHONPATH", "PYTHON", "SSL_CERT_DIR", "DYLD_X", "LD_PRELOAD", "PATH", "Path", "PATHEXT", "MY_PATH", "HOME", "HOMEPAGE",
    "USERPROFILE", "APPDATA", "LOCALAPPDATA", "SYSTEMROOT", "WINDIR", "COMSPEC", "TEMP", "TMP", "TMPDIR", "SHELL", "BASH_ENV", "ENV", "PROMPT_COMMAND",
    "NO_PROXY", "HTTPS_PROXY", "PROXY", "A_BASE_URL", "BASE_URL", "A_ENDPOINT", "ENDPOINT", "A_CA_B", "CA_B", "A_CA", "AZURE_OPENAI_BASE_URL",
    "azure_openai_base_url", "OPENAI_API_KEY", "OPENAI_BASE_URL", "GOOGLE_APPLICATION_CREDENTIALS", "STRIPE_SECRET_KEY", "p\u017fth", "LUC\u0131D_X",
  ];
  names.forEach((n, i) => {
    add("is_reserved_env_name", `${i}`, n, isReservedEnvName);
    add("may_hold_global_env", `${i}`, n, mayHoldGlobalEnv);
    add("may_hold_workspace_env", `${i}`, n, mayHoldWorkspaceEnv);
  });
  add("provider_key_envs", "all", null, () => [...providerKeyEnvs()].sort());
  add("provider_config_envs", "all", null, () => [...providerConfigEnvs()].sort());
}
