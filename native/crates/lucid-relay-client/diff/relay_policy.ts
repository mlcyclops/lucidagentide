// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for relay_policy: authorizeRelayConnect over endpoints and allowlists.
import { authorizeRelayConnect } from "../../../../desktop/managed_config.ts";

export async function cases(): Promise<unknown[]> {
  const policies = [
    { orgName: "Acme", allowed: ["relay.corp.internal:443", "my.omp.sh"] },
    { orgName: null, allowed: ["[::1]:8790", "FE80::1", "10.0.0.5:80", "bad.example:port", " ", "Upper.Example:8443", "127.0.0.1", "xn--bcher-kva.example", "a:b:c", "[fe80::2]", "h:0x10"] },
    { orgName: "Acme", allowed: [] },
    { orgName: "Acme", allowed: null },
  ];
  const endpoints = [
    "wss://anything.example", "wss://relay.corp.internal/r/abc", "wss://my.omp.sh/r/x", "wss://evil.example/r/x",
    "ws://relay.corp.internal:8790/r/x", "ws://relay.corp.internal:443/r/x", "relay.corp.internal:443", "my.omp.sh",
    "WSS://MY.OMP.SH/r/x", "not a url", "", "wss://", "ws://[::1]:8790/r/x", "ws://[::1]:8791/r/x", "wss://[fe80::1]/r/x",
    "ws://10.0.0.5/r/x", "wss://10.0.0.5/r/x", "ws://10.5/r/x", "ws://upper.example:8443", "ws://127.1/r/x", "ws://0x7f.0.0.1/r/x",
    "wss://bücher.example/r/x", "wss://my.omp.sh@evil.example/r/x", "wss://evil.example\\@my.omp.sh/r/x",
    "wss://evil.example#@my.omp.sh", "wss://my%2eomp%2esh/r/x", "https://my.omp.sh", "wss://my.omp.sh:99999/r/x",
    "wss://my.omp.sh./r/x", " wss://my.omp.sh/r/x", "wss:\\\\my.omp.sh/r/x", "ws://a:b:c/", "ws://h:16/", "wss://[fe80:0::2]/",
  ];
  const out: unknown[] = [];
  for (const p of policies) {
    const mc = { ...(p.orgName ? { orgName: p.orgName } : {}), collab: { ...(p.allowed ? { allowedRelays: p.allowed } : {}) } };
    for (const endpoint of endpoints) {
      const r = authorizeRelayConnect(endpoint, mc);
      out.push({ orgName: p.orgName, allowed: p.allowed, endpoint, ok: r.ok, reason: r.reason ?? null });
    }
  }
  return out;
}
