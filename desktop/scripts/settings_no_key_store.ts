// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// `bun --preload` this before an engine that a test starts: its vault has no key store, so this machine's own (Keychain,
// DPAPI, Secret Service) is never asked.

import { _setVaultBackendForTest } from "../engine_vault.ts";

_setVaultBackendForTest(() => null);
