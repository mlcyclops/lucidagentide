// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/personal_door.ts - what this engine asks the Rust engine about the personal store it may not open while the
// Rust engine owns the group `personal` (docs/parity/personal-door-cases.json). The key and the address come in the
// start line. Each request carries a channel MAC (harness/omp/engine_channel.ts), so the key is never sent, and a reply
// is read only when its proof holds, so a program that took the port cannot put text into a prompt.

import { request } from "node:http";
import { randomBytes } from "../harness/crypto/fips_crypto.ts";
import { CHANNEL_MAC_HEADER, CHANNEL_NONCE_HEADER, CHANNEL_PROOF_HEADER, CHANNEL_TIME_HEADER, channelProof, channelRequestMac } from "../harness/omp/engine_channel.ts";
import { tokenValid } from "./origin_guard.ts";

/** How long a call waits. `learn` has no limit: it may ask a model. */
const WAIT_MS = 30_000;

let door: { key: string; url: string } | null = null;

/** The key and address of the start line; without both there is no door, and every call fails. */
export function takePersonalDoor(key: string | undefined, url: string | undefined): void {
  door = key && url ? { key, url } : null;
}

export type PersonalOp = "recall-preamble" | "learn" | "agent-recall" | "agent-retain" | "groom-ready" | "groom-write" | "graph-texts" | "lock" | "import-status" | "import-cancel";

/** The `data` of the proven answer. THROWS when there is none: no door, no answer, no proof, or a refusal. The message
 *  names the operation and holds nothing of what was asked or answered, except the reason of a proven refusal. */
export function askPersonal<T>(op: PersonalOp, body: object): Promise<T> {
  const failed = (why: string): Error => new Error(`the Rust engine could not be asked about the personal store (${op}): ${why}`);
  if (!door) return Promise.reject(failed("this engine was told no way to it"));
  const { key } = door;
  const url = new URL(`${door.url}/${op}`);
  const sent = Buffer.from(JSON.stringify(body));
  const nonce = randomBytes(16).toString("hex");
  const time = String(Date.now());
  const mac = channelRequestMac(key, nonce, "POST", url.pathname, time, sent);
  const { promise, resolve, reject } = Promise.withResolvers<T>();
  // node:http, which uses no proxy: what is said here must not leave this machine.
  const req = request({
    hostname: url.hostname, port: url.port, path: url.pathname, method: "POST", agent: false,
    headers: { "content-type": "application/json", "content-length": sent.length, [CHANNEL_NONCE_HEADER]: nonce, [CHANNEL_TIME_HEADER]: time, [CHANNEL_MAC_HEADER]: mac },
  }, (res) => {
    const parts: Buffer[] = [];
    res.on("data", (d: Buffer) => parts.push(d));
    res.on("error", () => reject(failed("the answer was cut off")));
    res.on("end", () => {
      const reply = Buffer.concat(parts);
      const status = res.statusCode ?? 0;
      const proof = res.headers[CHANNEL_PROOF_HEADER];
      if (!tokenValid(typeof proof === "string" ? proof : null, channelProof(key, mac, status, reply))) return reject(failed(`an answer without proof, status ${status}`));
      let r: { ok?: unknown; data?: unknown; error?: unknown };
      try { r = JSON.parse(reply.toString("utf8")) as typeof r; } catch { return reject(failed(`status ${status}`)); }
      if (status !== 200 || r?.ok !== true) return reject(failed(typeof r?.error === "string" ? r.error : `status ${status}`));
      resolve(r.data as T);
    });
  });
  const timer = op === "learn" ? undefined : setTimeout(() => req.destroy(new Error("no answer in time")), WAIT_MS);
  req.on("error", (e) => reject(failed(e.message)));
  req.end(sent);
  return promise.finally(() => clearTimeout(timer));
}
