// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-FLEET.L21 (ADR-0846): a saved git token carries the host it was saved for (host and port) in its vault
// metadata, and the engine compares that host exactly. A token saved earlier with no host is used only for
// the host its label names, or, with no label naming one, for the host whose name gives its slug. The vault
// names stay as they are.

import { afterAll, describe, expect, test } from "bun:test";
import { randomBytes } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { credEnvPlan } from "./cred_env.ts";
import { _setVaultBackendForTest, openVault, sealEntries } from "./engine_vault.ts";
import { vaultPut, vaultRotate } from "./vault_store.ts";
import { gitCredRef, gitSavedHostEnvName, gitTokenEnvName } from "./git_url.ts";
import { hostTokenForUrl } from "./workspace.ts";

const plan = (entries: Record<string, { value: string; label?: string; host?: string }>): Record<string, string> =>
  credEnvPlan({
    refs: () => Object.keys(entries),
    read: (ref) => entries[ref]?.value ?? null,
    meta: (ref) => entries[ref],
  }, null);

describe("a token saved with its host", () => {
  test("is passed to the engine beside the token", () => {
    const env = plan({ [gitCredRef("example.org")]: { value: "tok1", label: "Git token (example.org)", host: "example.org:8443" } });
    expect(env[gitTokenEnvName("example.org")]).toBe("tok1");
    expect(env[gitSavedHostEnvName("example.org")]).toBe("example.org:8443");
  });
  test("is used on that host and port only", () => {
    const at8443 = plan({ [gitCredRef("example.org")]: { value: "tok1", host: "example.org:8443" } });
    expect(hostTokenForUrl("https://example.org:8443/acme/widget", at8443)).toBe("tok1");
    expect(hostTokenForUrl("https://example.org/acme/widget", at8443)).toBeNull();
    const at443 = plan({ [gitCredRef("example.org")]: { value: "tok1", host: "example.org" } });
    expect(hostTokenForUrl("https://example.org/acme/widget", at443)).toBe("tok1");
    expect(hostTokenForUrl("https://example.org:8443/acme/widget", at443)).toBeNull();
  });
  test("is not used for another host whose name gives the same vault name", () => {
    const env = plan({ [gitCredRef("git.example.org")]: { value: "tok1", host: "git.example.org" } });
    expect(hostTokenForUrl("https://git-example.org/acme/widget", env)).toBeNull();
    expect(hostTokenForUrl("https://git.example.org/acme/widget", env)).toBe("tok1");
  });
  test("with no host stored or named, is not used where its vault name does not give the host", () => {
    const env = plan({ [gitCredRef("git.example.org")]: { value: "tok1" } });
    expect(hostTokenForUrl("https://git-example.org/acme/widget", env)).toBeNull();
  });
});

describe("a token saved earlier without a host", () => {
  test("is used only for the host its label names", () => {
    const env = plan({ [gitCredRef("git.example.org")]: { value: "tok1", label: "Git token (git.example.org)" } });
    expect(hostTokenForUrl("https://git.example.org/acme/widget", env)).toBe("tok1");
    expect(hostTokenForUrl("https://git-example.org/acme/widget", env)).toBeNull();
  });
  test("with no label naming a host, is used where its vault name gives the host", () => {
    const env = plan({ [gitCredRef("git.example.org")]: { value: "tok1" } });
    expect(hostTokenForUrl("https://git.example.org/acme/widget", env)).toBe("tok1");
  });
});

describe("the engine vault", () => {
  test("keeps the saved host in the entry metadata", () => {
    const key = randomBytes(32);
    const at = Date.now();
    const sealed = sealEntries(key, { git_pat_example_org: { ref: "git_pat_example_org", value: "tok1", label: "Git token (example.org)", kind: "apikey", source: "typed", addedAt: at, updatedAt: at, host: "example.org:8443" } });
    expect(openVault(key, sealed, at).entries.git_pat_example_org?.host).toBe("example.org:8443");
  });
});

describe("storing over a saved token", () => {
  const before = { file: process.env.LUCID_GUI_SETTINGS_FILE, dir: process.env.LUCID_ENGINE_VAULT_DIR };
  const root = mkdtempSync(join(tmpdir(), "saved-token-host-"));
  afterAll(() => {
    _setVaultBackendForTest(null);
    if (before.file === undefined) delete process.env.LUCID_GUI_SETTINGS_FILE; else process.env.LUCID_GUI_SETTINGS_FILE = before.file;
    if (before.dir === undefined) delete process.env.LUCID_ENGINE_VAULT_DIR; else process.env.LUCID_ENGINE_VAULT_DIR = before.dir;
    rmSync(root, { recursive: true, force: true });
  });
  test("a new value without a host drops the old host; a rotation keeps it", () => {
    process.env.LUCID_GUI_SETTINGS_FILE = join(root, "lucid-gui.json");
    delete process.env.LUCID_ENGINE_VAULT_DIR;
    let held: Buffer | null = null;
    _setVaultBackendForTest(() => ({ kind: "dpapi", read: () => (held ? Buffer.from(held) : { missing: "absent" }), create: (k: Buffer) => { held = Buffer.from(k); return true; } }));
    expect(vaultPut({ ref: "git_pat_example_org", value: "tok-first-000000001", kind: "apikey", source: "typed", host: "example.org:8443" }).host).toBe("example.org:8443");
    expect(vaultRotate("git_pat_example_org", "tok-second-00000002")?.host).toBe("example.org:8443");
    expect(vaultPut({ ref: "git_pat_example_org", value: "tok-third-000000003", kind: "apikey", source: "env-import" }).host).toBeUndefined();
  });
});
