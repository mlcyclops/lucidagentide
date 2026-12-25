// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript side of tests/ts_vault_destinations.rs: the pure functions of the real desktop/vault_destinations.ts.
// Usage: bun interop_vault_destinations.ts <file>; the file holds {names, scrub, inputs}. The vault is empty.

import { readFileSync } from "node:fs";
import { azureSecretName, lucidSecretTags, scrubValues, validateDestinationInput } from "../../../../desktop/vault_destinations.ts";

const input = JSON.parse(readFileSync(process.argv[2]!, "utf8"));
const tried = (f: () => unknown): unknown => { try { return f(); } catch (e) { return { error: (e as Error).message }; } };
console.log(JSON.stringify({
  names: input.names.map((r: string) => tried(() => azureSecretName(r))),
  tags: input.names.map((r: string, i: number) => lucidSecretTags(r, "pem", 1_700_000_000_000 + i)),
  scrub: input.scrub.map(([text, secrets]: [string, string[]]) => scrubValues(text, secrets)),
  inputs: input.inputs.map((i: unknown) => tried(() => validateDestinationInput(i))),
}));
