// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/plugins/install_resolved.test.ts: a plugin download goes to the address that was checked.
//
// The download host is looked up once (`deps.resolve`), every address is judged, and the request is sent to the
// checked addresses in order, with the name as Host and as TLS server name. A request that a proxy from the
// environment carries is sent to that proxy by name.

import { afterAll, beforeEach, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { installPluginFromUrl, type InstallDeps } from "./install.ts";

const work = mkdtempSync(join(tmpdir(), "lucid-install-resolved-"));
const ENV_KEYS = ["LUCID_PLUGINS_DIR", "LUCID_PLUGIN_DATA_DIR", "LUCID_PLUGIN_LOG_PATH", "HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "NO_PROXY", "no_proxy"] as const;
const saved = Object.fromEntries(ENV_KEYS.map((k) => [k, process.env[k]]));
beforeEach(() => {
  for (const k of ENV_KEYS) delete process.env[k];
  process.env.LUCID_PLUGINS_DIR = join(work, "plugins");
  process.env.LUCID_PLUGIN_DATA_DIR = join(work, "plugin-data");
  process.env.LUCID_PLUGIN_LOG_PATH = join(work, "lucid-plugins.jsonl");
});
afterAll(() => {
  for (const k of ENV_KEYS) if (saved[k] === undefined) delete process.env[k]; else process.env[k] = saved[k];
  rmSync(work, { recursive: true, force: true });
});

interface Sent { url: string; init: { headers?: Record<string, string>; redirect?: string; tls?: { serverName?: string } } }

/** Deps whose fetch records what it was asked and answers 404, and whose resolver gives `addresses`. */
function deps(addresses: string[] | Error, managed: InstallDeps["managedEgress"] = {}): { d: InstallDeps; sent: Sent[]; lookups: string[] } {
  const sent: Sent[] = [];
  const lookups: string[] = [];
  const fetchImpl = (async (url: string, init: Sent["init"]) => { sent.push({ url: String(url), init }); return new Response("", { status: 404 }); }) as unknown as typeof fetch;
  const resolve = async (host: string) => { lookups.push(host); if (addresses instanceof Error) throw addresses; return addresses; };
  const d = { fetchImpl, record: () => {}, managedEgress: managed, resolve, egress: {} } as InstallDeps;
  return { d, sent, lookups };
}

const URL_ = "https://plugins.example.com/pkg/one.lplugin.zip";

test("the download is sent to the checked address with the name kept", async () => {
  const { d, sent, lookups } = deps(["93.184.215.14"]);
  await installPluginFromUrl(URL_, "fixture-server", d);
  expect(lookups).toEqual(["plugins.example.com"]);
  expect(sent.length).toBe(1);
  const h = Object.fromEntries(Object.entries(sent[0]!.init.headers ?? {}).map(([k, v]) => [k.toLowerCase(), v]));
  expect({ host: new URL(sent[0]!.url).hostname, header: h.host, serverName: sent[0]!.init.tls?.serverName, redirect: sent[0]!.init.redirect })
    .toEqual({ host: "93.184.215.14", header: "plugins.example.com", serverName: "plugins.example.com", redirect: "error" });
});

test("an address in an organization's denied range refuses the download", async () => {
  const { d, sent } = deps(["10.1.2.3"], { deniedHosts: ["10.0.0.0/8"] });
  const r = await installPluginFromUrl(URL_, "fixture-server", d);
  expect({ ok: r.ok, gate: r.ok ? null : r.gate, sent: sent.length }).toEqual({ ok: false, gate: "download", sent: 0 });
});

test("a metadata address refuses the download", async () => {
  const { d, sent } = deps(["93.184.215.14", "169.254.169.254"]);
  const r = await installPluginFromUrl(URL_, "fixture-server", d);
  expect({ ok: r.ok, sent: sent.length }).toEqual({ ok: false, sent: 0 });
});

test("a name that does not resolve is not downloaded", async () => {
  const { d, sent } = deps(Object.assign(new Error("getaddrinfo ENOTFOUND plugins.example.com"), { code: "ENOTFOUND" }));
  const r = await installPluginFromUrl(URL_, "fixture-server", d);
  expect({ ok: r.ok, gate: r.ok ? null : r.gate, sent: sent.length }).toEqual({ ok: false, gate: "download", sent: 0 });
});

test("a request a proxy from the environment carries is sent to that proxy by name", async () => {
  process.env.HTTPS_PROXY = "http://proxy.corp.example:3128";
  const { d, sent, lookups } = deps(Object.assign(new Error("getaddrinfo ENOTFOUND plugins.example.com"), { code: "ENOTFOUND" }));
  await installPluginFromUrl(URL_, "fixture-server", d);
  expect({ lookups: lookups.length, sent: sent.map((s) => new URL(s.url).hostname) }).toEqual({ lookups: 0, sent: ["plugins.example.com"] });
});

test("a host listed in NO_PROXY is looked up even when a proxy is set", async () => {
  process.env.HTTPS_PROXY = "http://proxy.corp.example:3128";
  process.env.NO_PROXY = "example.com";
  const { d, sent, lookups } = deps(["93.184.215.14"]);
  await installPluginFromUrl(URL_, "fixture-server", d);
  expect({ lookups, sent: sent.map((s) => new URL(s.url).hostname) }).toEqual({ lookups: ["plugins.example.com"], sent: ["93.184.215.14"] });
});
