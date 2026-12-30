// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-FLEET.L21 (ADR-0846): the host a git token was saved for is not a secret, so agents read host names as
// they are while the token itself is still replaced. ssh addresses clone as before; an address or host
// that starts with "-" is refused. Hosts with "_" are kept with their saved host. GitHub CI tokens go to the
// server GITHUB_SERVER_URL names.

import { afterAll, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { buildRedactor } from "../harness/omp/vault_redact_extension.ts";
import { credEnvPlan } from "./cred_env.ts";
import { _setVaultBackendForTest } from "./engine_vault.ts";
import { gitCredRef, gitLabelHostEnvName, gitSavedHostEnvName, gitTokenEnvName } from "./git_url.ts";
import { _resetVaultEnvForTest, applyVaultEnv, vaultRedactEnv } from "./vault_env.ts";
import { vaultPut } from "./vault_store.ts";
import * as ws from "./workspace.ts";
const { cloneErrorHint, cloneWithToken, hostTokenForUrl } = ws;
// Read through the namespace so a missing export fails as an assertion.
const savedTokenNote = (url: string, env: Record<string, string>): string => (ws as unknown as { savedTokenNote?: (u: string, e: Record<string, string>) => string }).savedTokenNote?.(url, env) ?? "";

const root = mkdtempSync(join(tmpdir(), "clone-round3-"));
const before = { file: process.env.LUCID_GUI_SETTINGS_FILE, dir: process.env.LUCID_ENGINE_VAULT_DIR, ssh: process.env.GIT_SSH_COMMAND };
afterAll(() => {
  _setVaultBackendForTest(null);
  _resetVaultEnvForTest();
  for (const n of [gitTokenEnvName("example.org"), gitSavedHostEnvName("example.org")]) delete process.env[n];
  if (before.file === undefined) delete process.env.LUCID_GUI_SETTINGS_FILE; else process.env.LUCID_GUI_SETTINGS_FILE = before.file;
  if (before.dir === undefined) delete process.env.LUCID_ENGINE_VAULT_DIR; else process.env.LUCID_ENGINE_VAULT_DIR = before.dir;
  if (before.ssh === undefined) delete process.env.GIT_SSH_COMMAND; else process.env.GIT_SSH_COMMAND = before.ssh;
  rmSync(root, { recursive: true, force: true });
});

const plan = (entries: Record<string, { value: string; label?: string; host?: string }>): Record<string, string> =>
  credEnvPlan({ refs: () => Object.keys(entries), read: (ref) => entries[ref]?.value ?? null, meta: (ref) => entries[ref] }, null);

describe("what agents read", () => {
  test("keeps host names and still replaces the token", () => {
    process.env.LUCID_GUI_SETTINGS_FILE = join(root, "lucid-gui.json");
    delete process.env.LUCID_ENGINE_VAULT_DIR;
    let held: Buffer | null = null;
    _setVaultBackendForTest(() => ({ kind: "dpapi", read: () => (held ? Buffer.from(held) : { missing: "absent" }), create: (k: Buffer) => { held = Buffer.from(k); return true; } }));
    vaultPut({ ref: gitCredRef("example.org"), value: "tok-round3-000001", kind: "apikey", source: "typed", label: "Git token (example.org)", host: "example.org" });
    applyVaultEnv();
    const names = vaultRedactEnv({}).LUCID_VAULT_REDACT_NAMES.split(",").filter(Boolean);
    expect(names).toContain(gitTokenEnvName("example.org"));
    const redact = buildRedactor(names.map((name) => ({ name, value: process.env[name] ?? "" })));
    expect(redact("origin  https://example.org/acme/widget.git (fetch)")).toBe("origin  https://example.org/acme/widget.git (fetch)");
    expect(redact("token tok-round3-000001")).not.toContain("tok-round3-000001");
  });
});

describe("ssh addresses", () => {
  test("are not refused by the http(s) parse check", async () => {
    process.env.GIT_SSH_COMMAND = "false"; // nothing is dialed
    for (const [i, url] of ["git@github-work:acme/widget.git", "git@gitserver:acme/widget.git", "git@git.example.org:/srv/widget.git", "ssh://git@[::1]/acme/widget.git"].entries()) {
      const r = await cloneWithToken(url, undefined, join(root, `ssh${i}`));
      expect(r.ok).toBe(false);
      expect(r.error ?? "").not.toContain("not a plain repository address");
    }
  });
  test("an address or host that starts with a dash is refused before anything runs", async () => {
    for (const [i, url] of ["git@-oProxyCommand=x:acme/widget.git", "-oProxyCommand=x:acme/widget.git", "ssh://-oProxyCommand=x/acme/widget.git"].entries()) {
      const parent = join(root, `dash${i}`);
      const r = await cloneWithToken(url, undefined, parent);
      expect(r.ok).toBe(false);
      expect(existsSync(parent)).toBe(false);
    }
  });
});

describe("hosts with an underscore", () => {
  test("keep the host they were saved for", () => {
    const env = plan({ [gitCredRef("git_srv.example.org")]: { value: "tok1", host: "git_srv.example.org" } });
    expect(env[gitSavedHostEnvName("git_srv.example.org")]).toBe("git_srv.example.org");
    expect(vaultPut({ ref: gitCredRef("git_srv.example.org"), value: "tok-round3-000002", kind: "apikey", source: "typed", host: "git_srv.example.org" }).host).toBe("git_srv.example.org");
    expect(hostTokenForUrl("https://git.srv.example.org/acme/widget", env)).toBeNull();
  });
  test("an older entry with no host is not used for a host with an underscore", () => {
    const env = plan({ [gitCredRef("git.srv.example.org")]: { value: "tok1" } });
    expect(hostTokenForUrl("https://git_srv.example.org/acme/widget", env)).toBeNull();
  });
});

describe("older entries", () => {
  test("a label whose host gives another vault name is not a host", () => {
    const env = plan({ [gitCredRef("example.org")]: { value: "tok1", label: "Git token (work)" } });
    expect(env[gitLabelHostEnvName("example.org")]).toBeUndefined();
    expect(hostTokenForUrl("https://example.org/acme/widget", env)).toBe("tok1");
  });
  test("a clone that cannot use one asks to save the token again", () => {
    const env = plan({ [gitCredRef("git.example.org")]: { value: "tok1" } });
    expect(savedTokenNote("https://git-example.org/acme/widget", env)).toContain("Save a token for git-example.org");
  });
});

describe("GitHub CI tokens", () => {
  test("go to the server GITHUB_SERVER_URL names, not to github.com", () => {
    const env = { GITHUB_TOKEN: "ci", GITHUB_SERVER_URL: "https://github.example.org" };
    expect(hostTokenForUrl("https://github.example.org/acme/widget", env)).toBe("ci");
    expect(hostTokenForUrl("https://github.com/acme/widget", env)).toBeNull();
    expect(hostTokenForUrl("https://github.com/acme/widget", { GITHUB_TOKEN: "ci", GITHUB_SERVER_URL: "https://github.com" })).toBe("ci");
  });
  test("go to the server GITHUB_SERVER_URL names only, whatever GH_HOST says", () => {
    const server = "https://git.corp.example/acme/widget";
    const other = "https://github.example.org/acme/widget";
    const pub = "https://github.com/acme/widget";
    for (const ghHost of ["github.com", "github.example.org", "git.corp.example"]) {
      for (const name of ["GITHUB_TOKEN", "GH_TOKEN"]) {
        const env = { [name]: "ci", GITHUB_SERVER_URL: "https://git.corp.example", GH_HOST: ghHost };
        expect(hostTokenForUrl(server, env)).toBe("ci");
        expect(hostTokenForUrl(pub, env)).toBeNull();
        expect(hostTokenForUrl(other, env)).toBeNull();
      }
    }
    // GH_HOST alone names the host; github.com is the host when neither variable names one.
    expect(hostTokenForUrl(other, { GITHUB_TOKEN: "ci", GH_HOST: "github.example.org" })).toBe("ci");
    expect(hostTokenForUrl(pub, { GITHUB_TOKEN: "ci", GH_HOST: "github.example.org" })).toBe("ci");
    expect(hostTokenForUrl(pub, { GITHUB_TOKEN: "ci", GITHUB_SERVER_URL: "https://github.com", GH_HOST: "github.example.org" })).toBe("ci");
    expect(hostTokenForUrl(other, { GITHUB_TOKEN: "ci", GITHUB_SERVER_URL: "https://github.com", GH_HOST: "github.example.org" })).toBeNull();
    // The other providers' variables set beside them keep their own tokens apart.
    const mixed = { GITHUB_TOKEN: "ci", GITLAB_TOKEN: "gl", GITHUB_SERVER_URL: "https://git.corp.example", CI_SERVER_URL: "https://github.example.org", GH_HOST: "github.example.org" };
    expect(hostTokenForUrl(server, mixed)).toBe("ci");
    expect(hostTokenForUrl(other, mixed)).toBe("gl");
  });
});

describe("a rejected token", () => {
  test("names the git version that can send it", () => {
    expect(cloneErrorHint("fatal: Authentication failed for 'https://example.org/acme/widget.git'", true)).toContain("git 2.31");
  });
});
