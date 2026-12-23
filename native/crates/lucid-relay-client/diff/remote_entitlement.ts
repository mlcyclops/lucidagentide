// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for remote_entitlement. No network: fetch is scripted with a real Response.
import {
  createRemoteCheckout, decodeClaims, entitlementActive, isEntitlementDenied, remoteGate,
} from "../../../../desktop/collab/remote_entitlement.ts";
import { RELAY_NOT_ENTITLED_REASON } from "../../../../desktop/collab/relay_client.ts";

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [{ fn: "reason", output: RELAY_NOT_ENTITLED_REASON }];
  const b64 = (s: string) => Buffer.from(s, "utf8").toString("base64");
  const url = (s: string) => b64(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  const payloads = [
    "{}", "[]", '["premium"]', "1", "null", "true", '"x"', "", "{", '{"premium":true}', '{"admin":true,"premium":false}',
    '{"premium":"true","admin":1}', '{"premium":false}', '{"premium":true,"premium":false}', '{"premium":false,"premium":true}',
    '{"Premium":true}', '{"nested":{"premium":true}}', '{"email":"a@b.io","exp":1700000000,"premium":true}',
    '{"email":"\u00e9@\u{1f600}.io"}', '{"a":"\\ud800","premium":true}', '{"a":1e400,"admin":true}', ' \t\r\n{"admin":true} ', '\ufeff{"admin":true}',
    '{"premium":true}x', '{"s":">>>???~~~","admin":true}',
  ];
  const tokens: string[] = [];
  for (const p of payloads) {
    tokens.push(`h.${url(p)}.s`, `h.${b64(p)}.s`);
  }
  const good = url('{"premium":true}');
  tokens.push(
    "", "a", "a.b", "a.b.c.d", "..", ".x.", "a..c", `.${good}.`, `h.${good}.s.t`, `h.${good}`,
    `h.${good.slice(0, 4)} ${good.slice(4)}.s`, `h.${good.slice(0, 4)}\n\t  ${good.slice(4)}.s`, `h.${good}=.s`, `h.${good}===.s`,
    `h.${good}A.s`, `h.@@@.s`, `h.\u00e9\u00e9\u00e9\u00e9.s`, `h.A.s`, `h.AAAAA.s`,
  );
  for (const token of tokens) {
    const claims = decodeClaims(token) as Record<string, unknown> | null;
    const picked = claims && Object.fromEntries(["premium", "admin", "email", "exp"].filter((k) => claims[k] !== undefined).map((k) => [k, claims[k]]));
    out.push({ fn: "decode", token, output: claims === null ? null : JSON.stringify(picked, (_k, x) => (typeof x === "string" ? x.toWellFormed() : x)), active: entitlementActive(token) });
  }

  for (const phase of ["ended", "live", "Ended", ""]) {
    for (const note of [RELAY_NOT_ENTITLED_REASON, RELAY_NOT_ENTITLED_REASON + " ", "room closed", "", null]) {
      out.push({ fn: "denied", phase, note, output: isEntitlementDenied({ phase, note }) });
    }
  }
  for (const signedIn of [true, false]) for (const denied of [true, false]) out.push({ fn: "gate", signedIn, denied, output: remoteGate(signedIn, denied) });

  // Both sides agree on these; the port's stricter rules are tested in tests/ts_remote_entitlement.rs.
  const ok = '{"result":{"url":"https://c.example/s"}}';
  const bodies = [
    ok, "", "not json", "null", "[]", "1", '"s"', "{}", '{"result":null}', '{"result":[]}', '{"result":{}}', '{"result":{"url":""}}',
    '{"result":{"url":5}}', '{"result":{"url":true}}', "\ufeff" + ok,
  ];
  for (const error of ["true", "1", "1e400", '"x"', "{}", "[]"]) bodies.push(`{"error":${error},"result":{"url":"https://c.example/s"}}`);
  const run = async (base: string, token: string | null, packId: string | undefined, status: number, body: string | null) => {
    const calls: unknown[] = [];
    const fetchImpl = (async (u: string, init: RequestInit) => {
      calls.push({ url: u, method: init.method, headers: init.headers, body: init.body });
      if (body === null) throw new Error("network down");
      // Bytes, as a network reply arrives: `json()` drops a byte order mark only then.
      return new Response(new TextEncoder().encode(body), { status });
    }) as unknown as typeof fetch;
    const output = await createRemoteCheckout({ functionsBaseUrl: base, token, packId, fetchImpl });
    out.push({ fn: "checkout", base, token, packId: packId ?? null, status, body, calls, output });
  };
  for (const body of bodies) await run("https://f.example", "tok", undefined, 200, body);
  for (const status of [200, 201, 299, 300, 400, 401, 403, 500]) await run("https://f.example", "tok", undefined, status, ok);
  for (const base of ["", "https://f.example/", "https://f.example//", "https://f.example/a/b"]) await run(base, "tok", undefined, 200, ok);
  for (const token of [null, "", " ", "a b"]) await run("https://f.example", token, undefined, 200, ok);
  for (const packId of ["", "other\"pack\\"]) await run("https://f.example", "tok", packId, 200, ok);
  await run("https://f.example", "tok", undefined, 200, null);
  return out;
}
