// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Cases for the hosting relay check, written to tests/fixtures/hosting_relay/hosting_differential.json. The check is
// not in this branch's desktop/ yet, so the checkout to read is an argument. From the repo root:
//   bun native/crates/lucid-relay-client/diff/hosting_relay.ts <checkout of 76ab623ff>
import { join, resolve } from "node:path";

const root = resolve(process.argv[2] ?? ".");
const m = await import(join(root, "desktop/collab/manager.ts"));

const long = "a".repeat(3_000);
const policies: unknown[] = [
  null,
  {},
  [],
  { orgName: "Acme" },
  { orgName: "Acme", collab: null },
  { orgName: "Acme", collab: {} },
  { orgName: null, collab: { allowedRelays: ["relay.corp.example"] } },
  { orgName: "", collab: { allowedRelays: ["relay.corp.example:443"], allowedBinds: ["10.0.0.5"] } },
  { orgName: "Acme", collab: { allowedRelays: [], allowedBinds: [] } },
  { orgName: "Acme", collab: { allowedRelays: null, allowedBinds: null, allowServe: null } },
  { orgName: "Acme", collab: { allowedRelays: ["127.0.0.1:8790", "[::1]:8790", "RELAY.Corp.Example:8443", "xn--bcher-kva.example"], allowedBinds: ["10.0.0.5:8790", "[FD00::5]:8790", "0.0.0.0:1", "::"] } },
  { orgName: "Acme", collab: { allowedRelays: ["b\u00fccher.example", "relay.c\u043erp.example", " relay.corp.example "], allowedBinds: [" 10.0.0.5 ", "10.0.0.6:"] } },
  { orgName: "Acme", collab: { allowServe: false } },
  { orgName: "Acme", collab: { allowedRelays: ["relay.corp.example:443.4", "127.0.0.1:0x2256", "b\u00fccher.example:+443"], allowedBinds: ["10.0.0.5:8790.4", "fd00::5", "0.0.0.0:8790.0"] } },
  { orgName: "Acme", collab: { allowServe: true, allowedRelays: [long, long + ".example:443"], allowedBinds: [long] } },
];
const OWN = ["ws://127.0.0.1:8790", "ws://10.0.0.5:8790", "ws://[::1]:8790", "ws://[fd00::5]:8790", "ws://0.0.0.0:8790"];
const pairs: [string, string | null][] = [
  ...OWN.flatMap((own): [string, string | null][] => [[own, own], [own, null], [own + "/", own], [own.replace(":8790", ":8791"), own]]),
  ["ws://127.1:8790", OWN[0]!], ["WS://0x7f.0.0.1:8790/x?y#z", OWN[0]!], ["ws://localhost:8790", OWN[0]!], ["wss://127.0.0.1:8790", OWN[0]!],
  ["http://127.0.0.1:8790", OWN[0]!], ["127.0.0.1:8790", OWN[0]!], ["ws://user@127.0.0.1:8790", OWN[0]!], ["ws://127.0.0.1:8790@relay.example.org", OWN[0]!],
  ["ws://127.0.0.1:8790", "not a url"], ["not a url", "not a url"], ["", ""], ["foo:x", OWN[0]!], ["ws://127.0.0.1", "ws://127.0.0.1:80"],
  ["wss://relay.corp.example", null], ["wss://relay.corp.example:443/", null], ["ws://relay.corp.example", null], ["wss://RELAY.CORP.example:8443", null], ["relay.corp.example:443", null],
  ["wss://relay.corp.example.", null], ["wss://relay.corp.example@relay.example.org", null], ["wss://relay.example.org#@relay.corp.example", null], ["wss://relay.example.org\\@relay.corp.example", null],
  ["wss://relay%2ecorp%2eexample", null], ["wss://relay.corp.example:99999", null], ["wss://relay.c\u043erp.example", null], ["wss://b\u00fccher.example", null], ["wss://relay\u3002corp\u3002example", null], ["wss://", null], ["wss:///", null], ["wss://relay.corp.example?x", null],
  ["https://relay.corp.example", null], [" wss://relay.corp.example ", null], ["wss://" + long + ".example", null], ["wss://relay.corp.example/" + long, null],
];
const check = [];
for (const [policy, config] of policies.entries()) for (const [pair, [wsBase, serving]] of pairs.entries()) {
  const r = m.hostingAuthz(wsBase, serving, config);
  check.push({ policy, pair, ok: r.ok, reason: r.reason ?? null });
}
const urls = [
  ...pairs.map(([u]) => u), "wss://relay.aiworkshopapps.com", "wss://RELAY.aiworkshopapps.com:443/", "wss://relay.aiworkshopapps.com.", "wss://relay.aiworkshopapps.com:8443", "wss:relay.aiworkshopapps.com",
  "ws://relay.aiworkshopapps.com", "ws://relay.aiworkshopapps.com:x@127.0.0.1:9000", "wss://relay.aiworkshopapps.com.example.org", "wss://relay.\u0430iworkshopapps.com", "ws://LOCALHOST:1", "ws://localhost.", "ws://127.0.0.2", "ws://[::ffff:127.0.0.1]", "ws://[0:0::1]", "ws:/127.0.0.1", "ws:", "\tws://127.0.0.1\n",
];
const address = urls.map((url) => ({ url, hosted: m.isHostedRelay(url), token: m.tokenTransportOk(url), ws: m.isRelayWsUrl(url) }));
const dest = new URL("../tests/fixtures/hosting_relay/hosting_differential.json", import.meta.url).pathname;
await Bun.write(dest, JSON.stringify({ policies, pairs, check, address }) + "\n");
console.log(check.length, address.length);
